//! The excluded programs as the settings dialog shows and adds them, as the .NET version (Apps):
//! the full path of a program (.exe), or an app (UWP, or a packaged program such as the Notepad of
//! Windows 11) by its AUMID, written "aumid:<AUMID>" (`w10wheel::exclusions::entry_of_app`).
//!
//! The shell is used (the names and the icons of the apps): call these on a thread with COM (STA,
//! `ComApartment`), not on the UI thread (a lookup can wait, e.g. for a network share).

use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use w10wheel::exclusions::{app_id_of_entry, entry_of_app};
use w10wheel::{
    app_id_of_frame, app_id_of_process, is_app_frame_window, process_path, window_process_id,
};

use crate::icons::IconHandle;

type Handle = *mut c_void;

const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const SHGFI_ICON: u32 = 0x100;
const SHGFI_DISPLAYNAME: u32 = 0x200;
const SHGFI_SMALLICON: u32 = 0x1;
const SHGFI_PIDL: u32 = 0x8;
const GWL_EXSTYLE: i32 = -20;
const GW_OWNER: u32 = 4;
const WS_EX_TOOLWINDOW: isize = 0x80;
const WS_EX_APPWINDOW: isize = 0x40000;
const DWMWA_CLOAKED: u32 = 14;

#[repr(C)]
struct ShFileInfoW {
    icon: Handle,
    icon_index: i32,
    attributes: u32,
    display_name: [u16; 260],
    type_name: [u16; 80],
}

impl ShFileInfoW {
    fn new() -> Self {
        Self {
            icon: null_mut(),
            icon_index: 0,
            attributes: 0,
            display_name: [0; 260],
            type_name: [0; 80],
        }
    }
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHParseDisplayName(
        name: *const u16,
        bind_ctx: Handle,
        pidl: *mut Handle,
        sfgao_in: u32,
        sfgao_out: *mut u32,
    ) -> i32;
    fn SHGetFileInfoW(
        path: *const u16,
        file_attributes: u32,
        info: *mut ShFileInfoW,
        info_size: u32,
        flags: u32,
    ) -> usize;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(pv: Handle);
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetPackagesByPackageFamily(
        family: *const u16,
        count: *mut u32,
        full_names: *mut *mut u16,
        buffer_length: *mut u32,
        buffer: *mut u16,
    ) -> i32;
    fn GetPackagePathByFullName(full_name: *const u16, length: *mut u32, path: *mut u16) -> i32;
    fn GetCurrentProcessId() -> u32;
}

