//! The hidden window of W10Wheel beside GPUI's: the target of the commands (ipc::CommandWindow
//! posts IPC_COMMAND_MESSAGE to it), of the clicks on the tray icon (tray) and of the hook thread
//! (the scroll mode for the cursor, the hooks that could not be installed), and the lock, unlock,
//! suspend and resume. GPUI's message loop dispatches its messages (GetMessageW for all the windows
//! of the thread); those the app acts on are passed on a channel, as the window procedure has no
//! access to the App. The cursor is changed here at once, as before.

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;

use gpui_kit::Action;
use w10wheel::cli::IpcCommand;
use w10wheel::{
    DEVICES_CHANGED_MESSAGE, HookFailure, IPC_COMMAND_MESSAGE, KEYBOARD_HOOK_FAILED_MESSAGE, MOUSE_HOOK_FAILED_MESSAGE,
    SCROLL_ACTIVITY_MESSAGE, ScrollAxis, TRAY_CALLBACK_MESSAGE, TRAY_MENU_MESSAGE, ipc,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    HPOWERNOTIFY, RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification,
};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, RegisterClassW, WM_POWERBROADCAST, WM_SETTINGCHANGE,
    WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_OVERLAPPED, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use crate::cursor::{RESTORE_TIMER, ScrollCursor};
use crate::tray;
use crate::win::{Handle, kill_timer, set_timer, sync_menu_theme, to_wide};

pub(crate) enum HostEvent {
    Command(IpcCommand),
    /// --sendLoadProp: the name as listed
    LoadProp(String),
    TrayDoubleClick,
    /// The tray icon was clicked to open its menu
    TrayMenu,
    /// Chosen in the menu of the tray icon
    TrayAction(Box<dyn Action>),
    TaskbarCreated,
    Lock,
    Unlock,
    Suspend,
    Resume { automatic: bool },
    KeyboardHookFailed(HookFailure),
    MouseHookFailed { error: i32 },
    /// The devices connected changed, while they are shown (w10wheel::take_connected_devices)
    DevicesChanged,
    /// The registration for the lock and unlock is tried again (see HostWindow::create)
    RetrySessionNotification,
}

// The timer that tries the registration for the lock and unlock again
const SESSION_RETRY_TIMER: usize = 3;
const SESSION_RETRY_MS: u32 = 10_000;

thread_local! {
    static EVENTS: RefCell<Option<async_channel::Sender<HostEvent>>> = const { RefCell::new(None) };
    static CURSOR: RefCell<ScrollCursor> = RefCell::new(ScrollCursor::default());
    // While paused, the cursor is not changed (a scroll mode reported late)
    static PAUSED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) struct HostWindow {
    hwnd: Handle,
    power: HPOWERNOTIFY,
    session: bool,
    _commands: Option<ipc::CommandWindow>,
}

impl HostWindow {
    pub(crate) fn create(events: async_channel::Sender<HostEvent>) -> Option<Self> {
        EVENTS.with(|cell| *cell.borrow_mut() = Some(events));
        let class = to_wide("W10Wheel.Host");
        let hwnd = unsafe {
            let instance = GetModuleHandleW(null_mut());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            // Top-level (hidden): it gets the broadcasts
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        // The suspend and resume also with modern standby, where they are sent only to the windows
        // registered for them. If one cannot be registered, the other still works.
        let power = unsafe { RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE) };
        let mut host = Self {
            hwnd,
            power,
            session: false,
            _commands: None,
        };
        host.register_session(0);
        Some(host)
    }

    /// Started at the start of the session, WTSRegisterSessionNotification can fail until the
    /// services it needs have started: tried again 3 times, 10 s apart (tries: those made)
    pub(crate) fn register_session(&mut self, tries: u32) -> bool {
        if self.session {
            return true;
        }
        self.session = unsafe { WTSRegisterSessionNotification(self.hwnd, NOTIFY_FOR_THIS_SESSION) } != 0;
        if self.session {
            kill_timer(self.hwnd, SESSION_RETRY_TIMER);
        } else if tries < 3 {
            set_timer(self.hwnd, SESSION_RETRY_TIMER, SESSION_RETRY_MS);
        } else {
            kill_timer(self.hwnd, SESSION_RETRY_TIMER);
        }
        self.session
    }

    /// The commands (--sendExit...) taken from now on: once all is ready. Not fatal: W10Wheel
    /// runs without them. find_profile, can_reload: see ipc::CommandWindow::create.
    pub(crate) fn take_commands(
        &mut self,
        find_profile: impl Fn(&str) -> Option<String> + 'static,
        can_reload: impl Fn() -> bool + 'static,
    ) {
        self._commands = ipc::CommandWindow::create(self.hwnd as usize, find_profile, can_reload).ok();
    }

