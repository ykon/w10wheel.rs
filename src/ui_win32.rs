use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{MaybeUninit, size_of};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, POINT, RECT, RPC_E_CHANGED_MODE};
use windows_sys::Win32::Graphics::Gdi::{
    self, BeginPaint, CLEARTYPE_QUALITY, CreateFontIndirectW, DEFAULT_CHARSET, DeleteObject,
    DrawTextW, DT_CALCRECT, DT_EDITCONTROL, DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK, EndPaint, GetDC,
    GetMonitorInfoW, InvalidateRect, LOGFONTW, MonitorFromPoint, MonitorFromWindow, MONITORINFO,
    PAINTSTRUCT, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
    ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::Com::{
    self, CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, CoUninitialize, STGM_READ,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::System::WindowsProgramming::MulDiv;
use windows_sys::Win32::UI::Controls::{
    self, ICC_STANDARD_CLASSES, ICC_UPDOWN_CLASS, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, TTF_ABSOLUTE, TTF_IDISHWND, TTF_SUBCLASS, TTF_TRACK, TTM_ACTIVATE,
    TTM_ADDTOOLW, TTM_SETDELAYTIME, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION,
    TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NODEREFERENCELINKS,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, IsWindowEnabled, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    self, AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EndMenu, EnumThreadWindows, GetClassNameW, GetCursorPos, GetMessageW, GetScrollPos,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HWND_TOP, IDC_HAND, IDC_WAIT,
    IDCANCEL, IDOK, IsDialogMessageW, IsWindow, IsWindowVisible, KillTimer, LB_DELETESTRING,
    LB_GETANCHORINDEX, LB_GETTOPINDEX, LB_INSERTSTRING, LB_SETTOPINDEX, LoadCursorW, MSG,
    NONCLIENTMETRICSW, PostMessageW, PostThreadMessageW, RegisterClassExW, SB_HORZ, SendMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, SPI_GETNONCLIENTMETRICS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SystemParametersInfoW, TranslateMessage, WM_HSCROLL, WM_NULL, WM_QUIT,
    WM_SETREDRAW, WNDCLASSEXW,
};
use windows_sys::core::{GUID, PCWSTR};
pub(crate) use windows_sys::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST;
pub(crate) use windows_sys::Win32::System::SystemServices::{
    SS_EDITCONTROL, SS_ICON, SS_LEFT, SS_NOPREFIX, SS_NOTIFY, SS_REALSIZECONTROL,
};
pub(crate) use windows_sys::Win32::UI::Controls::{
    BCM_SETSHIELD, UDM_SETBUDDY, UDM_SETPOS32, UDM_SETRANGE32, UDS_ARROWKEYS, UDS_NOTHOUSANDS,
    UDS_SETBUDDYINT, WM_MOUSELEAVE,
};
pub(crate) use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL,
    CB_SETDROPPEDWIDTH, CB_SETITEMHEIGHT, CW_USEDEFAULT, GWLP_USERDATA, LB_ADDSTRING,
    LB_GETCARETINDEX, LB_GETCOUNT, LB_GETCURSEL, LB_GETSEL, LB_GETSELCOUNT, LB_GETSELITEMS,
    LB_RESETCONTENT, LB_SETANCHORINDEX, LB_SETCARETINDEX, LB_SETCURSEL, LB_SETHORIZONTALEXTENT,
    LB_SETITEMHEIGHT, LB_SETSEL, STM_SETICON, SW_SHOW, SW_SHOWNORMAL, WM_ACTIVATE, WM_CLOSE,
    WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM, WM_ENDSESSION, WM_ERASEBKGND, WM_MEASUREITEM,
    WM_MOUSEMOVE, WM_NCDESTROY, WM_NOTIFY, WM_SETCURSOR, WM_SETFONT, WM_SETICON, WM_SHOWWINDOW,
    WM_TIMER, WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_DISABLED, WS_EX_CONTROLPARENT,
    WS_EX_TOPMOST, WS_GROUP, WS_HSCROLL, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};

pub(crate) type Handle = *mut c_void;
pub(crate) type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;
/// What GetProcAddress gives (FARPROC), cast to the type of the function it is
type FarProc = unsafe extern "system" fn() -> isize;
type SetProcessDpiAwarenessContextFn = unsafe extern "system" fn(isize) -> i32;
type GetDpiForWindowFn = unsafe extern "system" fn(Handle) -> u32;
type AdjustWindowRectExForDpiFn =
    unsafe extern "system" fn(*mut RECT, u32, i32, u32, u32) -> i32;

const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
const FW_NORMAL: i32 = Gdi::FW_NORMAL as i32;
const FW_BOLD: i32 = Gdi::FW_BOLD as i32;

const TTDT_AUTOPOP: usize = Controls::TTDT_AUTOPOP as usize;
/// How long a tooltip stays (as the .NET version: AutoPopDelay 20 s) and the delay before one shows
/// (InitialDelay 0.5 s)
pub(crate) const TIP_AUTOPOP_MS: u32 = 20_000;
pub(crate) const TIP_INITIAL_DELAY_MS: u32 = 500;

pub(crate) const BS_PUSHBUTTON: u32 = WindowsAndMessaging::BS_PUSHBUTTON as u32;
pub(crate) const BS_DEFPUSHBUTTON: u32 = WindowsAndMessaging::BS_DEFPUSHBUTTON as u32;
pub(crate) const BS_AUTOCHECKBOX: u32 = WindowsAndMessaging::BS_AUTOCHECKBOX as u32;
pub(crate) const BS_AUTORADIOBUTTON: u32 = WindowsAndMessaging::BS_AUTORADIOBUTTON as u32;
pub(crate) const ES_AUTOHSCROLL: u32 = WindowsAndMessaging::ES_AUTOHSCROLL as u32;
pub(crate) const ES_NUMBER: u32 = WindowsAndMessaging::ES_NUMBER as u32;
pub(crate) const CBS_DROPDOWNLIST: u32 = WindowsAndMessaging::CBS_DROPDOWNLIST as u32;
pub(crate) const CBS_OWNERDRAWFIXED: u32 = WindowsAndMessaging::CBS_OWNERDRAWFIXED as u32;
pub(crate) const CBS_HASSTRINGS: u32 = WindowsAndMessaging::CBS_HASSTRINGS as u32;
pub(crate) const LBS_NOTIFY: u32 = WindowsAndMessaging::LBS_NOTIFY as u32;
pub(crate) const LBS_OWNERDRAWFIXED: u32 = WindowsAndMessaging::LBS_OWNERDRAWFIXED as u32;
pub(crate) const LBS_HASSTRINGS: u32 = WindowsAndMessaging::LBS_HASSTRINGS as u32;
pub(crate) const LBS_NOINTEGRALHEIGHT: u32 = WindowsAndMessaging::LBS_NOINTEGRALHEIGHT as u32;
pub(crate) const LBS_EXTENDEDSEL: u32 = WindowsAndMessaging::LBS_EXTENDEDSEL as u32;

pub(crate) const BN_CLICKED: u16 = WindowsAndMessaging::BN_CLICKED as u16;
pub(crate) const CBN_SELCHANGE: u16 = WindowsAndMessaging::CBN_SELCHANGE as u16;
pub(crate) const LBN_SELCHANGE: u16 = WindowsAndMessaging::LBN_SELCHANGE as u16;
pub(crate) const EN_KILLFOCUS: u16 = WindowsAndMessaging::EN_KILLFOCUS as u16;
pub(crate) const EN_CHANGE: u16 = WindowsAndMessaging::EN_CHANGE as u16;

pub(crate) const BST_UNCHECKED: usize = Controls::BST_UNCHECKED as usize;
pub(crate) const BST_CHECKED: usize = Controls::BST_CHECKED as usize;
const SB_THUMBPOSITION: usize = WindowsAndMessaging::SB_THUMBPOSITION as usize;

const COINIT_APARTMENTTHREADED: u32 = Com::COINIT_APARTMENTTHREADED as u32;
const COINIT_DISABLE_OLE1DDE: u32 = Com::COINIT_DISABLE_OLE1DDE as u32;

#[derive(Clone, Copy)]
pub(crate) enum UiFontKind {
    Normal,
    Bold,
    Link,
    /// A heading: bold, 1.3 times larger (as the .NET and Java versions)
    Heading,
}

const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x0002_1401_0000_0000_C000_0000_0000_0046);
const IID_ISHELL_LINK_W: GUID = GUID::from_u128(0x0002_14F9_0000_0000_C000_0000_0000_0046);
const IID_IPERSIST_FILE: GUID = GUID::from_u128(0x0000_010B_0000_0000_C000_0000_0000_0046);

