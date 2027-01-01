//! W10Wheel: the startup, the tray, the commands and the exit, on GPUI. The hooks run on a thread
//! of their own (InputEngine, in the library); the GUI is GPUI's, on the main thread, with a hidden
//! Win32 window beside it (host) for what Windows and the hook thread send.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::*;
use gpui_tray::{Icon, Tray};
use w10wheel::autostart;
use w10wheel::cli::{CliAction, IpcCommand, LaunchOptions, OpenDialog, parse_args};
use w10wheel::config::UiLanguage;
use w10wheel::config_store::ConfigStore;
use w10wheel::devices::ConnectedDevice;
use w10wheel::locale::{format_tray_tooltip, tr};
use w10wheel::remap::RemapConfig;
use w10wheel::settings::{DEFAULT_PROFILE, FILE_NAME, LoadError, find_profile, peek_language, user_profile_dir};
use w10wheel::{
    AdminStartResult, EngineConfig, EngineControl, HookFailure, InputEngine, InstanceLock,
    allow_setting_change_message, allow_taskbar_created_message, ipc, is_process_elevated,
    restart_as_admin, set_process_priority, system_ui_language, take_connected_devices,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows_sys::Win32::UI::Controls::LoadIconWithScaleDown;
use windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSMICON;

use crate::gui::dialog::{self, Answer, Level, Message};
use crate::gui::{custom_table, devices, lists, settings, windows_picker};
use crate::host::{self, HostEvent, HostWindow};
use crate::tray_menu;
use crate::win::{self, IconHandle};

actions!(w10wheel, [TrayActivate, OpenSettings, OpenDevices, TogglePause, About, Exit]);

/// The profile of this name chosen in the tray menu
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = w10wheel, no_json)]
struct SwitchProfile(String);

// The hooks are installed again this long after a resume or an unlock, and once more later in case
// the other software was late (see schedule_reinstall_hooks)
const REINSTALL_HOOKS_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(8)];
// An instance restarted as administrator waits for this one to exit
const ADMIN_RESTART_LOCK_WAIT: Duration = Duration::from_secs(30);
pub(crate) const PROGRAM_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (Rust)");

/// The state of W10Wheel, shared by the tray, the windows and the commands
pub(crate) struct AppState {
    pub store: ConfigStore,
    /// Counted at each load (apply_load): the number boxes show the loaded values, even one being
    /// edited
    pub loads: u64,
    /// Counted at each load given to the hook thread, also when a profile is added (HookFailure::load)
    engine_loads: u32,
    pub control: EngineControl,
    engine: Option<InputEngine>,
    /// The devices connected, while they are shown
    pub connected: Vec<ConnectedDevice>,
    pub paused: bool,
    pub settings: Option<AnyWindowHandle>,
    pub devices_window: Option<AnyWindowHandle>,
    tray: Option<Tray>,
    run_icon: Option<Icon>,
    stop_icon: Option<Icon>,
    last_activate: Option<Instant>,
    resume_seen: bool,
    // A later resume or unlock replaces the hooks installed again for an earlier one
    reinstall_generation: u64,
    session_tries: u32,
    host: Option<HostWindow>,
    _lock: InstanceLock,
}

impl Global for AppState {}

impl AppState {
    pub fn lang(&self) -> UiLanguage {
        self.store.config().ui_language
    }

    /// The mappings applied (Apply)
    pub fn push_mappings(&self) {
        let _ = self.control.set_mappings(effective_remap(&self.store), self.store.devices().clone());
    }

    /// The settings of a profile loaded (Reload, switching, deleting or resetting it): the priority
    /// set, and the triggers given the settings (the keyboard hook installed again, a scroll ended)
    pub fn apply_load(&mut self) {
        self.loads += 1;
        let _ = set_process_priority(self.store.config().process_priority);
        self.load_engine_config();
    }

    /// As apply_load, the priority left as it is (a profile added, a copy of the selected one)
    pub fn load_engine_config(&mut self) {
        self.engine_loads = self.engine_loads.wrapping_add(1);
        let _ = self.control.load_config(EngineConfig::from_store(&self.store), self.engine_loads);
    }

    /// A setting changed (or a list of programs): applied at once (a scroll goes on, with most of
    /// the scroll settings it started with: see TriggerEngine::set_config), and stored
    pub fn apply_change(&mut self) {
        self.apply_unstored();
        self.store.store();
    }

    fn apply_unstored(&self) {
        let _ = self.control.set_config(EngineConfig::from_store(&self.store));
    }
}

/// The common mapping for the triggers: off unless W10Wheel runs as administrator
fn effective_remap(store: &ConfigStore) -> RemapConfig {
    store.remap().effective(is_process_elevated())
}

/// A setting changed in a window: applied and stored, then the windows and the tray (the language,
/// the profile) shown again
pub(crate) fn mutate_config(cx: &mut App, edit: impl FnOnce(&mut w10wheel::config::Config)) {
    mutate_store(cx, |store| edit(store.config_mut()));
}

