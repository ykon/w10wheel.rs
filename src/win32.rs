use std::env;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{MaybeUninit, align_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::cli::{OpenDialog, build_restart_admin_args};
use crate::config::{ProcessPriority, UiLanguage};
use crate::program_list::{ProgramMap, ProgramMatcher};
use crate::device_settings::DeviceEntries;
use crate::devices::RawMouse;
use crate::remap::RemapConfig;
use crate::sender::{MouseButton, Point, SendPacket, SendSink};
use crate::trigger::{HookDecision, HookKeyEvent, HookMouseEvent, HookMouseKind, KeyAction};
use crate::wm_app::COMMAND_WAKE_MESSAGE;
use crate::{EngineConfig, SCROLL_ACTIVITY_MESSAGE, ScrollAxis};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_CLASS_ALREADY_EXISTS, ERROR_INSUFFICIENT_BUFFER,
    GetLastError, LocalFree, POINT, RPC_E_CHANGED_MODE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
use windows_sys::Win32::Security::{
    CheckTokenMembership, GetTokenInformation, LookupAccountNameW, LookupAccountSidW,
    SECURITY_MAX_SID_SIZE, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::SystemServices::LANG_JAPANESE;
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetCurrentThreadId, HIGH_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, SetPriorityClass, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::GetUserNameW;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RegisterRawInputDevices, RID_INPUT, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIDEV_REMOVE,
    RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    SendInput, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, ChangeWindowMessageFilter, ChangeWindowMessageFilterEx, CreateWindowExW,
    DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, GA_ROOT, GIDC_ARRIVAL,
    GIDC_REMOVAL, GetAncestor, GetClassNameW, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowThreadProcessId, HC_ACTION, HWND_MESSAGE,
    KBDLLHOOKSTRUCT, KillTimer, LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED,
    LLMHF_LOWER_IL_INJECTED, MSG, MSGFLT_ADD, MSGFLT_ALLOW, MSLLHOOKSTRUCT, PM_REMOVE, PeekMessageW,
    PostMessageW, QS_RAWINPUT, SM_SWAPBUTTON, WM_INPUT_DEVICE_CHANGE, WM_QUIT,
    PostQuitMessage, PostThreadMessageW, RegisterClassExW, RegisterWindowMessageW,
    SendMessageTimeoutW, SetTimer, SetWindowsHookExW, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT,
    SW_SHOWNORMAL, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WindowFromPoint, WM_ENDSESSION,
    WM_INPUT, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
    WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSEXW, XBUTTON1, XBUTTON2,
};

pub(crate) use windows_sys::Win32::UI::WindowsAndMessaging::WM_COPYDATA;

pub(crate) type Handle = *mut c_void;
pub(crate) type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

const INITIAL_IMAGE_PATH_LEN: usize = 512;
const MAX_IMAGE_PATH_LEN: usize = 32768;
const KEY_INJECTED_FLAGS: u32 = LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED;
const MOUSE_INJECTED_FLAGS: u32 = LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED;

/// The E2E test build only (`cargo build --features e2e`), never a release: the inputs of the test
/// agent (the E2E tests of W10Wheel.NET, run in Windows Sandbox), injected with this marker in
/// dwExtraInfo, are taken as physical (injected input is ignored). A release must not have it:
/// running as administrator, W10Wheel would then resend the input of any program of a lower
/// integrity, which Windows keeps from the windows of administrator. Its top bit is set: no tag of a
/// resend has it (sender.rs).
#[cfg(feature = "e2e")]
fn is_e2e_input(extra_info: usize) -> bool {
    extra_info == 0x80E2_E000
}

#[cfg(not(feature = "e2e"))]
fn is_e2e_input(_extra_info: usize) -> bool {
    false
}

const POLL_WAIT_TIMER: usize = 1;
const GLIDE_TIMER: usize = 2;
// Its ticks come as often as Windows gives them (about 16 ms)
const GLIDE_TIMER_MS: u32 = 10;
const LOCK_FILE_NAME: &str = "W10Wheel.lock";
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) enum Command {
    Stop,
    Pause(bool),
    /// A setting changed in the settings dialog
    Config(Box<EngineConfig>),
    /// A profile loaded (Reload, switching, adding, deleting or resetting it), with the
    /// number of the load
    Load(Box<EngineConfig>, u32),
    InitState,
    /// Installs the hooks again (after a resume or an unlock), to be first in the chain again
    ReinstallHooks,
    /// The input was not seen (a lock, an unlock, a suspend or a resume): the triggers are reset
    InputLost,
    WatchScroll(usize),
    /// The mappings applied (at startup, or Apply in the dialog of the devices), with the settings
    /// of the devices
    Mappings(RemapConfig, DeviceEntries),
    /// As Mappings, read again from the settings file (Reload): the wait and the scroll ended too
    LoadMappings(RemapConfig, DeviceEntries),
    /// The settings of the devices changed by their dialog (used for scrolling or not, deleted)
    Devices(DeviceEntries),
    /// The dialog of the devices is shown, or not any more
    ShowDevices(bool),
    /// The devices connected are read again (after a resume or an unlock)
    RefreshDevices,
    /// The hardware ID of a device was looked up
    DeviceId { device: usize, path: String, id: Option<String> },
}

pub(crate) enum LoopEvent {
    RawInput { mouse: RawMouse, time: u32 },
    /// The hDevice of a mouse
    DeviceArrived(usize),
    DeviceRemoved(usize),
    PollTimeout,
    GlideTick,
    Wake,
}

fn module_handle() -> io::Result<Handle> {
    let module = unsafe { GetModuleHandleW(null()) };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(module)
}

/// Shared single-instance lock file matching Java and .NET W10Wheel (`%TEMP%\W10Wheel.lock`).
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(wait: Duration) -> io::Result<Self> {
        Self::acquire_at(&Self::path(), wait)
    }

    pub fn path() -> PathBuf {
        env::temp_dir().join(LOCK_FILE_NAME)
    }

    pub fn acquire_at(path: &Path, wait: Duration) -> io::Result<Self> {
        let deadline = Instant::now().checked_add(wait);
        loop {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(path)
            {
                Ok(file) => return Ok(Self { _file: file }),
                Err(error) if is_lock_conflict(&error) => {
                    let expired = match deadline {
                        Some(end) => Instant::now() >= end,
                        None => true,
                    };
                    if expired {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            "W10Wheel is already running.",
                        ));
                    }
                    thread::sleep(LOCK_RETRY_INTERVAL);
                }
                Err(error) => return Err(error),
            }
        }
    }
}

fn is_lock_conflict(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(32 | 33))
}