/// The dialogs of Windows on this thread (class "#32770": the file dialog of the excluded
/// programs) are canceled, as their Cancel button would
unsafe extern "system" fn cancel_system_dialog(hwnd: Handle, _: isize) -> i32 {
    let mut buf = [0u16; 16];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len > 0
        && String::from_utf16_lossy(&buf[..len as usize]) == "#32770"
        && unsafe { IsWindowVisible(hwnd) } != 0
    {
        unsafe { PostMessageW(hwnd, WM_COMMAND, IDCANCEL as usize, 0) };
    }
    1
}

pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn module_handle() -> Handle {
    unsafe { GetModuleHandleW(null()) }
}

pub(crate) fn init_ui_process() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| unsafe {
        let user32 = to_wide("user32.dll");
        let h_user32 = GetModuleHandleW(user32.as_ptr());
        if !h_user32.is_null() {
            let proc = GetProcAddress(h_user32, c"SetProcessDpiAwarenessContext".as_ptr().cast());
            if let Some(proc) = proc {
                let set_dpi = std::mem::transmute::<FarProc, SetProcessDpiAwarenessContextFn>(proc);
                let _ = set_dpi(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
        }
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES | ICC_STANDARD_CLASSES | ICC_UPDOWN_CLASS,
        };
        let _ = InitCommonControlsEx(&icc);
    });
}

pub(crate) fn dpi_for_window(hwnd: Handle) -> u32 {
    static GET_DPI: OnceLock<Option<GetDpiForWindowFn>> = OnceLock::new();
    if hwnd.is_null() {
        return 96;
    }
    let f = *GET_DPI.get_or_init(|| unsafe {
        let user32 = to_wide("user32.dll");
        let h_user32 = GetModuleHandleW(user32.as_ptr());
        if h_user32.is_null() {
            return None;
        }
        let proc = GetProcAddress(h_user32, c"GetDpiForWindow".as_ptr().cast());
        proc.map(|proc| std::mem::transmute::<FarProc, GetDpiForWindowFn>(proc))
    });
    if let Some(get_dpi) = f {
        let dpi = unsafe { get_dpi(hwnd) };
        if dpi > 0 {
            return dpi;
        }
    }
    96
}

pub(crate) fn scale(px: i32, dpi: u32) -> i32 {
    unsafe { MulDiv(px, dpi as i32, 96) }
}

