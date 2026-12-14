//! A trial of the GUI of W10Wheel on GPUI: the tray (gpui-tray) and the settings window
//! (gpui-kit), on the library of W10Wheel (the properties, the hooks, the commands). Only the
//! General page is made; the others are placeholders.
#![windows_subsystem = "windows"]

mod host;
mod settings;

use std::io::Write as _;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::*;
use gpui_tray::{Icon, Tray};
use w10wheel::cli::{CliAction, IpcCommand, parse_args};
use w10wheel::config::UiLanguage;
use w10wheel::locale::tr;
use w10wheel::properties::ConfigStore;
use w10wheel::{
    EngineConfig, EngineControl, InputEngine, InstanceLock, allow_taskbar_created_message, ipc,
    set_process_priority, system_ui_language,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSMICON;

use host::{HostEvent, HostWindow};

actions!(w10wheel_poc, [TrayActivate, OpenSettings, TogglePause, Quit]);

// The hooks are installed again this long after a resume or an unlock (as app.rs)
const REINSTALL_HOOKS_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(8)];
const ADMIN_RESTART_LOCK_WAIT: Duration = Duration::from_secs(30);

/// The state of the app, shared by the tray, the settings window and the commands
pub struct Poc {
    pub store: ConfigStore,
    pub control: EngineControl,
    engine: Option<InputEngine>,
    pub paused: bool,
    tray: Option<Tray>,
    run_icon: Option<Icon>,
    stop_icon: Option<Icon>,
    last_activate: Option<Instant>,
    resume_seen: bool,
    // The settings window, if open
    pub settings: Option<AnyWindowHandle>,
    _host: Option<HostWindow>,
    _lock: InstanceLock,
}

impl Global for Poc {}

impl Poc {
    pub fn lang(&self) -> UiLanguage {
        self.store.config().ui_language
    }
}

/// A setting changed: applied to the hooks at once and stored (as SettingsShared::apply_change)
pub fn mutate_config(cx: &mut App, edit: impl FnOnce(&mut w10wheel::config::Config)) {
    let poc = cx.global_mut::<Poc>();
    let lang = poc.lang();
    edit(poc.store.config_mut());
    let _ = poc.control.set_config(EngineConfig::from_store(&poc.store));
    if let Err(error) = poc.store.store() {
        log(&format!("store failed: {error}"));
    }
    if poc.lang() != lang {
        on_language_changed(cx);
    }
    cx.refresh_windows();
}

fn on_language_changed(cx: &mut App) {
    let lang = cx.global::<Poc>().lang();
    gpui_kit::component::set_locale(locale_of(lang));
    sync_tray(cx);
}

fn locale_of(lang: UiLanguage) -> &'static str {
    match lang {
        UiLanguage::Ja => "ja",
        UiLanguage::En => "en",
    }
}

/// A line of the log of the trial (%TEMP%\W10WheelGpui.log): what came to the windows, for checking
pub fn log(message: &str) {
    let path = std::env::temp_dir().join("W10WheelGpui.log");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let _ = writeln!(file, "{ms} {message}");
    }
}

