use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use crate::properties::{TextEncoding, TextFile};

const STACK_PATH_LEN: usize = 512;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlUpcaseUnicodeChar(source_character: u16) -> u16;
}

fn ntfs_upcase_unit(unit: u16) -> u16 {
    let normalized = if unit == b'/' as u16 {
        b'\\' as u16
    } else {
        unit
    };
    unsafe { RtlUpcaseUnicodeChar(normalized) }
}

pub fn ntfs_upcase_utf16_slice(units: &[u16], out: &mut Vec<u16>) {
    out.clear();
    out.reserve(units.len());
    for &unit in units {
        out.push(ntfs_upcase_unit(unit));
    }
}

pub fn ntfs_upcase_utf16(path: &str) -> Box<[u16]> {
    let mut out = Vec::new();
    for unit in path.encode_utf16() {
        out.push(ntfs_upcase_unit(unit));
    }
    out.into_boxed_slice()
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFullPathNameW(
        file_name: *const u16,
        buffer_length: u32,
        buffer: *mut u16,
        file_part: *mut *mut u16,
    ) -> u32;
}

/// As .NET Path.IsPathFullyQualified: a UNC or device path (`\\`), or a drive with its root
/// (`C:\`). Not a relative one (e.g. `game.exe`, `C:game.exe`, `\Games\game.exe`).
fn is_fully_qualified(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with("\\\\") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
}

/// The full path as Windows writes the path of a process (GetFullPathName: "." and ".." resolved,
/// the dots and spaces at the end of a name dropped), as .NET Path.GetFullPath; None if it fails
fn full_path(path: &str) -> Option<String> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 512];
    loop {
        let len = unsafe {
            GetFullPathNameW(wide.as_ptr(), buf.len() as u32, buf.as_mut_ptr(), std::ptr::null_mut())
        } as usize;
        if len == 0 {
            return None;
        }
        if len < buf.len() {
            return String::from_utf16(&buf[..len]).ok();
        }
        // Too small: len is the size needed (with the terminating null)
        buf.resize(len, 0);
    }
}

/// The prefix of an app's entry: an app (UWP, or a packaged program such as the Notepad of Windows
/// 11) in a list by its AUMID (Application User Model ID), as .NET (Apps): the path of a packaged
/// program changes at each of its updates, and the window of a UWP app is often of
/// ApplicationFrameHost.exe, the same for all of them. An older version keeps such a line as a
/// relative path, which matches no program.
const APP_PREFIX: &str = "aumid:";

/// The entry of an app by its AUMID
pub fn entry_of_app(app_id: &str) -> String {
    format!("{APP_PREFIX}{app_id}")
}

/// The AUMID of an app's entry: its prefix in any case, the spaces after it dropped. None for a
/// path, or for the prefix alone (kept as a path, never matched, as an older version keeps it).
pub fn app_id_of_entry(entry: &str) -> Option<&str> {
    let prefix = entry.get(..APP_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(APP_PREFIX) {
        return None;
    }
    let id = entry[APP_PREFIX.len()..].trim();
    (!id.is_empty()).then_some(id)
}

/// A line of a list of programs (or a path added) as it is kept and compared, as .NET
/// (Ctx.ProgramList.SetPrograms): the spaces and the quotes around it dropped (e.g. pasted from
/// "Copy as path" of Explorer: no path can have a quote), and a full path written as Windows gives
/// the path of a process ("/" as "\", ".." resolved...). A relative one (e.g. written in the file by
/// hand) is kept as it is: it would be taken from the current folder. An app's entry is kept as
/// `entry_of_app` writes it. None if empty.
pub fn normalize_program_entry(line: &str) -> Option<String> {
    let unquoted = line.trim().trim_matches('"').trim();
    if unquoted.is_empty() {
        return None;
    }
    if let Some(id) = app_id_of_entry(unquoted) {
        return Some(entry_of_app(id));
    }
    let path = unquoted.replace('/', "\\");
    if is_fully_qualified(&path) {
        Some(full_path(&path).unwrap_or(path))
    } else {
        Some(path)
    }
}

/// Whether a set of upcased keys has `units` upcased (on the stack if short: it runs in the hook)
fn contains_upcased(set: &HashSet<Box<[u16]>>, units: &[u16]) -> bool {
    if set.is_empty() {
        return false;
    }
    if units.len() <= STACK_PATH_LEN {
        let mut stack = [0u16; STACK_PATH_LEN];
        for (dst, &src) in stack.iter_mut().zip(units.iter()) {
            *dst = ntfs_upcase_unit(src);
        }
        return set.contains(&stack[..units.len()]);
    }
    let mut heap = Vec::new();
    ntfs_upcase_utf16_slice(units, &mut heap);
    set.contains(heap.as_slice())
}

/// A list of programs (e.g. those in whose windows the triggers do nothing) as the hooks look them
/// up: the full paths of their .exe, and the apps by their AUMID, both without case (as the file
/// system and Windows compare them). Each kind is looked up only if one of it is in the list
/// (`has_paths`, `has_apps`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramMatcher {
    paths: HashSet<Box<[u16]>>,
    apps: HashSet<Box<[u16]>>,
}