pub(crate) fn adjust_window_size(
    style: u32,
    ex_style: u32,
    dpi: u32,
    client_w: i32,
    client_h: i32,
) -> (i32, i32) {
    static ADJUST_FOR_DPI: OnceLock<Option<AdjustWindowRectExForDpiFn>> = OnceLock::new();
    let f = *ADJUST_FOR_DPI.get_or_init(|| unsafe {
        let user32 = to_wide("user32.dll");
        let h_user32 = GetModuleHandleW(user32.as_ptr());
        if h_user32.is_null() {
            return None;
        }
        let proc = GetProcAddress(h_user32, c"AdjustWindowRectExForDpi".as_ptr().cast());
        proc.map(|proc| std::mem::transmute::<FarProc, AdjustWindowRectExForDpiFn>(proc))
    });
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    let ok = if let Some(adjust) = f {
        unsafe { adjust(&mut rc, style, 0, ex_style, dpi) != 0 }
    } else {
        unsafe { AdjustWindowRectEx(&mut rc, style, 0, ex_style) != 0 }
    };
    if ok {
        (rc.right - rc.left, rc.bottom - rc.top)
    } else {
        (client_w + scale(16, dpi), client_h + scale(39, dpi))
    }
}

pub(crate) fn register_window_class(
    class_name: &str,
    wnd_proc: WndProc,
    cursor: PCWSTR,
    icon: Handle,
) -> bool {
    let class_w = to_wide(class_name);
    let cursor = unsafe { LoadCursorW(null_mut(), cursor) };
    let wx = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: module_handle(),
        hIcon: icon,
        hCursor: cursor,
        lpszClassName: class_w.as_ptr(),
        hIconSm: icon,
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&wx) } != 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(ERROR_CLASS_ALREADY_EXISTS as i32)
}

pub(crate) fn create_window(
    ex_style: u32,
    class_name: &str,
    title: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: Handle,
    id: usize,
    param: Handle,
) -> Handle {
    let class_w = to_wide(class_name);
    let title_w = to_wide(title);
    unsafe {
        CreateWindowExW(
            ex_style,
            class_w.as_ptr(),
            title_w.as_ptr(),
            style,
            x,
            y,
            w,
            h,
            parent,
            id as Handle,
            module_handle(),
            param,
        )
    }
}

pub(crate) fn def_window_proc(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

pub(crate) fn destroy_window(hwnd: Handle) {
    if !hwnd.is_null() {
        unsafe { DestroyWindow(hwnd) };
    }
}

pub(crate) fn is_window(hwnd: Handle) -> bool {
    !hwnd.is_null() && unsafe { IsWindow(hwnd) != 0 }
}

pub(crate) fn set_user_data<T>(hwnd: Handle, ptr: *mut T) {
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize) };
}

pub(crate) unsafe fn user_data<T>(hwnd: Handle) -> *mut T {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut T }
}

pub(crate) fn set_window_icon(hwnd: Handle, small: bool, icon: Handle) {
    let _ = send_msg(hwnd, WM_SETICON, usize::from(!small), icon as isize);
}

pub(crate) fn set_timer(hwnd: Handle, id: usize, ms: u32) {
    unsafe { SetTimer(hwnd, id, ms, None) };
}

pub(crate) fn kill_timer(hwnd: Handle, id: usize) {
    unsafe { KillTimer(hwnd, id) };
}

pub(crate) fn invalidate(hwnd: Handle) {
    if !hwnd.is_null() {
        unsafe { InvalidateRect(hwnd, null(), 1) };
    }
}

pub(crate) fn begin_paint(hwnd: Handle, ps: &mut PAINTSTRUCT) -> Handle {
    unsafe { BeginPaint(hwnd, ps) }
}

pub(crate) fn end_paint(hwnd: Handle, ps: &PAINTSTRUCT) {
    unsafe {
        let _ = EndPaint(hwnd, ps);
    }
}

pub(crate) fn redraw_window_all(hwnd: Handle, include_frame: bool) {
    if hwnd.is_null() {
        return;
    }
    let mut flags = RDW_ERASE | RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW;
    if include_frame {
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        flags |= RDW_FRAME;
    }
    unsafe {
        let _ = RedrawWindow(hwnd, null(), null_mut(), flags);
    }
}

pub(crate) fn set_hand_cursor_now() {
    unsafe {
        let hand = LoadCursorW(null_mut(), IDC_HAND);
        if !hand.is_null() {
            let _ = SetCursor(hand);
        }
    }
}

/// The wait cursor while it is kept: for a call that keeps the UI thread busy (e.g. reading all the
/// tasks of Task Scheduler, a second or so)
pub(crate) struct WaitCursor(Handle);

impl WaitCursor {
    pub(crate) fn show() -> Self {
        unsafe { Self(SetCursor(LoadCursorW(null_mut(), IDC_WAIT))) }
    }
}

impl Drop for WaitCursor {
    fn drop(&mut self) {
        unsafe {
            let _ = SetCursor(self.0);
        }
    }
}

pub(crate) fn set_foreground(hwnd: Handle) {
    if !hwnd.is_null() {
        unsafe { SetForegroundWindow(hwnd) };
    }
}

pub(crate) fn set_focus(hwnd: Handle) {
    if !hwnd.is_null() {
        unsafe { SetFocus(hwnd) };
    }
}