/// As mutate_config, of anything stored (e.g. the settings of a program)
pub(crate) fn mutate_store(cx: &mut App, edit: impl FnOnce(&mut ConfigStore)) {
    let state = cx.global_mut::<AppState>();
    edit(&mut state.store);
    state.apply_change();
    on_settings_changed(cx);
}

/// As mutate_store, but not stored yet: a slider being dragged changes its setting many times, and
/// stores it at the end (store_config)
pub(crate) fn mutate_unstored(cx: &mut App, edit: impl FnOnce(&mut ConfigStore)) {
    let state = cx.global_mut::<AppState>();
    edit(&mut state.store);
    state.apply_unstored();
    cx.refresh_windows();
}

/// Stores the settings changed by mutate_unstored
pub(crate) fn store_config(cx: &mut App) {
    cx.global_mut::<AppState>().store.store();
    on_settings_changed(cx);
}

/// The settings changed (a setting, another profile, a reload): the language of GPUI Kit, the
/// names for --sendLoadProp, the tray and the windows
pub(crate) fn on_settings_changed(cx: &mut App) {
    let state = cx.global::<AppState>();
    list_profiles_for_commands(&state.store);
    let lang = state.lang();
    gpui_kit::component::set_locale(locale_of(lang));
    sync_tray(cx);
    cx.refresh_windows();
}

fn locale_of(lang: UiLanguage) -> &'static str {
    match lang {
        UiLanguage::Ja => "ja",
        UiLanguage::En => "en",
    }
}

pub(crate) fn main() -> ExitCode {
    let _ = allow_taskbar_created_message();
    let _ = allow_setting_change_message();
    let action = parse_args(std::env::args().skip(1));
    // A command to each W10Wheel running (see ipc): 1 if none has taken it, nothing shown
    if let CliAction::Command(command) = &action {
        return if ipc::send_command(command) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if let CliAction::LoadProp(name) = &action {
        return if ipc::send_load_prop(name) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        // Resident in the tray: not ended when the last window is closed
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            crate::gui::sync_theme(None, cx);
            crate::win::sync_menu_theme();
            dialog::init(cx);
            cx.spawn(async move |cx| match action {
                CliAction::Run(options) => start(cx, options).await,
                CliAction::UnknownCommand(name) => command_error(cx, "Unknown Command", name).await,
                CliAction::InvalidArg { command, value } => {
                    command_error(cx, "Invalid Command Argument", format!("{command}: {value}")).await
                }
                CliAction::MissingProfileName => {
                    command_error(cx, "Specify the name of the profile", String::new()).await
                }
                CliAction::Command(_) | CliAction::LoadProp(_) => unreachable!(),
            })
            .detach();
        });
    if FAILED.load(Ordering::Relaxed) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// The language of the messages before the settings are loaded
fn startup_language(profile: Option<&str>) -> UiLanguage {
    peek_language(user_profile_dir(), profile, system_ui_language())
}

async fn command_error(cx: &mut AsyncApp, heading: &'static str, detail: String) {
    let lang = startup_language(None);
    gpui_kit::component::set_locale(locale_of(lang));
    let message = Message::new(Level::Error, tr(lang, heading), detail);
    dialog::ask(cx, message).await;
    cx.update(quit_failed);
}

async fn show_and_quit(cx: &mut AsyncApp, lang: UiLanguage, heading: &str, detail: String) {
    dialog::ask(cx, Message::new(Level::Error, heading, detail).buttons([tr(lang, "OK")])).await;
    cx.update(quit_failed);
}

/// Set when W10Wheel ends on an error: the exit code is 1 then, as before
static FAILED: AtomicBool = AtomicBool::new(false);

fn quit_failed(cx: &mut App) {
    FAILED.store(true, Ordering::Relaxed);
    cx.quit();
}

/// The heading (not translated) and the detail of an error of InstanceLock::acquire: another
/// instance running is told alone; another error (e.g. no temp folder) with its reason and the lock
/// file, as the Java version
fn lock_error_text(error: &std::io::Error, path: &Path) -> (&'static str, String) {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        ("W10Wheel is already running. This instance will exit.", String::new())
    } else {
        ("The lock file could not be opened", format!("{error}\n{}", path.display()))
    }
}

/// The buttons of the question at startup when W10Wheel is not running as administrator
const ADMIN_RESTART: usize = 0;
const ADMIN_CONTINUE: usize = 1;

/// "Do not ask again" is only the choice to run without the rights: checked with the restart, it is
/// asked again at the next startup without them
fn turns_off_admin_check(answer: &Answer) -> bool {
    answer.checked && answer.button == Some(ADMIN_CONTINUE)
}

