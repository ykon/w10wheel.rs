use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use indexmap::IndexMap;

use crate::program_settings::{self, Overrides};
use crate::properties::TextFile;
use windows_sys::Wdk::System::SystemServices::RtlUpcaseUnicodeChar;
use windows_sys::Win32::Storage::FileSystem::GetFullPathNameW;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

const STACK_PATH_LEN: usize = 512;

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
    out.extend(units.iter().map(|&unit| ntfs_upcase_unit(unit)));
}

pub fn ntfs_upcase_utf16(path: &str) -> Box<[u16]> {
    path.encode_utf16().map(ntfs_upcase_unit).collect()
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
    let (prefix, id) = entry.split_at_checked(APP_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(APP_PREFIX) {
        return None;
    }
    let id = id.trim();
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

/// The value of `units` upcased in a map of upcased keys (on the stack if short: it runs in the
/// hook)
fn get_upcased<'a, T>(map: &'a HashMap<Box<[u16]>, T>, units: &[u16]) -> Option<&'a T> {
    if map.is_empty() {
        return None;
    }
    if units.len() <= STACK_PATH_LEN {
        let mut stack = [0u16; STACK_PATH_LEN];
        for (dst, &src) in stack.iter_mut().zip(units.iter()) {
            *dst = ntfs_upcase_unit(src);
        }
        return map.get(&stack[..units.len()]);
    }
    let mut heap = Vec::new();
    ntfs_upcase_utf16_slice(units, &mut heap);
    map.get(heap.as_slice())
}

/// A list of programs as the hooks look them up, each with a value (its settings): the full paths
/// of their .exe, and the apps by their AUMID, both without case (as the file system and Windows
/// compare them). Each kind is looked up only if one of it is in the list (`has_paths`,
/// `has_apps`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramMap<T> {
    paths: HashMap<Box<[u16]>, T>,
    apps: HashMap<Box<[u16]>, T>,
}

/// Only whether a program is in the list (e.g. those in whose windows the triggers do nothing)
pub type ProgramMatcher = ProgramMap<()>;

impl<T> Default for ProgramMap<T> {
    fn default() -> Self {
        Self { paths: HashMap::new(), apps: HashMap::new() }
    }
}

impl<T> ProgramMap<T> {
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

    pub fn get_utf16(&self, units: &[u16]) -> Option<&T> {
        get_upcased(&self.paths, units)
    }

    pub fn get_path(&self, path: &str) -> Option<&T> {
        self.get_utf16(&path.encode_utf16().collect::<Vec<u16>>())
    }

    pub fn matches_path(&self, path: &str) -> bool {
        self.get_path(path).is_some()
    }

    /// An app in the list by its AUMID (as GetApplicationUserModelId gives it, without its null)
    pub fn get_app_utf16(&self, units: &[u16]) -> Option<&T> {
        get_upcased(&self.apps, units)
    }

    pub fn get_app(&self, app_id: &str) -> Option<&T> {
        self.get_app_utf16(&app_id.encode_utf16().collect::<Vec<u16>>())
    }

    pub fn matches_app(&self, app_id: &str) -> bool {
        self.get_app(app_id).is_some()
    }
}

/// An entry of a list as it is written, and the settings of its program (`ListKind::Programs`: none
/// set in the other lists)
#[derive(Clone, Debug, PartialEq, Eq)]
struct ListEntry {
    name: String,
    overrides: Overrides,
}

/// The entries in their order, each by its key: upcased (as the paths are compared)
#[derive(Clone, Debug, Default)]
pub struct ProgramList {
    entries: IndexMap<Box<[u16]>, ListEntry>,
}

/// The same entries in the same order, with the same settings (IndexMap's own ignores the order)
impl PartialEq for ProgramList {
    fn eq(&self, other: &Self) -> bool {
        self.entries.as_slice() == other.entries.as_slice()
    }
}

