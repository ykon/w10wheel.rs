//! The menu of the tray icon as it is when it opens: gpui-tray keeps a menu made before, but the
//! files of the properties may have been added or deleted since, and whether they can be switched
//! changes with the windows open. gpui-tray tells nothing of the opening: the click that opens the
//! menu is taken here from its hidden window (subclassed), the menu made again (HostEvent::TrayMenu:
//! the window procedure has no access to the App), then the click given to it (show).

use std::cell::Cell;
use std::ptr::null_mut;

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_APP, WM_CONTEXTMENU, WM_NCDESTROY, WM_RBUTTONUP,
};

use crate::host::{self, HostEvent};
use crate::win::{Handle, to_wide};

/// Those of gpui-tray (its backend for Windows): the class of its window, and the message of its
/// icon, with the message of the mouse in lparam. If they change, the window is not found or the
/// click not taken: the menu is then the one made before.
const TRAY_CLASS: &str = "gpui-tray-hidden-window-class";
const TRAY_CALLBACK: u32 = WM_APP + 0x471;
/// The wparam of the click given back by show (gpui-tray does not read it): the menu opens
const SHOW: usize = usize::MAX;

thread_local! {
    /// The window of gpui-tray, once subclassed
    static WINDOW: Cell<Handle> = const { Cell::new(null_mut()) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Once the tray icon is made, on its thread
pub(crate) fn hook() {
    let class = to_wide(TRAY_CLASS);
    let mut window = null_mut();
    loop {
        window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), null_mut()) };
        if window.is_null() {
            return;
        }
        // Not that of another program
        if unsafe { GetWindowThreadProcessId(window, null_mut()) == GetCurrentThreadId() } {
            break;
        }
    }
    if unsafe { SetWindowSubclass(window, Some(subclass_proc), 1, 0) } != 0 {
        WINDOW.set(window);
    }
}

/// Whether the menu is made again as it opens: not needed at each change then
pub(crate) fn is_hooked() -> bool {
    !WINDOW.get().is_null()
}

/// Whether the menu is open: not to be replaced (gpui-tray destroys the one before)
pub(crate) fn is_open() -> bool {
    OPEN.get()
}

/// Opens the menu, from the message loop
pub(crate) fn show() {
    let window = WINDOW.get();
    // Destroyed since the click (the exit)
    if !window.is_null() {
        unsafe { PostMessageW(window, TRAY_CALLBACK, SHOW, WM_RBUTTONUP as isize) };
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: Handle,
    msg: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    _: usize,
) -> isize {
    if msg == TRAY_CALLBACK && matches!(lparam as u32, WM_RBUTTONUP | WM_CONTEXTMENU) {
        if wparam != SHOW {
            host::send(HostEvent::TrayMenu);
            return 0;
        }
        if OPEN.replace(true) {
            return 0;
        }
        // Until the menu is closed
        let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        OPEN.set(false);
        return result;
    }
    if msg == WM_NCDESTROY {
        WINDOW.set(null_mut());
        unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), id) };
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}