async fn start(cx: &mut AsyncApp, options: LaunchOptions) {
    let lang = startup_language(options.profile.as_deref());
    gpui_kit::component::set_locale(locale_of(lang));

    let wait = if options.wait_for_lock {
        ADMIN_RESTART_LOCK_WAIT
    } else {
        Duration::ZERO
    };
    // Up to 30 s for the instance being replaced: not on the UI thread
    let lock = cx
        .background_executor()
        .spawn(async move { InstanceLock::acquire(wait) })
        .await;
    let lock = match lock {
        Ok(lock) => lock,
        Err(error) => {
            let (heading, detail) = lock_error_text(&error, &InstanceLock::path());
            return show_and_quit(cx, lang, tr(lang, heading), detail).await;
        }
    };

    // After the lock: an instance replaced, or one of an older version, may have stored a change until then
    let mut store = ConfigStore::new(user_profile_dir(), system_ui_language());
    let missing = store.load_startup(options.profile.as_deref());
    let lang = store.config().ui_language;
    gpui_kit::component::set_locale(locale_of(lang));

    if let Some(missing) = missing {
        let heading = format!("{}: {missing}", tr(lang, "The profile does not exist"));
        dialog::ask(cx, Message::new(Level::Error, heading, "").buttons([tr(lang, "OK")])).await;
    }

    if !is_process_elevated() && store.config().admin_check {
        let message = Message::new(
            Level::Warning,
            tr(lang, "W10Wheel is not running as administrator"),
            tr(
                lang,
                "So it won't work in the windows of some programs (those running as administrator). It's highly recommended to run it as administrator.",
            ),
        )
        .buttons([
            tr(lang, "Restart as administrator"),
            tr(lang, "Continue anyway"),
        ])
        .check(tr(lang, "Do not ask again"), false);
        let answer = dialog::ask(cx, message).await;
        if turns_off_admin_check(&answer) {
            store.config_mut().admin_check = false;
            store.store();
        }
        if answer.button == Some(ADMIN_RESTART) {
            let selected = store.selected_profile().to_owned();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let profile = (selected != DEFAULT_PROFILE).then_some(selected.as_str());
                    restart_as_admin(profile, OpenDialog::None)
                })
                .await;
            match result {
                AdminStartResult::Started => {
                    drop(lock);
                    cx.update(|cx| cx.quit());
                    return;
                }
                AdminStartResult::Canceled => {}
                AdminStartResult::Failed(error) => {
                    let message = Message::new(
                        Level::Error,
                        tr(lang, "Failed to restart as administrator"),
                        error.to_string(),
                    )
                    .buttons([tr(lang, "OK")]);
                    dialog::ask(cx, message).await;
                }
            }
        }
    }

    let _ = set_process_priority(store.config().process_priority);
    let config = EngineConfig::from_store(&store);
    let engine = match InputEngine::start(config, effective_remap(&store), store.devices().clone()) {
        Ok(engine) => engine,
        Err(error) => {
            let detail = error.to_string();
            let heading = if detail.contains("mouse hook") {
                tr(lang, "Failed mouse hook install")
            } else if detail.contains("keyboard hook") {
                tr(lang, "Failed keyboard hook install")
            } else {
                "W10Wheel"
            };
            drop(lock);
            return show_and_quit(cx, lang, heading, detail).await;
        }
    };

    let (sender, receiver) = async_channel::unbounded();
    let host = HostWindow::create(sender);
    cx.update(|cx| {
        cx.set_global(AppState {
            control: engine.control(),
            engine: Some(engine),
            connected: Vec::new(),
            store,
            paused: false,
            settings: None,
            devices_window: None,
            tray: None,
            run_icon: tray_icon(2),
            stop_icon: tray_icon(3),
            last_activate: None,
            resume_seen: false,
            reinstall_generation: 0,
            loads: 0,
            engine_loads: 0,
            session_tries: 0,
            host,
            _lock: lock,
        });
        init_app(cx, options.open, receiver);
    });
}