impl ProgramMatcher {
    /// None (e.g. no program excluded, the default): nothing is looked up
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.apps.is_empty()
    }

    pub fn len(&self) -> usize {
        self.paths.len() + self.apps.len()
    }

    /// No path (only apps): the paths of the windows are not looked up
    pub fn has_paths(&self) -> bool {
        !self.paths.is_empty()
    }

    /// No app: the AUMIDs of the windows are not looked up (only the paths)
    pub fn has_apps(&self) -> bool {
        !self.apps.is_empty()
    }

    pub fn matches_utf16(&self, units: &[u16]) -> bool {
        contains_upcased(&self.paths, units)
    }

    pub fn matches_path(&self, path: &str) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let units: Vec<u16> = path.encode_utf16().collect();
        contains_upcased(&self.paths, &units)
    }

    /// An app in the list by its AUMID (as GetApplicationUserModelId gives it, without its null)
    pub fn matches_app_utf16(&self, units: &[u16]) -> bool {
        contains_upcased(&self.apps, units)
    }

    pub fn matches_app(&self, app_id: &str) -> bool {
        if self.apps.is_empty() {
            return false;
        }
        let units: Vec<u16> = app_id.encode_utf16().collect();
        contains_upcased(&self.apps, &units)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramList {
    paths: Vec<String>,
    keys: HashSet<Box<[u16]>>,
}

impl ProgramList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_lines<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut list = Self::new();
        for line in lines {
            list.add(line.as_ref());
        }
        list
    }

    pub fn entries(&self) -> &[String] {
        &self.paths
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn contains(&self, path: &str) -> bool {
        let Some(norm) = normalize_program_entry(path) else {
            return false;
        };
        let key = ntfs_upcase_utf16(&norm);
        self.keys.contains(key.as_ref())
    }

    pub fn add(&mut self, path: &str) -> bool {
        let Some(norm) = normalize_program_entry(path) else {
            return false;
        };
        let key = ntfs_upcase_utf16(&norm);
        if self.keys.insert(key) {
            self.paths.push(norm);
            true
        } else {
            false
        }
    }

    pub fn remove(&mut self, path: &str) -> bool {
        let Some(norm) = normalize_program_entry(path) else {
            return false;
        };
        let key = ntfs_upcase_utf16(&norm);
        if self.keys.remove(key.as_ref()) {
            if let Some(pos) = self
                .paths
                .iter()
                .position(|existing| ntfs_upcase_utf16(existing) == key)
            {
                self.paths.remove(pos);
            }
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.paths.clear();
        self.keys.clear();
    }

    /// The same entries in the same order, a path without case (as they are looked up)
    pub fn same_entries(&self, other: &ProgramList) -> bool {
        self.paths.len() == other.paths.len()
            && self
                .paths
                .iter()
                .zip(&other.paths)
                .all(|(a, b)| ntfs_upcase_utf16(a) == ntfs_upcase_utf16(b))
    }

    pub fn to_matcher(&self) -> ProgramMatcher {
        let mut matcher = ProgramMatcher::default();
        for entry in &self.paths {
            match app_id_of_entry(entry) {
                Some(id) => matcher.apps.insert(ntfs_upcase_utf16(id)),
                None => matcher.paths.insert(ntfs_upcase_utf16(entry)),
            };
        }
        matcher
    }
}

/// The lists of programs of the properties, each in a file of its own
/// (`crate::properties::list_path`)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListKind {
    /// The programs in whose windows the triggers do nothing
    Exclusions,
    /// The programs sent the horizontal scroll as WM_HSCROLL (H-Scroll Compatibility), which
    /// ignore WM_MOUSEHWHEEL (e.g. Explorer)
    HScroll,
}

impl ListKind {
    /// In this order (e.g. the lists written by an Add of properties, their errors told)
    pub const ALL: [ListKind; 2] = [ListKind::Exclusions, ListKind::HScroll];

    pub fn index(self) -> usize {
        self as usize
    }