type EnumWindowsProc = unsafe extern "system" fn(hwnd: Handle, lparam: isize) -> i32;

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(proc: EnumWindowsProc, lparam: isize) -> i32;
    fn IsWindowVisible(hwnd: Handle) -> i32;
    fn GetWindowTextLengthW(hwnd: Handle) -> i32;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, max_count: i32) -> i32;
    fn GetWindow(hwnd: Handle, cmd: u32) -> Handle;
    fn GetShellWindow() -> Handle;
    fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(hwnd: Handle, attribute: u32, value: *mut c_void, size: u32) -> i32;
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide_z(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// The shell item of an app (shell:AppsFolder\<AUMID>, as the Start menu lists them), given to `f`:
/// None if it is not installed (for this user), or hidden from the Start menu
fn with_app_item<R>(app_id: &str, f: impl FnOnce(Handle) -> Option<R>) -> Option<R> {
    let name = wide_z(&format!("shell:AppsFolder\\{app_id}"));
    let mut pidl: Handle = null_mut();
    if unsafe { SHParseDisplayName(name.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) } < 0
        || pidl.is_null()
    {
        return None;
    }
    let result = f(pidl);
    unsafe { CoTaskMemFree(pidl) };
    result
}

/// SHGetFileInfo of a PIDL or a path
fn file_info(target: *const u16, flags: u32) -> Option<ShFileInfoW> {
    let mut info = ShFileInfoW::new();
    let ok = unsafe { SHGetFileInfoW(target, 0, &mut info, size_of::<ShFileInfoW>() as u32, flags) };
    (ok != 0).then_some(info)
}

/// The name of an installed app (e.g. Calculator, in the language of Windows): None if it is not
/// installed (e.g. uninstalled)
pub(crate) fn app_name(app_id: &str) -> Option<String> {
    with_app_item(app_id, |pidl| {
        let info = file_info(pidl as *const u16, SHGFI_PIDL | SHGFI_DISPLAYNAME)?;
        let name = from_wide_z(&info.display_name);
        (!name.is_empty()).then_some(name)
    })
}

/// The small icon of an entry (of the shell, at the size of the main display): None if it is not
/// found
pub(crate) fn entry_icon(entry: &str) -> Option<IconHandle> {
    let info = match app_id_of_entry(entry) {
        Some(id) => with_app_item(id, |pidl| {
            file_info(pidl as *const u16, SHGFI_PIDL | SHGFI_ICON | SHGFI_SMALLICON)
        })?,
        None => file_info(wide_z(entry).as_ptr(), SHGFI_ICON | SHGFI_SMALLICON)?,
    };
    IconHandle::from_raw(info.icon)
}

/// The full names of the packages of a family installed (for this user). An error, or a size of 0,
/// stops the lookup, as .NET (1ecdc18).
fn packages_of_family(family: &str) -> Vec<String> {
    let family = wide_z(family);
    let mut count = 0u32;
    let mut length = 0u32;
    // ERROR_INSUFFICIENT_BUFFER with the sizes, as no buffer is given
    let r = unsafe {
        GetPackagesByPackageFamily(family.as_ptr(), &mut count, null_mut(), &mut length, null_mut())
    };
    if r != ERROR_INSUFFICIENT_BUFFER || count == 0 || length == 0 {
        return Vec::new();
    }
    // The names point into the buffer
    let mut names = vec![null_mut::<u16>(); count as usize];
    let mut buffer = vec![0u16; length as usize];
    let r = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        )
    };
    if r != 0 {
        return Vec::new();
    }
    let range = buffer.as_ptr_range();
    names
        .iter()
        .take(count as usize)
        .filter(|&&p| range.contains(&(p as *const u16)))
        .map(|&p| {
            let start = unsafe { p.offset_from(buffer.as_ptr()) } as usize;
            from_wide_z(&buffer[start..])
        })
        .collect()
}

/// The folder of a package
fn package_path(full_name: &str) -> Option<PathBuf> {
    let name = wide_z(full_name);
    let mut length = 0u32;
    // ERROR_INSUFFICIENT_BUFFER with the length, as no buffer is given: else no path
    if unsafe { GetPackagePathByFullName(name.as_ptr(), &mut length, null_mut()) }
        != ERROR_INSUFFICIENT_BUFFER
        || length == 0
    {
        return None;
    }
    let mut path = vec![0u16; length as usize + 1];
    length = path.len() as u32;
    if unsafe { GetPackagePathByFullName(name.as_ptr(), &mut length, path.as_mut_ptr()) } != 0 {
        return None;
    }
    Some(PathBuf::from(from_wide_z(&path)))
}

/// The value of an attribute in the attributes of a tag (`name="value"` or `name='value'`)
fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attributes;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let eq = rest.find('=')?;
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|&c| c == '"' || c == '\'')?;
        let close = after[1..].find(quote)?;
        if key == name {
            return Some(&after[1..1 + close]);
        }
        rest = &after[1 + close + 1..];
    }
}

/// The IDs of the apps of a manifest (AppxManifest.xml): the Id of each Application element, in
/// any namespace (as .NET compares its local name). Read as text: no XML library is used.
fn application_ids(xml: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        let name_end = tag
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(tag.len());
        let name = &tag[..name_end];
        let local = name.rsplit(':').next().unwrap_or(name);
        if local == "Application"
            && let Some(id) = attribute(&tag[name_end..], "Id")
        {
            ids.push(id.to_owned());
        }
        rest = &rest[end..];
    }
    ids
}

/// The IDs of the apps of a package (its manifest)
fn apps_of_package(full_name: &str) -> Vec<String> {
    let Some(dir) = package_path(full_name) else {
        return Vec::new();
    };
    match fs::read(dir.join("AppxManifest.xml")) {
        Ok(bytes) => application_ids(&String::from_utf8_lossy(&bytes)),
        Err(_) => Vec::new(),
    }
}