fn init_app(cx: &mut App, open: OpenDialog, receiver: async_channel::Receiver<HostEvent>) {
    list_profiles_for_commands(&cx.global::<AppState>().store);

    cx.on_action(|_: &TrayActivate, cx| on_tray_activate(cx))
        .on_action(|_: &OpenSettings, cx| settings::open(cx))
        .on_action(|_: &OpenDevices, cx| devices::open(cx, None))
        .on_action(|action: &SwitchProfile, cx| switch_profile_from_outside(cx, &action.0))
        .on_action(|_: &TogglePause, cx| toggle_paused(cx))
        .on_action(|_: &About, cx| settings::open_page(cx, Some(settings::ABOUT_PAGE)))
        .on_action(|_: &Exit, cx| exit(cx));

    // Also at the end of the session: GPUI runs these at WM_ENDSESSION, then ends the process (its
    // own hidden window gets it, maybe before the host window). The settings are not stored here:
    // each change is stored at once (of a slider: at the end of its drag, or as the window closes).
    cx.on_window_closed(settings::on_window_closed).detach();
    cx.on_window_closed(devices::on_window_closed).detach();
    cx.on_app_quit(|cx| {
        ipc::request_exit();
        host::restore_cursor();
        let state = cx.global_mut::<AppState>();
        let tray = state.tray.take();
        if let Some(tray) = tray {
            let _ = tray.close(cx);
        }
        let state = cx.global_mut::<AppState>();
        let _ = state.control.watch_scroll(0);
        // The host window first: no command is taken while exiting
        state.host = None;
        if let Some(engine) = state.engine.take() {
            let _ = engine.shutdown();
        }
        async {}
    })
    .detach();

    let state = cx.global::<AppState>();
    let tray = Tray::builder()
        .tooltip(tray_tooltip(state))
        .on_activate(TrayActivate)
        .menu(tray_menu);
    let tray = match state.run_icon.clone() {
        Some(icon) => tray.icon(icon),
        None => tray,
    };
    match tray.build(cx) {
        Ok(tray) => {
            cx.global_mut::<AppState>().tray = Some(tray);
            tray_menu::hook();
        }
        Err(error) => {
            let lang = cx.global::<AppState>().lang();
            let message = Message::new(
                Level::Error,
                tr(lang, "Failed to create system tray icon"),
                error.to_string(),
            )
            .buttons([tr(lang, "OK")]);
            cx.spawn(async move |cx| {
                dialog::ask(cx, message).await;
                cx.update(quit_failed);
            })
            .detach();
            return;
        }
    }

    let state = cx.global_mut::<AppState>();
    if let Some(host) = state.host.as_mut() {
        let _ = state.control.watch_scroll(host.hwnd());
        host.take_commands(
            |name| if is_switch_blocked() { None } else { find_profile_for_command(name) },
            || !is_switch_blocked(),
        );
    }

    cx.spawn(async move |cx| {
        while let Ok(event) = receiver.recv().await {
            cx.update(|cx| on_host_event(cx, event));
        }
    })
    .detach();

    // The end of the session seen by the hook thread while starting: nothing is shown for the exit
    if ipc::is_exit_requested() {
        return;
    }

    // Restarted as administrator from a window: it is opened again
    match open {
        OpenDialog::Settings => settings::open(cx),
        OpenDialog::Remapping => devices::open(cx, Some(devices::REMAPPING_TAB)),
        OpenDialog::None => {}
    }

    // After all, with the hooks installed: not waited for
    show_load_error(cx);
}

/// Exit (the menu, --sendExit): the hooks removed and the windows closed (on_app_quit)
pub(crate) fn exit(cx: &mut App) {
    ipc::request_exit();
    cx.quit();
}

thread_local! {
    /// Restarting as administrator, until the answers (to the question about the changes not saved,
    /// and to UAC)
    static RESTARTING_ADMIN: Cell<bool> = const { Cell::new(false) };
}

/// Restarting as administrator: the buttons that do it are disabled
pub(crate) fn restarting_admin() -> bool {
    RESTARTING_ADMIN.get()
}

/// Whether the profile cannot be switched from outside the settings window now (the tray menu,
/// --sendLoadProp), nor the settings read again (--sendReloadProp): something is being done with the
/// selected one, which would not be done after the switch (settings::same_profile), or would go on
/// with the other (the drag of a slider). A
/// question or an error is shown (any: also of a switch or a load), something is being chosen or
/// edited in a window opened from the settings, a mouse button is held in a window, or UAC is being
/// answered: the new instance is started with their name. Not from the App: a command is answered
/// from a window procedure, where the App may be in use.
fn is_switch_blocked() -> bool {
    is_reload_blocked() || win::is_mouse_held()
}

/// The same for the Reload button of the settings window, which is clicked with the mouse
pub(crate) fn is_reload_blocked() -> bool {
    restarting_admin()
        || dialog::is_shown()
        || custom_table::editing()
        || windows_picker::picking()
        || lists::browsing()
}

