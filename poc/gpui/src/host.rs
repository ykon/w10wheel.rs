//! The hidden Win32 window beside GPUI: the target of the commands (ipc::CommandWindow posts
//! IPC_COMMAND_MESSAGE to it), and the lock, unlock, suspend and resume. Its messages are
//! dispatched by GPUI's message loop (GetMessageW for all the windows of the thread), and passed
//! to the app on a channel: the window procedure has no access to the App.

use std::ptr::null_mut;

use w10wheel::IPC_COMMAND_MESSAGE;
use w10wheel::cli::IpcCommand;
use w10wheel::ipc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    HPOWERNOTIFY, RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification,
};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, RegisterClassW, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE,
    WNDCLASSW, WS_OVERLAPPED, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use crate::log;

pub enum HostEvent {
    Command(IpcCommand),
    Lock,
    Unlock,
    Suspend,
    Resume { automatic: bool },
}

thread_local! {
    static EVENTS: std::cell::RefCell<Option<async_channel::Sender<HostEvent>>> =
        const { std::cell::RefCell::new(None) };
}

pub struct HostWindow {
    hwnd: HWND,
    power: HPOWERNOTIFY,
    session: bool,
    _commands: Option<ipc::CommandWindow>,
}

impl HostWindow {
    pub fn create(events: async_channel::Sender<HostEvent>) -> Option<Self> {
        EVENTS.with(|cell| *cell.borrow_mut() = Some(events));
        let class: Vec<u16> = "W10WheelGpui.Host\0".encode_utf16().collect();
        let hwnd = unsafe {
            let instance = GetModuleHandleW(null_mut());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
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
            log("host: CreateWindowExW failed");
            return None;
        }
        let power = unsafe { RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE) };
        let session = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } != 0;
        let commands = ipc::CommandWindow::create(hwnd as usize);
        log(&format!(
            "host: created; suspend/resume registered: {}, session registered: {session}, command window: {}",
            power != 0,
            commands.is_ok()
        ));
        Some(Self {
            hwnd,
            power,
            session,
            _commands: commands.ok(),
        })
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        unsafe {
            if self.power != 0 {
                UnregisterSuspendResumeNotification(self.power);
            }
            if self.session {
                WTSUnRegisterSessionNotification(self.hwnd);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

fn send(event: HostEvent) {
    EVENTS.with(|cell| {
        if let Some(sender) = cell.borrow().as_ref() {
            let _ = sender.try_send(event);
        }
    });
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        IPC_COMMAND_MESSAGE => {
            if let Some(command) = ipc::decode_command(wparam, 0) {
                log(&format!("host: command {command:?}"));
                send(HostEvent::Command(command));
            }
            return 0;
        }
        WM_WTSSESSION_CHANGE => {
            match wparam as u32 {
                WTS_SESSION_LOCK => send(HostEvent::Lock),
                WTS_SESSION_UNLOCK => send(HostEvent::Unlock),
                _ => {}
            }
            log(&format!("host: session change {wparam}"));
        }
        WM_POWERBROADCAST => {
            match wparam as u32 {
                PBT_APMSUSPEND => send(HostEvent::Suspend),
                PBT_APMRESUMEAUTOMATIC => send(HostEvent::Resume { automatic: true }),
                PBT_APMRESUMESUSPEND => send(HostEvent::Resume { automatic: false }),
                _ => {}
            }
            log(&format!("host: power {wparam}"));
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
