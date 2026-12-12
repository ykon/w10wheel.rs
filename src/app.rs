use std::cell::RefCell;
use std::io;
use std::mem::size_of;
use std::process::ExitCode;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use w10wheel::cli::{CliAction, IpcCommand, LaunchOptions, OpenDialog, parse_args};
use w10wheel::config::UiLanguage;
use w10wheel::ipc::{self, CommandWindow};
use w10wheel::locale::{format_tray_tooltip, tr};
use w10wheel::properties::{ConfigStore, DEFAULT_PROFILE};
use w10wheel::remap::RemapStore;
use w10wheel::wm_app::{DIALOG_STATE_MESSAGE, TRAY_CALLBACK_MESSAGE};
use w10wheel::{
    AdminStartResult, EngineConfig, EngineControl, IPC_COMMAND_MESSAGE, InputEngine,
    KEYBOARD_HOOK_FAILED_MESSAGE, KEYBOARD_HOOK_FAILED_ON_LOAD, MOUSE_HOOK_FAILED_MESSAGE,
    InstanceLock, SCROLL_ACTIVITY_MESSAGE, ScrollAxis, allow_taskbar_created_message,
    is_process_elevated, restart_as_admin, set_process_priority, system_ui_language,
};

use crate::cursor::{RESTORE_TIMER, ScrollCursor};
use crate::dialogs::{ask_restart_as_admin, show_about, show_error_dialog};
use crate::icons::{IconHandle, create_app_icon, create_tray_icon, system_icon_size};
use crate::remap_ui::RemapWindow;
use crate::settings_ui::{
    ADMIN_RESTART_MESSAGE, ADMIN_RESTART_STARTED, AppShared, SettingsWindow, TRAY_SYNC_MESSAGE,
    admin_restart_origin,
};
use crate::theme::{flush_menu_themes, init_uxtheme_dark_mode, is_windows_dark};
use crate::ui_win32::{
    Handle, WS_OVERLAPPED, WM_CREATE, WM_DESTROY, WM_ENDSESSION, WM_NCDESTROY, WM_TIMER,
    ModalGuard, create_window, cursor_pos, def_window_proc, destroy_window, dpi_for_window, end_modals,
    init_ui_process, is_modal_active, is_window, kill_timer, modals_ending, register_window_class,
    run_main_message_loop, set_foreground, set_timer, set_user_data, to_wide, user_data,
};
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::System::Power::{
    HPOWERNOTIFY, RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification,
};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS,
    NIM_SETVERSION, NOTIFY_ICON_MESSAGE, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    self, AppendMenuW, ChangeWindowMessageFilterEx, CheckMenuItem, CreatePopupMenu, DEVICE_NOTIFY_WINDOW_HANDLE, DestroyMenu,
    HMENU, IDC_ARROW, IDI_APPLICATION, LoadIconW, MF_BYCOMMAND, MF_CHECKED, MSGFLT_ALLOW, MF_SEPARATOR,
    MF_STRING, PostMessageW, PostQuitMessage, RegisterWindowMessageW, SetMenuDefaultItem,
    TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTALIGN, TrackPopupMenu,
    WM_NULL, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_WTSSESSION_CHANGE,
};
use windows_sys::core::w;

// Retries an exit received while a nested message loop ran (see shutdown_host)
const EXIT_RETRY_TIMER: usize = 3;
const EXIT_RETRY_MS: u32 = 50;

// The hooks are installed again after a resume or an unlock (see schedule_reinstall_hooks)
const REINSTALL_HOOKS_TIMER: usize = 4;
const REINSTALL_HOOKS_DELAYS_MS: [u32; 2] = [2_000, 8_000];

// The registration for the lock and unlock, retried if it failed (see
// register_session_notification)
const SESSION_NOTIFICATION_RETRY_TIMER: usize = 5;
const SESSION_NOTIFICATION_RETRY_MS: u32 = 10_000;
const SESSION_NOTIFICATION_RETRIES: u32 = 3;

const PBT_APMSUSPEND: usize = WindowsAndMessaging::PBT_APMSUSPEND as usize;
const PBT_APMRESUMESUSPEND: usize = WindowsAndMessaging::PBT_APMRESUMESUSPEND as usize;
const PBT_APMRESUMEAUTOMATIC: usize = WindowsAndMessaging::PBT_APMRESUMEAUTOMATIC as usize;
const WTS_SESSION_LOCK: usize = WindowsAndMessaging::WTS_SESSION_LOCK as usize;
const WTS_SESSION_UNLOCK: usize = WindowsAndMessaging::WTS_SESSION_UNLOCK as usize;

const TRAY_CLASS: &str = "W10WheelTrayHost";
const ICON_ID: u32 = 1;

