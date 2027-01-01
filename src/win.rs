//! The few Win32 helpers of the GUI: handles, wide strings, timers, and icons (an HICON, made into
//! the pixels GPUI draws)

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::{Arc, OnceLock};

use gpui_kit::RenderImage;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW,
    BITMAP, ReleaseDC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, KillTimer, SetTimer};

pub(crate) type Handle = *mut c_void;

pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn set_timer(hwnd: Handle, id: usize, ms: u32) {
    unsafe { SetTimer(hwnd, id, ms, None) };
}

pub(crate) fn kill_timer(hwnd: Handle, id: usize) {
    unsafe { KillTimer(hwnd, id) };
}

/// The menus of Windows (that of the tray) dark or light as its apps are, as they are now: at
/// startup, and when the mode changes. Also the file dialog. There is no documented way: functions
/// of uxtheme.dll without a name, of Windows 10 1809 or later (before, the menus stay light).
pub(crate) fn sync_menu_theme() {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

    const WINDOWS_10_1809: u32 = 17763;
    const SET_PREFERRED_APP_MODE: usize = 135;
    const FLUSH_MENU_THEMES: usize = 136;
    // As the apps are. (Before 1903, the function takes whether dark is allowed: the same value)
    const ALLOW_DARK: i32 = 1;

    type SetMode = unsafe extern "system" fn(i32) -> i32;
    type Flush = unsafe extern "system" fn();
    static FUNCTIONS: OnceLock<Option<(SetMode, Flush)>> = OnceLock::new();

    let functions = FUNCTIONS.get_or_init(|| unsafe {
        let mut version: OSVERSIONINFOW = std::mem::zeroed();
        version.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        if RtlGetVersion(&mut version) != 0 || version.dwBuildNumber < WINDOWS_10_1809 {
            return None;
        }
        // Never freed: the functions are kept
        let uxtheme = LoadLibraryExW(to_wide("uxtheme.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if uxtheme.is_null() {
            return None;
        }
        // A number (an ordinal) in place of the name
        let function = |ordinal: usize| GetProcAddress(uxtheme, ordinal as *const u8);
        let (set_mode, flush) = (function(SET_PREFERRED_APP_MODE)?, function(FLUSH_MENU_THEMES)?);
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SetMode>(set_mode),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Flush>(flush),
        ))
    });
    if let Some((set_mode, flush)) = functions {
        unsafe {
            set_mode(ALLOW_DARK);
            flush();
        }
    }
}

pub(crate) struct IconHandle(Handle);

// An icon is of the process, not of a thread: one made on a thread of its own (e.g. the icons of
// the open windows, looked up apart from the UI) is used and destroyed on another
unsafe impl Send for IconHandle {}

impl IconHandle {
    /// An icon made elsewhere (e.g. by SHGetFileInfo), destroyed with the handle: None if null
    pub fn from_raw(icon: Handle) -> Option<Self> {
        (!icon.is_null()).then_some(Self(icon))
    }

    pub fn raw(&self) -> Handle {
        self.0
    }

    /// Its pixels, top-down BGRA (as GPUI draws them), with its width and height
    pub fn to_bgra(&self) -> Option<(Vec<u8>, u32, u32)> {
        unsafe {
            let mut info: ICONINFO = std::mem::zeroed();
            if GetIconInfo(self.0, &mut info) == 0 {
                return None;
            }
            let result = icon_bgra(info.hbmColor, info.hbmMask);
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
            result
        }
    }

    /// The image of the icon, for GPUI's img()
    pub fn to_image(&self) -> Option<Arc<RenderImage>> {
        let (bgra, width, height) = self.to_bgra()?;
        let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
    }
}

impl Drop for IconHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { DestroyIcon(self.0) };
            self.0 = null_mut();
        }
    }
}

/// The pixels of an icon, top-down BGRA. One without alpha (all 0, an old icon of 24 bits or
/// less) is transparent where its mask is set, else opaque. A monochrome icon (no color bitmap)
/// has none.
unsafe fn icon_bgra(color: Handle, mask: Handle) -> Option<(Vec<u8>, u32, u32)> {
    let (mut pixels, width, height) = unsafe { bitmap_bgra(color) }?;
    if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        // The mask: white (1) where transparent, as large as the color bitmap
        let mask = unsafe { bitmap_bgra(mask) }.filter(|(_, w, h)| (*w, *h) == (width, height));
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let transparent = mask.as_ref().is_some_and(|(mask, _, _)| mask[i * 4] != 0);
            // Transparent black: the color left there would show at the edges when drawn
            if transparent {
                *p = [0; 4];
            } else {
                p[3] = 255;
            }
        }
    }
    Some((pixels, width, height))
}

/// The pixels of a bitmap, top-down BGRA (32 bits, as GetDIBits gives them)
unsafe fn bitmap_bgra(bitmap: Handle) -> Option<(Vec<u8>, u32, u32)> {
    if bitmap.is_null() {
        return None;
    }
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    if unsafe { GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut bm).cast()) } == 0 {
        return None;
    }
    let (width, height) = (bm.bmWidth, bm.bmHeight);
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        // Negative: top-down
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { std::mem::zeroed() }
    };
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let dc = unsafe { GetDC(null_mut()) };
    if dc.is_null() {
        return None;
    }
    let lines = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    unsafe { ReleaseDC(null_mut(), dc) };
    if lines == 0 {
        return None;
    }
    Some((pixels, width as u32, height as u32))
}