    /// The extension of its files
    pub fn ext(self) -> &'static str {
        match self {
            ListKind::Exclusions => "exclusions",
            ListKind::HScroll => "hscroll",
        }
    }

    /// Its entries when its file is not found: none excluded; Explorer for H-Scroll
    /// Compatibility. Removed, it stays removed (its file written empty).
    pub fn defaults(self) -> &'static ProgramList {
        static NONE: OnceLock<ProgramList> = OnceLock::new();
        static EXPLORER: OnceLock<ProgramList> = OnceLock::new();
        match self {
            ListKind::Exclusions => NONE.get_or_init(ProgramList::new),
            ListKind::HScroll => EXPLORER.get_or_init(|| {
                let dir = system_windows_dir().unwrap_or_else(|| "C:\\Windows".to_owned());
                ProgramList::from_lines([format!("{dir}\\explorer.exe")])
            }),
        }
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
}

/// The folder of Windows (e.g. C:\Windows), None if it cannot be read
fn system_windows_dir() -> Option<String> {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (len > 0 && len < buf.len()).then(|| String::from_utf16_lossy(&buf[..len]))
}

/// A list of programs in a file of its own, a line each
pub struct ProgramListFile;

impl ProgramListFile {
    /// Its lines (the spaces at the ends and the empty lines dropped). Not found: the defaults of
    /// the list (an empty file: none). Another error (e.g. locked) is returned.
    pub fn read(path: &Path, defaults: &ProgramList) -> io::Result<ProgramList> {
        match TextFile::read(path) {
            Ok(file) => Ok(ProgramList::from_lines(file.lines)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(defaults.clone()),
            Err(err) => Err(err),
        }
    }

    /// Written whole (a write that fails leaves the file as it was), or deleted when the list is
    /// its defaults (not found: the defaults; none for the excluded programs). A symbolic link is
    /// written instead: it stays a link, as the properties file.
    pub fn write(path: &Path, defaults: &ProgramList, list: &ProgramList) -> io::Result<()> {
        if list.same_entries(defaults) {
            match fs::symlink_metadata(path) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(err) => return Err(err),
                Ok(meta) if meta.file_type().is_symlink() => {}
                Ok(meta) => {
                    // Windows' own error (in its language), as for the properties file
                    if meta.is_dir() || meta.permissions().readonly() {
                        return Err(io::Error::from_raw_os_error(
                            crate::properties::ERROR_ACCESS_DENIED,
                        ));
                    }
                    return fs::remove_file(path);
                }
            }
        }

        let (encoding, newline) = read_format_or_default(path);
        TextFile::write(
            path,
            &TextFile {
                lines: list.entries().to_vec(),
                newline,
                encoding,
            },
        )
    }
}