const WM_LBUTTONDBLCLK: u16 = WindowsAndMessaging::WM_LBUTTONDBLCLK as u16;
const WM_CONTEXTMENU: u16 = WindowsAndMessaging::WM_CONTEXTMENU as u16;
const TRAY_KEY_ACTIVATE: u16 = 0x0401; // NIN_KEYSELECT

const OPEN_SETTINGS: u16 = 100;
const TOGGLE_PAUSE: u16 = 101;
const ABOUT: u16 = 102;
const EXIT: u16 = 103;
const OPEN_REMAP_SETTINGS: u16 = 104;

const ADMIN_RESTART_LOCK_WAIT: Duration = Duration::from_secs(30);

struct TrayHostState {
    shared: Rc<RefCell<AppShared>>,
    control: EngineControl,
    cursor: ScrollCursor,
    settings: Option<SettingsWindow>,
    remap: Option<RemapWindow>,
    tray_icon: Option<IconHandle>,
    taskbar_created_msg: u32,
    paused: bool,
    shutting_down: bool,
    // An exit waits for the nested message loops to return (see shutdown_host)
    exit_deferred: bool,
    // The next of REINSTALL_HOOKS_DELAYS_MS after the one running
    reinstall_hooks_step: usize,
    // The registrations for a resume and an unlock (see register_resume_notifications), undone
    // once (cleanup_tray_resources runs at the exit and again at WM_DESTROY)
    suspend_resume_notification: Option<HPOWERNOTIFY>,
    session_notification: bool,
    session_notification_retries: u32,
    // A resume was notified since the suspend (see resume_resets_input)
    resume_seen: bool,
}