thread_local! {
    /// The names of the profiles that can be switched to, for find_profile_for_command: none until the
    /// settings file has been read
    static PROFILE_NAMES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn list_profiles_for_commands(store: &ConfigStore) {
    let names = if store.is_ever_loaded() { store.profile_names() } else { Vec::new() };
    PROFILE_NAMES.replace(names);
}

/// --sendLoadProp: the name of the profile as it is in the settings file (its case may differ). Not from
/// the App, as is_switch_blocked.
fn find_profile_for_command(name: &str) -> Option<String> {
    PROFILE_NAMES.with_borrow(|names| {
        // Default is always found
        if names.is_empty() { None } else { find_profile(names, name).map(str::to_owned) }
    })
}

/// The profile switched from outside the settings window, to a name of the list. The one selected
/// is not loaded again.
fn switch_profile_from_outside(cx: &mut App, name: &str) {
    if !ipc::is_exit_requested() && !is_switch_blocked() {
        settings::switch_profile(cx, name.to_owned());
    }
}

/// The submenu of the profiles, the selected one checked: None while there is only Default to choose.
/// The & of a name is shown as it is (it would underline the next character).
fn profiles_menu(lang: UiLanguage, names: &[String], selected: &str, blocked: bool) -> Option<MenuItem> {
    if selected == DEFAULT_PROFILE && names == [DEFAULT_PROFILE] {
        return None;
    }
    let items = names.iter().map(|name| {
        let label = settings::shown_profile_name(lang, name).replace('&', "&&");
        MenuItem::action(label, SwitchProfile(name.clone())).checked(name == selected)
    });
    Some(MenuItem::submenu(Menu::new(tr(lang, "Profile")).items(items)).disabled(blocked))
}

fn tray_menu(cx: &mut App) -> Vec<MenuItem> {
    let state = cx.global::<AppState>();
    let lang = state.lang();
    let store = &state.store;
    let mut menu = vec![
        MenuItem::action(tr(lang, "Settings..."), OpenSettings),
        MenuItem::action(tr(lang, "Device Settings..."), OpenDevices),
    ];
    menu.extend(profiles_menu(lang, &store.profile_names(), store.selected_profile(), is_switch_blocked()));
    menu.extend([
        MenuItem::action(tr(lang, "Pause"), TogglePause).checked(state.paused),
        MenuItem::separator(),
        MenuItem::action(tr(lang, "About"), About),
        MenuItem::action(tr(lang, "Exit"), Exit),
    ]);
    menu
}

fn tray_tooltip(state: &AppState) -> String {
    format_tray_tooltip(state.lang(), state.paused, state.store.selected_profile())
}

/// The tray shows the state: its icon, its tooltip (the profile), its menu (in the language)
pub(crate) fn sync_tray(cx: &mut App) {
    let state = cx.global::<AppState>();
    let Some(tray) = state.tray.clone() else {
        return;
    };
    let tooltip = tray_tooltip(state);
    let icon = if state.paused {
        state.stop_icon.clone()
    } else {
        state.run_icon.clone()
    };
    if let Some(icon) = icon {
        let _ = tray.set_icon(icon, cx);
    }
    let _ = tray.set_tooltip(Some(tooltip), cx);
    if !tray_menu::is_hooked() {
        let _ = tray.refresh_menu(cx);
    }
}

/// gpui-tray sends a left click (WM_LBUTTONUP) only: a double click is two of them within the
/// double-click time
fn on_tray_activate(cx: &mut App) {
    let now = Instant::now();
    let interval = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
    let state = cx.global_mut::<AppState>();
    if state
        .last_activate
        .is_some_and(|last| now.duration_since(last) <= interval)
    {
        state.last_activate = None;
        toggle_paused(cx);
    } else {
        state.last_activate = Some(now);
    }
}

/// The tray and the cursor show it at once; the hook thread follows (and tells if the pause could
/// not end: MouseHookFailed)
pub(crate) fn set_paused(cx: &mut App, paused: bool) {
    let state = cx.global_mut::<AppState>();
    state.paused = paused;
    let _ = state.control.set_paused(paused);
    if let Some(host) = state.host.as_ref() {
        host::set_cursor_paused(host.hwnd(), paused);
    }
    sync_tray(cx);
    cx.refresh_windows();
}

fn toggle_paused(cx: &mut App) {
    let paused = !cx.global::<AppState>().paused;
    set_paused(cx, paused);
}

fn on_host_event(cx: &mut App, event: HostEvent) {
    match event {
        HostEvent::Command(command) => {
            // Taken before the exit was asked, but not run yet: not run
            if ipc::is_exit_requested() && command != IpcCommand::SendExit {
                return;
            }
            match command {
                IpcCommand::SendExit => exit(cx),
                IpcCommand::SendPause(paused) => set_paused(cx, paused),
                IpcCommand::SendPauseToggle => toggle_paused(cx),
                // As the Reload button, without its error shown: the windows tell it
                IpcCommand::SendReloadProp => {
                    if !is_switch_blocked() {
                        reload_settings(cx);
                    }
                }
                IpcCommand::SendInitState => {
                    let state = cx.global::<AppState>();
                    let _ = state.control.init_state();
                    if let Some(host) = state.host.as_ref() {
                        host::reset_cursor(host.hwnd());
                    }
                }
            }
        }
        HostEvent::LoadProp(name) => switch_profile_from_outside(cx, &name),
        HostEvent::TrayMenu => {
            // Open already: not opened again once it is closed, as it was made before
            if tray_menu::is_open() {
                return;
            }
            if let Some(tray) = cx.global::<AppState>().tray.clone() {
                let _ = tray.refresh_menu(cx);
            }
            tray_menu::show();
        }
        // The input is not seen meanwhile (the secure desktop, the sleep): a scroll ended and the
        // records of the keys and buttons reset, at the event
        HostEvent::Lock => {
            let _ = cx.global::<AppState>().control.input_lost();
        }
        HostEvent::Suspend => {
            let state = cx.global_mut::<AppState>();
            state.resume_seen = false;
            let _ = state.control.input_lost();
        }
        HostEvent::Unlock => {
            let state = cx.global::<AppState>();
            let _ = state.control.input_lost();
            let _ = state.control.refresh_devices();
            schedule_reinstall_hooks(cx);
        }
        HostEvent::Resume { automatic } => {
            let state = cx.global_mut::<AppState>();
            if resume_resets_input(&mut state.resume_seen, automatic) {
                let _ = state.control.input_lost();
            }
            let _ = state.control.refresh_devices();
            schedule_reinstall_hooks(cx);
        }
        HostEvent::KeyboardHookFailed(failure) => keyboard_hook_failed(cx, failure),
        HostEvent::MouseHookFailed { error } => {
            // Exiting: nothing to show
            if ipc::is_exit_requested() {
                return;
            }
            set_paused(cx, true);
            let lang = cx.global::<AppState>().lang();
            show_error(cx, tr(lang, "Failed mouse hook install"), &os_error(error));
        }
        HostEvent::DevicesChanged => devices_changed(cx),
        HostEvent::RetrySessionNotification => {
            let state = cx.global_mut::<AppState>();
            state.session_tries += 1;
            let tries = state.session_tries;
            if let Some(host) = state.host.as_mut() {
                host.register_session(tries);
            }
        }
    }
}

/// Shown a little later, once for the changes until then: two devices moved together would show the
/// last one used again without end
fn devices_changed(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(100)).await;
        cx.update(|cx| {
            if let Some(connected) = take_connected_devices() {
                cx.global_mut::<AppState>().connected = connected;
                devices::refresh(cx);
            }
        });
    })
    .detach();
}