impl Eq for ProgramList {}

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

    pub fn entries(&self) -> impl ExactSizeIterator<Item = &str> + Clone {
        self.entries.values().map(|entry| entry.name.as_str())
    }

    /// The entries with the settings of their programs
    pub fn programs(&self) -> impl ExactSizeIterator<Item = (&str, &Overrides)> {
        self.entries.values().map(|entry| (entry.name.as_str(), &entry.overrides))
    }

    /// The settings of an entry (of a program not in, none set)
    pub fn overrides(&self, path: &str) -> Overrides {
        normalize_program_entry(path)
            .and_then(|norm| self.entries.get(&ntfs_upcase_utf16(&norm)))
            .map(|entry| entry.overrides)
            .unwrap_or_default()
    }

    /// The settings of an entry changed (of a program not in, nothing)
    pub fn update(&mut self, path: &str, change: impl FnOnce(&mut Overrides)) {
        if let Some(norm) = normalize_program_entry(path)
            && let Some(entry) = self.entries.get_mut(&ntfs_upcase_utf16(&norm))
        {
            change(&mut entry.overrides);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.find(path).is_some()
    }

    /// The entry of a program as it is written in the list (e.g. in another case)
    pub fn find(&self, path: &str) -> Option<&str> {
        let norm = normalize_program_entry(path)?;
        self.entries.get(&ntfs_upcase_utf16(&norm)).map(|entry| entry.name.as_str())
    }

    /// Added at the end, with no settings set. false if it is in already (it keeps its settings), or
    /// empty.
    pub fn add(&mut self, path: &str) -> bool {
        let Some(norm) = normalize_program_entry(path) else {
            return false;
        };
        match self.entries.entry(ntfs_upcase_utf16(&norm)) {
            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(ListEntry { name: norm, overrides: Overrides::default() });
                true
            }
            indexmap::map::Entry::Occupied(_) => false,
        }
    }

    pub fn remove(&mut self, path: &str) -> bool {
        let Some(norm) = normalize_program_entry(path) else {
            return false;
        };
        self.entries
            .shift_remove(&ntfs_upcase_utf16(&norm))
            .is_some()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The same entries in the same order, a path without case (as they are looked up)
    pub fn same_entries(&self, other: &ProgramList) -> bool {
        self.entries.keys().eq(other.entries.keys())
    }

    fn to_map<T>(&self, value: impl Fn(&Overrides) -> T) -> ProgramMap<T> {
        let mut map = ProgramMap::default();
        for (key, entry) in &self.entries {
            let value = value(&entry.overrides);
            match app_id_of_entry(&entry.name) {
                Some(id) => map.apps.insert(ntfs_upcase_utf16(id), value),
                None => map.paths.insert(key.clone(), value),
            };
        }
        map
    }

    pub fn to_matcher(&self) -> ProgramMatcher {
        self.to_map(|_| ())
    }

    /// The settings of the programs, as a scroll looks them up when it starts
    pub fn to_settings(&self) -> ProgramMap<Overrides> {
        self.to_map(|overrides| *overrides)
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
    /// The programs with settings of their own (crate::program_settings)
    Programs,
}

impl ListKind {
    /// In this order (e.g. the lists written by an Add of properties, their errors told)
    pub const ALL: [ListKind; 3] = [ListKind::Exclusions, ListKind::HScroll, ListKind::Programs];

    pub fn index(self) -> usize {
        self as usize
    }

    /// The extension of its files
    pub fn ext(self) -> &'static str {
        match self {
            ListKind::Exclusions => "exclusions",
            ListKind::HScroll => "hscroll",
            ListKind::Programs => "programs",
        }
    }

    /// Its entries when its file is not found: none excluded, none with
    /// settings of its own; Explorer for H-Scroll Compatibility. Removed, it stays removed (its file written empty).
    pub fn defaults(self) -> &'static ProgramList {
        static NONE: OnceLock<ProgramList> = OnceLock::new();
        static EXPLORER: OnceLock<ProgramList> = OnceLock::new();
        match self {
            ListKind::Exclusions | ListKind::Programs => NONE.get_or_init(ProgramList::new),
            ListKind::HScroll => EXPLORER.get_or_init(|| {
                let dir = system_windows_dir().unwrap_or_else(|| "C:\\Windows".to_owned());
                ProgramList::from_lines([format!("{dir}\\explorer.exe")])
            }),
        }
    }
}