pub(crate) fn move_window(hwnd: Handle, x: i32, y: i32, w: i32, h: i32) {
    if !hwnd.is_null() {
        unsafe { SetWindowPos(hwnd, HWND_TOP, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }
}

/// The strings of items of a list box (LBS_HASSTRINGS) replaced, `(index, text)`: their
/// selection, the caret, the anchor of a Shift selection and the scroll kept (a string is replaced
/// by deleting and inserting it: the list emptied, e.g. of its only item, scrolls back to the left)
pub(crate) fn set_list_item_texts(list: Handle, texts: &[(usize, &str)]) {
    let count = send_msg(list, LB_GETCOUNT, 0, 0).max(0) as usize;
    let caret = send_msg(list, LB_GETCARETINDEX, 0, 0);
    let anchor = send_msg(list, LB_GETANCHORINDEX, 0, 0);
    let top = send_msg(list, LB_GETTOPINDEX, 0, 0);
    let left = unsafe { GetScrollPos(list, SB_HORZ) };
    send_msg(list, WM_SETREDRAW, 0, 0);
    for &(i, text) in texts {
        if i >= count {
            continue;
        }
        let selected = send_msg(list, LB_GETSEL, i, 0) > 0;
        let w = to_wide(text);
        send_msg(list, LB_DELETESTRING, i, 0);
        send_msg(list, LB_INSERTSTRING, i, w.as_ptr() as isize);
        if selected {
            send_msg(list, LB_SETSEL, 1, i as isize);
        }
    }
    if anchor >= 0 {
        send_msg(list, LB_SETANCHORINDEX, anchor as usize, 0);
    }
    if caret >= 0 {
        send_msg(list, LB_SETCARETINDEX, caret as usize, 0);
    }
    if top >= 0 {
        send_msg(list, LB_SETTOPINDEX, top as usize, 0);
    }
    // The position of SB_THUMBPOSITION has 16 bits: one past 65535 px (an item of some 12000
    // characters) comes back to another place, left so (only the scroll is off)
    if left > 0 {
        send_msg(list, WM_HSCROLL, ((left as usize) << 16) | SB_THUMBPOSITION, 0);
    }
    send_msg(list, WM_SETREDRAW, 1, 0);
    // With its scroll bars (not drawn while the redraw was off)
    unsafe {
        let _ = RedrawWindow(list, null(), null_mut(), RDW_ERASE | RDW_INVALIDATE | RDW_FRAME);
    }
}

pub(crate) fn center_window(hwnd: Handle, owner: Handle) {
    if hwnd.is_null() {
        return;
    }
    let mut rc = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rc) };
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    let work = work_area(owner);
    let mut target_x = work.left + (work.right - work.left - w) / 2;
    let mut target_y = work.top + (work.bottom - work.top - h) / 2;

    if !owner.is_null() && is_window(owner) {
        let mut orc = RECT::default();
        if unsafe { GetWindowRect(owner, &mut orc) } != 0 {
            target_x = orc.left + (orc.right - orc.left - w) / 2;
            target_y = orc.top + (orc.bottom - orc.top - h) / 2;
        }
    }

    let x = target_x.clamp(work.left, (work.right - w).max(work.left));
    let y = target_y.clamp(work.top, (work.bottom - h).max(work.top));
    unsafe {
        SetWindowPos(hwnd, HWND_TOP, x, y, 0, 0, SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// The work area of the monitor of `owner` (else of the cursor), where a window is centered
pub(crate) fn work_area(owner: Handle) -> RECT {
    let monitor = if !owner.is_null() && is_window(owner) {
        unsafe { MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST) }
    } else {
        let mut pt = POINT::default();
        unsafe {
            GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        }
    };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT::default(),
        rcWork: RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        },
        dwFlags: 0,
    };
    if !monitor.is_null() {
        unsafe { GetMonitorInfoW(monitor, &mut mi) };
    }
    mi.rcWork
}