/// A resume is notified once or twice: PBT_APMRESUMEAUTOMATIC first, always, and
/// PBT_APMRESUMESUSPEND after it when the user wakes the system, maybe much later. The input is
/// reset at the automatic one, always, and at the user's only if it came alone (none since the
/// suspend): the hooks have seen the input since. `resume_seen` is set at a resume, cleared at the
/// suspend.
fn resume_resets_input(resume_seen: &mut bool, automatic: bool) -> bool {
    let reset = automatic || !*resume_seen;
    *resume_seen = true;
    reset
}

/// After a resume or an unlock, the hooks are installed again, first in the chain again: mouse
/// software can install its hook again then (e.g. X-Mouse Button Control), and W10Wheel ignores
/// the input it injects. Some time after the event, and once more later. Not while paused (none
/// is installed), nor with reinstallHooks off (the order of the hooks kept).
fn schedule_reinstall_hooks(cx: &mut App) {
    let state = cx.global_mut::<AppState>();
    state.reinstall_generation += 1;
    let generation = state.reinstall_generation;
    // Off now: not scheduled (turned on later, it waits for the next resume or unlock)
    if !state.store.config().reinstall_hooks {
        return;
    }
    cx.spawn(async move |cx| {
        for delay in REINSTALL_HOOKS_DELAYS {
            cx.background_executor().timer(delay).await;
            let current = cx.update(|cx| {
                let state = cx.global::<AppState>();
                // Turned off since: the rest is not done either
                if state.reinstall_generation != generation || !state.store.config().reinstall_hooks {
                    return false;
                }
                if !state.paused && state.store.config().reinstall_hooks {
                    let _ = state.control.reinstall_hooks();
                }
                true
            });
            if !current {
                return;
            }
        }
    })
    .detach();
}

/// The settings file read again (Reload, --sendReloadProp): false if it cannot be (then nothing
/// changes, see ConfigStore::reload)
pub(crate) fn reload_settings(cx: &mut App) -> bool {
    let state = cx.global_mut::<AppState>();
    let is_loaded = state.store.reload().is_ok();
    if is_loaded {
        let _ = state.control.load_mappings(effective_remap(&state.store), state.store.devices().clone());
        state.apply_load();
        devices::show_loaded(cx);
    }
    on_settings_changed(cx);
    is_loaded
}

/// The keyboard hook could not be installed (at startup, at a load, or turned on): the keyboard
/// trigger is turned off and the error shown, as .NET does
fn keyboard_hook_failed(cx: &mut App, failure: HookFailure) {
    let HookFailure { error, on_load, load } = failure;
    let state = cx.global_mut::<AppState>();
    // Of the settings before the last load (e.g. of the profile switched from): that load installs
    // the hook again, and tells its own failure
    if load != state.engine_loads {
        return;
    }
    // Reported again before the setting reached the hook thread: told once
    if !state.store.config().keyboard_hook {
        return;
    }
    state.store.turn_off_keyboard_hook(on_load);
    let _ = state.control.set_config(EngineConfig::from_store(&state.store));
    if !on_load {
        state.store.store();
    }
    let lang = state.lang();
    cx.refresh_windows();
    show_error(cx, tr(lang, "Failed keyboard hook install"), &os_error(error));
}

fn os_error(error: i32) -> String {
    std::io::Error::from_raw_os_error(error).to_string()
}

pub(crate) fn show_error(cx: &mut App, heading: &str, detail: &str) {
    let lang = cx.global::<AppState>().lang();
    dialog::show(cx, Message::new(Level::Error, heading, detail).buttons([tr(lang, "OK")]));
}