pub(crate) fn main() -> ExitCode {
    init_ui_process();
    init_uxtheme_dark_mode();
    let _ = allow_taskbar_created_message();

    match parse_args(std::env::args().skip(1)) {
        CliAction::Run(options) => run(options),
        // To each W10Wheel running (see ipc): 1 if none has taken it, with nothing shown (also if
        // none is running)
        CliAction::Command(command) => {
            if ipc::send_command(&command) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        CliAction::UnknownCommand(name) => {
            let lang = detect_cli_language(None);
            show_error_dialog(
                null_mut(),
                lang,
                is_windows_dark(),
                tr(lang, "Command Error"),
                tr(lang, "Unknown Command"),
                &name,
            );
            ExitCode::FAILURE
        }
        CliAction::InvalidBoolArg { command, value } => {
            let lang = detect_cli_language(None);
            show_error_dialog(
                null_mut(),
                lang,
                is_windows_dark(),
                tr(lang, "Command Error"),
                tr(lang, "Invalid Command Argument"),
                &format!("{command}: {value}"),
            );
            ExitCode::FAILURE
        }
    }
}

fn detect_cli_language(profile: Option<&str>) -> UiLanguage {
    let sys_lang = system_ui_language();
    let Ok(mut store) = ConfigStore::open_user(sys_lang) else {
        return sys_lang;
    };
    let _ = store.load_startup(profile);
    store.config().ui_language
}

fn run(options: LaunchOptions) -> ExitCode {
    let wait = if options.wait_for_lock {
        ADMIN_RESTART_LOCK_WAIT
    } else {
        Duration::ZERO
    };
    let instance_lock = match InstanceLock::acquire(wait) {
        Ok(lock) => lock,
        Err(err) => {
            // As .NET (Program.messageDoubleLaunch): the message alone, in the language of the
            // properties, captioned Error. The English text of the lock error is not added under
            // it; an unexpected error (not the lock held) has its Windows message (in the language
            // of Windows) as the detail.
            let lang = detect_cli_language(options.profile.as_deref());
            let detail = if err.kind() == std::io::ErrorKind::AlreadyExists {
                String::new()
            } else {
                err.to_string()
            };
            show_error_dialog(
                null_mut(),
                lang,
                is_windows_dark(),
                tr(lang, "Error"),
                tr(lang, "W10Wheel is already running. This instance will exit."),
                &detail,
            );
            return ExitCode::FAILURE;
        }
    };

    let system_lang = system_ui_language();
    let mut store = ConfigStore::open_user(system_lang)
        .unwrap_or_else(|error| ConfigStore::session_only(system_lang, error.to_string()));
    let report = store.load_startup(options.profile.as_deref());
    let lang = store.config().ui_language;
    let dark = is_windows_dark();

    if let Some(missing) = report.missing_profile {
        show_error_dialog(
            null_mut(),
            lang,
            dark,
            "W10Wheel",
            &format!("{}: {missing}", tr(lang, "Properties does not exist")),
            "",
        );
    }

    if !is_process_elevated() && store.config().admin_check {
        let (restart, dont_ask) = ask_restart_as_admin(lang, dark);
        if dont_ask {
            store.config_mut().admin_check = false;
            let _ = store.store();
        }
        if restart {
            let selected = store.selected_profile().to_owned();
            let profile_arg = (selected != DEFAULT_PROFILE).then_some(selected.as_str());
            match restart_as_admin(profile_arg, OpenDialog::None) {
                AdminStartResult::Started => {
                    drop(instance_lock);
                    return ExitCode::SUCCESS;
                }
                AdminStartResult::Canceled => {}
                AdminStartResult::Failed(err) => {
                    show_error_dialog(
                        null_mut(),
                        lang,
                        dark,
                        "W10Wheel",
                        tr(lang, "Failed to restart as administrator"),
                        &err.to_string(),
                    );
                }
            }
        }
    }

    let _ = set_process_priority(store.config().process_priority);

    let initial_config = EngineConfig::from_store(&store);
    let engine = match InputEngine::start(initial_config) {
        Ok(eng) => eng,
        Err(err) => {
            let detail = err.to_string();
            let heading = if detail.contains("mouse hook") {
                tr(lang, "Failed mouse hook install")
            } else if detail.contains("keyboard hook") {
                tr(lang, "Failed keyboard hook install")
            } else {
                "W10Wheel"
            };
            show_error_dialog(null_mut(), lang, dark, "W10Wheel", heading, &detail);
            drop(instance_lock);
            return ExitCode::FAILURE;
        }
    };

    // At startup only (not by Reload), as .NET: shared by all the properties
    let remap = RemapStore::load(store.dir());
    let shared = Rc::new(RefCell::new(AppShared {
        store,
        control: engine.control(),
        dark,
        tray_host: null_mut(),
        restarting_admin: false,
        admin_error: Arc::new(Mutex::new(None)),
        remap,
    }));
    shared.borrow().push_remap();

    let tray_class_icon = create_app_icon(system_icon_size(96, false));
    let raw_class_icon = tray_class_icon
        .as_ref()
        .map_or(null_mut(), |icon| icon.raw());
    let _ = register_window_class(TRAY_CLASS, tray_wnd_proc, IDC_ARROW, raw_class_icon);

    let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let tray_host = create_window(
        0,
        TRAY_CLASS,
        "W10Wheel",
        WS_OVERLAPPED,
        0,
        0,
        0,
        0,
        null_mut(),
        0,
        null_mut(),
    );
    if tray_host.is_null() {
        let _ = engine.shutdown();
        drop(instance_lock);
        return ExitCode::FAILURE;
    }
    // Run as admin, the change of the colors sent by a program not elevated too (e.g. a tool that
    // switches dark and light)
    unsafe { ChangeWindowMessageFilterEx(tray_host, WM_SETTINGCHANGE, MSGFLT_ALLOW, null_mut()) };

    shared.borrow_mut().tray_host = tray_host;

    let settings = match SettingsWindow::create(Rc::clone(&shared)) {
        Some(win) => win,
        None => {
            destroy_window(tray_host);
            let _ = engine.shutdown();
            drop(instance_lock);
            return ExitCode::FAILURE;
        }
    };
    let settings_hwnd = settings.hwnd();
    // Not fatal: the menu item does nothing without it
    let remap = RemapWindow::create(Rc::clone(&shared));
    let remap_hwnd = remap.as_ref().map_or(null_mut(), RemapWindow::hwnd);

    let mut host_state = Box::new(TrayHostState {
        shared: Rc::clone(&shared),
        control: engine.control(),
        cursor: ScrollCursor::default(),
        settings: Some(settings),
        remap,
        tray_icon: None,
        taskbar_created_msg,
        paused: false,
        shutting_down: false,
        exit_deferred: false,
        reinstall_hooks_step: 0,
        suspend_resume_notification: None,
        session_notification: false,
        session_notification_retries: 0,
        resume_seen: false,
    });

    if let Err(err) = sync_tray(tray_host, &mut host_state) {
        if let Some(mut s) = host_state.settings.take() {
            s.destroy();
        }
        if let Some(mut r) = host_state.remap.take() {
            r.destroy();
        }
        destroy_window(tray_host);
        let _ = engine.shutdown();
        drop(instance_lock);
        show_error_dialog(
            null_mut(),
            lang,
            dark,
            "W10Wheel",
            tr(lang, "Failed to create system tray icon"),
            &err.to_string(),
        );
        return ExitCode::FAILURE;
    }

    let _ = engine.control().watch_scroll(tray_host as usize);
    register_resume_notifications(tray_host, &mut host_state);

    // Restarted as administrator from a dialog: it is opened again
    match options.open {
        OpenDialog::Settings => {
            if let Some(ref mut s) = host_state.settings {
                s.show();
            }
        }
        OpenDialog::Remap => {
            if let Some(ref mut r) = host_state.remap {
                r.show();
            }
        }
        OpenDialog::None => {}
    }

    set_user_data(tray_host, Box::into_raw(host_state));

    // The commands (--sendExit...) taken once all is ready, not if the exit has been asked: they
    // run from the message loop (posted to the tray window). Not fatal: W10Wheel runs without
    // them.
    let command_window = if ipc::is_exit_requested() {
        None
    } else {
        CommandWindow::create(tray_host as usize).ok()
    };

    // The keys of the dialog (Tab, Esc...) to the one active
    let _exit_code = run_main_message_loop(|| {
        let active = unsafe { GetActiveWindow() };
        if !active.is_null() && (active == settings_hwnd || active == remap_hwnd) && is_window(active) {
            active
        } else {
            null_mut()
        }
    });

    // First: no command is taken while exiting (one taken now would not run: the loop has ended)
    drop(command_window);
    let _ = engine.control().watch_scroll(0);
    // The settings are not stored: the settings dialog stores each change at once (a number
    // 300 ms after its last change), and one that could not be stored then would mostly fail
    // again, as .NET does
    let _ = engine.shutdown();
    drop(instance_lock);
    ExitCode::SUCCESS
}

/// The area of the settings that a WM_SETTINGCHANGE names (its lparam) is "ImmersiveColorSet"
fn is_immersive_color_set(lparam: isize) -> bool {
    if lparam == 0 {
        return false;
    }
    let name = lparam as *const u16;
    // Without case. Up to the first unit that differs: never past the end of a shorter name
    let lower = |unit: u16| u8::try_from(unit).map_or(unit, |b| u16::from(b.to_ascii_lowercase()));
    let expected = "immersivecolorset".encode_utf16().chain([0]);
    expected.enumerate().all(|(i, unit)| lower(unsafe { *name.add(i) }) == unit)
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: Handle,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if msg == WM_CREATE {
        return 0;
    }

    let ptr = unsafe { user_data::<TrayHostState>(hwnd) };
    if ptr.is_null() {
        return def_window_proc(hwnd, msg, wparam, lparam);
    }
    let state = unsafe { &mut *ptr };

    match msg {
        TRAY_CALLBACK_MESSAGE => {
            handle_tray_callback(hwnd, state, lparam);
            return 0;
        }
        m if state.taskbar_created_msg != 0 && m == state.taskbar_created_msg => {
            let _ = sync_tray(hwnd, state);
            return 0;
        }
        SCROLL_ACTIVITY_MESSAGE => {
            let axis = if state.paused {
                None
            } else {
                ScrollAxis::from_wparam(wparam)
            };
            state.cursor.set_axis(hwnd, axis);
            return 0;
        }
        WM_TIMER => {
            if wparam == EXIT_RETRY_TIMER {
                if !is_modal_active() {
                    kill_timer(hwnd, EXIT_RETRY_TIMER);
                    shutdown_host(hwnd, state);
                }
                return 0;
            }
            if wparam == RESTORE_TIMER {
                state.cursor.retry_restore(hwnd);
                return 0;
            }
            if wparam == REINSTALL_HOOKS_TIMER {
                reinstall_hooks_on_timer(hwnd, state);
                return 0;
            }
            if wparam == SESSION_NOTIFICATION_RETRY_TIMER {
                register_session_notification(hwnd, state);
                return 0;
            }
        }
        WM_POWERBROADCAST if wparam == PBT_APMSUSPEND => {
            state.resume_seen = false;
            on_input_lost(hwnd, state);
        }
        WM_POWERBROADCAST
            if wparam == PBT_APMRESUMEAUTOMATIC || wparam == PBT_APMRESUMESUSPEND =>
        {
            let automatic = wparam == PBT_APMRESUMEAUTOMATIC;
            if resume_resets_input(&mut state.resume_seen, automatic) {
                on_input_lost(hwnd, state);
            }
            schedule_reinstall_hooks(hwnd, state);
        }
        WM_WTSSESSION_CHANGE if wparam == WTS_SESSION_LOCK => {
            on_input_lost(hwnd, state);
        }
        WM_WTSSESSION_CHANGE if wparam == WTS_SESSION_UNLOCK => {
            on_input_lost(hwnd, state);
            schedule_reinstall_hooks(hwnd, state);
        }
        IPC_COMMAND_MESSAGE => {
            handle_ipc_command(hwnd, state, wparam);
            return 0;
        }
        KEYBOARD_HOOK_FAILED_MESSAGE => {
            handle_keyboard_hook_failed(state, wparam, lparam);
            return 0;
        }
        MOUSE_HOOK_FAILED_MESSAGE => {
            handle_mouse_hook_failed(hwnd, state, wparam);
            return 0;
        }
        // The colors of Windows changed ("ImmersiveColorSet", sent to the top-level windows): the
        // dialogs and the menu themed again if the apps turned dark or light (not for the accent)
        WM_SETTINGCHANGE if is_immersive_color_set(lparam) => {
            let dark = is_windows_dark();
            if dark == state.shared.borrow().dark {
                return 0;
            }
            state.shared.borrow_mut().dark = dark;
            flush_menu_themes();
            if let Some(ref mut settings) = state.settings {
                settings.apply_theme(dark);
            }
            if let Some(ref mut remap) = state.remap {
                remap.apply_theme(dark);
            }
            let _ = sync_tray(hwnd, state);
            return 0;
        }
        ADMIN_RESTART_MESSAGE => {
            if wparam == ADMIN_RESTART_STARTED {
                shutdown_host(hwnd, state);
            } else {
                // Both dialogs have the button; the one that started it says why it failed
                state.shared.borrow_mut().restarting_admin = false;
                let origin = admin_restart_origin(lparam);
                if let Some(ref mut settings) = state.settings {
                    settings.on_admin_restart_result(wparam, origin);
                }
                if let Some(ref mut remap) = state.remap {
                    remap.on_admin_restart_result(wparam, origin);
                }
            }
            return 0;
        }
        TRAY_SYNC_MESSAGE => {
            on_settings_changed(hwnd, state);
            return 0;
        }
        DIALOG_STATE_MESSAGE => {
            if let Some(ref mut settings) = state.settings {
                settings.refresh_values();
            }
            if let Some(ref mut remap) = state.remap {
                remap.refresh_state();
            }
            return 0;
        }
        WM_ENDSESSION => {
            if wparam != 0 {
                shutdown_host(hwnd, state);
            }
            return 0;
        }
        WM_DESTROY => {
            cleanup_tray_resources(hwnd, state);
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        WM_NCDESTROY => {
            set_user_data::<TrayHostState>(hwnd, null_mut());
            let boxed = unsafe { Box::from_raw(ptr) };
            drop(boxed);
            return 0;
        }
        _ => {}
    }

    def_window_proc(hwnd, msg, wparam, lparam)
}

fn handle_tray_callback(hwnd: Handle, state: &mut TrayHostState, lparam: isize) {
    let notification = lparam as u32;
    if notification >> 16 != ICON_ID {
        return;
    }

    match notification as u16 {
        WM_LBUTTONDBLCLK => {
            set_paused(hwnd, state, !state.paused);
        }
        TRAY_KEY_ACTIVATE => {
            if let Some(ref mut settings) = state.settings {
                settings.show();
            }
        }
        WM_CONTEXTMENU => {
            let (lang, dark) = {
                let s = state.shared.borrow();
                (s.store.config().ui_language, s.dark)
            };
            match tray_menu(hwnd, lang, state.paused) {
                Some(OPEN_SETTINGS) => {
                    if let Some(ref mut settings) = state.settings {
                        settings.show();
                    }
                }
                Some(OPEN_REMAP_SETTINGS) => {
                    if let Some(ref mut remap) = state.remap {
                        remap.show();
                    }
                }
                Some(TOGGLE_PAUSE) => {
                    set_paused(hwnd, state, !state.paused);
                }
                Some(ABOUT) => {
                    let owner = state
                        .settings
                        .as_ref()
                        .filter(|s| s.is_visible())
                        .map_or(null_mut(), |s| s.hwnd());
                    show_about(owner, lang, dark);
                }
                Some(EXIT) => {
                    shutdown_host(hwnd, state);
                }
                _ => {
                    let _ = notify_icon(NIM_SETFOCUS, &tray_data(hwnd));
                }
            }
        }
        _ => {}
    }
}

fn handle_ipc_command(hwnd: Handle, state: &mut TrayHostState, wparam: usize) {
    let Some(cmd) = ipc::decode_command(wparam, 0) else {
        return;
    };
    // Taken before the exit was asked, but not run yet: not run (as in the other versions, where
    // the exit ends the message loop the commands are posted to)
    if ipc::is_exit_requested() && cmd != IpcCommand::SendExit {
        return;
    }
    match cmd {
        IpcCommand::SendExit => shutdown_host(hwnd, state),
        IpcCommand::SendPause(next) => set_paused(hwnd, state, next),
        IpcCommand::SendReloadProp => {
            if let Some(ref mut settings) = state.settings {
                settings.on_reload_ipc();
            }
            on_settings_changed(hwnd, state);
        }
        IpcCommand::SendInitState => init_state(hwnd, state),
    }
}

/// --sendInitState: ends a scroll and resets the triggers' records
fn init_state(hwnd: Handle, state: &mut TrayHostState) {
    let _ = state.control.init_state();
    state.cursor.set_axis(hwnd, None);
}

/// The session was locked or unlocked, or the system suspended or resumed: the hooks see nothing
/// of the input meanwhile (it goes to the secure desktop, or is lost), so a trigger released then
/// would keep its scroll mode (the moves suppressed), and a key or button released then would keep
/// its records. A scroll is ended and all the records are reset (TriggerEngine::on_input_lost).
/// Done at the event, not when the hooks are installed again later (a scroll started after it
/// goes on).
fn on_input_lost(hwnd: Handle, state: &mut TrayHostState) {
    let _ = state.control.input_lost();
    state.cursor.set_axis(hwnd, None);
}

/// A resume is notified once or twice: PBT_APMRESUMEAUTOMATIC first, always, and
/// PBT_APMRESUMESUSPEND after it when the user wakes the system, maybe much later: at the first
/// input after an automatic resume. The input is reset at PBT_APMRESUMEAUTOMATIC, always (also if
/// the suspend was not notified), and at PBT_APMRESUMESUSPEND only if it came alone (none since the
/// suspend): the hooks have seen the input since, and a reset would forget what they saw (a trigger
/// key passed meanwhile would be taken as a new press: its repeats would start scroll mode, and its
/// up be suppressed, the key left pressed in the application). The hooks are installed again after
/// both (schedule_reinstall_hooks: from the last). As the Java and .NET versions do.
/// `resume_seen` is set at a resume, cleared at the suspend.
fn resume_resets_input(resume_seen: &mut bool, automatic: bool) -> bool {
    if !automatic && *resume_seen {
        return false;
    }
    *resume_seen = true;
    true
}

/// The keyboard hook could not be installed (at startup, at a load, or turned on in the dialog): the
/// keyboard trigger is turned off and the error shown, as .NET does (Ctx.setKeyboardHookOf).
fn handle_keyboard_hook_failed(state: &mut TrayHostState, wparam: usize, lparam: isize) {
    let on_load = lparam == KEYBOARD_HOOK_FAILED_ON_LOAD;
    let (lang, dark) = {
        let mut s = state.shared.borrow_mut();
        // Reported again before the setting reached the hook thread: told once
        if !s.store.config().keyboard_hook {
            return;
        }
        s.store.turn_off_keyboard_hook(on_load);
        let next = EngineConfig::from_store(&s.store);
        let _ = s.control.set_config(next);
        if !on_load {
            let _ = s.store.store();
        }
        (s.store.config().ui_language, s.dark)
    };
    if let Some(ref mut settings) = state.settings {
        settings.refresh_values();
    }
    let owner = state
        .settings
        .as_ref()
        .filter(|s| s.is_visible())
        .map_or(null_mut(), |s| s.hwnd());
    let detail = std::io::Error::from_raw_os_error(wparam as u32 as i32).to_string();
    show_error_dialog(
        owner,
        lang,
        dark,
        "W10Wheel",
        tr(lang, "Failed keyboard hook install"),
        &detail,
    );
}

/// The mouse hook could not be installed at the end of a pause (HookApp::set_paused): the pause
/// goes on. The tray shows it again (and the hook thread is told it again: a later end of the pause
/// may have been asked meanwhile), then the error is shown.
fn handle_mouse_hook_failed(hwnd: Handle, state: &mut TrayHostState, wparam: usize) {
    // Exiting (also while it waits for the dialogs to close): nothing to show
    if ipc::is_exit_requested() {
        return;
    }
    set_paused(hwnd, state, true);
    let (lang, dark) = {
        let s = state.shared.borrow();
        (s.store.config().ui_language, s.dark)
    };
    let owner = state
        .settings
        .as_ref()
        .filter(|s| s.is_visible())
        .map_or(null_mut(), |s| s.hwnd());
    let detail = std::io::Error::from_raw_os_error(wparam as u32 as i32).to_string();
    show_error_dialog(
        owner,
        lang,
        dark,
        "W10Wheel",
        tr(lang, "Failed mouse hook install"),
        &detail,
    );
}

/// The tray shows it at once; the hook thread follows (HookApp::set_paused), and tells if the
/// pause could not end (handle_mouse_hook_failed)
fn set_paused(hwnd: Handle, state: &mut TrayHostState, paused: bool) {
    let _ = state.control.set_paused(paused);
    state.paused = paused;
    state.cursor.set_axis(hwnd, None);
    let _ = sync_tray(hwnd, state);
    if let Some(ref mut settings) = state.settings {
        settings.refresh_values();
    }
}

/// The suspend and resume (WM_POWERBROADCAST) also with modern standby (S0 Low Power Idle), where
/// they are sent only to the windows registered for them, and the lock and unlock
/// (WM_WTSSESSION_CHANGE). If one cannot be registered, the other still works.
fn register_resume_notifications(hwnd: Handle, state: &mut TrayHostState) {
    let notification = unsafe { RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE) };
    state.suspend_resume_notification = (notification != 0).then_some(notification);
    register_session_notification(hwnd, state);
}

/// Started at the start of the session, WTSRegisterSessionNotification can fail until the
/// services it needs have started (RPC_S_INVALID_BINDING): retried 3 times, 10 s apart. Started
/// after the sign-in as usual, they have started already.
fn register_session_notification(hwnd: Handle, state: &mut TrayHostState) {
    if unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } != 0 {
        state.session_notification = true;
        kill_timer(hwnd, SESSION_NOTIFICATION_RETRY_TIMER);
    } else if state.session_notification_retries < SESSION_NOTIFICATION_RETRIES {
        state.session_notification_retries += 1;
        set_timer(hwnd, SESSION_NOTIFICATION_RETRY_TIMER, SESSION_NOTIFICATION_RETRY_MS);
    } else {
        kill_timer(hwnd, SESSION_NOTIFICATION_RETRY_TIMER);
    }
}