pub fn set_process_priority(priority: ProcessPriority) -> io::Result<()> {
    let class = match priority {
        ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
        ProcessPriority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        ProcessPriority::High => HIGH_PRIORITY_CLASS,
    };
    if unsafe { SetPriorityClass(GetCurrentProcess(), class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn system_ui_language() -> UiLanguage {
    let primary = unsafe { GetUserDefaultUILanguage() } & 0x03FF;
    if u32::from(primary) == LANG_JAPANESE {
        UiLanguage::Ja
    } else {
        UiLanguage::En
    }
}

const INPUT_WINDOW_CLASS: *const u16 = w!("W10Wheel_WM");

static INPUT_WINDOW_CLASS_REG: OnceLock<Result<(), i32>> = OnceLock::new();

unsafe extern "system" fn input_window_proc(
    hwnd: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_ENDSESSION {
        if wparam != 0 {
            crate::handle_session_end();
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn ensure_input_window_class(module: Handle) -> io::Result<()> {
    let reg = INPUT_WINDOW_CLASS_REG.get_or_init(|| {
        let wx = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(input_window_proc),
            hInstance: module,
            lpszClassName: INPUT_WINDOW_CLASS,
            ..Default::default()
        };
        let atom = unsafe { RegisterClassExW(&wx) };
        if atom != 0 {
            Ok(())
        } else {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_CLASS_ALREADY_EXISTS as i32) {
                Ok(())
            } else {
                Err(err.raw_os_error().unwrap_or(0))
            }
        }
    });
    match reg {
        Ok(()) => Ok(()),
        Err(code) => Err(io::Error::from_raw_os_error(*code)),
    }
}

pub(crate) struct InputWindow(Handle);

impl InputWindow {
    pub(crate) fn new() -> io::Result<Self> {
        let module = module_handle()?;
        ensure_input_window_class(module)?;
        // Top-level hidden window (parent = null) receives WM_ENDSESSION on shutdown/logoff.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                INPUT_WINDOW_CLASS,
                null(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(hwnd))
    }

    pub(crate) fn register_mouse(&self) -> bool {
        register_mouse(RIDEV_INPUTSINK, self.0)
    }

    /// With the arrivals and the removals of the devices (WM_INPUT_DEVICE_CHANGE)
    pub(crate) fn register_mouse_devices(&self) -> bool {
        register_mouse(RIDEV_INPUTSINK | RIDEV_DEVNOTIFY, self.0)
    }

    pub(crate) fn unregister_mouse(&self) {
        register_mouse(RIDEV_REMOVE, null_mut());
    }

    pub(crate) fn set_poll_timer(&self, timeout_ms: u32) {
        unsafe { SetTimer(self.0, POLL_WAIT_TIMER, timeout_ms, None) };
    }

    pub(crate) fn kill_poll_timer(&self) {
        unsafe { KillTimer(self.0, POLL_WAIT_TIMER) };
    }

    pub(crate) fn set_glide_timer(&self) {
        unsafe { SetTimer(self.0, GLIDE_TIMER, GLIDE_TIMER_MS, None) };
    }

    pub(crate) fn kill_glide_timer(&self) {
        unsafe { KillTimer(self.0, GLIDE_TIMER) };
    }
}

impl Drop for InputWindow {
    fn drop(&mut self) {
        self.kill_poll_timer();
        self.kill_glide_timer();
        self.unregister_mouse();
        unsafe { DestroyWindow(self.0) };
    }
}

fn register_mouse(flags: u32, target: Handle) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: 1, // Generic Desktop Controls
        usUsage: 2,     // Mouse
        dwFlags: flags,
        hwndTarget: target,
    };
    unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
}

fn raw_mouse(lparam: isize) -> Option<RawMouse> {
    let header_size = size_of::<RAWINPUTHEADER>() as u32;
    // Only the generic mouse usage is registered, so RAWINPUT's union holds RAWMOUSE.
    let min_size = size_of::<RAWINPUT>();
    let mut size = 0u32;
    let query = unsafe {
        GetRawInputData(
            lparam as Handle,
            RID_INPUT,
            null_mut(),
            &mut size,
            header_size,
        )
    };
    if query != 0 || (size as usize) < min_size {
        return None;
    }

    let mut stack_buf = [0u64; 16]; // 128 bytes
    let mut heap_buf = Vec::<u64>::new();
    let ptr = if (size as usize) <= size_of::<[u64; 16]>() {
        stack_buf.as_mut_ptr().cast::<c_void>()
    } else {
        heap_buf.resize((size as usize).div_ceil(size_of::<u64>()), 0);
        heap_buf.as_mut_ptr().cast::<c_void>()
    };

    let mut read_size = size;
    let read = unsafe { GetRawInputData(lparam as Handle, RID_INPUT, ptr, &mut read_size, header_size) };
    if read == u32::MAX || (read as usize) < min_size {
        return None;
    }

    // Win32 wrote at least RAWINPUT bytes into an 8-byte aligned buffer.
    const _: () = assert!(align_of::<RAWINPUT>() <= align_of::<u64>());
    let data = unsafe { &*ptr.cast::<RAWINPUT>() };
    // The union read only as the type Windows wrote
    if data.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    let mouse = unsafe { &data.data.mouse };
    Some(RawMouse {
        device: data.header.hDevice as usize,
        // usFlags can have other bits with a relative move (e.g. MOUSE_MOVE_NOCOALESCE)
        absolute: mouse.usFlags & MOUSE_MOVE_ABSOLUTE != 0,
        buttons: unsafe { mouse.Anonymous.Anonymous.usButtonFlags },
        x: mouse.lLastX,
        y: mouse.lLastY,
    })
}

/// Reads a WM_INPUT, then lets Windows free it
fn read_input_message(message: &MSG) -> Option<RawMouse> {
    let mouse = raw_mouse(message.lParam);
    unsafe { DefWindowProcW(message.hwnd, message.message, message.wParam, message.lParam) };
    mouse
}

/// The next WM_INPUT, taken from the queue in the mouse hook, with its time (the input None if it
/// cannot be read); None if there is none. Only the messages of Raw Input are looked at
/// (QS_RAWINPUT): no timer nor other message is handled meanwhile, no other hook is called.
pub(crate) fn take_raw_input() -> Option<(Option<RawMouse>, u32)> {
    let mut message = MSG::default();
    let flags = PM_REMOVE | (QS_RAWINPUT << 16);
    if unsafe { PeekMessageW(&mut message, null_mut(), WM_INPUT, WM_INPUT, flags) } == 0 {
        return None;
    }
    if message.message != WM_INPUT {
        // WM_QUIT is given whatever is asked for: posted again, for the message loop
        if message.message == WM_QUIT {
            unsafe { PostQuitMessage(message.wParam as i32) };
        }
        return None;
    }
    Some((read_input_message(&message), message.time))
}

/// The left and the right buttons are exchanged in Windows
pub(crate) fn are_buttons_swapped() -> bool {
    unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 }
}

fn xbutton_from_mouse_data(mouse_data: u32) -> Option<MouseButton> {
    match (mouse_data >> 16) as u16 {
        XBUTTON1 => Some(MouseButton::X1),
        XBUTTON2 => Some(MouseButton::X2),
        _ => None,
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == HC_ACTION as i32 && lparam != 0 {
        // Windows provides this structure for the duration of an HC_ACTION callback.
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let kind = match wparam as u32 {
            WM_MOUSEMOVE => Some(HookMouseKind::Move),
            WM_LBUTTONDOWN => Some(HookMouseKind::Down(MouseButton::Left)),
            WM_LBUTTONUP => Some(HookMouseKind::Up(MouseButton::Left)),
            WM_RBUTTONDOWN => Some(HookMouseKind::Down(MouseButton::Right)),
            WM_RBUTTONUP => Some(HookMouseKind::Up(MouseButton::Right)),
            WM_MBUTTONDOWN => Some(HookMouseKind::Down(MouseButton::Middle)),
            WM_MBUTTONUP => Some(HookMouseKind::Up(MouseButton::Middle)),
            WM_XBUTTONDOWN => xbutton_from_mouse_data(info.mouseData).map(HookMouseKind::Down),
            WM_XBUTTONUP => xbutton_from_mouse_data(info.mouseData).map(HookMouseKind::Up),
            _ => None,
        };
        if let Some(kind) = kind {
            let event = HookMouseEvent {
                kind,
                point: Point { x: info.pt.x, y: info.pt.y },
                time: info.time,
                injected: (info.flags & MOUSE_INJECTED_FLAGS) != 0
                    && !is_e2e_input(info.dwExtraInfo),
                extra_info: info.dwExtraInfo,
            };
            if matches!(crate::handle_mouse(event), HookDecision::Suppress) {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == HC_ACTION as i32 && lparam != 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if (info.flags & KEY_INJECTED_FLAGS) == 0 || is_e2e_input(info.dwExtraInfo) {
            let action = match wparam as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(KeyAction::Down),
                WM_KEYUP | WM_SYSKEYUP => Some(KeyAction::Up),
                _ => None,
            };
            if let Some(action) = action {
                let event = HookKeyEvent {
                    vk_code: info.vkCode,
                    action,
                    time: info.time,
                };
                if matches!(crate::handle_key(event), HookDecision::Suppress) {
                    return 1;
                }
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

struct MouseHook(Handle);

impl MouseHook {
    fn install() -> io::Result<Self> {
        let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module_handle()?, 0) };
        if hook.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(hook))
    }

    /// Unhooks it: false if Windows had removed it already
    fn remove(self) -> bool {
        let removed = unsafe { UnhookWindowsHookEx(self.0) } != 0;
        std::mem::forget(self);
        removed
    }
}

impl Drop for MouseHook {
    fn drop(&mut self) {
        unsafe { UnhookWindowsHookEx(self.0) };
    }
}

pub(crate) struct KeyboardHook(Handle);

/// What `KeyboardHook::sync` did
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyboardHookSync {
    /// Nothing changed, also when a replacement could not be installed (the old hook stays)
    Unchanged,
    /// Installed where there was none
    Installed,
    /// Replaced by a new one, installed before the old one was removed: no event was missed.
    /// `old_hook_lost`: Windows had removed the old one already (e.g. for a timeout; its
    /// UnhookWindowsHookEx failed), so events may have been missed before.
    Replaced { old_hook_lost: bool },
    /// Removed: no keyboard events are seen any more
    Removed,
    /// Could not be installed where there was none (the Win32 error code)
    Failed(i32),
}

impl KeyboardHook {
    fn install() -> io::Result<Self> {
        let module = module_handle()?;
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0) };
        if hook.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(hook))
    }

    /// Unhooks it: false if Windows had removed it already
    fn remove(self) -> bool {
        let removed = unsafe { UnhookWindowsHookEx(self.0) } != 0;
        std::mem::forget(self);
        removed
    }

    /// Installs or removes the hook as `enabled` says. `reinstall`: an installed hook is replaced
    /// by a new one, first in the chain (on every load of a profile, after a resume or an
    /// unlock: also recovers a hook that Windows removed silently). As the mouse hook
    /// (Hooks::reinstall_mouse): the new one is installed before the old one is removed, with no
    /// event handled in between, and the old one stays if that fails.
    pub(crate) fn sync(slot: &mut Option<Self>, enabled: bool, reinstall: bool) -> KeyboardHookSync {
        match (enabled, slot.take()) {
            (true, Some(old)) if reinstall => match Self::install() {
                Ok(hook) => {
                    let old_hook_lost = !old.remove();
                    *slot = Some(hook);
                    KeyboardHookSync::Replaced { old_hook_lost }
                }
                Err(_) => {
                    *slot = Some(old);
                    KeyboardHookSync::Unchanged
                }
            },
            (true, Some(hook)) => {
                *slot = Some(hook);
                KeyboardHookSync::Unchanged
            }
            (true, None) => match Self::install() {
                Ok(hook) => {
                    *slot = Some(hook);
                    KeyboardHookSync::Installed
                }
                Err(err) => KeyboardHookSync::Failed(err.raw_os_error().unwrap_or(0)),
            },
            (false, Some(hook)) => {
                let _ = hook.remove();
                KeyboardHookSync::Removed
            }
            (false, None) => KeyboardHookSync::Unchanged,
        }
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        unsafe { UnhookWindowsHookEx(self.0) };
    }
}

/// The hooks of the hook thread
pub(crate) struct Hooks {
    /// None while paused (see HookApp::set_paused)
    mouse: Option<MouseHook>,
    pub(crate) keyboard: Option<KeyboardHook>,
}

impl Hooks {
    pub(crate) fn has_mouse(&self) -> bool {
        self.mouse.is_some()
    }

    /// Installs the mouse hook where there is none (at the end of a pause), up to `tries` times,
    /// `retry_delay` apart: Err(the Win32 error code) of the last try
    pub(crate) fn install_mouse(&mut self, tries: u32, retry_delay: Duration) -> Result<(), i32> {
        if self.mouse.is_some() {
            return Ok(());
        }
        let mut tries_left = tries.max(1);
        loop {
            match MouseHook::install() {
                Ok(hook) => {
                    self.mouse = Some(hook);
                    return Ok(());
                }
                Err(err) => {
                    tries_left -= 1;
                    if tries_left == 0 {
                        return Err(err.raw_os_error().unwrap_or(0));
                    }
                    thread::sleep(retry_delay);
                }
            }
        }
    }

    /// Removes the mouse hook (at the start of a pause)
    pub(crate) fn remove_mouse(&mut self) {
        if let Some(hook) = self.mouse.take() {
            let _ = hook.remove();
        }
    }

    /// Installs the mouse hook again: the newest hook is called first, so this puts it before
    /// the hooks installed after it (e.g. mouse software that installs its hook again after a
    /// resume and then sees the buttons first, and passes on only the ones it injects). The new
    /// hook is installed before the old one is removed (kept if that fails); no event is handled
    /// in between, as the hooks are called on this thread only when it takes its messages.
    /// Ok(true): Windows had removed the old one already (e.g. for a timeout; its
    /// UnhookWindowsHookEx failed), so events may have been missed before. None is installed
    /// where there is none (paused): Ok(false).
    pub(crate) fn reinstall_mouse(&mut self) -> io::Result<bool> {
        let Some(old) = self.mouse.as_mut() else {
            return Ok(false);
        };
        let old = std::mem::replace(old, MouseHook::install()?);
        Ok(!old.remove())
    }
}

/// `on_initial_keyboard_hook`: whether the keyboard hook could be installed at the start (Err:
/// the Win32 error code), called before any event is handled; not called if it is not to be
/// installed (`initial_keyboard_hook` false)
pub(crate) fn message_loop(
    initial_keyboard_hook: bool,
    on_initial_keyboard_hook: impl FnOnce(Result<(), i32>),
    on_ready: impl FnOnce(u32),
    on_begin_close: impl FnOnce(),
    mut on_event: impl FnMut(LoopEvent, &mut Hooks),
) -> io::Result<()> {
    let mut hooks = Hooks {
        mouse: Some(MouseHook::install()?),
        keyboard: None,
    };
    if initial_keyboard_hook {
        match KeyboardHook::install() {
            Ok(hook) => {
                hooks.keyboard = Some(hook);
                on_initial_keyboard_hook(Ok(()));
            }
            Err(err) => on_initial_keyboard_hook(Err(err.raw_os_error().unwrap_or(0))),
        }
    }
    on_ready(unsafe { GetCurrentThreadId() });
    let mut loop_result = Ok(());
    loop {
        let mut message = MaybeUninit::<MSG>::uninit();
        match unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) } {
            -1 => {
                loop_result = Err(io::Error::last_os_error());
                break;
            }
            0 => break,
            _ => {}
        }
        let message = unsafe { message.assume_init() };
        match message.message {
            WM_INPUT => {
                if let Some(mouse) = read_input_message(&message) {
                    on_event(LoopEvent::RawInput { mouse, time: message.time }, &mut hooks);
                }
            }
            WM_INPUT_DEVICE_CHANGE => {
                let device = message.lParam as usize;
                match message.wParam as u32 {
                    GIDC_ARRIVAL => on_event(LoopEvent::DeviceArrived(device), &mut hooks),
                    GIDC_REMOVAL => on_event(LoopEvent::DeviceRemoved(device), &mut hooks),
                    _ => {}
                }
            }
            WM_TIMER if message.wParam == POLL_WAIT_TIMER => {
                on_event(LoopEvent::PollTimeout, &mut hooks);
            }
            WM_TIMER if message.wParam == GLIDE_TIMER => {
                on_event(LoopEvent::GlideTick, &mut hooks);
            }
            COMMAND_WAKE_MESSAGE if message.hwnd.is_null() => {
                on_event(LoopEvent::Wake, &mut hooks);
            }
            _ => {
                unsafe { DispatchMessageW(&message) };
            }
        }
    }
    // Before unhooking: only the ups left are sent from now on, each tried once, and this thread
    // waits for none of them here (a SendInput could be waiting for its hook).
    on_begin_close();
    drop(hooks);
    loop_result
}