    /// The window the hook thread reports to (EngineControl::watch_scroll)
    pub(crate) fn hwnd(&self) -> usize {
        self.hwnd as usize
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        // No command taken while exiting
        self._commands = None;
        unsafe {
            if self.power != 0 {
                UnregisterSuspendResumeNotification(self.power);
            }
            if self.session {
                WTSUnRegisterSessionNotification(self.hwnd);
            }
            DestroyWindow(self.hwnd);
        }
        restore_cursor();
    }
}

/// The pause shown by the cursor too: not changed while paused, restored at once
pub(crate) fn set_cursor_paused(hwnd: usize, paused: bool) {
    PAUSED.with(|p| p.set(paused));
    if paused {
        CURSOR.with(|c| c.borrow_mut().set_axis(hwnd as Handle, None));
    }
}

/// --sendInitState: the scroll ended, the cursor restored
pub(crate) fn reset_cursor(hwnd: usize) {
    CURSOR.with(|c| c.borrow_mut().set_axis(hwnd as Handle, None));
}

/// At the exit (also at the end of the session, where the process may end soon)
pub(crate) fn restore_cursor() {
    CURSOR.with(|c| {
        let _ = c.borrow_mut().restore();
    });
}

pub(crate) fn send(event: HostEvent) {
    EVENTS.with(|cell| {
        if let Some(sender) = cell.borrow().as_ref() {
            let _ = sender.try_send(event);
        }
    });
}

/// Whether a WM_SETTINGCHANGE is for the colors of Windows, dark or light too: its lparam is the name
/// of what was changed
fn is_immersive_color_set(lparam: isize) -> bool {
    if lparam == 0 {
        return false;
    }
    let name = lparam as *const u16;
    // Up to the first unit that differs: never past the end of a shorter name
    let mut expected = "ImmersiveColorSet".encode_utf16().chain([0]).enumerate();
    expected.all(|(i, unit)| unsafe { *name.add(i) } == unit)
}

unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> isize {
    match msg {
        IPC_COMMAND_MESSAGE => {
            if wparam == ipc::W10_MESSAGE_LOAD_PROP as usize {
                if let Some(name) = ipc::next_load_prop() {
                    send(HostEvent::LoadProp(name));
                }
            } else if let Some(command) = ipc::decode_command(wparam, 0) {
                send(HostEvent::Command(command));
            }
            return 0;
        }
        SCROLL_ACTIVITY_MESSAGE => {
            let axis = if PAUSED.with(Cell::get) {
                None
            } else {
                ScrollAxis::from_wparam(wparam)
            };
            CURSOR.with(|c| c.borrow_mut().set_axis(hwnd, axis));
            return 0;
        }
        KEYBOARD_HOOK_FAILED_MESSAGE => {
            send(HostEvent::KeyboardHookFailed(HookFailure::from_params(wparam, lparam)));
            return 0;
        }
        MOUSE_HOOK_FAILED_MESSAGE => {
            send(HostEvent::MouseHookFailed {
                error: wparam as u32 as i32,
            });
            return 0;
        }
        DEVICES_CHANGED_MESSAGE => {
            send(HostEvent::DevicesChanged);
            return 0;
        }
        TRAY_CALLBACK_MESSAGE => {
            tray::on_callback(lparam as u32);
            return 0;
        }
        TRAY_MENU_MESSAGE => {
            tray::open_menu(hwnd);
            return 0;
        }
        WM_TIMER if wparam == RESTORE_TIMER => {
            CURSOR.with(|c| c.borrow_mut().retry_restore(hwnd));
            return 0;
        }
        WM_TIMER if wparam == SESSION_RETRY_TIMER => {
            kill_timer(hwnd, SESSION_RETRY_TIMER);
            send(HostEvent::RetrySessionNotification);
            return 0;
        }
        // The windows follow it by themselves (GPUI)
        WM_SETTINGCHANGE if wparam == 0 && is_immersive_color_set(lparam) => sync_menu_theme(),
        WM_WTSSESSION_CHANGE => match wparam as u32 {
            WTS_SESSION_LOCK => send(HostEvent::Lock),
            WTS_SESSION_UNLOCK => send(HostEvent::Unlock),
            _ => {}
        },
        WM_POWERBROADCAST => match wparam as u32 {
            PBT_APMSUSPEND => send(HostEvent::Suspend),
            PBT_APMRESUMEAUTOMATIC => send(HostEvent::Resume { automatic: true }),
            PBT_APMRESUMESUSPEND => send(HostEvent::Resume { automatic: false }),
            _ => {}
        },
        _ if msg == tray::taskbar_created_message() => send(HostEvent::TaskbarCreated),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::{is_immersive_color_set, to_wide};

    #[test]
    fn only_the_change_of_the_colors_is_told_from_the_name() {
        let is = |name: &str| is_immersive_color_set(to_wide(name).as_ptr() as isize);
        assert!(is("ImmersiveColorSet"));
        for name in ["", "Immersive", "ImmersiveColorSetting", "immersivecolorset", "Policy"] {
            assert!(!is(name), "{name}");
        }
        assert!(!is_immersive_color_set(0));
    }
}