fn unregister_resume_notifications(hwnd: Handle, state: &mut TrayHostState) {
    kill_timer(hwnd, SESSION_NOTIFICATION_RETRY_TIMER);
    if let Some(notification) = state.suspend_resume_notification.take() {
        unsafe { UnregisterSuspendResumeNotification(notification) };
    }
    if std::mem::take(&mut state.session_notification) {
        unsafe { WTSUnRegisterSessionNotification(hwnd) };
    }
}

/// After a resume or an unlock, the hooks are installed again, so that they are first in the
/// chain again (the newest hook is called first). Mouse software can install its hook again then
/// (e.g. X-Mouse Button Control). It is then called first, blocks the buttons it remaps and
/// injects others, and W10Wheel ignores injected input: no mouse trigger works any more. The
/// hooks are installed some time after the event, after the other software's, and once more later
/// in case that software was late. Ending a pause that was not on (--sendPause false) does it
/// at once (see HookApp::set_paused). While paused, none is installed (both are removed).
/// Not with reinstallHooks off: the order of the hooks is kept then, e.g. the software that
/// installed its hook after W10Wheel stays first (PowerToys Grab and Move).
fn schedule_reinstall_hooks(hwnd: Handle, state: &mut TrayHostState) {
    state.reinstall_hooks_step = 1;
    kill_timer(hwnd, REINSTALL_HOOKS_TIMER);
    if reinstall_hooks_enabled(state) {
        set_timer(hwnd, REINSTALL_HOOKS_TIMER, REINSTALL_HOOKS_DELAYS_MS[0]);
    }
}