/// What is told of a settings file that could not be read, and why, with its path
fn load_error_texts(lang: UiLanguage, dir: Option<&Path>, error: &LoadError) -> (&'static str, String) {
    match error {
        LoadError::NewerVersion => {
            let path = dir.map_or_else(|| FILE_NAME.into(), |dir| dir.join(FILE_NAME));
            (tr(lang, "The settings file is of a newer version"), path.display().to_string())
        }
        LoadError::NotRead { path, error } => {
            let path = path.display().to_string();
            let why = if error.contains(&path) { error.clone() } else { format!("{path}\n{error}") };
            (tr(lang, "The settings file could not be read"), why)
        }
    }
}

/// That the settings file could not be read (at startup, at a Reload), if so
pub(crate) fn show_load_error(cx: &mut App) {
    let state = cx.global::<AppState>();
    if let Some(error) = state.store.load_error() {
        let (heading, why) = load_error_texts(state.lang(), state.store.dir(), error);
        show_error(cx, heading, &why);
    }
}

/// Restarts W10Wheel as administrator from a window, which the new instance opens again
/// (`open`): the settings are stored first, and their loss asked about if they cannot be. UAC
/// is asked on a thread of its own. Started: this one exits.
pub(crate) fn restart_admin(cx: &mut App, open: OpenDialog) {
    if restarting_admin() {
        return;
    }
    let state = cx.global_mut::<AppState>();
    state.store.store();
    let lang = state.lang();
    let selected = state.store.selected_profile().to_owned();
    let unsaved = state.store.is_unstored().then(|| loss_question(state));
    set_restarting_admin(cx, true);
    cx.spawn(async move |cx| {
        if let Some(message) = unsaved {
            let answer = dialog::ask(cx, message.buttons([tr(lang, "Restart as administrator"), tr(lang, "Cancel")])).await;
            if answer.button != Some(0) {
                cx.update(|cx| set_restarting_admin(cx, false));
                return;
            }
        }
        let result = cx
            .background_executor()
            .spawn(async move {
                let profile = (selected != DEFAULT_PROFILE).then_some(selected.as_str());
                restart_as_admin(profile, open)
            })
            .await;
        cx.update(|cx| {
            set_restarting_admin(cx, false);
            match result {
                AdminStartResult::Started => exit(cx),
                AdminStartResult::Canceled => {}
                AdminStartResult::Failed(error) => {
                    show_error(cx, tr(lang, "Failed to restart as administrator"), &error.to_string());
                }
            }
        });
    })
    .detach();
}

fn set_restarting_admin(cx: &mut App, restarting: bool) {
    RESTARTING_ADMIN.set(restarting);
    cx.refresh_windows();
}

/// Whether to restart though the changes are lost, with why they could not be saved
fn loss_question(state: &AppState) -> Message {
    let (lang, store) = (state.lang(), &state.store);
    let why = match store.load_error() {
        Some(error) => Some(load_error_texts(lang, store.dir(), error).1),
        None => store.store_error().map(str::to_owned),
    };
    let loss = tr(lang, "Restarting loses the changes that could not be saved.");
    let text = why.map_or(loss.to_owned(), |why| format!("{why}\n{loss}"));
    Message::new(Level::Warning, tr(lang, "The changes could not be saved"), text)
}

/// The path of this program, as the auto start runs it
pub(crate) fn exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The state of the auto start for this program (read again)
pub(crate) fn autostart_status() -> Result<autostart::Status, String> {
    autostart::get_status(&exe_path()).map_err(|e| autostart::error_message(&e))
}