pub(crate) fn post_wake(thread: u32) -> io::Result<()> {
    if unsafe { PostThreadMessageW(thread, COMMAND_WAKE_MESSAGE, 0, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn post_window_message(window: usize, message: u32, wparam: usize, lparam: isize) -> bool {
    unsafe { PostMessageW(window as Handle, message, wparam, lparam) != 0 }
}

pub(crate) fn post_scroll(window: usize, axis: Option<ScrollAxis>) -> bool {
    post_window_message(
        window,
        SCROLL_ACTIVITY_MESSAGE,
        axis.map_or(0, |direction| direction as usize),
        0,
    )
}

pub fn allow_taskbar_created_message() -> bool {
    let msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    msg != 0 && unsafe { ChangeWindowMessageFilter(msg, MSGFLT_ADD) } != 0
}

/// The change of a setting of Windows (dark or light) taken from the programs that do not run as
/// administrator, by all the windows: running as administrator, W10Wheel would not get it (UIPI)
pub fn allow_setting_change_message() -> bool {
    unsafe { ChangeWindowMessageFilter(WM_SETTINGCHANGE, MSGFLT_ADD) != 0 }
}

/// RegisterWindowMessage: the number of the message, the same in all the processes of the session
/// (Err: the Win32 error code, read at once)
pub(crate) fn register_window_message(name: &str) -> Result<u32, i32> {
    let name = to_wide_null(std::ffi::OsStr::new(name));
    match unsafe { RegisterWindowMessageW(name.as_ptr()) } {
        0 => Err(io::Error::last_os_error().raw_os_error().unwrap_or(0)),
        msg => Ok(msg),
    }
}

/// A message-only window (its parent HWND_MESSAGE: not shown, not enumerated, and sent no
/// broadcast) of its own class, destroyed when dropped. On the thread that made it, which takes
/// its messages.
pub(crate) struct MessageWindow(Handle);

impl MessageWindow {
    pub(crate) fn create(class_name: &str, wnd_proc: WndProc) -> io::Result<Self> {
        let module = module_handle()?;
        let class = to_wide_null(std::ffi::OsStr::new(class_name));
        let wx = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if unsafe { RegisterClassExW(&wx) } == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_CLASS_ALREADY_EXISTS as i32) {
                return Err(err);
            }
        }
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                module,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(hwnd))
    }

    /// The message taken also from the processes of a lower integrity (UIPI would drop it), for
    /// this window only
    pub(crate) fn allow_message(&self, message: u32) -> io::Result<()> {
        if unsafe { ChangeWindowMessageFilterEx(self.0, message, MSGFLT_ALLOW, null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

pub(crate) fn def_window_proc(hwnd: Handle, message: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// `run` with the lparam of a WM_COPYDATA of the number and the bytes, valid until it returns
pub(crate) fn with_copy_data<T>(number: usize, bytes: &[u8], run: impl FnOnce(isize) -> T) -> T {
    let data = COPYDATASTRUCT {
        dwData: number,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr().cast_mut().cast(),
    };
    run((&raw const data) as isize)
}

/// The bytes of a WM_COPYDATA received, copied: None if there are none, or if its number and its
/// size are not accepted.
///
/// # Safety
/// lparam is that of a WM_COPYDATA being answered (or 0): Windows has copied the data into this
/// process, as large as it says.
pub(crate) unsafe fn read_copy_data(lparam: isize, accepts: impl FnOnce(usize, u32) -> bool) -> Option<Vec<u8>> {
    let data = lparam as *const COPYDATASTRUCT;
    if data.is_null() {
        return None;
    }
    let data = unsafe { data.read_unaligned() };
    if data.lpData.is_null() || !accepts(data.dwData, data.cbData) {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) }.to_vec())
}

/// The message-only windows of the class (of this session), all found before any is used: a
/// window destroyed meanwhile would end the search from it
pub(crate) fn find_message_windows(class_name: &str) -> Vec<usize> {
    let class = to_wide_null(std::ffi::OsStr::new(class_name));
    let mut found = Vec::new();
    let mut after: Handle = null_mut();
    loop {
        after = unsafe { FindWindowExW(HWND_MESSAGE, after, class.as_ptr(), null()) };
        if after.is_null() {
            return found;
        }
        found.push(after as usize);
    }
}

/// SendMessageTimeout (SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT): the result of the window, None if
/// it could not be sent or answered in time (or the window or its process has ended)
pub(crate) fn send_message_timeout(
    window: usize,
    message: u32,
    wparam: usize,
    lparam: isize,
    timeout_ms: u32,
) -> Option<usize> {
    let mut result = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            window as Handle,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            timeout_ms,
            &mut result,
        )
    };
    (sent != 0).then_some(result)
}

pub(crate) fn quit() {
    unsafe { PostQuitMessage(0) };
}

/// Plays a WAV file image asynchronously (PlaySound: a sound playing is stopped)
///
/// # Safety
/// The image is read while it plays: it must stay valid until it ends or is stopped (stop_sound,
/// or the next sound).
pub(crate) unsafe fn play_sound_async(image: &[u8]) -> bool {
    unsafe {
        PlaySoundW(
            image.as_ptr().cast(),
            null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        ) != 0
    }
}

/// Stops the sound playing (play_sound_async)
pub(crate) fn stop_sound() {
    unsafe {
        PlaySoundW(null(), null_mut(), 0);
    }
}

pub(crate) fn current_thread_id() -> u32 {
    unsafe { GetCurrentThreadId() }
}

/// The time now of the messages and of the hooks (MSG::time), in ms
pub(crate) fn tick_count() -> u32 {
    unsafe { GetTickCount() }
}

/// None if it cannot be read (e.g. while another desktop has the input)
pub(crate) fn cursor_pos() -> Option<Point> {
    let mut pt = POINT::default();
    let read = unsafe { GetCursorPos(&mut pt) } != 0;
    read.then_some(Point { x: pt.x, y: pt.y })
}

fn is_vk_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) < 0 }
}

