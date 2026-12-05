use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use crate::ui_win32::{FarProc, user32_proc};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::LoadIconWithScaleDown;
use windows_sys::Win32::UI::Shell::{
    SHDefExtractIconW, SHGetStockIconInfo, SHGSI_ICONLOCATION, SHSTOCKICONINFO, SIID_ERROR,
    SIID_INFO, SIID_SHIELD, SIID_WARNING,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetSystemMetrics, SM_CXICON, SM_CXSMICON,
};

type Handle = *mut c_void;
type GetSystemMetricsForDpiFn = unsafe extern "system" fn(i32, u32) -> i32;

// The icons of the exe (assets/W10Wheel.rc)
const APP_ICON_ID: u16 = 1;
const TRAY_RUN_ICON_ID: u16 = 2;
const TRAY_STOP_ICON_ID: u16 = 3;

pub(crate) struct IconHandle(Handle);

// An icon is of the process, not of a thread: one made on a thread of its own (e.g. the icons of
// the open windows, looked up apart from the UI) is drawn and destroyed on the UI thread
unsafe impl Send for IconHandle {}

impl IconHandle {
    /// An icon made elsewhere (e.g. by SHGetFileInfo), destroyed with the handle: None if null
    pub fn from_raw(icon: Handle) -> Option<Self> {
        (!icon.is_null()).then_some(Self(icon))
    }

    pub fn raw(&self) -> Handle {
        self.0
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

pub(crate) fn system_icon_size(dpi: u32, small: bool) -> i32 {
    static METRICS_FOR_DPI: OnceLock<Option<GetSystemMetricsForDpiFn>> = OnceLock::new();
    let f = *METRICS_FOR_DPI.get_or_init(|| {
        user32_proc(c"GetSystemMetricsForDpi")
            .map(|proc| unsafe { std::mem::transmute::<FarProc, GetSystemMetricsForDpiFn>(proc) })
    });
    let index = if small { SM_CXSMICON } else { SM_CXICON };
    if let Some(get_for_dpi) = f {
        let size = unsafe { get_for_dpi(index, dpi) };
        if size > 0 {
            return size;
        }
    }
    let base = unsafe { GetSystemMetrics(index) }.max(16);
    ((base as i64 * dpi as i64 + 48) / 96).max(16) as i32
}

pub(crate) fn create_app_icon(size: i32) -> Option<IconHandle> {
    load_icon(APP_ICON_ID, size)
}

pub(crate) fn create_tray_icon(size: i32, paused: bool) -> Option<IconHandle> {
    load_icon(if paused { TRAY_STOP_ICON_ID } else { TRAY_RUN_ICON_ID }, size)
}

/// An icon of the exe at `size` pixels: its image of that size, else one larger scaled down (not
/// a smaller one scaled up, unless it has none larger)
fn load_icon(id: u16, size: i32) -> Option<IconHandle> {
    let size = size.clamp(16, 256);
    let mut icon: Handle = null_mut();
    let hr = unsafe {
        LoadIconWithScaleDown(GetModuleHandleW(null()), id as usize as *const u16, size, size, &mut icon)
    };
    (hr == 0 && !icon.is_null()).then_some(IconHandle(icon))
}

/// The stock icons of the shell (as `SystemIcons.GetStockIcon` of the .NET version): drawn in the
/// style of the running Windows (the flat ones of Windows 11), unlike `LoadIcon(IDI_*)`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(i32)]
pub(crate) enum StockIcon {
    Shield = SIID_SHIELD,
    Warning = SIID_WARNING,
    Info = SIID_INFO,
    Error = SIID_ERROR,
}

/// A stock icon made at `size` pixels (not scaled from another size)
pub(crate) fn create_stock_icon(icon: StockIcon, size: i32) -> Option<IconHandle> {
    let size = size.clamp(8, 256);
    let mut info = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    if unsafe { SHGetStockIconInfo(icon as i32, SHGSI_ICONLOCATION, &mut info) } != 0 {
        return None;
    }
    let mut large: Handle = null_mut();
    let hr = unsafe {
        SHDefExtractIconW(
            info.szPath.as_ptr(),
            info.iIcon,
            0,
            &mut large,
            null_mut(),
            size as u32 & 0xFFFF,
        )
    };
    (hr == 0 && !large.is_null()).then_some(IconHandle(large))
}

type StockIconCache = std::collections::HashMap<(StockIcon, i32), IconHandle>;

thread_local! {
    static STOCK_ICONS: std::cell::RefCell<StockIconCache> = std::cell::RefCell::new(StockIconCache::new());
}

/// A stock icon at `size` pixels, made once per size and kept for the thread (the UI thread draws
/// the same few icons: notes, shield buttons). Null if it could not be made.
pub(crate) fn cached_stock_icon(icon: StockIcon, size: i32) -> Handle {
    STOCK_ICONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(h) = cache.get(&(icon, size)) {
            return h.raw();
        }
        match create_stock_icon(icon, size) {
            Some(h) => {
                let raw = h.raw();
                cache.insert((icon, size), h);
                raw
            }
            None => null_mut(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_icons_across_dpi_sizes() {
        for size in [16, 20, 24, 28, 32, 40, 48, 64] {
            let app = create_app_icon(size).expect("app icon");
            assert!(!app.raw().is_null());
            let run = create_tray_icon(size, false).expect("run icon");
            assert!(!run.raw().is_null());
            let stop = create_tray_icon(size, true).expect("stop icon");
            assert!(!stop.raw().is_null());
        }
        assert!(system_icon_size(96, true) >= 16);
        assert!(system_icon_size(144, false) >= 32);
    }

    #[test]
    fn makes_stock_icons_at_dpi_sizes() {
        for icon in [StockIcon::Shield, StockIcon::Warning, StockIcon::Info, StockIcon::Error] {
            for size in [16, 20, 28, 32, 56] {
                let made = create_stock_icon(icon, size).expect("stock icon");
                assert!(!made.raw().is_null());
            }
            // Made once per size
            let a = cached_stock_icon(icon, 24);
            assert!(!a.is_null());
            assert_eq!(a, cached_stock_icon(icon, 24));
        }
    }
}