thread_local! {
    // The nested message loops running on the UI thread (modal dialogs, the file dialog, the tray
    // menu): a window procedure is waiting below each, with references to its state
    static MODAL_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    // Set when W10Wheel exits during one: they end, and no new one starts
    static END_MODALS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Held while a nested message loop runs (see is_modal_active)
pub(crate) struct ModalGuard(());

impl ModalGuard {
    pub(crate) fn enter() -> Self {
        MODAL_DEPTH.with(|d| d.set(d.get() + 1));
        Self(())
    }
}

impl Drop for ModalGuard {
    fn drop(&mut self) {
        MODAL_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// A nested message loop is running: the window procedure that started it is still on the stack,
/// so its window and state must not be destroyed yet (it uses them when the loop returns). An exit
/// received meanwhile (e.g. --sendExit, the end of the session) waits for them to return.
pub(crate) fn is_modal_active() -> bool {
    MODAL_DEPTH.with(|d| d.get() > 0)
}

/// W10Wheel exits: the modal dialogs and the tray menu end (as canceled), and none starts any more
pub(crate) fn end_modals() {
    END_MODALS.with(|e| e.set(true));
    unsafe {
        EndMenu();
        // The file dialog of Windows runs its own loop, which the flag above does not end
        EnumThreadWindows(GetCurrentThreadId(), Some(cancel_system_dialog), 0);
        // Wakes the loops waiting in GetMessage, which then see it
        PostThreadMessageW(GetCurrentThreadId(), WM_NULL, 0, 0);
    }
}

pub(crate) fn modals_ending() -> bool {
    END_MODALS.with(|e| e.get())
}

pub(crate) fn run_modal_loop(dialog_hwnd: Handle, owner: Handle, done: &std::cell::Cell<bool>) {
    let _guard = ModalGuard::enter();
    if modals_ending() {
        // Exiting: not shown, as canceled
        destroy_window(dialog_hwnd);
        return;
    }
    if !owner.is_null() && is_window(owner) {
        enable_window(owner, false);
    }
    show_window(dialog_hwnd, SW_SHOW);
    set_foreground(dialog_hwnd);

    let mut msg = MaybeUninit::<MSG>::uninit();
    while !done.get() && !modals_ending() && is_window(dialog_hwnd) {
        let res = unsafe { GetMessageW(msg.as_mut_ptr(), null_mut(), 0, 0) };
        if res <= 0 {
            if res == 0 {
                let m = unsafe { msg.assume_init() };
                unsafe { PostMessageW(null_mut(), WM_QUIT, m.wParam, m.lParam) };
            }
            break;
        }
        let m = unsafe { msg.assume_init() };
        if unsafe { IsDialogMessageW(dialog_hwnd, &m) == 0 } {
            unsafe {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }

    if !owner.is_null() && is_window(owner) {
        enable_window(owner, true);
        set_foreground(owner);
    }
    destroy_window(dialog_hwnd);
}

pub(crate) fn run_main_message_loop(is_dialog_target: impl Fn() -> Handle) -> i32 {
    let mut msg = MaybeUninit::<MSG>::uninit();
    loop {
        let res = unsafe { GetMessageW(msg.as_mut_ptr(), null_mut(), 0, 0) };
        if res <= 0 {
            return if res == 0 {
                unsafe { msg.assume_init().wParam as i32 }
            } else {
                1
            };
        }
        let m = unsafe { msg.assume_init() };
        let dlg = is_dialog_target();
        if !dlg.is_null() && unsafe { IsDialogMessageW(dlg, &m) != 0 } {
            continue;
        }
        unsafe {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

pub(crate) const fn dialog_ids() -> (i32, i32) {
    (IDOK, IDCANCEL)
}

pub(crate) struct FontHandle(Handle);

impl FontHandle {
    pub fn raw(&self) -> Handle {
        self.0
    }
}

impl Drop for FontHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { DeleteObject(self.0) };
            self.0 = null_mut();
        }
    }
}

pub(crate) fn create_ui_font(dpi: u32, kind: UiFontKind) -> Option<FontHandle> {
    let mut metrics = MaybeUninit::<NONCLIENTMETRICSW>::zeroed();
    let ptr = metrics.as_mut_ptr();
    unsafe {
        (*ptr).cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
    }
    let mut lf = if unsafe {
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            size_of::<NONCLIENTMETRICSW>() as u32,
            ptr.cast::<c_void>(),
            0,
        )
    } != 0
    {
        unsafe { metrics.assume_init() }.lfMessageFont
    } else {
        let mut fallback = LOGFONTW {
            lfHeight: -scale(12, dpi),
            lfWeight: FW_NORMAL,
            lfCharSet: DEFAULT_CHARSET,
            lfQuality: CLEARTYPE_QUALITY,
            ..Default::default()
        };
        let face = to_wide("Segoe UI");
        let n = face.len().min(fallback.lfFaceName.len());
        fallback.lfFaceName[..n].copy_from_slice(&face[..n]);
        fallback
    };
    let size = if matches!(kind, UiFontKind::Heading) { 16 } else { 12 };
    lf.lfHeight = -((scale(size, dpi).abs()).max(9));
    lf.lfWeight = match kind {
        UiFontKind::Bold | UiFontKind::Heading => FW_BOLD,
        UiFontKind::Normal | UiFontKind::Link => FW_NORMAL,
    };
    lf.lfUnderline = u8::from(matches!(kind, UiFontKind::Link));
    let font = unsafe { CreateFontIndirectW(&lf) };
    (!font.is_null()).then_some(FontHandle(font))
}

pub(crate) fn send_msg(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, wparam, lparam) }
}

pub(crate) fn set_font(hwnd: Handle, font: Handle) {
    if !hwnd.is_null() && !font.is_null() {
        let _ = send_msg(hwnd, WM_SETFONT, font as usize, 1);
    }
}

fn measure_text_rect(
    hwnd: Handle,
    font: Handle,
    text: &str,
    max_width: Option<i32>,
) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return (0, 0);
    }
    let hdc = unsafe { GetDC(hwnd) };
    if hdc.is_null() {
        return (0, 0);
    }
    let old_font = if !font.is_null() {
        unsafe { SelectObject(hdc, font) }
    } else {
        null_mut()
    };
    let (flags, right) = match max_width {
        // As a STATIC of SS_EDITCONTROL wraps it: a word wider than the width (e.g. a long path)
        // is broken, not cut
        Some(w) => (DT_CALCRECT | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX, w.max(1)),
        None => (DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX, 0),
    };
    let mut rc = RECT {
        left: 0,
        top: 0,
        right,
        bottom: 0,
    };
    unsafe {
        let _ = DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, &mut rc, flags);
        if !old_font.is_null() {
            let _ = SelectObject(hdc, old_font);
        }
        let _ = ReleaseDC(hwnd, hdc);
    }
    ((rc.right - rc.left).max(0), (rc.bottom - rc.top).max(0))
}

pub(crate) fn measure_text_width(hwnd: Handle, font: Handle, text: &str) -> i32 {
    measure_text_rect(hwnd, font, text, None).0
}

pub(crate) fn measure_text_height(
    hwnd: Handle,
    font: Handle,
    text: &str,
    max_width: i32,
) -> i32 {
    measure_text_rect(hwnd, font, text, Some(max_width)).1
}

pub(crate) fn set_window_text(hwnd: Handle, text: &str) {
    if hwnd.is_null() {
        return;
    }
    let wide = to_wide(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, wide.as_ptr());
    }
}

pub(crate) fn get_window_text(hwnd: Handle) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize])
}

pub(crate) fn enable_window(hwnd: Handle, enable: bool) {
    if !hwnd.is_null() {
        unsafe {
            let _ = EnableWindow(hwnd, i32::from(enable));
        }
    }
}

pub(crate) fn show_window(hwnd: Handle, cmd: i32) {
    if !hwnd.is_null() {
        unsafe {
            let _ = ShowWindow(hwnd, cmd);
        }
    }
}