/// Whether the key is down now (the state of the keyboard, not of the messages taken so far)
pub(crate) fn is_key_down(vk_code: u32) -> bool {
    i32::try_from(vk_code).is_ok_and(is_vk_down)
}

pub(crate) fn is_escape_down() -> bool {
    is_vk_down(VK_ESCAPE.into())
}

pub(crate) fn is_modifier_down() -> bool {
    is_vk_down(VK_SHIFT.into()) || is_vk_down(VK_CONTROL.into()) || is_vk_down(VK_MENU.into())
}

struct KernelHandle(Handle);

impl KernelHandle {
    fn open_process(pid: u32) -> Option<Self> {
        Self::open_process_for(PROCESS_QUERY_LIMITED_INFORMATION, pid)
    }

    fn open_process_for(access: u32, pid: u32) -> Option<Self> {
        let handle = unsafe { OpenProcess(access, 0, pid) };
        (!handle.is_null()).then_some(Self(handle))
    }

    fn open_current_process_token() -> Option<Self> {
        let mut token = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } != 0
            && !token.is_null()
        {
            Some(Self(token))
        } else {
            None
        }
    }
}

impl Drop for KernelHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// The process of a window, opened to wait for its end
pub(crate) struct WindowProcess(KernelHandle);

impl WindowProcess {
    /// None if it cannot be opened (e.g. it has ended)
    pub(crate) fn open(window: usize) -> Option<Self> {
        let mut pid = 0u32;
        if unsafe { GetWindowThreadProcessId(window as Handle, &mut pid) } == 0 {
            return None;
        }
        KernelHandle::open_process_for(SYNCHRONIZE, pid).map(Self)
    }