/// An app installed (for this user): a package of its family (the AUMID before "!") has it (the ID
/// after "!", as the AUMID is matched whole). For an app not in shell:AppsFolder (hidden from the
/// Start menu, e.g. AppListEntry="none" in its manifest): found then, by its AUMID only.
fn is_app_installed(app_id: &str) -> bool {
    // Not an AUMID (no family, or no app after "!", e.g. written by hand): not found
    let Some((family, app)) = app_id.split_once('!') else {
        return false;
    };
    if family.is_empty() || app.is_empty() {
        return false;
    }
    packages_of_family(family).iter().any(|package| {
        apps_of_package(package)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(app))
    })
}

/// An entry as the settings dialog shows it: an app by its name and AUMID, a program by its path;
/// and whether it is found (an app installed, a program's file there: else e.g. uninstalled, or the
/// path of an older version of a packaged program). A path that is not full (e.g. written in the
/// file by hand) is never matched, as not found.
pub(crate) fn describe_entry(entry: &str) -> (String, bool) {
    match app_id_of_entry(entry) {
        Some(id) => match app_name(id) {
            Some(name) => (format!("{name} ({id})"), true),
            None => (id.to_owned(), is_app_installed(id)),
        },
        None => {
            let path = Path::new(entry);
            (entry.to_owned(), path.is_absolute() && path.is_file())
        }
    }
}

/// The entry that excludes the program of a top-level window, as the hooks match it: the app of a
/// frame of a UWP app, else the app of its process (a packaged program), else the full path of its
/// program. None if it is not known (e.g. the process of an administrator, or a frame whose app is
/// not found: excluding ApplicationFrameHost.exe would exclude all the UWP apps).
pub(crate) fn entry_of_window(hwnd: Handle) -> Option<String> {
    let window = hwnd as usize;
    if let Some(id) = app_id_of_frame(window) {
        return Some(entry_of_app(&id));
    }
    if is_app_frame_window(window) {
        return None;
    }
    let pid = window_process_id(window);
    if pid == 0 {
        return None;
    }
    match app_id_of_process(pid) {
        Some(id) => Some(entry_of_app(&id)),
        None => process_path(pid),
    }
}

/// A window in the list to exclude from (the settings dialog): its title, the entry that excludes
/// its program, and what the entry is (an app's name, or the program's file name)
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenWindow {
    pub title: String,
    pub entry: String,
    pub program: String,
}

fn window_title(hwnd: Handle) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    if length <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; length as usize + 1];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// As the windows of the taskbar and Alt+Tab: visible, not cloaked (e.g. a suspended UWP app, or on
/// another virtual desktop), shown in the taskbar (WS_EX_APPWINDOW, also with an owner: e.g. the
/// main window of an app owned by a hidden window), or with no owner (not a dialog) and not a tool
/// window. Not the desktop (the shell window, Program Manager of explorer.exe: excluding it would
/// exclude Explorer).
fn is_listed_window(hwnd: Handle) -> bool {
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let is_cloaked = || {
        let mut cloaked = 0u32;
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
        };
        hr == 0 && cloaked != 0
    };
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let owned = || !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null();
    visible
        && hwnd != unsafe { GetShellWindow() }
        && (ex_style & WS_EX_APPWINDOW != 0 || (!owned() && ex_style & WS_EX_TOOLWINDOW == 0))
        && !is_cloaked()
}

unsafe extern "system" fn collect_window(hwnd: Handle, lparam: isize) -> i32 {
    let windows = unsafe { &mut *(lparam as *mut Vec<Handle>) };
    windows.push(hwnd);
    1
}