/// The folder of Windows (e.g. C:\Windows), None if it cannot be read
fn system_windows_dir() -> Option<String> {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (len > 0 && len < buf.len()).then(|| String::from_utf16_lossy(&buf[..len]))
}

/// A list of programs in a file of its own, a line each (`ListKind::Programs`: with their settings,
/// crate::program_settings)
pub struct ProgramListFile;

impl ProgramListFile {
    /// Its lines (the spaces at the ends and the empty lines dropped). Not found: the defaults of
    /// the list (an empty file: none). Another error (e.g. locked) is returned.
    pub fn read(path: &Path, kind: ListKind) -> io::Result<ProgramList> {
        match TextFile::read(path) {
            Ok(file) => Ok(match kind {
                ListKind::Programs => program_settings::parse(&file.lines),
                ListKind::Exclusions | ListKind::HScroll => ProgramList::from_lines(file.lines),
            }),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(kind.defaults().clone()),
            Err(err) => Err(err),
        }
    }

    /// Written whole (a write that fails leaves the file as it was), or deleted when the list is
    /// its defaults (not found: the defaults; none for the excluded programs). A symbolic link is
    /// written instead: it stays a link, as the properties file.
    pub fn write(path: &Path, kind: ListKind, list: &ProgramList) -> io::Result<()> {
        if list.same_entries(kind.defaults()) {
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

        let lines = match kind {
            ListKind::Programs => program_settings::to_lines(list),
            ListKind::Exclusions | ListKind::HScroll => list.entries().map(str::to_owned).collect(),
        };
        TextFile::write(path, &TextFile { lines })
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::symlink_file;

    use super::*;
    use crate::properties::tests::in_all_encodings;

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
            list.entries().collect::<Vec<_>>(),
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
        assert!(matcher.get_utf16(&wide).is_some());

        assert!(list.remove("\"c:\\games\\my#app\\game.exe\""));
        assert!(!list.contains("C:\\Games\\My#App\\game.exe"));
    }

    #[test]
    fn empty_matcher_always_false_and_long_paths_work() {
        let empty = ProgramMatcher::default();
        assert!(empty.is_empty());
        assert!(!empty.matches_path("C:\\Windows\\notepad.exe"));
        assert!(empty.get_utf16(&[b'C' as u16, b':' as u16]).is_none());

        let long_dir = "a\\".repeat(300);
        let long_path = format!("C:\\{long_dir}long_app.exe");
        let list = ProgramList::from_lines([&long_path]);
        let matcher = list.to_matcher();
        let wide_upper: Vec<u16> = long_path.to_uppercase().encode_utf16().collect();
        assert!(matcher.get_utf16(&wide_upper).is_some());
        assert!(matcher.matches_path(&long_path.replace('\\', "/").to_uppercase()));
    }

    #[test]
    fn exclusions_file_is_written_in_utf8_crlf_and_handles_empty_and_readonly() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(".W10Wheel.exclusions");

        // Missing file reads as empty and writing empty does not create a file.
        assert!(ProgramListFile::read(&path, ListKind::Exclusions)?.is_empty());
        ProgramListFile::write(&path, ListKind::Exclusions, &ProgramList::new())?;
        assert!(!path.exists());

        // Read in any encoding and line endings, written in UTF-8 without a BOM, in CRLF
        for bytes in in_all_encodings("C:\\ゲーム\\app.exe\n\nC:\\Tools\\tool.exe\n") {
            fs::write(&path, bytes)?;
            let mut list = ProgramListFile::read(&path, ListKind::Exclusions)?;
            assert_eq!(list.len(), 2);
            list.remove("c:\\tools\\TOOL.EXE");
            list.add("C:\\Apps\\a.exe");
            ProgramListFile::write(&path, ListKind::Exclusions, &list)?;
            assert_eq!(fs::read(&path)?, "C:\\ゲーム\\app.exe\r\nC:\\Apps\\a.exe\r\n".as_bytes());
        }

        // Read-only file rejects modification and deletion.
        let mut perms = fs::metadata(&path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms.clone())?;
        assert_eq!(
            ProgramListFile::write(&path, ListKind::Exclusions, &ProgramList::new())
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&path, perms)?;

        // Writing empty list removes a regular file.
        ProgramListFile::write(&path, ListKind::Exclusions, &ProgramList::new())?;
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn a_list_with_defaults_is_deleted_as_them_and_written_empty() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(".W10Wheel.hscroll");
        let kind = ListKind::HScroll;
        let defaults = kind.defaults();
        let explorer = defaults.entries().next().unwrap();

        // Not found: the defaults, and they are not written
        assert_eq!(ProgramListFile::read(&path, kind)?, *defaults);
        ProgramListFile::write(&path, kind, defaults)?;
        assert!(!path.exists());

        // None: an empty file (no BOM, also if the file had one), read as none
        fs::write(&path, "\u{FEFF}C:\\Apps\\a.exe\n")?;
        ProgramListFile::write(&path, kind, &ProgramList::new())?;
        assert!(fs::read(&path)?.is_empty());
        assert!(ProgramListFile::read(&path, kind)?.is_empty());

        // Back to the defaults (a path without case): deleted
        let same = ProgramList::from_lines([explorer.to_uppercase()]);
        ProgramListFile::write(&path, kind, &same)?;
        assert!(!path.exists());

        // More than them: written
        let more = ProgramList::from_lines([explorer, "C:\\Apps\\a.exe"]);
        ProgramListFile::write(&path, kind, &more)?;
        assert_eq!(ProgramListFile::read(&path, kind)?, more);
        Ok(())
    }

