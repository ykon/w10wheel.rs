//! The tray icon and its menu, on the hidden window (host). Its clicks are passed on as HostEvents:
//! the window procedure has no access to the App. The menu is made as it opens (show_menu, from the
//! App: the profiles, and whether they can be switched, as they are now), then opened from the
//! window procedure (open_menu): it runs its own message loop, where the App must not be in use.

use std::cell::{Cell, RefCell};
use std::io;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use gpui_kit::{Action, MenuItem};
use w10wheel::{TRAY_CALLBACK_MESSAGE, TRAY_MENU_MESSAGE};
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::LoadIconWithScaleDown;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_ESCAPE};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS, NOTIFY_ICON_MESSAGE,
    NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HMENU, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, PostMessageW, RegisterWindowMessageW, SM_CXSMICON, SetForegroundWindow, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP,
};
use windows_sys::core::w;

use crate::host::{self, HostEvent};
use crate::win::{Handle, IconHandle, to_wide};

const ICON_ID: u32 = 1;
// The icons as W10Wheel.rc numbers them
const RUN_ICON: u16 = 2;
const STOP_ICON: u16 = 3;

/// The icon in the tray, removed when dropped
pub(crate) struct Tray {
    hwnd: Handle,
    run_icon: Option<IconHandle>,
    stop_icon: Option<IconHandle>,
}

impl Tray {
    /// hwnd: the hidden window (HostWindow::hwnd), which gets the clicks
    pub(crate) fn add(hwnd: usize, paused: bool, tooltip: &str) -> io::Result<Self> {
        let tray = Self {
            hwnd: hwnd as Handle,
            run_icon: load_icon(RUN_ICON),
            stop_icon: load_icon(STOP_ICON),
        };
        tray.notify(NIM_ADD, paused, tooltip)?;
        Ok(tray)
    }

    /// The icon and the tooltip changed. Added again if it is not there (the taskbar made again: see
    /// taskbar_created_message).
    pub(crate) fn update(&self, paused: bool, tooltip: &str) {
        if self.notify(NIM_MODIFY, paused, tooltip).is_err() {
            let _ = self.notify(NIM_ADD, paused, tooltip);
        }
    }

    fn notify(&self, message: NOTIFY_ICON_MESSAGE, paused: bool, tooltip: &str) -> io::Result<()> {
        let icon = if paused { &self.stop_icon } else { &self.run_icon };
        let mut data = icon_data(self.hwnd);
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = TRAY_CALLBACK_MESSAGE;
        data.hIcon = icon.as_ref().map_or(null_mut(), IconHandle::raw);
        // Cut to the room, with its null
        let room = data.szTip.len() - 1;
        for (unit, text) in data.szTip.iter_mut().zip(tooltip.encode_utf16().take(room)) {
            *unit = text;
        }
        if unsafe { Shell_NotifyIconW(message, &data) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(self.hwnd)) };
    }
}

/// Which icon it is
fn icon_data(hwnd: Handle) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

/// An icon at the size of the small icons: scaled down from a larger size if it has not this one
fn load_icon(id: u16) -> Option<IconHandle> {
    let mut icon = null_mut();
    let result = unsafe {
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem());
        LoadIconWithScaleDown(GetModuleHandleW(null()), id as usize as *const u16, size, size, &mut icon)
    };
    if result == 0 { IconHandle::from_raw(icon) } else { None }
}

/// Broadcast when the taskbar is made (Explorer restarted): the icons are to be added again
pub(crate) fn taskbar_created_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// TRAY_CALLBACK_MESSAGE: what the mouse did on the icon (the keys open the menu as a right click)
pub(crate) fn on_callback(mouse_message: u32) {
    match mouse_message {
        WM_LBUTTONDBLCLK => host::send(HostEvent::TrayDoubleClick),
        WM_RBUTTONUP | WM_CONTEXTMENU => host::send(HostEvent::TrayMenu),
        _ => {}
    }
}