pub(crate) fn set_button_shield(hwnd: Handle, show: bool) {
    let _ = send_msg(hwnd, BCM_SETSHIELD, 0, isize::from(show));
    // Also drawn by the dark custom draw (which skips the drawing of the button)
    crate::theme::set_button_shield_prop(hwnd, show);
}

pub(crate) fn open_shell_target(target: &str) -> bool {
    // ShellExecute can pump messages (COM) while it runs: an exit meanwhile waits for it
    let _guard = ModalGuard::enter();
    let verb = to_wide("open");
    let file = to_wide(target);
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    (res as usize) > 32
}

// The ID of the tool of the tracking tooltip (the one shown for the disabled controls)
const DISABLED_TIP_TOOL_ID: usize = 1;

fn create_tooltip_window(owner: Handle, dpi: u32) -> Handle {
    let class = to_wide("tooltips_class32");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            class.as_ptr(),
            null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            owner,
            null_mut(),
            module_handle(),
            null_mut(),
        )
    };
    if !hwnd.is_null() {
        send_msg(hwnd, TTM_ACTIVATE, 1, 0);
        send_msg(hwnd, TTM_SETMAXTIPWIDTH, 0, scale(360, dpi) as isize);
        send_msg(hwnd, TTM_SETDELAYTIME, TTDT_AUTOPOP, TIP_AUTOPOP_MS as isize);
    }
    hwnd
}

pub(crate) struct TooltipManager {
    hwnd: Handle,
    owner: Handle,
    // The text of each control's tip (also to show it while the control is disabled)
    registered: HashMap<usize, String>,
    // A disabled control gets no mouse messages, so the tooltip above never shows its tip: this
    // one is shown by the owner instead (show_tracking), as the .NET version does
    track_hwnd: Handle,
}

impl TooltipManager {
    pub fn new(owner: Handle, dpi: u32, dark: bool) -> Self {
        let hwnd = create_tooltip_window(owner, dpi);
        let track_hwnd = create_tooltip_window(owner, dpi);
        if !track_hwnd.is_null() {
            let mut empty = [0u16; 1];
            let mut ti = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_TRACK | TTF_ABSOLUTE,
                hwnd: owner,
                uId: DISABLED_TIP_TOOL_ID,
                lpszText: empty.as_mut_ptr(),
                ..Default::default()
            };
            send_msg(track_hwnd, TTM_ADDTOOLW, 0, (&raw mut ti) as isize);
        }
        let mgr = Self {
            hwnd,
            owner,
            registered: HashMap::new(),
            track_hwnd,
        };
        mgr.apply_theme(dark);
        mgr
    }

    pub fn apply_theme(&self, dark: bool) {
        for hwnd in [self.hwnd, self.track_hwnd] {
            crate::theme::apply_control_theme(hwnd, dark, crate::theme::ControlTheme::Explorer);
        }
    }

    pub fn update_dpi(&self, dpi: u32) {
        for hwnd in [self.hwnd, self.track_hwnd] {
            if !hwnd.is_null() {
                send_msg(hwnd, TTM_SETMAXTIPWIDTH, 0, scale(360, dpi) as isize);
            }
        }
    }

    pub fn set_tip(&mut self, control: Handle, text: &str) {
        if self.hwnd.is_null() || control.is_null() {
            return;
        }
        let mut wide = to_wide(text);
        let mut ti = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: self.owner,
            uId: control as usize,
            lpszText: wide.as_mut_ptr(),
            ..Default::default()
        };
        if self.registered.contains_key(&(control as usize)) {
            send_msg(self.hwnd, TTM_UPDATETIPTEXTW, 0, (&raw mut ti) as isize);
            self.registered.insert(control as usize, text.to_owned());
        } else {
            let ok = send_msg(self.hwnd, TTM_ADDTOOLW, 0, (&raw mut ti) as isize);
            if ok != 0 {
                self.registered.insert(control as usize, text.to_owned());
            }
        }
    }

    /// The visible, disabled control with a tip at `screen_pt` (the controls of the owner are not
    /// nested: their rectangles are looked up). None if there is none, or the control there is
    /// enabled (its own tooltip shows then).
    pub fn disabled_tool_at(&self, screen_pt: POINT) -> Option<Handle> {
        self.registered.keys().copied().map(|c| c as Handle).find(|&control| unsafe {
            let mut rect = RECT::default();
            IsWindowVisible(control) != 0
                && IsWindowEnabled(control) == 0
                && GetWindowRect(control, &mut rect) != 0
                && screen_pt.x >= rect.left
                && screen_pt.x < rect.right
                && screen_pt.y >= rect.top
                && screen_pt.y < rect.bottom
        })
    }

    /// The text of the tip of a control
    pub fn tip_text(&self, control: Handle) -> Option<&str> {
        self.registered.get(&(control as usize)).map(String::as_str)
    }

    /// Shows the tip of a (disabled) control at a point of the screen (below the mouse)
    pub fn show_tracking(&self, control: Handle, screen_pt: POINT) {
        let Some(text) = self.tip_text(control) else {
            return;
        };
        if self.track_hwnd.is_null() {
            return;
        }
        let mut wide = to_wide(text);
        let mut ti = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            hwnd: self.owner,
            uId: DISABLED_TIP_TOOL_ID,
            lpszText: wide.as_mut_ptr(),
            ..Default::default()
        };
        send_msg(self.track_hwnd, TTM_UPDATETIPTEXTW, 0, (&raw mut ti) as isize);
        let pos = ((screen_pt.y as u32 & 0xFFFF) << 16) | (screen_pt.x as u32 & 0xFFFF);
        send_msg(self.track_hwnd, TTM_TRACKPOSITION, 0, pos as isize);
        send_msg(self.track_hwnd, TTM_TRACKACTIVATE, 1, (&raw mut ti) as isize);
    }

    pub fn hide_tracking(&self) {
        if self.track_hwnd.is_null() {
            return;
        }
        let mut ti = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            hwnd: self.owner,
            uId: DISABLED_TIP_TOOL_ID,
            lpszText: null_mut(),
            ..Default::default()
        };
        send_msg(self.track_hwnd, TTM_TRACKACTIVATE, 0, (&raw mut ti) as isize);
    }
}