fn main() {
    let options = match parse_args(std::env::args().skip(1)) {
        CliAction::Run(options) => options,
        CliAction::Command(command) => {
            std::process::exit(if ipc::send_command(&command) { 0 } else { 1 });
        }
        _ => std::process::exit(1),
    };
    let _ = allow_taskbar_created_message();
    let wait = if options.wait_for_lock {
        ADMIN_RESTART_LOCK_WAIT
    } else {
        Duration::ZERO
    };
    let Ok(lock) = InstanceLock::acquire(wait) else {
        log("already running");
        return;
    };

    let started = Instant::now();
    let system_lang = system_ui_language();
    let mut store = ConfigStore::open_user(system_lang)
        .unwrap_or_else(|error| ConfigStore::session_only(system_lang, error.to_string()));
    store.load_startup(options.profile.as_deref());
    let _ = set_process_priority(store.config().process_priority);
    let engine = match InputEngine::start(EngineConfig::from_store(&store)) {
        Ok(engine) => engine,
        Err(error) => {
            log(&format!("hooks failed: {error}"));
            return;
        }
    };
    let open_settings = options.open == w10wheel::cli::OpenDialog::Settings;

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        // Resident in the tray: not ended when the settings window is closed
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            gpui_kit::component::set_locale(locale_of(store.config().ui_language));

            let (sender, receiver) = async_channel::unbounded();
            let host = HostWindow::create(sender);
            cx.set_global(Poc {
                control: engine.control(),
                engine: Some(engine),
                store,
                paused: false,
                tray: None,
                run_icon: tray_icon(include_bytes!("../../../assets/TrayIcon-Run.ico")),
                stop_icon: tray_icon(include_bytes!("../../../assets/TrayIcon-Stop.ico")),
                last_activate: None,
                resume_seen: false,
                settings: None,
                _host: host,
                _lock: lock,
            });

            cx.on_action(|_: &TrayActivate, cx| on_tray_activate(cx))
                .on_action(|_: &OpenSettings, cx| settings::open(cx))
                .on_action(|_: &TogglePause, cx| {
                    let paused = !cx.global::<Poc>().paused;
                    set_paused(cx, paused);
                })
                .on_action(|_: &Quit, cx| cx.quit());

            // Also at the end of the session: GPUI runs these at WM_ENDSESSION, then ends the
            // process (its own hidden window gets it, maybe before ours)
            cx.on_app_quit(|cx| {
                log("quit: removing the hooks");
                let poc = cx.global_mut::<Poc>();
                ipc::request_exit();
                if let Some(tray) = poc.tray.take() {
                    let _ = tray.close(cx);
                }
                let poc = cx.global_mut::<Poc>();
                if let Some(engine) = poc.engine.take() {
                    let _ = engine.shutdown();
                }
                log("quit: done");
                async {}
            })
            .detach();

            let tray = Tray::builder()
                .tooltip(tray_tooltip(cx.global::<Poc>()))
                .on_activate(TrayActivate)
                .menu(tray_menu);
            let tray = match cx.global::<Poc>().run_icon.clone() {
                Some(icon) => tray.icon(icon),
                None => tray,
            };
            match tray.build(cx) {
                Ok(tray) => cx.global_mut::<Poc>().tray = Some(tray),
                Err(error) => log(&format!("tray failed: {error}")),
            }

            cx.spawn(async move |cx| {
                while let Ok(event) = receiver.recv().await {
                    cx.update(|cx| on_host_event(cx, event));
                }
            })
            .detach();

            log(&format!("started in {} ms", started.elapsed().as_millis()));
            if open_settings {
                settings::open(cx);
            }
        });
}

fn tray_menu(cx: &mut App) -> Vec<MenuItem> {
    let poc = cx.global::<Poc>();
    let lang = poc.lang();
    vec![
        MenuItem::action(tr(lang, "Settings..."), OpenSettings),
        MenuItem::action(tr(lang, "Pause"), TogglePause).checked(poc.paused),
        MenuItem::separator(),
        MenuItem::action(tr(lang, "Exit"), Quit),
    ]
}

fn tray_tooltip(poc: &Poc) -> String {
    let lang = poc.lang();
    let state = if poc.paused { "Stopped" } else { "Runnable" };
    format!("W10Wheel - {}", tr(lang, state))
}

/// The tray shows the state: its icon, its tooltip, its menu (checked, in the language)
fn sync_tray(cx: &mut App) {
    let poc = cx.global::<Poc>();
    let Some(tray) = poc.tray.clone() else {
        return;
    };
    let tooltip = tray_tooltip(poc);
    let icon = if poc.paused {
        poc.stop_icon.clone()
    } else {
        poc.run_icon.clone()
    };
    if let Some(icon) = icon {
        let _ = tray.set_icon(icon, cx);
    }
    let _ = tray.set_tooltip(Some(tooltip), cx);
    let _ = tray.refresh_menu(cx);
}