/// An icon of the tray (2: running, 3: paused, as W10Wheel.rc numbers them) at the size of the
/// small icons, as gpui-tray takes it (RGBA)
fn tray_icon(id: u16) -> Option<Icon> {
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
    let module = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
    // Scaled down from a larger size if the icon has not this one (as before); destroyed with the
    // handle
    let mut raw = std::ptr::null_mut();
    let result = unsafe { LoadIconWithScaleDown(module, id as usize as *const u16, size, size, &mut raw) };
    if result != 0 {
        return None;
    }
    let (bgra, width, height) = IconHandle::from_raw(raw)?.to_bgra()?;
    let rgba: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], p[3]])
        .collect();
    Icon::from_rgba(rgba, width, height).build().ok()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use w10wheel::InstanceLock;
    use w10wheel::config::UiLanguage;
    use w10wheel::config_store::ConfigStore;
    use w10wheel::locale::tr;
    use w10wheel::settings::LoadError;

    use gpui_kit::MenuItem;

    use super::{
        ADMIN_CONTINUE, ADMIN_RESTART, RESTARTING_ADMIN, SwitchProfile, find_profile_for_command, is_switch_blocked,
        list_profiles_for_commands, load_error_texts, lock_error_text, profiles_menu, resume_resets_input,
        turns_off_admin_check,
    };
    use crate::gui::dialog::Answer;

    #[test]
    fn only_a_conflict_of_the_lock_file_is_told_as_already_running() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let error_at = |path: &std::path::Path| InstanceLock::acquire_at(path, Duration::ZERO).err().unwrap();

        let path = dir.path().join("W10Wheel.lock");
        let _running = InstanceLock::acquire_at(&path, Duration::ZERO)?;
        let (heading, detail) = lock_error_text(&error_at(&path), &path);
        assert_eq!(tr(UiLanguage::Ja, heading), "二重起動を検出したため終了します。");
        assert_eq!(detail, "");

        // Its folder is missing
        let path = dir.path().join("none").join("W10Wheel.lock");
        let error = error_at(&path);
        let (heading, detail) = lock_error_text(&error, &path);
        assert_eq!(tr(UiLanguage::Ja, heading), "ロックファイルを開けませんでした");
        assert_eq!(detail, format!("{error}\n{}", path.display()));
        Ok(())
    }

    #[test]
    fn do_not_ask_again_is_stored_with_continue_only() {
        let answer = |button, checked| Answer { button, checked, ..Answer::default() };
        assert!(turns_off_admin_check(&answer(Some(ADMIN_CONTINUE), true)));
        assert!(!turns_off_admin_check(&answer(Some(ADMIN_CONTINUE), false)));
        assert!(!turns_off_admin_check(&answer(Some(ADMIN_RESTART), true)));
        // Closed
        assert!(!turns_off_admin_check(&answer(None, true)));
    }

    #[test]
    fn resume_resets_input_once_per_resume() {
        // Suspend (cleared), automatic resume, then the user's: reset at the first only
        let mut seen = false;
        assert!(resume_resets_input(&mut seen, true));
        assert!(!resume_resets_input(&mut seen, false));
        // The user's resume alone after a suspend: reset
        seen = false;
        assert!(resume_resets_input(&mut seen, false));
        // An automatic resume always resets, also when the suspend was not notified
        assert!(resume_resets_input(&mut seen, true));
        assert!(resume_resets_input(&mut seen, true));
        assert!(!resume_resets_input(&mut seen, false));
    }

    /// The text, the name switched to, and whether it is checked, of each item of the submenu
    fn items(menu: &MenuItem) -> Vec<(String, String, bool)> {
        let MenuItem::Submenu(menu) = menu else {
            panic!("not a submenu");
        };
        let item = |item: &MenuItem| match item {
            MenuItem::Action { name, action, .. } => {
                let SwitchProfile(profile) = action.as_any().downcast_ref().unwrap();
                (name.to_string(), profile.clone(), item.is_checked())
            }
            _ => panic!("not an action"),
        };
        menu.items.iter().map(item).collect()
    }

    #[test]
    fn the_submenu_lists_the_profiles_the_selected_one_checked() {
        let names = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        let of = |text: &str, name: &str, checked| (text.to_owned(), name.to_owned(), checked);
        let ja = UiLanguage::Ja;

        // Only Default to choose
        assert!(profiles_menu(ja, &names(&["Default"]), "Default", false).is_none());
        // The names as they are, but Default (also one that is a text of the menu)
        let menu = profiles_menu(ja, &names(&["Default", "A & B", "Pause"]), "A & B", false).unwrap();
        assert_eq!(
            items(&menu),
            [of("デフォルト", "Default", false), of("A && B", "A & B", true), of("Pause", "Pause", false)]
        );
        assert!(!menu.is_disabled());
        // The file could not be read at startup: only the one given
        let menu = profiles_menu(UiLanguage::En, &names(&["Game"]), "Game", true).unwrap();
        assert_eq!(items(&menu), [of("Game", "Game", true)]);
        assert!(menu.is_disabled());
    }

    #[test]
    fn the_error_of_the_settings_file_has_its_path_once() {
        let of = |error: &LoadError| load_error_texts(UiLanguage::En, Some(Path::new("C:\\Users\\me")), error).1;
        let path = "C:\\Users\\me\\.W10Wheel.json";
        assert_eq!(of(&LoadError::NewerVersion), path);
        let not_read = |error: &str| LoadError::NotRead { path: path.into(), error: error.to_owned() };
        assert_eq!(of(&not_read("Access is denied.")), format!("{path}\nAccess is denied."));
        let with_path = format!("{path}: line 3");
        assert_eq!(of(&not_read(&with_path)), with_path);
    }

    #[test]
    fn a_command_finds_the_profiles_listed_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ConfigStore::new(Some(dir.path().to_owned()), UiLanguage::En);
        list_profiles_for_commands(&store);
        assert_eq!(find_profile_for_command("Default"), None);
        store.load_startup(None);
        store.add_profile("Game").unwrap();
        list_profiles_for_commands(&store);
        assert_eq!(find_profile_for_command("gAME").as_deref(), Some("Game"));
        assert_eq!(find_profile_for_command("default").as_deref(), Some("Default"));
        assert_eq!(find_profile_for_command("..\\Game"), None);
    }

    #[test]
    fn no_switch_from_outside_while_uac_is_answered() {
        assert!(!is_switch_blocked());
        RESTARTING_ADMIN.set(true);
        assert!(is_switch_blocked());
        RESTARTING_ADMIN.set(false);
        assert!(!is_switch_blocked());
    }
}