fn read_format_or_default(path: &Path) -> (TextEncoding, String) {
    match TextFile::read(path) {
        Ok(existing) => (existing.encoding, existing.newline),
        Err(_) => (TextEncoding::Utf8 { bom: false }, "\r\n".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::os::windows::fs::symlink_file;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    static TEST_SEQ: AtomicU32 = AtomicU32::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> io::Result<Self> {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = env::temp_dir().join(format!(
                "w10wheel-excl-test-{}-{ts}-{seq}",
                std::process::id()
            ));
            fs::create_dir(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn normalization_deduplication_and_ntfs_case_rules() {
        let mut list = ProgramList::from_lines([
            "",
            "   ",
            "\" C:/Games/My#App/game.exe \"",
            "c:\\games\\my#app\\GAME.EXE",
            "//server/share/Tools/app.exe",
            "C:\\Users\\straße.exe",
        ]);

        assert_eq!(
            list.entries(),
            &[
                "C:\\Games\\My#App\\game.exe",
                "\\\\server\\share\\Tools\\app.exe",
                "C:\\Users\\straße.exe",
            ]
        );
        assert!(list.contains("c:\\games\\my#app\\game.exe"));
        assert!(list.contains("\\\\SERVER\\SHARE\\tools\\APP.EXE"));

        // NTFS uppercase maps ä -> Ä via RtlUpcaseUnicodeChar while keeping ß distinct from ss/SS.
        assert!(list.add("C:\\Users\\ärger.exe"));
        assert!(!list.add("c:\\users\\ÄRGER.EXE"));
        assert!(list.contains("c:\\users\\Ärger.exe"));

        let matcher = list.to_matcher();
        assert!(matcher.matches_path("C:/USERS/ÄRGER.EXE"));
        assert!(matcher.matches_path("C:\\Users\\straße.exe"));
        assert!(!matcher.matches_path("C:\\Users\\strasse.exe"));
        assert!(!matcher.matches_path("C:\\Users\\STRASSE.EXE"));

        let wide: Vec<u16> = "C:/Games/My#App/GAME.EXE".encode_utf16().collect();
        assert!(matcher.matches_utf16(&wide));

        assert!(list.remove("\"c:\\games\\my#app\\game.exe\""));
        assert!(!list.contains("C:\\Games\\My#App\\game.exe"));
    }

    #[test]
    fn empty_matcher_always_false_and_long_paths_work() {
        let empty = ProgramMatcher::default();
        assert!(empty.is_empty());
        assert!(!empty.matches_path("C:\\Windows\\notepad.exe"));
        assert!(!empty.matches_utf16(&[b'C' as u16, b':' as u16]));

        let long_dir = "a\\".repeat(300);
        let long_path = format!("C:\\{long_dir}long_app.exe");
        let list = ProgramList::from_lines([&long_path]);
        let matcher = list.to_matcher();
        let wide_upper: Vec<u16> = long_path.to_uppercase().encode_utf16().collect();
        assert!(matcher.matches_utf16(&wide_upper));
        assert!(matcher.matches_path(&long_path.replace('\\', "/").to_uppercase()));
    }

    #[test]
    fn exclusions_file_read_write_preserves_encoding_and_handles_empty_and_readonly() -> io::Result<()>
    {
        let dir = TestDir::new()?;
        let path = dir.0.join(".W10Wheel.exclusions");

        // Missing file reads as empty and writing empty does not create a file.
        assert!(ProgramListFile::read(&path, &ProgramList::new())?.is_empty());
        ProgramListFile::write(&path, &ProgramList::new(), &ProgramList::new())?;
        assert!(!path.exists());

        // Write UTF-16 LE BOM + LF file, read it back, and re-write preserving format.
        let initial = TextFile {
            lines: vec![
                "C:\\Program Files\\App\\app.exe".to_owned(),
                "C:\\Tools\\tool.exe".to_owned(),
            ],
            newline: "\n".to_owned(),
            encoding: TextEncoding::Utf16Le,
        };
        TextFile::write(&path, &initial)?;

        let mut list = ProgramListFile::read(&path, &ProgramList::new())?;
        assert_eq!(list.len(), 2);
        list.remove("c:\\tools\\TOOL.EXE");
        ProgramListFile::write(&path, &ProgramList::new(), &list)?;

        let reread_raw = TextFile::read(&path)?;
        assert_eq!(reread_raw.encoding, TextEncoding::Utf16Le);
        assert_eq!(reread_raw.newline, "\n");
        assert_eq!(reread_raw.lines, vec!["C:\\Program Files\\App\\app.exe"]);

        // Read-only file rejects modification and deletion.
        let mut perms = fs::metadata(&path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms.clone())?;
        assert_eq!(
            ProgramListFile::write(&path, &ProgramList::new(), &ProgramList::new())
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&path, perms)?;

        // Writing empty list removes a regular file.
        ProgramListFile::write(&path, &ProgramList::new(), &ProgramList::new())?;
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn a_list_with_defaults_is_deleted_as_them_and_written_empty() -> io::Result<()> {
        let dir = TestDir::new()?;
        let path = dir.0.join(".W10Wheel.hscroll");
        let defaults = ProgramList::from_lines(["C:\\Windows\\explorer.exe"]);

        // Not found: the defaults, and they are not written
        assert_eq!(ProgramListFile::read(&path, &defaults)?, defaults);
        ProgramListFile::write(&path, &defaults, &defaults)?;
        assert!(!path.exists());

        // None: an empty file, read as none
        ProgramListFile::write(&path, &defaults, &ProgramList::new())?;
        assert!(path.exists());
        assert!(ProgramListFile::read(&path, &defaults)?.is_empty());

        // Back to the defaults (a path without case): deleted
        let same = ProgramList::from_lines(["c:\\windows\\EXPLORER.EXE"]);
        ProgramListFile::write(&path, &defaults, &same)?;
        assert!(!path.exists());

        // More than them: written
        let more = ProgramList::from_lines(["C:\\Windows\\explorer.exe", "C:\\Apps\\a.exe"]);
        ProgramListFile::write(&path, &defaults, &more)?;
        assert_eq!(ProgramListFile::read(&path, &defaults)?, more);
        Ok(())
    }

    #[test]
    fn writing_empty_exclusions_through_symlink_clears_target_without_deleting_link()
    -> io::Result<()> {
        let dir = TestDir::new()?;
        let target = dir.0.join("shared.exclusions");
        let link = dir.0.join(".W10Wheel.exclusions");
        TextFile::write(
            &target,
            &TextFile {
                lines: vec!["C:\\Apps\\one.exe".to_owned()],
                newline: "\n".to_owned(),
                encoding: TextEncoding::Utf8 { bom: true },
            },
        )?;
        if symlink_file(&target, &link).is_err() {
            // Skip if privilege to create file symlinks is absent on this host.
            return Ok(());
        }

        ProgramListFile::write(&link, &ProgramList::new(), &ProgramList::new())?;
        assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
        // Emptied, its encoding kept: the BOM alone (no line, so no newline to keep)
        assert_eq!(fs::read(&target)?, [0xEF, 0xBB, 0xBF]);
        let target_raw = TextFile::read(&target)?;
        assert!(target_raw.lines.is_empty());
        assert_eq!(target_raw.encoding, TextEncoding::Utf8 { bom: true });
        Ok(())
    }

    #[test]
    fn full_paths_are_normalized_as_windows_writes_process_paths() {
        // Quotes trimmed at either end (as .NET Trim('"')), then the spaces inside them
        assert_eq!(
            normalize_program_entry("  \" C:\\Games\\game.exe \"  ").as_deref(),
            Some("C:\\Games\\game.exe")
        );
        assert_eq!(
            normalize_program_entry("\"C:\\Games\\game.exe").as_deref(),
            Some("C:\\Games\\game.exe")
        );
        // "/" ".", ".." and trailing dots resolved for a full path
        assert_eq!(
            normalize_program_entry("C:/Games/./old/../game.exe.").as_deref(),
            Some("C:\\Games\\game.exe")
        );
        assert_eq!(
            normalize_program_entry("\\\\server\\share\\x\\..\\app.exe").as_deref(),
            Some("\\\\server\\share\\app.exe")
        );
        // A relative one is kept as written (not taken from the current folder)
        assert_eq!(normalize_program_entry("game.exe").as_deref(), Some("game.exe"));
        assert_eq!(
            normalize_program_entry("..\\game.exe").as_deref(),
            Some("..\\game.exe")
        );
        assert_eq!(normalize_program_entry(" \"\" "), None);

        // Matched as the process path Windows gives
        let list = ProgramList::from_lines(["C:/Games/old/../Game.EXE"]);
        assert!(list.to_matcher().matches_path("c:\\games\\game.exe"));
    }

    const UWP_APP: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";

    #[test]
    fn the_entries_of_the_apps_are_kept_as_written_once_beside_the_paths() {
        let app = entry_of_app(UWP_APP);
        let list = ProgramList::from_lines([
            format!(" AUMID: {UWP_APP} "),
            "C:\\Games\\game.exe".to_owned(),
            app.to_uppercase(),
            "\"aumid:".to_owned() + UWP_APP + "\"",
            // The prefix alone has no AUMID: kept as a path (never matched), as an older version
            "aumid:".to_owned(),
        ]);
        assert_eq!(
            list.entries(),
            &[app.as_str(), "C:\\Games\\game.exe", "aumid:"]
        );
        assert!(list.contains(&app.to_lowercase()));

        let matcher = list.to_matcher();
        assert!(matcher.has_paths() && matcher.has_apps());
        assert!(matcher.matches_app(&UWP_APP.to_lowercase()));
        let wide: Vec<u16> = UWP_APP.encode_utf16().collect();
        assert!(matcher.matches_app_utf16(&wide));
        // An app is not a path, nor a path an app
        assert!(!matcher.matches_path(&app));
        assert!(!matcher.matches_app("C:\\Games\\game.exe"));
        assert!(!matcher.matches_app("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"));

        let apps_only = ProgramList::from_lines([&app]).to_matcher();
        assert!(!apps_only.has_paths() && apps_only.has_apps());
        let mut list = list;
        assert!(list.remove(&format!("Aumid:{}", UWP_APP.to_lowercase())));
        assert!(!list.to_matcher().has_apps());
    }

    #[test]
    fn an_entry_is_an_apps_only_with_its_prefix() {
        assert_eq!(app_id_of_entry(&format!("aumid:{UWP_APP}")), Some(UWP_APP));
        assert_eq!(
            app_id_of_entry(&format!("AUMID:  {UWP_APP}")),
            Some(UWP_APP)
        );
        assert_eq!(app_id_of_entry("C:\\Games\\game.exe"), None);
        assert_eq!(app_id_of_entry(&format!("C:\\aumid:{UWP_APP}")), None);
        assert_eq!(app_id_of_entry("aumid:  "), None);
        assert_eq!(app_id_of_entry("aum"), None);
        // A multi-byte character where the prefix would end: no panic
        assert_eq!(app_id_of_entry("aumiä"), None);
    }
}