fn reinstall_hooks_on_timer(hwnd: Handle, state: &mut TrayHostState) {
    // Not if turned off since it was scheduled
    if !reinstall_hooks_enabled(state) {
        kill_timer(hwnd, REINSTALL_HOOKS_TIMER);
        return;
    }
    let _ = state.control.reinstall_hooks();
    match REINSTALL_HOOKS_DELAYS_MS.get(state.reinstall_hooks_step) {
        Some(&delay) => {
            state.reinstall_hooks_step += 1;
            set_timer(hwnd, REINSTALL_HOOKS_TIMER, delay);
        }
        None => kill_timer(hwnd, REINSTALL_HOOKS_TIMER),
    }
}

fn reinstall_hooks_enabled(state: &TrayHostState) -> bool {
    state.shared.borrow().store.config().reinstall_hooks
}

fn cleanup_tray_resources(hwnd: Handle, state: &mut TrayHostState) {
    kill_timer(hwnd, RESTORE_TIMER);
    kill_timer(hwnd, REINSTALL_HOOKS_TIMER);
    unregister_resume_notifications(hwnd, state);
    let _ = state.control.watch_scroll(0);
    let _ = state.cursor.restore();
    delete_tray_icon(hwnd);
    state.tray_icon = None;
}

fn shutdown_host(hwnd: Handle, state: &mut TrayHostState) {
    // The commands refused from now on (see ipc): they would not run
    ipc::request_exit();
    if state.shutting_down {
        return;
    }
    // Received in a nested message loop (a dialog of the settings, the file dialog, the tray menu,
    // About): the window procedure that started it uses its state when it returns, so the settings
    // window (and its state) cannot be destroyed now. The loops are ended, and the exit retried
    // once they have all returned (EXIT_RETRY_TIMER). The cursor is restored at once: at the end
    // of the session (WM_ENDSESSION) the process may end before.
    if is_modal_active() {
        if !state.exit_deferred {
            state.exit_deferred = true;
            end_modals();
            let _ = state.cursor.restore();
            set_timer(hwnd, EXIT_RETRY_TIMER, EXIT_RETRY_MS);
        }
        return;
    }
    kill_timer(hwnd, EXIT_RETRY_TIMER);
    state.shutting_down = true;
    cleanup_tray_resources(hwnd, state);
    if let Some(ref mut settings) = state.settings {
        settings.destroy();
    }
    state.settings = None;
    if let Some(ref mut remap) = state.remap {
        remap.destroy();
    }
    state.remap = None;
    destroy_window(hwnd);
}