    #[test]
    fn writing_empty_exclusions_through_symlink_clears_target_without_deleting_link()
    -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("shared.exclusions");
        let link = dir.path().join(".W10Wheel.exclusions");
        fs::write(&target, "\u{FEFF}C:\\Apps\\one.exe\n")?;
        if symlink_file(&target, &link).is_err() {
            // Skip if privilege to create file symlinks is absent on this host.
            return Ok(());
        }

        ProgramListFile::write(&link, ListKind::Exclusions, &ProgramList::new())?;
        assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
        assert!(fs::read(&target)?.is_empty());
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
            list.entries().collect::<Vec<_>>(),
            &[app.as_str(), "C:\\Games\\game.exe", "aumid:"]
        );
        assert!(list.contains(&app.to_lowercase()));

        let matcher = list.to_matcher();
        assert!(matcher.has_paths() && matcher.has_apps());
        assert!(matcher.matches_app(&UWP_APP.to_lowercase()));
        let wide: Vec<u16> = UWP_APP.encode_utf16().collect();
        assert!(matcher.get_app_utf16(&wide).is_some());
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

    #[test]
    fn the_settings_of_a_program_stay_with_its_entry() {
        let app = entry_of_app(UWP_APP);
        let mut list = ProgramList::from_lines(["C:\\a.exe", "C:\\b.exe", &app]);
        let plain = list.clone();
        list.update("c:/B.EXE", |o| o.vertical_scroll_speed = Some(50));
        list.update(&app.to_uppercase(), |o| o.inertial_scroll = Some(true));
        list.update("C:\\none.exe", |o| o.inertial_scroll = Some(true));
        assert_eq!(list.len(), 3);
        // A change of a setting is one of the list, not of its entries
        assert!(list != plain && list.same_entries(&plain));

        // Added again, or another removed: kept
        assert!(!list.add("c:\\b.exe"));
        assert_eq!(list.find("c:/B.EXE"), Some("C:\\b.exe"));
        assert!(list.remove("C:\\a.exe"));
        assert_eq!(list.find("C:\\a.exe"), None);
        assert_eq!(list.overrides("C:\\B.exe").vertical_scroll_speed, Some(50));
        assert_eq!(list.overrides("C:\\a.exe"), Overrides::default());

        let map = list.to_settings();
        assert_eq!(map.get_path("C:\\b.EXE").unwrap().vertical_scroll_speed, Some(50));
        assert_eq!(map.get_app(UWP_APP).unwrap().inertial_scroll, Some(true));
        assert!(map.get_path("C:\\a.exe").is_none());

        // Removed and added: none set
        assert!(list.remove("C:\\b.exe") && list.add("C:\\b.exe"));
        assert_eq!(list.overrides("C:\\b.exe"), Overrides::default());
    }
}