/// The open windows (as Alt+Tab lists them, from the front), not those of W10Wheel, with a title;
/// only those whose program is known (`entry_of_window`)
pub(crate) fn open_windows() -> Vec<OpenWindow> {
    let mut handles: Vec<Handle> = Vec::new();
    unsafe { EnumWindows(collect_window, &mut handles as *mut Vec<Handle> as isize) };
    let own = unsafe { GetCurrentProcessId() };
    handles
        .into_iter()
        .filter(|&hwnd| is_listed_window(hwnd) && window_process_id(hwnd as usize) != own)
        .filter_map(|hwnd| {
            let title = window_title(hwnd);
            if title.is_empty() {
                return None;
            }
            let entry = entry_of_window(hwnd)?;
            let program = match app_id_of_entry(&entry) {
                Some(id) => app_name(id).unwrap_or_else(|| id.to_owned()),
                None => Path::new(&entry)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| entry.clone()),
            };
            Some(OpenWindow {
                title,
                entry,
                program,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;
    use crate::ui_win32::ComApartment;

    #[test]
    fn the_ids_of_the_apps_are_read_from_a_manifest() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
  <Applications>
    <Application Id="App" Executable="CalculatorApp.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="ms-resource:AppName" Id="NotAnApp"/>
    </Application>
    <Application
        Executable='Second.exe' Id='Second'/>
    <x:Application Id="Prefixed"></x:Application>
    <ApplicationExtension Id="NotAnApp"/>
  </Applications>
</Package>"#;
        assert_eq!(
            application_ids(xml),
            ["App", "Second", "Prefixed"]
        );
        assert!(application_ids("<Application Executable=\"a.exe\">").is_empty());
        assert!(application_ids("<Application Id=\"Unclosed").is_empty());
        assert!(application_ids("").is_empty());
    }

    #[test]
    fn a_program_is_found_by_its_full_path_only() {
        let exe = env::current_exe().unwrap();
        let exe = exe.to_str().unwrap();
        assert_eq!(describe_entry(exe), (exe.to_owned(), true));
        let missing = "C:\\NonExistent\\missing.exe";
        assert_eq!(describe_entry(missing), (missing.to_owned(), false));
        // A relative path, a folder: never matched
        let name = Path::new(exe).file_name().unwrap().to_str().unwrap();
        assert!(!describe_entry(name).1);
        assert!(!describe_entry(Path::new(exe).parent().unwrap().to_str().unwrap()).1);
    }

    #[test]
    fn an_app_not_installed_is_described_by_its_aumid() {
        let _com = ComApartment::init();
        let id = "W10Wheel.NoSuchApp_0000000000000!App";
        assert_eq!(describe_entry(&entry_of_app(id)), (id.to_owned(), false));
        // No app after "!", or no family: not found
        assert!(!describe_entry("aumid:Microsoft.WindowsCalculator_8wekyb3d8bbwe!").1);
        assert!(!describe_entry("aumid:!App").1);
        assert!(!describe_entry("aumid:Microsoft.WindowsCalculator_8wekyb3d8bbwe").1);
    }

    #[test]
    fn an_installed_app_is_found_by_its_package_and_named_by_the_shell() {
        let _com = ComApartment::init();
        // Settings, if installed (not on every edition of Windows): skipped otherwise
        let family = "windows.immersivecontrolpanel_cw5n1h2txyewy";
        if packages_of_family(family).is_empty() {
            return;
        }
        let id = format!("{family}!microsoft.windows.immersivecontrolpanel");
        assert!(is_app_installed(&id));
        assert!(is_app_installed(&id.to_uppercase()));
        assert!(!is_app_installed(&format!("{family}!NoSuchApp")));
        let (text, found) = describe_entry(&entry_of_app(&id));
        assert!(found);
        if let Some(name) = app_name(&id) {
            assert_eq!(text, format!("{name} ({id})"));
        }
    }

    #[test]
    fn the_icons_of_the_entries_found() {
        let _com = ComApartment::init();
        let exe = env::current_exe().unwrap();
        assert!(entry_icon(exe.to_str().unwrap()).is_some());
        assert!(entry_icon("C:\\NonExistent\\missing.exe").is_none());
        assert!(entry_icon(&entry_of_app("W10Wheel.NoSuchApp_0000000000000!App")).is_none());
    }

    #[test]
    fn the_open_windows_have_their_titles_and_entries() {
        let _com = ComApartment::init();
        let own = env::current_exe().unwrap();
        for window in open_windows() {
            assert!(!window.title.is_empty());
            assert!(!window.program.is_empty());
            // An app's entry, or a full path (not this program's)
            assert!(
                app_id_of_entry(&window.entry).is_some() || Path::new(&window.entry).is_absolute(),
                "{window:?}"
            );
            assert_ne!(Path::new(&window.entry), own.as_path());
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: Handle,
        ) -> Handle;
        fn DestroyWindow(hwnd: Handle) -> i32;
    }

    #[test]
    fn a_window_of_a_program_is_excluded_by_its_path() {
        let class = wide_z("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                10,
                10,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        assert!(!hwnd.is_null());
        let entry = entry_of_window(hwnd);
        unsafe { DestroyWindow(hwnd) };
        assert_eq!(entry.map(PathBuf::from), Some(env::current_exe().unwrap()));
        // Hidden: not listed
        assert!(!is_listed_window(hwnd));
    }
}