    /// Whether it has ended within `timeout_ms`
    pub(crate) fn wait(&self, timeout_ms: u32) -> bool {
        unsafe { WaitForSingleObject(self.0.0, timeout_ms) == WAIT_OBJECT_0 }
    }
}

pub fn is_process_elevated() -> bool {
    let Some(token) = KernelHandle::open_current_process_token() else {
        return false;
    };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            (&raw mut elevation).cast::<c_void>(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    };
    ok != 0 && elevation.TokenIsElevated != 0
}

/// The SID of the user of this process (a PSID), given to f while it is read (from a buffer
/// aligned for TOKEN_USER)
pub(crate) fn with_user_sid<T>(f: impl FnOnce(*const c_void) -> T) -> Option<T> {
    let token = KernelHandle::open_current_process_token()?;
    let mut len = 0u32;
    unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut len) };
    if (len as usize) < size_of::<TOKEN_USER>() {
        return None;
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(size_of::<u64>())];
    let ok = unsafe {
        GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast::<c_void>(), len, &mut len)
    };
    if ok == 0 {
        return None;
    }
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    (!user.User.Sid.is_null()).then(|| f(user.User.Sid.cast_const()))
}

/// A text that Windows wrote, ended by a null
unsafe fn read_wide(text: *const u16) -> String {
    let len = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) })
}

/// A SID (a PSID) as a text, e.g. "S-1-5-21-..."
pub(crate) fn sid_text(sid: *const c_void) -> Option<String> {
    let mut text = null_mut();
    if unsafe { ConvertSidToStringSidW(sid.cast_mut(), &mut text) } == 0 {
        return None;
    }
    let s = unsafe { read_wide(text) };
    unsafe { LocalFree(text.cast()) };
    Some(s)
}

/// The account of a SID and its domain (or computer)
pub(crate) fn account_of_sid(sid: *const c_void) -> Option<(String, String)> {
    let mut name = [0u16; 512];
    let mut domain = [0u16; 512];
    let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
    let mut kind = 0;
    let ok = unsafe {
        LookupAccountSidW(
            null(),
            sid.cast_mut(),
            name.as_mut_ptr(),
            &mut name_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            &mut kind,
        )
    };
    (ok != 0).then(|| {
        (
            String::from_utf16_lossy(&name[..name_len as usize]),
            String::from_utf16_lossy(&domain[..domain_len as usize]),
        )
    })
}

/// The name of the user of this thread
pub(crate) fn user_name() -> Option<String> {
    let mut buf = [0u16; 257];
    let mut len = buf.len() as u32;
    (unsafe { GetUserNameW(buf.as_mut_ptr(), &mut len) } != 0)
        .then(|| String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]))
}

/// The SID of a user or a group (a name, with its domain or not, or a SID as a text: "S-1-..."),
/// given to f while it is read. None if it cannot be resolved.
pub(crate) fn with_sid_of<T>(id: &str, f: impl FnOnce(*const c_void) -> Option<T>) -> Option<T> {
    let wide = to_wide_null(id.as_ref());
    if id.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("S-1-")) {
        let mut sid = null_mut();
        if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) } == 0 {
            return None;
        }
        let result = f(sid);
        unsafe { LocalFree(sid) };
        return result;
    }
    // Aligned as a SID is
    let mut sid = [0u64; (SECURITY_MAX_SID_SIZE as usize).div_ceil(8)];
    let mut domain = [0u16; 512];
    let (mut sid_len, mut domain_len) = (size_of_val(&sid) as u32, domain.len() as u32);
    let mut kind = 0;
    let ok = unsafe {
        LookupAccountNameW(
            null(),
            wide.as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut sid_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            &mut kind,
        )
    };
    if ok == 0 { None } else { f(sid.as_ptr().cast()) }
}

/// Whether the token of this thread (or process) has a SID: e.g. the user is in a group
pub(crate) fn token_has_sid(sid: *const c_void) -> Option<bool> {
    let mut member = 0;
    (unsafe { CheckTokenMembership(null_mut(), sid.cast_mut(), &mut member) } != 0)
        .then_some(member != 0)
}

/// The environment variables of a text replaced by their values (e.g. %ProgramFiles%)
pub(crate) fn expand_environment(text: &str) -> Option<String> {
    let source = to_wide_null(text.as_ref());
    let mut buf = vec![0u16; 1024];
    loop {
        let len =
            unsafe { ExpandEnvironmentStringsW(source.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) }
                as usize;
        if len == 0 {
            return None;
        }
        // With the null: too small, len is the size needed
        if len <= buf.len() {
            return Some(String::from_utf16_lossy(&buf[..len - 1]));
        }
        buf.resize(len, 0);
    }
}

/// COM on this thread (an STA, as the UI thread) while it is kept: for the shell and Task
/// Scheduler. On a thread already in another apartment (an MTA: RPC_E_CHANGED_MODE), COM is used as
/// it is and not uninitialized. Not Send: uninitialized on the thread that initialized it.
pub struct ComApartment {
    uninit: bool,
    _thread: std::marker::PhantomData<*const ()>,
}

impl ComApartment {
    pub fn init() -> Option<Self> {
        let hr = unsafe {
            CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32)
        };
        if hr >= 0 {
            Some(Self { uninit: true, _thread: std::marker::PhantomData })
        } else if hr == RPC_E_CHANGED_MODE {
            Some(Self { uninit: false, _thread: std::marker::PhantomData })
        } else {
            None
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

pub enum AdminStartResult {
    Started,
    Canceled,
    Failed(io::Error),
}

pub(crate) fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

pub fn restart_as_admin(profile: Option<&str>, open: OpenDialog) -> AdminStartResult {
    let exe_path = match env::current_exe() {
        Ok(path) => path,
        Err(err) => return AdminStartResult::Failed(err),
    };
    let verb = to_wide_null("runas".as_ref());
    let file = to_wide_null(exe_path.as_os_str());
    let params = to_wide_null(build_restart_admin_args(profile, open).as_ref());
    let cwd_buf = env::current_dir().ok().map(|p| to_wide_null(p.as_os_str()));
    let directory = cwd_buf.as_ref().map_or(null(), |v| v.as_ptr());

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: params.as_ptr(),
        lpDirectory: directory,
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&raw mut info) } != 0 {
        AdminStartResult::Started
    } else {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            AdminStartResult::Canceled
        } else {
            AdminStartResult::Failed(err)
        }
    }
}

/// The full path of the program of a process (on the stack if short: it runs in the hook), given
/// to `f`. None if it cannot be read (e.g. the process of an administrator).
fn with_process_path<R>(pid: u32, f: impl FnOnce(&[u16]) -> R) -> Option<R> {
    let process = KernelHandle::open_process(pid)?;
    let mut stack = [0u16; INITIAL_IMAGE_PATH_LEN];
    let mut size = stack.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.0, 0, stack.as_mut_ptr(), &mut size) } != 0 {
        return Some(f(&stack[..size as usize]));
    }
    let mut cap = INITIAL_IMAGE_PATH_LEN * 2;
    while unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER && cap <= MAX_IMAGE_PATH_LEN {
        let mut heap = vec![0u16; cap];
        let mut heap_size = heap.len() as u32;
        if unsafe { QueryFullProcessImageNameW(process.0, 0, heap.as_mut_ptr(), &mut heap_size) }
            != 0
        {
            return Some(f(&heap[..heap_size as usize]));
        }
        cap *= 2;
    }
    None
}