thread_local! {
    /// The menu made, until it is opened
    static MENU: RefCell<Option<PopupMenu>> = const { RefCell::new(None) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Opens the menu, from the message loop. Nothing while one is open.
pub(crate) fn show_menu(hwnd: usize, items: Vec<MenuItem>) {
    if OPEN.get() {
        return;
    }
    MENU.set(PopupMenu::new(items));
    unsafe { PostMessageW(hwnd as Handle, TRAY_MENU_MESSAGE, 0, 0) };
}

/// TRAY_MENU_MESSAGE: until the menu is closed
pub(crate) fn open_menu(hwnd: Handle) {
    if OPEN.get() {
        return;
    }
    let Some(menu) = MENU.take() else {
        return;
    };
    OPEN.set(true);
    let action = menu.track(hwnd);
    OPEN.set(false);
    if let Some(action) = action {
        host::send(HostEvent::TrayAction(action));
    }
}

struct PopupMenu {
    handle: HMENU,
    /// Of the items: the id of an item is its place here, from 1
    actions: Vec<Box<dyn Action>>,
}

impl PopupMenu {
    fn new(items: Vec<MenuItem>) -> Option<Self> {
        let handle = unsafe { CreatePopupMenu() };
        if handle.is_null() {
            return None;
        }
        let mut menu = Self { handle, actions: Vec::new() };
        menu.append(handle, items);
        Some(menu)
    }

    fn append(&mut self, parent: HMENU, items: Vec<MenuItem>) {
        for item in items {
            let mut flags = MF_STRING;
            if item.is_checked() {
                flags |= MF_CHECKED;
            }
            if item.is_disabled() {
                flags |= MF_GRAYED;
            }
            match item {
                MenuItem::Separator => {
                    unsafe { AppendMenuW(parent, MF_SEPARATOR, 0, null()) };
                }
                MenuItem::Action { name, action, .. } => {
                    self.actions.push(action);
                    unsafe { AppendMenuW(parent, flags, self.actions.len(), to_wide(&name).as_ptr()) };
                }
                MenuItem::Submenu(menu) => unsafe {
                    let submenu = CreatePopupMenu();
                    // Destroyed with its parent
                    if AppendMenuW(parent, flags | MF_POPUP, submenu as usize, to_wide(&menu.name).as_ptr()) != 0 {
                        self.append(submenu, menu.items);
                    } else {
                        DestroyMenu(submenu);
                    }
                },
                // Of macOS
                MenuItem::SystemMenu(_) => {}
            }
        }
    }

    /// Shown until it is closed: the action of the item chosen
    fn track(mut self, hwnd: Handle) -> Option<Box<dyn Action>> {
        let id = unsafe {
            let point = menu_position(cursor_position(), icon_rect(hwnd))?;
            // Else the menu is not closed by a click elsewhere, and (WM_NULL) may close at once the
            // next time
            SetForegroundWindow(hwnd);
            let flags = TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD;
            let id = TrackPopupMenu(self.handle, flags, point.x, point.y, 0, hwnd, null());
            PostMessageW(hwnd, WM_NULL, 0, 0);
            // Closed by Esc: the focus back to the notification area, for the keyboard. Not if closed
            // by a click elsewhere: the focus is of what was clicked.
            if id == 0 && GetKeyState(VK_ESCAPE.into()) < 0 {
                Shell_NotifyIconW(NIM_SETFOCUS, &icon_data(hwnd));
            }
            id
        };
        let index = usize::try_from(id).ok()?.checked_sub(1)?;
        (index < self.actions.len()).then(|| self.actions.swap_remove(index))
    }
}

fn cursor_position() -> Option<POINT> {
    let mut point = POINT::default();
    (unsafe { GetCursorPos(&mut point) } != 0).then_some(point)
}

/// Where the icon is on the screen
fn icon_rect(hwnd: Handle) -> Option<RECT> {
    let icon = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    };
    let mut rect = RECT::default();
    (unsafe { Shell_NotifyIconGetRect(&icon, &mut rect) } == 0).then_some(rect)
}

/// The menu opens at the mouse if it is on the icon, else (opened with the keys) at the icon
fn menu_position(cursor: Option<POINT>, icon: Option<RECT>) -> Option<POINT> {
    let Some(icon) = icon else {
        return cursor;
    };
    let is_on_icon =
        |p: &POINT| (icon.left..icon.right).contains(&p.x) && (icon.top..icon.bottom).contains(&p.y);
    cursor.filter(is_on_icon).or(Some(POINT { x: icon.left, y: icon.top }))
}

impl Drop for PopupMenu {
    fn drop(&mut self) {
        unsafe { DestroyMenu(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Menu, MenuItem, actions};
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW, GetSubMenu, HMENU, MF_BYPOSITION, MF_CHECKED,
        MF_GRAYED, MF_SEPARATOR,
    };

    use super::{PopupMenu, menu_position};

    actions!(tray_test, [First, Second, Third]);

    #[test]
    fn the_menu_opens_at_the_mouse_on_the_icon_else_at_the_icon() {
        // On a screen at the left of the main one
        let icon = Some(RECT { left: -200, top: 1040, right: -176, bottom: 1080 });
        let at = |cursor: Option<(i32, i32)>, icon| {
            menu_position(cursor.map(|(x, y)| POINT { x, y }), icon).map(|p| (p.x, p.y))
        };
        assert_eq!(at(Some((-190, 1060)), icon), Some((-190, 1060)));
        for cursor in [Some((500, 300)), Some((-176, 1060)), Some((-190, 1039)), None] {
            assert_eq!(at(cursor, icon), Some((-200, 1040)));
        }
        // The place of the icon is not known
        assert_eq!(at(Some((500, 300)), None), Some((500, 300)));
        assert_eq!(at(None, None), None);
    }

    fn text(menu: HMENU, position: u32) -> String {
        let mut buffer = [0u16; 64];
        let len = unsafe { GetMenuStringW(menu, position, buffer.as_mut_ptr(), 64, MF_BYPOSITION) };
        String::from_utf16_lossy(&buffer[..len as usize])
    }

    #[test]
    fn the_menu_has_the_items_their_state_and_their_actions() {
        let submenu = Menu::new("Profile").items([MenuItem::action("二", Second).checked(true)]);
        let menu = PopupMenu::new(vec![
            MenuItem::action("First", First),
            MenuItem::submenu(submenu).disabled(true),
            MenuItem::separator(),
            MenuItem::action("Third", Third),
        ])
        .unwrap();
        let root = menu.handle;
        let state = |menu, position| unsafe { GetMenuState(menu, position, MF_BYPOSITION) };
        let id = |menu, position| unsafe { GetMenuItemID(menu, position) } as usize;
        let action = |id: usize| menu.actions[id - 1].name();

        assert_eq!(unsafe { GetMenuItemCount(root) }, 4);
        assert_eq!((text(root, 0).as_str(), action(id(root, 0))), ("First", "tray_test::First"));
        assert_eq!(state(root, 0) & (MF_CHECKED | MF_GRAYED), 0);
        assert_eq!(text(root, 1), "Profile");
        assert_ne!(state(root, 1) & MF_GRAYED, 0);
        assert_ne!(state(root, 2) & MF_SEPARATOR, 0);
        assert_eq!((text(root, 3).as_str(), action(id(root, 3))), ("Third", "tray_test::Third"));

        let submenu = unsafe { GetSubMenu(root, 1) };
        assert_eq!((text(submenu, 0).as_str(), action(id(submenu, 0))), ("二", "tray_test::Second"));
        assert_ne!(state(submenu, 0) & MF_CHECKED, 0);
    }
}