/// gpui-tray sends a left click (WM_LBUTTONUP) only: a double click is two of them within the
/// double-click time
fn on_tray_activate(cx: &mut App) {
    let now = Instant::now();
    let interval = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
    let poc = cx.global_mut::<Poc>();
    if poc
        .last_activate
        .is_some_and(|last| now.duration_since(last) <= interval)
    {
        poc.last_activate = None;
        let paused = !poc.paused;
        log("tray: double click");
        set_paused(cx, paused);
    } else {
        poc.last_activate = Some(now);
    }
}

fn set_paused(cx: &mut App, paused: bool) {
    let poc = cx.global_mut::<Poc>();
    poc.paused = paused;
    let _ = poc.control.set_paused(paused);
    sync_tray(cx);
}

fn on_host_event(cx: &mut App, event: HostEvent) {
    match event {
        HostEvent::Command(command) => {
            if ipc::is_exit_requested() && command != IpcCommand::SendExit {
                return;
            }
            match command {
                IpcCommand::SendExit => cx.quit(),
                IpcCommand::SendPause(paused) => set_paused(cx, paused),
                IpcCommand::SendReloadProp => {
                    let poc = cx.global_mut::<Poc>();
                    let lang = poc.lang();
                    let _ = poc.store.reload();
                    let _ = poc.control.load_config(EngineConfig::from_store(&poc.store));
                    if poc.lang() != lang {
                        on_language_changed(cx);
                    }
                    cx.refresh_windows();
                }
                IpcCommand::SendInitState => {
                    let _ = cx.global::<Poc>().control.init_state();
                }
            }
        }
        HostEvent::Lock | HostEvent::Suspend => {
            let poc = cx.global_mut::<Poc>();
            if matches!(event, HostEvent::Suspend) {
                poc.resume_seen = false;
            }
            let _ = poc.control.input_lost();
        }
        HostEvent::Unlock => {
            let _ = cx.global::<Poc>().control.input_lost();
            schedule_reinstall_hooks(cx);
        }
        HostEvent::Resume { automatic } => {
            let poc = cx.global_mut::<Poc>();
            // As app.rs (resume_resets_input): reset at the first resume only
            if automatic || !poc.resume_seen {
                let _ = poc.control.input_lost();
            }
            poc.resume_seen = true;
            schedule_reinstall_hooks(cx);
        }
    }
}

/// The hooks installed again after a resume or an unlock (see app.rs), not while paused nor with
/// reinstallHooks off. (Simplified: a later event does not cancel the earlier ones.)
fn schedule_reinstall_hooks(cx: &mut App) {
    cx.spawn(async move |cx| {
        for delay in REINSTALL_HOOKS_DELAYS {
            cx.background_executor().timer(delay).await;
            let _ = cx.update(|cx| {
                let poc = cx.global::<Poc>();
                if !poc.paused && poc.store.config().reinstall_hooks {
                    log("reinstalling the hooks");
                    let _ = poc.control.reinstall_hooks();
                }
            });
        }
    })
    .detach();
}

/// The icon of the size of the small icons (the tray) from a .ico of 32-bit bitmaps: the entry of
/// that size, or the next larger
fn tray_icon(ico: &[u8]) -> Option<Icon> {
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) } as u32;
    let read_u16 = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let read_u32 = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap());
    let count = usize::from(read_u16(4));
    let mut entries: Vec<(u32, usize)> = (0..count)
        .map(|i| {
            let at = 6 + 16 * i;
            let width = if ico[at] == 0 { 256 } else { u32::from(ico[at]) };
            (width, read_u32(at + 12) as usize)
        })
        .collect();
    entries.sort();
    let (width, offset) = entries
        .iter()
        .find(|(width, _)| *width >= size)
        .or(entries.last())
        .copied()?;
    // BITMAPINFOHEADER, then the BGRA rows bottom-up (the AND mask after them is not needed)
    let header = read_u32(offset) as usize;
    let pixels = &ico[offset + header..];
    let row = width as usize * 4;
    let mut rgba = Vec::with_capacity(row * width as usize);
    for y in (0..width as usize).rev() {
        for bgra in pixels[y * row..(y + 1) * row].chunks_exact(4) {
            rgba.extend_from_slice(&[bgra[2], bgra[1], bgra[0], bgra[3]]);
        }
    }
    Icon::from_rgba(rgba, width, width).build().ok()
}