/// The full path of the program of a process (as the settings dialog adds it)
pub fn process_path(pid: u32) -> Option<String> {
    with_process_path(pid, String::from_utf16_lossy)
}

/// The process of a window (its handle as a number, as post_window_message): 0 if none
pub fn window_process_id(window: usize) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window as Handle, &mut pid) };
    pid
}

// The apps (UWP, and the packaged programs such as the Notepad of Windows 11) by their AUMID
// (Application User Model ID), as .NET (Host.appIdOfProcess, Host.appIdOfFrame)

/// APPLICATION_USER_MODEL_ID_MAX_LENGTH (with its null)
const APP_ID_BUF_LEN: usize = 130 + 1;
type AppIdBuf = [u16; APP_ID_BUF_LEN];

/// The AUMID of a process (GetApplicationUserModelId): None if it is not of a packaged app or
/// cannot be read
fn process_app_id(pid: u32, buf: &mut AppIdBuf) -> Option<&[u16]> {
    let process = KernelHandle::open_process(pid)?;
    let mut len = buf.len() as u32;
    if unsafe { GetApplicationUserModelId(process.0, &mut len, buf.as_mut_ptr()) } != 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (n > 0).then_some(&buf[..n])
}

/// The frame of a UWP app: a top-level window of ApplicationFrameHost.exe, whose process is the
/// same for all the UWP apps (e.g. Calculator, Settings), the app in a child window (CoreWindow) of
/// its own
fn is_app_frame(hwnd: Handle) -> bool {
    const CLASS: &str = "ApplicationFrameWindow";
    let mut name = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    len > 0
        && name[..len as usize]
            .iter()
            .copied()
            .eq(CLASS.encode_utf16())
}

/// The AUMID set on a window (PKEY_AppUserModel_ID of SHGetPropertyStoreForWindow):
/// ApplicationFrameHost sets the one of its app on a frame. Any success is one: GetValue gives it
/// with S_FALSE on a thread without COM (the hook thread), as the Java version found. The store
/// released and the value cleared however GetValue ends.
fn window_property_app_id(hwnd: Handle, buf: &mut AppIdBuf) -> usize {
    let Ok(store) = (unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd)) }) else {
        return 0;
    };
    let Ok(value) = (unsafe { store.GetValue(&PKEY_AppUserModel_ID) }) else {
        return 0;
    };
    let fields = unsafe { &value.Anonymous.Anonymous };
    // The value read only as the type GetValue wrote: none (VT_EMPTY) if the property is not set
    if fields.vt != VT_LPWSTR {
        return 0;
    }
    let text = unsafe { fields.Anonymous.pwszVal };
    let mut len = 0usize;
    if !text.is_null() {
        while len < buf.len() && unsafe { *text.0.add(len) } != 0 {
            buf[len] = unsafe { *text.0.add(len) };
            len += 1;
        }
    }
    // Longer than an AUMID can be: none (it would match no app)
    if len == buf.len() { 0 } else { len }
}

/// The AUMID of the app in a frame (is_app_frame): set on the frame, else of the process of its
/// CoreWindow. None if it is not a frame, or its app is not found.
fn frame_app_id(hwnd: Handle, buf: &mut AppIdBuf) -> Option<&[u16]> {
    if !is_app_frame(hwnd) {
        return None;
    }
    let len = window_property_app_id(hwnd, buf);
    if len > 0 {
        return Some(&buf[..len]);
    }
    let core = unsafe { FindWindowExW(hwnd, null_mut(), w!("Windows.UI.Core.CoreWindow"), null()) };
    if core.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(core, &mut pid) };
    if pid == 0 {
        return None;
    }
    process_app_id(pid, buf)
}

/// The AUMID of a process (as the settings dialog adds an app): None if it is not of a packaged app
pub fn app_id_of_process(pid: u32) -> Option<String> {
    let mut buf = [0u16; APP_ID_BUF_LEN];
    process_app_id(pid, &mut buf).map(String::from_utf16_lossy)
}

/// The AUMID of the app in a frame of ApplicationFrameHost.exe: None if it is not a frame, or its
/// app is not found
pub fn app_id_of_frame(window: usize) -> Option<String> {
    let mut buf = [0u16; APP_ID_BUF_LEN];
    frame_app_id(window as Handle, &mut buf).map(String::from_utf16_lossy)
}

/// A frame of a UWP app (a top-level window of ApplicationFrameHost.exe)
pub fn is_app_frame_window(window: usize) -> bool {
    is_app_frame(window as Handle)
}

/// What the search of the program of a window in a list looks up (`find_program`): Windows, or a
/// fake in the tests (which counts the lookups)
pub(crate) trait ListedWindows {
    fn window_from_point(&self, point: Point) -> Handle;
    /// Its top-level window (GetAncestor GA_ROOT): null if none
    fn root_window(&self, hwnd: Handle) -> Handle;
    fn process_id(&self, hwnd: Handle) -> u32;
    /// The path of a process in the list
    fn find_path<'a, T>(&self, pid: u32, programs: &'a ProgramMap<T>) -> Option<&'a T>;
    /// The app of a process in the list (a packaged program, or the CoreWindow of a UWP app)
    fn find_app<'a, T>(&self, pid: u32, programs: &'a ProgramMap<T>) -> Option<&'a T>;
    /// The app of a frame of a UWP app (of ApplicationFrameHost.exe) in the list
    fn find_frame<'a, T>(&self, hwnd: Handle, programs: &'a ProgramMap<T>) -> Option<&'a T>;
}

struct Win32Windows;

impl ListedWindows for Win32Windows {
    fn window_from_point(&self, point: Point) -> Handle {
        unsafe { WindowFromPoint(POINT { x: point.x, y: point.y }) }
    }

    fn root_window(&self, hwnd: Handle) -> Handle {
        unsafe { GetAncestor(hwnd, GA_ROOT) }
    }

    fn process_id(&self, hwnd: Handle) -> u32 {
        window_process_id(hwnd as usize)
    }

    fn find_path<'a, T>(&self, pid: u32, programs: &'a ProgramMap<T>) -> Option<&'a T> {
        with_process_path(pid, |path| programs.get_utf16(path)).flatten()
    }

    fn find_app<'a, T>(&self, pid: u32, programs: &'a ProgramMap<T>) -> Option<&'a T> {
        let mut buf = [0u16; APP_ID_BUF_LEN];
        process_app_id(pid, &mut buf).and_then(|id| programs.get_app_utf16(id))
    }

    fn find_frame<'a, T>(&self, hwnd: Handle, programs: &'a ProgramMap<T>) -> Option<&'a T> {
        let mut buf = [0u16; APP_ID_BUF_LEN];
        frame_app_id(hwnd, &mut buf).and_then(|id| programs.get_app_utf16(id))
    }
}

/// The program of a process in a list: by its path, else by its app, each looked up only if one of
/// its kind is in the list
fn find_process<'a, T>(
    windows: &impl ListedWindows,
    pid: u32,
    programs: &'a ProgramMap<T>,
) -> Option<&'a T> {
    let by_path = || programs.has_paths().then(|| windows.find_path(pid, programs)).flatten();
    let by_app = || programs.has_apps().then(|| windows.find_app(pid, programs)).flatten();
    by_path().or_else(by_app)
}