/// Asks for WM_MOUSELEAVE when the mouse leaves the client area of `hwnd` (also onto one of its
/// child windows that gets the mouse messages)
pub(crate) fn track_mouse_leave(hwnd: Handle) {
    let mut info = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe { TrackMouseEvent(&mut info) };
}

pub(crate) fn cursor_pos() -> POINT {
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) };
    pt
}

impl Drop for TooltipManager {
    fn drop(&mut self) {
        for hwnd in [&mut self.hwnd, &mut self.track_hwnd] {
            if !hwnd.is_null() {
                unsafe { DestroyWindow(*hwnd) };
                *hwnd = null_mut();
            }
        }
    }
}

struct ComPtr(Handle);

impl ComPtr {
    fn vtable(&self) -> *const usize {
        unsafe { *(self.0.cast::<*const usize>()) }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release_ptr = *self.vtable().add(2);
                let release: unsafe extern "system" fn(Handle) -> u32 =
                    std::mem::transmute(release_ptr);
                let _ = release(self.0);
            }
            self.0 = null_mut();
        }
    }
}

/// COM on this thread (STA) while it is kept: for the shell (shortcuts, the apps of the excluded
/// programs)
pub(crate) struct ComApartment {
    should_uninit: bool,
}

impl ComApartment {
    pub(crate) fn init() -> Option<Self> {
        let hr =
            unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr >= 0 {
            Some(Self { should_uninit: true })
        } else if hr == RPC_E_CHANGED_MODE {
            Some(Self {
                should_uninit: false,
            })
        } else {
            None
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn resolve_shortcut_once(path: &Path) -> Option<PathBuf> {
    let mut link_raw: Handle = null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_SHELL_LINK,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut link_raw,
        )
    };
    if hr < 0 || link_raw.is_null() {
        return None;
    }
    let link = ComPtr(link_raw);

    let mut persist_raw: Handle = null_mut();
    let qi_res = unsafe {
        let qi_ptr = *link.vtable();
        let qi: unsafe extern "system" fn(Handle, *const GUID, *mut Handle) -> i32 =
            std::mem::transmute(qi_ptr);
        qi(link.0, &IID_IPERSIST_FILE, &mut persist_raw)
    };
    if qi_res < 0 || persist_raw.is_null() {
        return None;
    }
    let persist = ComPtr(persist_raw);

    let wide_path: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let load_res = unsafe {
        let load_ptr = *persist.vtable().add(5);
        let load: unsafe extern "system" fn(Handle, *const u16, u32) -> i32 =
            std::mem::transmute(load_ptr);
        load(persist.0, wide_path.as_ptr(), STGM_READ)
    };
    if load_res < 0 {
        return None;
    }

    let mut target_buf = vec![0u16; 32768];
    let get_path_res = unsafe {
        let get_path_ptr = *link.vtable().add(3);
        let get_path: unsafe extern "system" fn(Handle, *mut u16, i32, Handle, u32) -> i32 =
            std::mem::transmute(get_path_ptr);
        get_path(
            link.0,
            target_buf.as_mut_ptr(),
            target_buf.len() as i32,
            null_mut(),
            0,
        )
    };
    if get_path_res < 0 {
        return None;
    }
    let end = target_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(target_buf.len());
    if end == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&target_buf[..end])))
}

fn resolve_exe_target(path: &Path) -> Option<String> {
    let mut current = path.to_path_buf();
    for _ in 0..8 {
        let is_lnk = current
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        if !is_lnk {
            break;
        }
        current = resolve_shortcut_once(&current)?;
    }
    let is_exe = current
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if is_exe && current.is_file() {
        Some(current.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn parse_open_file_buffer(buf: &[u16]) -> Vec<PathBuf> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    while start < buf.len() {
        let rel_end = buf[start..].iter().position(|&c| c == 0).unwrap_or(0);
        if rel_end == 0 {
            break;
        }
        parts.push(String::from_utf16_lossy(&buf[start..start + rel_end]));
        start += rel_end + 1;
    }
    match parts.as_slice() {
        [] => Vec::new(),
        [single] => vec![PathBuf::from(single)],
        [dir, files @ ..] => {
            let base = PathBuf::from(dir);
            files.iter().map(|name| base.join(name)).collect()
        }
    }
}

pub(crate) fn filter_exe_selection(paths: &[PathBuf]) -> (Vec<String>, Vec<String>) {
    let _com = ComApartment::init();
    let mut valid = Vec::new();
    let mut rejected = Vec::new();
    for path in paths {
        if let Some(exe) = resolve_exe_target(path) {
            if !valid
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&exe))
            {
                valid.push(exe);
            }
        } else {
            rejected.push(path.to_string_lossy().into_owned());
        }
    }
    (valid, rejected)
}