/// The programs chosen in the file dialog of Windows: only the programs (*.exe) are listed, as in
/// the .NET version. A file that is not one (e.g. its name typed in the box) is returned apart
/// (the second list), to be told and not added. None if canceled. Run on a thread of its own (the
/// dialog runs its own message loop), without an owner: a window of the UI thread would be tied
/// to this thread (and disabled) until the dialog is closed, even when W10Wheel ends. Not modal,
/// as the other dialogs.
pub(crate) fn pick_programs(title: &str, exe_filter_label: &str) -> Option<(Vec<String>, Vec<String>)> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NODEREFERENCELINKS,
        FOS_PATHMUSTEXIST, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::HSTRING;

    let _com = w10wheel::ComApartment::init();
    let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let label = HSTRING::from(exe_filter_label);
    let filter = [COMDLG_FILTERSPEC {
        pszName: windows::core::PCWSTR(label.as_ptr()),
        pszSpec: windows::core::w!("*.exe"),
    }];
    let paths = unsafe {
        dialog.SetFileTypes(&filter).ok()?;
        dialog.SetTitle(&HSTRING::from(title)).ok()?;
        let options = dialog.GetOptions().ok()?
            | FOS_ALLOWMULTISELECT
            | FOS_FILEMUSTEXIST
            | FOS_PATHMUSTEXIST
            | FOS_NODEREFERENCELINKS
            | FOS_FORCEFILESYSTEM;
        dialog.SetOptions(options).ok()?;
        dialog.Show(None).ok()?;
        let items = dialog.GetResults().ok()?;
        (0..items.GetCount().ok()?)
            .filter_map(|i| {
                let name = items.GetItemAt(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                let path = String::from_utf16_lossy(name.as_wide());
                CoTaskMemFree(Some(name.0.cast_const().cast()));
                Some(std::path::PathBuf::from(path))
            })
            .collect::<Vec<_>>()
    };
    Some(filter_exe_selection(&paths))
}

/// The target of a shortcut (.lnk, followed a few times), else the file: a program (.exe) that is
/// there, or None
fn resolve_exe_target(path: &std::path::Path) -> Option<String> {
    let mut current = path.to_path_buf();
    for _ in 0..8 {
        let is_lnk = current
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        if !is_lnk {
            break;
        }
        current = std::path::PathBuf::from(w10wheel::autostart::shortcut_target(&current)?.0);
    }
    let is_exe = current
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    (is_exe && current.is_file()).then(|| current.to_string_lossy().into_owned())
}

/// Whether a mouse button is held in a window of this thread (e.g. the drag of a slider): the window
/// has captured the mouse. The menu of the tray captures it too, for a window that is hidden.
pub(crate) fn is_mouse_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    unsafe { IsWindowVisible(GetCapture()) != 0 }
}

/// The id of the thread that calls it (e.g. to close the dialogs it shows later)
pub(crate) fn current_thread_id() -> u32 {
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// Closes the visible windows of a thread (as their close box: a dialog is canceled). The hidden
/// ones (e.g. of COM) are left.
pub(crate) fn close_thread_windows(thread_id: u32) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, IsWindowVisible, PostMessageW, WM_CLOSE};
    unsafe extern "system" fn close(hwnd: HWND, _: LPARAM) -> i32 {
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        1
    }
    unsafe { EnumThreadWindows(thread_id, Some(close), 0) };
}

/// The programs (each once) and the files that are not
pub(crate) fn filter_exe_selection(paths: &[std::path::PathBuf]) -> (Vec<String>, Vec<String>) {
    let _com = w10wheel::ComApartment::init();
    let mut valid: Vec<String> = Vec::new();
    let mut rejected = Vec::new();
    for path in paths {
        match resolve_exe_target(path) {
            Some(exe) => {
                if !valid.iter().any(|existing| existing.eq_ignore_ascii_case(&exe)) {
                    valid.push(exe);
                }
            }
            None => rejected.push(path.to_string_lossy().into_owned()),
        }
    }
    (valid, rejected)
}

#[cfg(test)]
mod tests {
    use super::filter_exe_selection;

    #[test]
    fn filter_exe_selection_keeps_existing_exe_and_rejects_non_exe() -> std::io::Result<()> {
        let exe = std::env::current_exe()?;
        let tmp = tempfile::Builder::new().suffix(".txt").tempfile()?;
        let tmp_txt = tmp.path().to_path_buf();
        std::fs::write(&tmp_txt, "not an exe")?;

        let (valid, rejected) = filter_exe_selection(&[exe.clone(), tmp_txt.clone()]);

        assert_eq!(valid, vec![exe.to_string_lossy().into_owned()]);
        assert_eq!(rejected, vec![tmp_txt.to_string_lossy().into_owned()]);
        Ok(())
    }
}