/// Whether the window at `point` (physical coordinates, as WindowFromPoint takes them) is of a
/// program in a list (e.g. the excluded programs), found only if the list has any (`find_program`)
pub(crate) fn is_window_excluded_at(
    windows: &impl ListedWindows,
    point: Point,
    matcher: &ProgramMatcher,
) -> bool {
    !matcher.is_empty() && find_program(windows, windows.window_from_point(point), matcher).is_some()
}

/// The program in a list of a window found at a point (WindowFromPoint: null if none), the one the
/// input goes to: the first found, of that window, then of its top-level window if it is another: a
/// child window can be of another process, e.g. the content of WebView2 (msedgewebview2.exe) in the
/// window of an app. A UWP app: the window found is often of ApplicationFrameHost.exe (its frame,
/// the top-level window, e.g. its title bar), not of the app: the app of the frame is looked up
/// then. It runs in the hook (e.g. at a down of a trigger only): with an empty list (e.g. no
/// program excluded, the default), nothing is looked up; with no app in it, only the paths.
pub(crate) fn find_program<'a, T>(
    windows: &impl ListedWindows,
    hwnd: Handle,
    programs: &'a ProgramMap<T>,
) -> Option<&'a T> {
    if programs.is_empty() || hwnd.is_null() {
        return None;
    }
    let of_process = |pid: u32| (pid != 0).then(|| find_process(windows, pid, programs)).flatten();
    let pid = windows.process_id(hwnd);
    if let Some(found) = of_process(pid) {
        return Some(found);
    }
    let root = windows.root_window(hwnd);
    let root = if root.is_null() { hwnd } else { root };
    let root_pid = if root == hwnd {
        pid
    } else {
        windows.process_id(root)
    };
    let of_root = if root_pid == pid { None } else { of_process(root_pid) };
    of_root.or_else(|| programs.has_apps().then(|| windows.find_frame(root, programs)).flatten())
}

pub(crate) fn is_point_excluded(point: Point, matcher: &ProgramMatcher) -> bool {
    is_window_excluded_at(&Win32Windows, point, matcher)
}

/// The window at `point` (0 if none), found once for a scroll that starts there: found again, it
/// could be another meanwhile (e.g. a popup)
pub(crate) fn window_at(point: Point) -> usize {
    Win32Windows.window_from_point(point) as usize
}

/// The value of the program of a window (`window_at`) in a list
pub(crate) fn program_of_window<T>(window: usize, programs: &ProgramMap<T>) -> Option<&T> {
    find_program(&Win32Windows, window as Handle, programs)
}

fn mouse_input(point: Point, flags: u32, data: i32, extra_info: usize) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: point.x,
                dy: point.y,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: extra_info,
            },
        },
    }
}

fn send_input(inputs: &[INPUT]) -> bool {
    let count = inputs.len() as u32;
    unsafe { SendInput(count, inputs.as_ptr(), size_of::<INPUT>() as i32) == count }
}

pub(crate) struct Win32SendSink;