/// The programs to exclude, chosen in the file dialog of Windows: only the programs (*.exe) are
/// listed, as in the .NET version. A file that is not one (e.g. its name typed in the box) is
/// returned apart (the second list), to be told and not added.
pub(crate) fn pick_excluded_programs(
    owner: Handle,
    title: &str,
    exe_filter_label: &str,
) -> Option<(Vec<String>, Vec<String>)> {
    let mut filter_w = Vec::new();
    filter_w.extend(exe_filter_label.encode_utf16());
    filter_w.push(0);
    filter_w.extend("*.exe".encode_utf16());
    filter_w.push(0);
    filter_w.push(0);

    // The file dialog runs its own message loop (see is_modal_active); not opened when exiting
    let _guard = ModalGuard::enter();
    if modals_ending() {
        return None;
    }
    let title_w = to_wide(title);
    let mut file_buf = vec![0u16; 32 * 1024];

    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter_w.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: file_buf.as_mut_ptr(),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: title_w.as_ptr(),
        Flags: OFN_ALLOWMULTISELECT
            | OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NODEREFERENCELINKS,
        ..Default::default()
    };

    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let selected = parse_open_file_buffer(&file_buf);
    Some(filter_exe_selection(&selected))
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::UI::WindowsAndMessaging::LB_GETTEXT;

    use super::*;

    fn list_text(list: Handle, i: usize) -> String {
        let mut buf = vec![0u16; 256];
        let n = send_msg(list, LB_GETTEXT, i, buf.as_mut_ptr() as isize);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    #[test]
    fn the_horizontal_scroll_of_a_list_of_one_item_is_kept_when_its_text_is_replaced() {
        let list = create_window(
            0,
            "LISTBOX",
            "",
            WS_HSCROLL | LBS_EXTENDEDSEL | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT,
            0,
            0,
            200,
            60,
            null_mut(),
            0,
            null_mut(),
        );
        assert!(!list.is_null());
        let w = to_wide("aumid:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        send_msg(list, LB_ADDSTRING, 0, w.as_ptr() as isize);
        send_msg(list, LB_SETHORIZONTALEXTENT, 1000, 0);
        send_msg(list, WM_HSCROLL, (150 << 16) | SB_THUMBPOSITION, 0);
        assert_eq!(unsafe { GetScrollPos(list, SB_HORZ) }, 150);

        set_list_item_texts(list, &[(0, "Calculator (Microsoft.WindowsCalculator_8wekyb3d8bbwe!App)")]);

        assert_eq!(list_text(list, 0), "Calculator (Microsoft.WindowsCalculator_8wekyb3d8bbwe!App)");
        assert_eq!(unsafe { GetScrollPos(list, SB_HORZ) }, 150);
        destroy_window(list);
    }

    #[test]
    fn the_texts_of_list_items_are_replaced_keeping_their_selection_caret_and_scroll() {
        let list = create_window(
            0,
            "LISTBOX",
            "",
            WS_VSCROLL | LBS_EXTENDEDSEL | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT,
            0,
            0,
            200,
            60,
            null_mut(),
            0,
            null_mut(),
        );
        assert!(!list.is_null());
        for i in 0..20 {
            let w = to_wide(&format!("item {i}"));
            send_msg(list, LB_ADDSTRING, 0, w.as_ptr() as isize);
        }
        send_msg(list, LB_SETSEL, 1, 3);
        send_msg(list, LB_SETSEL, 1, 5);
        send_msg(list, LB_SETANCHORINDEX, 3, 0);
        send_msg(list, LB_SETCARETINDEX, 5, 0);
        send_msg(list, LB_SETTOPINDEX, 4, 0);

        set_list_item_texts(list, &[(3, "three"), (4, "four"), (99, "none")]);

        assert_eq!(list_text(list, 3), "three");
        assert_eq!(list_text(list, 4), "four");
        assert_eq!(list_text(list, 5), "item 5");
        assert_eq!(send_msg(list, LB_GETCOUNT, 0, 0), 20);
        let selected: Vec<usize> = (0..20).filter(|&i| send_msg(list, LB_GETSEL, i, 0) > 0).collect();
        assert_eq!(selected, [3, 5]);
        assert_eq!(send_msg(list, LB_GETCARETINDEX, 0, 0), 5);
        assert_eq!(send_msg(list, LB_GETANCHORINDEX, 0, 0), 3);
        assert_eq!(send_msg(list, LB_GETTOPINDEX, 0, 0), 4);
        destroy_window(list);
    }

    #[test]
    fn parses_single_and_multiselect_open_file_buffers() {
        let single: Vec<u16> = "C:\\Apps\\one.exe\0\0".encode_utf16().collect();
        assert_eq!(
            parse_open_file_buffer(&single),
            vec![PathBuf::from("C:\\Apps\\one.exe")]
        );

        let multi: Vec<u16> = "C:\\Apps\0first.exe\0second.txt\0\0"
            .encode_utf16()
            .collect();
        assert_eq!(
            parse_open_file_buffer(&multi),
            vec![
                PathBuf::from("C:\\Apps\\first.exe"),
                PathBuf::from("C:\\Apps\\second.txt"),
            ]
        );
    }

    #[test]
    fn filter_exe_selection_keeps_existing_exe_and_rejects_non_exe() -> std::io::Result<()> {
        let exe = env::current_exe()?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_txt =
            env::temp_dir().join(format!("w10wheel-nonexe-{}-{ts}.txt", std::process::id()));
        fs::write(&tmp_txt, "not an exe")?;

        let (valid, rejected) = filter_exe_selection(&[exe.clone(), tmp_txt.clone()]);
        let _ = fs::remove_file(&tmp_txt);

        assert_eq!(valid, vec![exe.to_string_lossy().into_owned()]);
        assert_eq!(rejected, vec![tmp_txt.to_string_lossy().into_owned()]);
        Ok(())
    }
}