fn tray_data(hwnd: Handle) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn notify_icon(message: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> io::Result<()> {
    if unsafe { Shell_NotifyIconW(message, data) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn delete_tray_icon(hwnd: Handle) {
    let _ = notify_icon(NIM_DELETE, &tray_data(hwnd));
}

/// A setting changed (in the settings dialog, or by --sendReloadProp): the tray, and the remap
/// dialog's texts and state (the language, the trigger)
fn on_settings_changed(hwnd: Handle, state: &mut TrayHostState) {
    let _ = sync_tray(hwnd, state);
    if let Some(ref mut remap) = state.remap {
        remap.refresh();
    }
}

fn sync_tray(hwnd: Handle, state: &mut TrayHostState) -> io::Result<()> {
    let (lang, profile) = {
        let s = state.shared.borrow();
        (s.store.config().ui_language, s.store.selected_profile().to_owned())
    };
    let tip = format_tray_tooltip(lang, state.paused, &profile);

    let dpi = dpi_for_window(hwnd);
    let size = system_icon_size(dpi, true);
    let next_icon = create_tray_icon(size, state.paused);
    let fallback_raw = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };

    let mut data = tray_data(hwnd);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = TRAY_CALLBACK_MESSAGE;
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    data.hIcon = next_icon.as_ref().map_or(fallback_raw, |icon| icon.raw());
    // Cut to the room, with its null
    let room = data.szTip.len() - 1;
    for (unit, text) in data.szTip.iter_mut().zip(tip.encode_utf16().take(room)) {
        *unit = text;
    }

    let prev_icon = state.tray_icon.take();
    state.tray_icon = next_icon;

    if notify_icon(NIM_MODIFY, &data).is_err() {
        notify_icon(NIM_ADD, &data)?;
        if let Err(error) = notify_icon(NIM_SETVERSION, &data) {
            delete_tray_icon(hwnd);
            drop(prev_icon);
            return Err(error);
        }
    }

    drop(prev_icon);
    Ok(())
}

fn tray_anchor(hwnd: Handle) -> POINT {
    let identifier = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    };
    let mut bounds = RECT::default();
    if unsafe { Shell_NotifyIconGetRect(&identifier, &mut bounds) } == 0 {
        POINT {
            x: bounds.right,
            y: bounds.top,
        }
    } else {
        cursor_pos()
    }
}

struct PopupMenu(HMENU);

impl Drop for PopupMenu {
    fn drop(&mut self) {
        unsafe { DestroyMenu(self.0) };
    }
}

/// The command chosen, None if none (or the menu could not be shown)
fn tray_menu(hwnd: Handle, lang: UiLanguage, paused: bool) -> Option<u16> {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return None;
    }
    let menu = PopupMenu(menu);
    let items = [
        Some((OPEN_SETTINGS, "Settings...")),
        Some((OPEN_REMAP_SETTINGS, "Remap Settings...")),
        Some((TOGGLE_PAUSE, "Pause")),
        None,
        Some((ABOUT, "About")),
        Some((EXIT, "Exit")),
    ];
    for item in items {
        let appended = match item {
            Some((id, text)) => {
                let text = to_wide(tr(lang, text));
                unsafe { AppendMenuW(menu.0, MF_STRING, id as usize, text.as_ptr()) }
            }
            None => unsafe { AppendMenuW(menu.0, MF_SEPARATOR, 0, null()) },
        };
        if appended == 0 {
            return None;
        }
    }

    unsafe { SetMenuDefaultItem(menu.0, OPEN_SETTINGS as u32, 0) };
    if paused {
        unsafe { CheckMenuItem(menu.0, TOGGLE_PAUSE as u32, MF_BYCOMMAND | MF_CHECKED) };
    }

    let anchor = tray_anchor(hwnd);
    // The menu runs its own message loop (see is_modal_active): an exit meanwhile closes it, and
    // nothing chosen is done then
    let _guard = ModalGuard::enter();
    if modals_ending() {
        return None;
    }
    set_foreground(hwnd);
    let choice = unsafe {
        TrackPopupMenu(
            menu.0,
            TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            anchor.x,
            anchor.y,
            0,
            hwnd,
            null(),
        )
    };
    unsafe { PostMessageW(hwnd, WM_NULL, 0, 0) };
    if modals_ending() || choice == 0 {
        return None;
    }
    Some(choice as u16)
}

#[cfg(test)]
mod tests {
    use super::resume_resets_input;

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
}