impl SendSink for Win32SendSink {
    fn send(&mut self, packet: SendPacket) -> bool {
        let input = match packet {
            SendPacket::Wheel { axis, delta } => {
                let flag = match axis {
                    ScrollAxis::Vertical => MOUSEEVENTF_WHEEL,
                    ScrollAxis::Horizontal => MOUSEEVENTF_HWHEEL,
                };
                mouse_input(Point::default(), flag, delta, 0)
            }
            SendPacket::ButtonDown {
                button,
                point,
                extra_info,
            } => {
                let (flags, data) = match button {
                    MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, 0),
                    MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, 0),
                    MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, 0),
                    MouseButton::X1 => (MOUSEEVENTF_XDOWN, XBUTTON1 as i32),
                    MouseButton::X2 => (MOUSEEVENTF_XDOWN, XBUTTON2 as i32),
                };
                mouse_input(point, flags, data, extra_info)
            }
            SendPacket::ButtonUp {
                button,
                point,
                extra_info,
            } => {
                let (flags, data) = match button {
                    MouseButton::Left => (MOUSEEVENTF_LEFTUP, 0),
                    MouseButton::Right => (MOUSEEVENTF_RIGHTUP, 0),
                    MouseButton::Middle => (MOUSEEVENTF_MIDDLEUP, 0),
                    MouseButton::X1 => (MOUSEEVENTF_XUP, XBUTTON1 as i32),
                    MouseButton::X2 => (MOUSEEVENTF_XUP, XBUTTON2 as i32),
                };
                mouse_input(point, flags, data, extra_info)
            }
        };
        send_input(&[input])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_lock_path() -> io::Result<(tempfile::TempDir, PathBuf)> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(LOCK_FILE_NAME);
        Ok((dir, path))
    }

    #[test]
    fn instance_lock_excludes_second_owner_until_dropped() -> io::Result<()> {
        let (dir, path) = temp_lock_path()?;
        let guard = InstanceLock::acquire_at(&path, Duration::ZERO)?;
        let err = InstanceLock::acquire_at(&path, Duration::ZERO)
            .err()
            .expect("second lock should fail");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        drop(guard);

        let reacquired = InstanceLock::acquire_at(&path, Duration::ZERO)?;
        drop(reacquired);
        dir.close()?;
        Ok(())
    }

    #[test]
    fn instance_lock_waits_for_release_within_timeout() -> io::Result<()> {
        let (dir, path) = temp_lock_path()?;
        let guard = InstanceLock::acquire_at(&path, Duration::ZERO)?;
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(120));
            drop(guard);
        });

        // Got as soon as it is released: the limit is long, for a busy machine
        let reacquired = InstanceLock::acquire_at(&path, Duration::from_secs(60))?;
        drop(reacquired);
        releaser.join().unwrap();
        dir.close()?;
        Ok(())
    }

    #[test]
    fn process_exclusion_lookup_matches_current_exe_and_skips_empty() -> io::Result<()> {
        let exe = env::current_exe()?;
        let exe_str = exe.to_str().expect("current_exe should be valid UTF-8");
        let list = crate::program_list::ProgramList::from_lines([exe_str]);
        let matcher = list.to_matcher();

        assert!(Win32Windows.find_path(std::process::id(), &matcher).is_some());
        assert!(Win32Windows.find_path(
            std::process::id(),
            &crate::program_list::ProgramList::from_lines(["C:\\NonExistent\\missing.exe"])
                .to_matcher()
        ).is_none());
        assert!(!is_point_excluded(
            Point { x: 0, y: 0 },
            &ProgramMatcher::default()
        ));
        Ok(())
    }

    #[test]
    fn elevation_uipi_and_top_level_input_window_work() -> io::Result<()> {
        let _ = is_process_elevated();
        assert!(allow_taskbar_created_message());
        assert!(allow_setting_change_message());
        let first = InputWindow::new()?;
        let second = InputWindow::new()?;
        drop(first);
        drop(second);
        Ok(())
    }

    // The excluded programs by their AUMID (is_window_excluded_at), as the .NET version's
    // ExclusionTests: a UWP app, whose top-level window is a frame of ApplicationFrameHost.exe with
    // its CoreWindow in it (of the app's process), and a packaged program, whose path changes at its
    // updates. A window's process is its handle.
    mod app_exclusion {
        use std::cell::Cell;
        use std::collections::HashMap;

        use super::super::*;
        use crate::program_list::{ProgramList, entry_of_app};

        const UWP_APP: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
        const PACKAGED_APP: &str = "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App";
        const EXCLUDED_PROGRAM: &str = "C:\\Games\\game.exe";
        const FRAME_HOST: &str = "C:\\Windows\\System32\\ApplicationFrameHost.exe";

        const OTHER_WINDOW: usize = 1;
        const EXCLUDED_WINDOW: usize = 2;
        const APP_FRAME: usize = 3;
        const PACKAGED_WINDOW: usize = 4;
        const APP_CORE: usize = 5;

        #[derive(Default)]
        struct FakeWindows {
            points: HashMap<(i32, i32), usize>,
            app_lookups: Cell<u32>,
            path_lookups: Cell<u32>,
        }

        impl FakeWindows {
            fn at(mut self, x: i32, y: i32, hwnd: usize) -> Self {
                self.points.insert((x, y), hwnd);
                self
            }
        }

        impl ListedWindows for FakeWindows {
            fn window_from_point(&self, point: Point) -> Handle {
                *self
                    .points
                    .get(&(point.x, point.y))
                    .unwrap_or(&OTHER_WINDOW) as Handle
            }

            fn root_window(&self, hwnd: Handle) -> Handle {
                if hwnd as usize == APP_CORE {
                    APP_FRAME as Handle
                } else {
                    hwnd
                }
            }

            fn process_id(&self, hwnd: Handle) -> u32 {
                hwnd as u32
            }

            fn find_path<'a, T>(&self, pid: u32, programs: &'a ProgramMap<T>) -> Option<&'a T> {
                self.path_lookups.set(self.path_lookups.get() + 1);
                let path = match pid as usize {
                    EXCLUDED_WINDOW => EXCLUDED_PROGRAM,
                    APP_FRAME => FRAME_HOST,
                    PACKAGED_WINDOW => {
                        "C:\\Program Files\\WindowsApps\\Microsoft.WindowsNotepad_11.2609.11.0_x64__8wekyb3d8bbwe\\Notepad\\Notepad.exe"
                    }
                    APP_CORE => {
                        "C:\\Program Files\\WindowsApps\\Microsoft.WindowsCalculator_11.2607.0.0_x64__8wekyb3d8bbwe\\CalculatorApp.exe"
                    }
                    _ => "C:\\Apps\\app.exe",
                };
                programs.get_path(path)
            }

            fn find_app<'a, T>(&self, pid: u32, programs: &'a ProgramMap<T>) -> Option<&'a T> {
                self.app_lookups.set(self.app_lookups.get() + 1);
                match pid as usize {
                    APP_CORE => programs.get_app(UWP_APP),
                    PACKAGED_WINDOW => programs.get_app(PACKAGED_APP),
                    _ => None,
                }
            }

            fn find_frame<'a, T>(&self, hwnd: Handle, programs: &'a ProgramMap<T>) -> Option<&'a T> {
                self.app_lookups.set(self.app_lookups.get() + 1);
                (hwnd as usize == APP_FRAME).then(|| programs.get_app(UWP_APP)).flatten()
            }
        }

        fn matcher(entries: &[&str]) -> ProgramMatcher {
            ProgramList::from_lines(entries).to_matcher()
        }

        fn excluded_at(windows: &FakeWindows, x: i32, y: i32, matcher: &ProgramMatcher) -> bool {
            is_window_excluded_at(windows, Point { x, y }, matcher)
        }

        #[test]
        fn a_uwp_app_is_excluded_by_its_aumid_on_its_frame_and_in_its_core_window() {
            let windows = FakeWindows::default()
                .at(100, 100, APP_FRAME)
                .at(200, 200, APP_CORE)
                .at(400, 400, EXCLUDED_WINDOW);
            // The path of ApplicationFrameHost.exe is not that of the app
            let paths = matcher(&[EXCLUDED_PROGRAM]);
            assert!(!excluded_at(&windows, 100, 100, &paths));
            assert!(!excluded_at(&windows, 200, 200, &paths));
            assert!(excluded_at(&windows, 400, 400, &paths));

            let both = matcher(&[EXCLUDED_PROGRAM, &entry_of_app(UWP_APP)]);
            assert!(excluded_at(&windows, 100, 100, &both));
            assert!(excluded_at(&windows, 200, 200, &both));
            assert!(excluded_at(&windows, 400, 400, &both));
            assert!(!excluded_at(&windows, 300, 300, &both));
        }

        #[test]
        fn a_packaged_program_is_excluded_by_its_aumid_not_by_another_apps() {
            let windows = FakeWindows::default().at(100, 100, PACKAGED_WINDOW);
            assert!(!excluded_at(
                &windows,
                100,
                100,
                &matcher(&[&entry_of_app(UWP_APP)])
            ));
            assert!(excluded_at(
                &windows,
                100,
                100,
                &matcher(&[&entry_of_app(PACKAGED_APP)])
            ));
        }

        #[test]
        fn with_no_app_excluded_no_aumid_is_looked_up() {
            let windows =
                FakeWindows::default()
                    .at(100, 100, APP_FRAME)
                    .at(200, 200, PACKAGED_WINDOW);
            let paths = matcher(&[EXCLUDED_PROGRAM]);
            assert!(!excluded_at(&windows, 100, 100, &paths));
            assert!(!excluded_at(&windows, 200, 200, &paths));
            assert_eq!(windows.app_lookups.get(), 0);
            assert!(windows.path_lookups.get() > 0);
        }

        #[test]
        fn with_only_apps_excluded_no_path_is_looked_up() {
            let windows = FakeWindows::default().at(100, 100, APP_CORE);
            let apps = matcher(&[&entry_of_app(UWP_APP)]);
            assert!(excluded_at(&windows, 100, 100, &apps));
            assert!(!excluded_at(&windows, 300, 300, &apps));
            assert_eq!(windows.path_lookups.get(), 0);
        }

        #[test]
        fn with_nothing_excluded_nothing_is_looked_up() {
            let windows = FakeWindows::default().at(100, 100, APP_CORE);
            assert!(!excluded_at(
                &windows,
                100,
                100,
                &ProgramMatcher::default()
            ));
            assert_eq!(windows.path_lookups.get() + windows.app_lookups.get(), 0);
        }

        #[test]
        fn the_program_of_the_window_itself_is_found_first() {
            let windows = FakeWindows::default();
            let found = |hwnd: usize, entries: &[&str]| {
                let mut list = ProgramList::from_lines(entries);
                // Each told by its speed: its place in the list
                for (i, entry) in entries.iter().enumerate() {
                    list.update(entry, |o| o.vertical_scroll_speed = Some(i as i32));
                }
                find_program(&windows, hwnd as Handle, &list.to_settings())
                    .and_then(|o| o.vertical_scroll_speed)
            };
            let uwp = entry_of_app(UWP_APP);
            let calculator = "C:\\Program Files\\WindowsApps\\Microsoft.WindowsCalculator_11.2607.0.0_x64__8wekyb3d8bbwe\\CalculatorApp.exe";
            // The window's process: its path, then its app; then that of its top-level window
            assert_eq!(found(APP_CORE, &[FRAME_HOST, &uwp, calculator]), Some(2));
            assert_eq!(found(APP_CORE, &[FRAME_HOST, &uwp]), Some(1));
            assert_eq!(found(APP_CORE, &[FRAME_HOST]), Some(0));
            // The frame: its process, then its app
            assert_eq!(found(APP_FRAME, &[&uwp, FRAME_HOST]), Some(1));
            assert_eq!(found(APP_FRAME, &[EXCLUDED_PROGRAM, &uwp]), Some(1));
            assert_eq!(found(OTHER_WINDOW, &[&uwp, FRAME_HOST]), None);
            assert_eq!(found(0, &["C:\\Apps\\app.exe"]), None);
        }

        #[test]
        fn this_process_has_no_aumid_and_its_window_is_no_frame() -> io::Result<()> {
            // The tests run unpackaged
            let mut buf = [0u16; APP_ID_BUF_LEN];
            assert!(process_app_id(std::process::id(), &mut buf).is_none());
            let window = InputWindow::new()?;
            assert!(frame_app_id(window.0, &mut buf).is_none());
            Ok(())
        }
    }
}
