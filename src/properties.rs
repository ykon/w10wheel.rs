use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use crate::config::{Config, CustomTableState, UiLanguage, keys};
use crate::program_list::{ListKind, ProgramList, ProgramListFile, ntfs_upcase_utf16};
use windows_sys::Win32::Foundation::{self, GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FileDispositionInfo, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
    SetFileInformationByHandle,
};

pub const PROGRAM_NAME: &str = "W10Wheel";
pub const DEFAULT_PROFILE: &str = "Default";

const PROP_PREFIX: &str = ".W10Wheel";
const PROP_EXT: &str = "properties";
const INVALID_FILE_CHARS: &str = "\"<>|:*?\\/";
const REPLACE_RETRY_COUNT: usize = 3;
const REPLACE_RETRY_DELAY: Duration = Duration::from_millis(10);
pub(crate) const ERROR_ACCESS_DENIED: i32 = Foundation::ERROR_ACCESS_DENIED as i32;
const ERROR_CANT_RESOLVE_FILENAME: i32 = Foundation::ERROR_CANT_RESOLVE_FILENAME as i32;

static TEMP_SEQUENCE: AtomicU32 = AtomicU32::new(0);

/// The lines of a properties file or of a list of programs. Read in any encoding that its BOM tells
/// (none: UTF-8) with any line endings, but always written in UTF-8 without a BOM, in CRLF, as
/// .NET (File.ReadAllLines, Properties.writeLines): the format of the file read is not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextFile {
    pub lines: Vec<String>,
}

impl TextFile {
    pub fn read(path: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        Ok(Self::from_bytes(&bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self { lines: split_lines(&decode_bytes(bytes)) }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.lines.iter().flat_map(|line| [line.as_str(), "\r\n"]).collect::<String>().into_bytes()
    }

    /// Writes atomically via a temporary file in the target directory, following symlinks and
    /// preserving read-only rejection.
    pub fn write(path: &Path, file: &Self) -> io::Result<()> {
        let target = resolve_write_target(path)?;
        if let Ok(meta) = fs::metadata(&target) {
            // Windows' own errors (in its language, as a direct write would get them)
            if meta.is_dir() || meta.permissions().readonly() {
                return Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED));
            }
        }

        let directory = target.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Target path has no parent.")
        })?;
        fs::create_dir_all(directory)?;

        let payload = file.to_bytes();
        let existed = target.exists();
        let (temporary, mut handle) = create_temp_file(directory, &target)?;
        let write_result = handle.write_all(&payload).and_then(|()| handle.sync_all());
        drop(handle);
        // The temporary file could not be written (e.g. a full disk): the file is left as it was
        if let Err(err) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(err);
        }

        replace_or_write_direct(&temporary, &target, existed, &payload)
    }

    /// Deletes the file of nothing to write (none: nothing done). A symbolic link is written empty
    /// instead: it stays a link, as the properties file.
    pub fn remove(path: &Path) -> io::Result<()> {
        match fs::symlink_metadata(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
            Ok(meta) if meta.file_type().is_symlink() => Self::write(path, &Self { lines: Vec::new() }),
            // Windows' own error (in its language), as for a write
            Ok(meta) if meta.is_dir() || meta.permissions().readonly() => {
                Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED))
            }
            Ok(_) => fs::remove_file(path),
        }
    }
}

/// `target` replaced by the temporary file written with `payload`, else written directly with it if
/// it `existed` before the write
fn replace_or_write_direct(temporary: &Path, target: &Path, existed: bool, payload: &[u8]) -> io::Result<()> {
    let replaced = replace_with_retry(temporary, target);
    // Not left behind, also if ReplaceFile failed midway
    let _ = fs::remove_file(temporary);
    match replaced {
        Ok(()) => Ok(()),
        // The replacement failed (e.g. the file is open in a program that does not share its
        // deletion): written directly, as .NET does. The temporary file has been deleted, which
        // gives its room back first.
        Err(err) if existed => write_direct(target, payload).map_err(|_| err),
        Err(err) => Err(err),
    }
}

/// A path of this length or longer, in UTF-16 units with its NUL, is given the `\\?\` prefix, as
/// std does for its own calls (MAX_PATH less the 12 units that a directory must leave for a 8.3
/// file name)
const LEGACY_MAX_PATH: usize = 248;

/// The path, NUL-terminated, for a Win32 function called directly (std's own functions do this
/// themselves): one long once absolute is given the `\\?\` prefix, as std and .NET (File.Replace)
/// do. Without it, such a function fails for a long path (ERROR_PATH_NOT_FOUND) unless long
/// paths are enabled for both the system and the process. See long_path.
fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut wide = long_path(path.as_os_str().encode_wide().collect(), |wide| {
        // GetFullPathNameW, as std's get_long_path
        std::path::absolute(std::ffi::OsString::from_wide(wide))
            .ok()
            .map(|absolute| absolute.as_os_str().encode_wide().collect())
    });
    wide.push(0);
    wide
}

/// The path (no NUL) as std makes it for its own calls (sys::path::windows::get_long_path, with
/// prefer_verbatim false), `absolute` being GetFullPathNameW (None if it fails). Passed as it is
/// if already verbatim (`\\?\`, `\??\`) or empty, or short and absolute (`C:\`, `C:`, `\\`). Else
/// made absolute (normalized: `..` and `/` resolved, a relative one with the current directory),
/// and, if that is long, given the prefix: `\\?\C:\`, `\\?\` for `\\.\` (a device path, which a
/// file path may also be), `\\?\UNC\` for a share. A long path whose normalized form is short is
/// passed so, with no prefix. One that cannot be made absolute is passed as it is (not
/// normalized, `\\?\` would take it literally): the call then fails as it would have.
fn long_path(path: Vec<u16>, absolute: impl FnOnce(&[u16]) -> Option<Vec<u16>>) -> Vec<u16> {
    const SEP: u16 = b'\\' as u16;
    const ALT_SEP: u16 = b'/' as u16;
    const QUESTION: u16 = b'?' as u16;
    const DOT: u16 = b'.' as u16;
    const COLON: u16 = b':' as u16;
    let prefixed = |prefix: &str, rest: &[u16]| -> Vec<u16> {
        prefix.encode_utf16().chain(rest.iter().copied()).collect()
    };
    let short = path.len() + 1 < LEGACY_MAX_PATH;
    let as_it_is = match path.as_slice() {
        [] | [SEP, SEP, QUESTION, SEP, ..] | [SEP, QUESTION, QUESTION, SEP, ..] => true,
        [drive, COLON] | [drive, COLON, SEP | ALT_SEP, ..] => {
            short && *drive != SEP && *drive != ALT_SEP
        }
        [SEP | ALT_SEP, SEP | ALT_SEP, ..] => short,
        _ => false,
    };
    if as_it_is {
        return path;
    }
    let Some(absolute) = absolute(&path) else {
        return path;
    };
    if absolute.len() + 1 < LEGACY_MAX_PATH {
        return absolute;
    }
    match absolute.as_slice() {
        [_, COLON, SEP, ..] => prefixed(r"\\?\", &absolute),
        [SEP, SEP, DOT, SEP, rest @ ..] => prefixed(r"\\?\", rest),
        [SEP, SEP, QUESTION, SEP, ..] | [SEP, QUESTION, QUESTION, SEP, ..] => absolute,
        [SEP, SEP, rest @ ..] => prefixed(r"\\?\UNC\", rest),
        _ => absolute,
    }
}

/// The file replaced by the temporary one, which is renamed if there is no file. Checked at each
/// try: without a backup, ReplaceFile can fail with the file gone already and only the temporary one
/// left (ERROR_UNABLE_TO_MOVE_REPLACEMENT), and would then fail again for want of a file.
fn replace_file(temporary: &Path, target: &Path) -> io::Result<()> {
    if matches!(target.try_exists(), Ok(false)) {
        fs::rename(temporary, target)
    } else {
        replace_existing(temporary, target)
    }
}

/// The existing file replaced by the temporary one with ReplaceFile, as .NET File.Replace does: its
/// attributes (e.g. hidden, which a new file would lose) and its permissions are kept; if they
/// cannot be merged (e.g. a file system without them) it is still replaced.
fn replace_existing(temporary: &Path, target: &Path) -> io::Result<()> {
    let replaced = wide_path(target);
    let replacement = wide_path(temporary);
    let ok = unsafe {
        ReplaceFileW(
            replaced.as_ptr(),
            replacement.as_ptr(),
            std::ptr::null(),
            REPLACEFILE_IGNORE_MERGE_ERRORS,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn replace_with_retry(temporary: &Path, target: &Path) -> io::Result<()> {
    for attempt in 0..REPLACE_RETRY_COUNT {
        match replace_file(temporary, target) {
            Ok(()) => return Ok(()),
            Err(err) if attempt + 1 < REPLACE_RETRY_COUNT && is_transient_replace_error(&err) => {
                thread::sleep(REPLACE_RETRY_DELAY);
            }
            Err(err) => return Err(err),
        }
    }
    unreachable!("retry loop returns on last attempt")
}

/// The existing file written in place (opened then truncated, not created again: a hidden file can
/// be opened so, and its attributes stay), or created if it is gone (see replace_file)
fn write_direct(target: &Path, payload: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(target)?;
    file.set_len(0)?;
    file.write_all(payload)?;
    file.sync_all()
}

fn create_temp_file(directory: &Path, target: &Path) -> io::Result<(PathBuf, fs::File)> {
    let target_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("W10Wheel");
    loop {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let suffix = format!("-{}-{sequence}.tmp", std::process::id());
        let max_prefix_units = 255usize.saturating_sub(suffix.len());
        let prefix = truncate_utf16_prefix(target_name, max_prefix_units);
        let temporary = directory.join(format!("{prefix}{suffix}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
}

fn truncate_utf16_prefix(input: &str, max_units: usize) -> &str {
    let mut units = 0usize;
    let mut end = 0usize;
    for (idx, ch) in input.char_indices() {
        let len = ch.len_utf16();
        if units + len > max_units {
            break;
        }
        units += len;
        end = idx + ch.len_utf8();
    }
    &input[..end]
}

fn is_transient_replace_error(err: &io::Error) -> bool {
    // Access denied, sharing or lock violations, and ReplaceFile's own failures to move a file
    // that is open (ERROR_UNABLE_TO_REMOVE_REPLACED, ERROR_UNABLE_TO_MOVE_REPLACEMENT(_2))
    err.kind() == io::ErrorKind::PermissionDenied
        || matches!(err.raw_os_error(), Some(5 | 32 | 33 | 1175 | 1176 | 1177))
}

fn resolve_write_target(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&current)?;
                current = if target.is_absolute() {
                    target
                } else {
                    current
                        .parent()
                        .map_or_else(|| target.clone(), |parent| parent.join(&target))
                };
            }
            Ok(_) => return Ok(current),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from_raw_os_error(ERROR_CANT_RESOLVE_FILENAME))
}

/// The text of a file in the encoding of its BOM (none: UTF-8). An invalid byte is not an error: it
/// is read as U+FFFD, as .NET does.
fn decode_bytes(bytes: &[u8]) -> String {
    // The BOM of UTF-32 LE before that of UTF-16 LE, which it starts with
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE, 0x00, 0x00]) {
        decode_utf32(rest, u32::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0x00, 0x00, 0xFE, 0xFF]) {
        decode_utf32(rest, u32::from_be_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        decode_utf16(rest, u16::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        decode_utf16(rest, u16::from_be_bytes)
    } else {
        let rest = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        String::from_utf8_lossy(rest).into_owned()
    }
}

fn decode_utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> String {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    let mut out: String = char::decode_utf16(chunks.iter().copied().map(read))
        .map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    if !remainder.is_empty() {
        out.push(char::REPLACEMENT_CHARACTER);
    }
    out
}

fn decode_utf32(bytes: &[u8], read: fn([u8; 4]) -> u32) -> String {
    let (chunks, remainder) = bytes.as_chunks::<4>();
    let mut out: String = chunks
        .iter()
        .copied()
        .map(|chunk| char::from_u32(read(chunk)).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    if !remainder.is_empty() {
        out.push(char::REPLACEMENT_CHARACTER);
    }
    out
}

/// The lines of a text, each ended by CRLF, LF or CR, as .NET File.ReadAllLines (str::lines does not
/// end one at a CR alone)
fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                lines.push(text[start..i].to_owned());
                i += if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = i;
            }
            b'\n' => {
                lines.push(text[start..i].to_owned());
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < text.len() {
        lines.push(text[start..].to_owned());
    }
    lines
}

/// Parses a single `key=value` property line, stripping `#` comments.
pub fn parse_line(line: &str) -> Option<(&str, &str)> {
    let without_comment = line.split_once('#').map_or(line, |(before, _)| before).trim();
    let (key, value) = without_comment.split_once('=')?;
    let key = key.trim();
    let value = value.trim();
    if key.is_empty() || key.chars().any(char::is_whitespace) || value.is_empty() {
        return None;
    }
    Some((key, value))
}

pub struct PropertiesFile;

impl PropertiesFile {
    pub fn read_map(path: &Path) -> io::Result<BTreeMap<String, String>> {
        Ok(Self::map_of(&TextFile::read(path)?))
    }

    /// The properties of a text, as read_map reads them
    fn map_of(file: &TextFile) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for line in &file.lines {
            if let Some((key, value)) = parse_line(line) {
                map.insert(key.to_owned(), value.to_owned());
            }
        }
        map
    }

    pub fn store_map(path: &Path, map: &BTreeMap<String, String>) -> io::Result<()> {
        TextFile::write(path, &Self::text_of(map))
    }

    /// A new properties file with all of `map` (sorted)
    fn text_of(map: &BTreeMap<String, String>) -> TextFile {
        TextFile { lines: map.iter().map(|(k, v)| format!("{k}={v}")).collect() }
    }

    /// Updates only `keys` in `path`, preserving existing comments, formatting, unknown keys,
    /// and line order (not the encoding nor the line endings, see TextFile).
    pub fn update_keys(
        path: &Path,
        values: &BTreeMap<String, String>,
        keys: &[String],
    ) -> io::Result<()> {
        let updated = Self::updated(TextFile::read(path)?, values, keys);
        TextFile::write(path, &updated)
    }

    /// `file` with `keys` set to their `values` (see update_keys)
    fn updated(file: TextFile, values: &BTreeMap<String, String>, keys: &[String]) -> TextFile {
        let to_write: HashSet<&str> = keys.iter().map(String::as_str).collect();
        let mut written: HashSet<String> = HashSet::new();

        let mut new_lines: Vec<String> = file
            .lines
            .into_iter()
            .map(|line| match parse_line(&line) {
                Some((k, _)) if to_write.contains(k) => {
                    if let Some(val) = values.get(k) {
                        written.insert(k.to_owned());
                        let comment = match line.find('#') {
                            Some(idx) => format!(" {}", &line[idx..]),
                            None => String::new(),
                        };
                        format!("{k}={val}{comment}")
                    } else {
                        line
                    }
                }
                _ => line,
            })
            .collect();

        for key in keys {
            if written.insert(key.clone())
                && let Some(val) = values.get(key)
            {
                new_lines.push(format!("{key}={val}"));
            }
        }

        TextFile { lines: new_lines }
    }
}

pub fn user_profile_dir() -> io::Result<PathBuf> {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "USERPROFILE"))
}

pub fn profile_path(dir: &Path, name: &str) -> PathBuf {
    if name == DEFAULT_PROFILE {
        dir.join(format!("{PROP_PREFIX}.{PROP_EXT}"))
    } else {
        dir.join(format!("{PROP_PREFIX}.{name}.{PROP_EXT}"))
    }
}

/// The lists of programs of the properties of `name` are in files of their own, beside theirs, one
/// of each kind: .W10Wheel.<ext> (Default), .W10Wheel.<name>.<ext>. Not keys of the properties: a
/// path can have "#", which starts a comment there. Not .txt files, which could be edited by mistake.
pub fn list_path(dir: &Path, kind: ListKind, name: &str) -> PathBuf {
    let ext = kind.ext();
    if name == DEFAULT_PROFILE {
        dir.join(format!("{PROP_PREFIX}.{ext}"))
    } else {
        dir.join(format!("{PROP_PREFIX}.{name}.{ext}"))
    }
}

#[cfg(test)]
fn exclusions_path(dir: &Path, name: &str) -> PathBuf {
    list_path(dir, ListKind::Exclusions, name)
}

fn extract_profile_name(file_name: &str) -> Option<&str> {
    let stem = file_name
        .strip_prefix(".W10Wheel.")?
        .strip_suffix(".properties")?;
    if stem.is_empty() || stem.starts_with("--") || is_default_name(stem) {
        return None;
    }
    Some(stem)
}

/// The names of the properties in the folder, but Default, sorted without case as Windows compares
/// the names of files (those that differ only in case, in a case-sensitive folder: by ordinal).
/// None if the folder cannot be read.
pub fn list_profiles(dir: &Path) -> Vec<String> {
    read_profiles(dir).unwrap_or_default()
}

fn read_profiles(dir: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = extract_profile_name(name.to_str()?)?;
            // As profile_exists: also a symbolic link to a file (its file_type is not a file)
            entry.path().is_file().then(|| name.to_owned())
        })
        .collect();
    names.sort_by_cached_key(|name| (ntfs_upcase_utf16(name), name.clone()));
    Ok(names)
}

pub fn profile_exists(dir: &Path, name: &str) -> bool {
    profile_path(dir, name).is_file()
}

/// Default, whatever its case: no other properties can have this name (extract_profile_name,
/// validate_profile_name)
fn is_default_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_PROFILE)
}

/// The one of the properties in the folder that is `name`: as it is, else as Windows compares the
/// names of files (its case)
fn pick_profile_name(dir: &Path, name: &str) -> Option<String> {
    let names = list_profiles(dir);
    let upcased = ntfs_upcase_utf16(name);
    names
        .iter()
        .find(|n| n.as_str() == name)
        .or_else(|| names.iter().find(|n| ntfs_upcase_utf16(n) == upcased))
        .cloned()
}

/// The name of properties as in the list of their files, None if it is not in it: for a name got
/// from another program (--sendLoadProp), which may be less trusted than W10Wheel run as
/// administrator. No path is made of it: one with ..\ in it would be that of a file elsewhere.
/// Default always exists, as in find_profile_name, even with no folder (ConfigStore::dir).
pub fn find_listed_profile(dir: Option<&Path>, name: &str) -> Option<String> {
    if is_default_name(name) {
        return Some(DEFAULT_PROFILE.to_owned());
    }
    pick_profile_name(dir?, name)
}

/// The name of existing properties as in their file name, `name` in any case (e.g. typed as an
/// argument), compared as Windows compares the names of files: one it finds (profile_exists) is then
/// the one listed. None if they do not exist. Default always exists (its file is not written until
/// a setting is changed), and is found in any case too: never a file of that name, which is not
/// listed (extract_profile_name).
pub fn find_profile_name(dir: &Path, name: &str) -> Option<String> {
    if is_default_name(name) {
        return Some(DEFAULT_PROFILE.to_owned());
    }
    if !profile_exists(dir, name) {
        return None;
    }
    pick_profile_name(dir, name).or_else(|| Some(name.to_owned()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileNameError {
    LeadingOrTrailingSpaces,
    StartsWithDoubleDash,
    ReservedDefault,
    InvalidChars,
    AlreadyExists,
}

pub fn validate_profile_name(name: &str) -> Result<(), ProfileNameError> {
    if name.trim().is_empty() || name.trim() != name {
        return Err(ProfileNameError::LeadingOrTrailingSpaces);
    }
    if name.starts_with("--") {
        return Err(ProfileNameError::StartsWithDoubleDash);
    }
    if is_default_name(name) {
        return Err(ProfileNameError::ReservedDefault);
    }
    if name
        .chars()
        .any(|c| (c as u32) < 32 || INVALID_FILE_CHARS.contains(c))
    {
        return Err(ProfileNameError::InvalidChars);
    }
    Ok(())
}

pub fn validate_new_profile_name(dir: &Path, name: &str) -> Result<(), ProfileNameError> {
    validate_profile_name(name)?;
    if profile_exists(dir, name) {
        return Err(ProfileNameError::AlreadyExists);
    }
    Ok(())
}

/// The properties file of new properties (ConfigStore::add_profile), held open from its creation
/// until the Add is done. Created only if there is none (create_new): a file made there by another
/// program since the name was checked is not replaced (an AlreadyExists error), as .NET File.Copy
/// fails. Written whole at once with its final contents, through this handle, which shares nothing:
/// while it is held, no other program can open the file at all, so none can write, replace, rename
/// or delete it, and the file written, and the one deleted if the Add fails (discard), is always
/// this one. Not even reading is shared (nothing needs it: the Add loads what it wrote from
/// memory): a program reading it could map it into memory, and Windows does not delete a file
/// mapped so, which would leave the file of a failed Add behind, its name taken.
struct NewProfileFile {
    file: fs::File,
}

impl NewProfileFile {
    fn create(path: &Path, contents: &[u8]) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;

        let file = OpenOptions::new()
            // write: needed by OpenOptions for create_new (the access is access_mode)
            .write(true)
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .share_mode(0)
            .create_new(true)
            .open(path)?;
        let mut new = Self { file };
        let written = new.file.write_all(contents).and_then(|()| new.file.sync_all());
        if let Err(err) = written {
            let _ = new.discard();
            return Err(err);
        }
        Ok(new)
    }

    /// The Add failed: this file (not whatever is at its path) is deleted when the handle closes
    fn discard(self) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;

        let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        let ok = unsafe {
            SetFileInformationByHandle(
                self.file.as_raw_handle(),
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub fn delete_profile(dir: &Path, name: &str) -> io::Result<()> {
    if name == DEFAULT_PROFILE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Default profile cannot be deleted.",
        ));
    }
    fs::remove_file(profile_path(dir, name))?;
    // The properties are deleted: their lists of programs that cannot be deleted (e.g. the file
    // locked) are not an error, as in .NET (Ctx.deleteProperties). Else the deletion would stop
    // halfway, with the properties gone and still selected. A file left is a leftover that is
    // never loaded (no properties of its name), and replaced if properties of this name are added
    // again (ConfigStore::add_profile).
    for kind in ListKind::ALL {
        let _ = fs::remove_file(list_path(dir, kind, name));
    }
    Ok(())
}

/// The lists of programs of the properties as read from their files, in the order of
/// ListKind::ALL
type ReadLists = [io::Result<ProgramList>; ListKind::ALL.len()];

fn read_lists(dir: &Path, name: &str) -> ReadLists {
    ListKind::ALL.map(|kind| ProgramListFile::read(&list_path(dir, kind, name), kind))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreStatus {
    PropertiesUnreadableNotSaved,
    PropertiesSaveFailed,
    ListUnreadableNotSaved(ListKind),
    ListSaveFailed(ListKind),
    PropertiesReadFailed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartupLoadReport {
    pub missing_profile: Option<String>,
}

/// What is known of a file of the selected properties (the properties, or a list of programs)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FileState {
    /// Read at the load: its changes are stored. Not read (an error, or no settings folder): they
    /// are not, so that a file that could not be read is not overwritten.
    loaded: bool,
    /// Why it could not be read: at the load, or at a Reload that failed after it
    load_error: Option<String>,
    /// Why the last store failed
    store_error: Option<String>,
}

impl FileState {
    fn loaded() -> Self {
        Self {
            loaded: true,
            ..Self::default()
        }
    }

    fn unreadable(error: impl Into<String>) -> Self {
        Self {
            load_error: Some(error.into()),
            ..Self::default()
        }
    }

    /// Why its changes are not stored: the error of the store, else of the load
    fn reason(&self) -> Option<&str> {
        self.store_error.as_deref().or(self.load_error.as_deref())
    }
}

/// A list of programs of the selected properties: as it runs, and as it was read from its file or
/// last stored (written when they differ)
#[derive(Clone, Debug, Default)]
struct ListState {
    list: ProgramList,
    stored: ProgramList,
    file: FileState,
    /// Written at the next store even if unchanged (reset_to_defaults: a file made meanwhile
    /// outside W10Wheel is replaced)
    rewrite: bool,
}

impl ListState {
    /// Its changes are not stored yet (or could not be), or it is to be written again (rewrite:
    /// reset_to_defaults, whose store failed)
    fn unstored(&self) -> bool {
        self.rewrite || self.list != self.stored
    }

    /// Its defaults, as stored (no file to read: the folder of the settings unknown)
    fn defaults(kind: ListKind) -> Self {
        let list = kind.defaults().clone();
        Self { stored: list.clone(), list, ..Default::default() }
    }
}

/// Manages active settings, profile switching, partial persistence, and read/write error states.
pub struct ConfigStore {
    dir: Option<PathBuf>,
    selected: String,
    config: Config,
    custom_table: CustomTableState,
    /// The values of the custom table as read (customAccelThreshold, customAccelMultiplier): an
    /// invalid one is edited from them
    custom_read: [Option<String>; 2],
    /// The lists of programs, in the order of ListKind::ALL
    lists: [ListState; ListKind::ALL.len()],
    system_lang: UiLanguage,
    /// The properties file
    properties_file: FileState,
    stored_map: BTreeMap<String, String>,
}

impl ConfigStore {
    pub fn open_user(system_lang: UiLanguage) -> io::Result<Self> {
        let dir = user_profile_dir()?;
        Ok(Self::open_in(dir, system_lang))
    }

    pub fn open_in(dir: PathBuf, system_lang: UiLanguage) -> Self {
        let config = Config::default_for_language(system_lang);
        let stored_map = config.to_property_map();
        Self {
            dir: Some(dir),
            selected: DEFAULT_PROFILE.to_owned(),
            config,
            custom_table: CustomTableState::NotWritten,
            custom_read: Default::default(),
            lists: Default::default(),
            system_lang,
            properties_file: FileState::default(),
            stored_map,
        }
    }

    pub fn session_only(system_lang: UiLanguage, error: impl Into<String>) -> Self {
        let config = Config::default_for_language(system_lang);
        let stored_map = config.to_property_map();
        Self {
            dir: None,
            selected: DEFAULT_PROFILE.to_owned(),
            config,
            custom_table: CustomTableState::NotWritten,
            custom_read: Default::default(),
            system_lang,
            properties_file: FileState::unreadable(error),
            lists: ListKind::ALL.map(ListState::defaults),
            stored_map,
        }
    }

    /// The language of the UI: the messages of the errors are in it
    fn lang(&self) -> UiLanguage {
        self.config.ui_language
    }

    fn no_dir_error(&self) -> io::Error {
        io::Error::new(
            io::ErrorKind::NotFound,
            crate::locale::tr(self.lang(), "The settings folder is not available"),
        )
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    pub fn selected_profile(&self) -> &str {
        &self.selected
    }

    /// The names of the properties to choose from (the settings window, the tray menu), Default
    /// first. Only it and the selected ones if the folder cannot be read. Not the selected ones if
    /// their file has been deleted outside W10Wheel.
    pub fn profile_names(&self) -> Vec<String> {
        let others = match &self.dir {
            Some(dir) => read_profiles(dir).unwrap_or_else(|_| {
                let selected = Some(self.selected.clone());
                selected.into_iter().filter(|name| name != DEFAULT_PROFILE).collect()
            }),
            None => Vec::new(),
        };
        std::iter::once(DEFAULT_PROFILE.to_owned()).chain(others).collect()
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }

    pub fn custom_table(&self) -> &CustomTableState {
        &self.custom_table
    }

    /// The custom table made in the settings (valid: checked there), as a load of its lines
    /// applies it: stored with the settings (current_map)
    pub fn set_custom_table(&mut self, thresholds: Vec<i32>, multipliers: Vec<f64>) {
        debug_assert!(!thresholds.is_empty() && crate::config::check_custom_table(&thresholds, &multipliers).is_none());
        self.custom_table = CustomTableState::Loaded { thresholds, multipliers };
    }

    /// The custom table as texts (the thresholds, the multipliers), to be edited: as it is used,
    /// or its numbers as read if it is not valid (to be fixed). None if not written.
    pub fn custom_table_texts(&self) -> Option<(Vec<String>, Vec<String>)> {
        match &self.custom_table {
            CustomTableState::NotWritten => None,
            CustomTableState::Loaded { thresholds, multipliers } => Some((
                thresholds.iter().map(i32::to_string).collect(),
                multipliers.iter().map(|&d| crate::config::multiplier_text(d)).collect(),
            )),
            CustomTableState::Invalid(_) => {
                let split = |value: &Option<String>| -> Vec<String> {
                    value.as_deref().map_or_else(Vec::new, |v| {
                        v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
                    })
                };
                Some((split(&self.custom_read[0]), split(&self.custom_read[1])))
            }
        }
    }

    /// The settings as they are written in the properties: the custom table too, if it is valid.
    /// Its lines as they were read are not written again (the same numbers as stored_map has them,
    /// see apply_properties), only when it is set (set_custom_table). Not valid or not written:
    /// the lines of the file stay as they are.
    fn current_map(&self) -> BTreeMap<String, String> {
        let mut map = self.config.to_property_map();
        if let CustomTableState::Loaded { thresholds, multipliers } = &self.custom_table {
            let (t, m) = crate::config::format_custom_table(thresholds, multipliers);
            map.insert(keys::CUSTOM_ACCEL_THRESHOLD.to_owned(), t);
            map.insert(keys::CUSTOM_ACCEL_MULTIPLIER.to_owned(), m);
        }
        map
    }

    pub fn list(&self, kind: ListKind) -> &ProgramList {
        &self.lists[kind.index()].list
    }

    pub fn list_mut(&mut self, kind: ListKind) -> &mut ProgramList {
        &mut self.lists[kind.index()].list
    }

    pub fn exclusions(&self) -> &ProgramList {
        self.list(ListKind::Exclusions)
    }

    pub fn exclusions_mut(&mut self) -> &mut ProgramList {
        self.list_mut(ListKind::Exclusions)
    }

    pub fn is_loaded(&self) -> bool {
        self.properties_file.loaded
    }

    pub fn list_loaded(&self, kind: ListKind) -> bool {
        self.lists[kind.index()].file.loaded
    }

    pub fn load_error(&self) -> Option<&str> {
        self.properties_file.load_error.as_deref()
    }

    pub fn store_error(&self) -> Option<&str> {
        self.properties_file.store_error.as_deref()
    }

    pub fn list_load_error(&self, kind: ListKind) -> Option<&str> {
        self.lists[kind.index()].file.load_error.as_deref()
    }

    pub fn list_store_error(&self, kind: ListKind) -> Option<&str> {
        self.lists[kind.index()].file.store_error.as_deref()
    }

    /// The lists whose errors are told: those whose changes are left first (not one only not
    /// read, unchanged), each in the order of ListKind::ALL
    fn lists_unstored_first(&self) -> impl Iterator<Item = (ListKind, &ListState)> {
        let unstored = |s: &ListState| s.unstored();
        let all = ListKind::ALL.into_iter().map(|kind| (kind, &self.lists[kind.index()]));
        all.clone()
            .filter(move |(_, s)| unstored(s))
            .chain(all.filter(move |(_, s)| !unstored(s)))
    }

    /// Why the changes left unsaved could not be saved (has_unsaved_changes), as .NET tells it when
    /// asking before they are lost (Ctx.confirmUnstoredLoss): the error of the settings first if
    /// settings are left (that of the store, else of the load), else of the lists of programs
    pub fn unsaved_reason(&self) -> Option<&str> {
        let settings_unsaved = !changed_keys(&self.current_map(), &self.stored_map).is_empty();
        let of_settings = self.properties_file.reason();
        let of_lists = self.lists_unstored_first().find_map(|(_, s)| s.file.reason());
        if settings_unsaved {
            of_settings.or(of_lists)
        } else {
            of_lists.or(of_settings)
        }
    }

    pub fn has_unsaved_changes(&self) -> bool {
        !changed_keys(&self.current_map(), &self.stored_map).is_empty()
            || self.lists.iter().any(ListState::unstored)
    }

    pub fn store_status(&self) -> Option<StoreStatus> {
        let properties = &self.properties_file;
        let of_lists = self.lists_unstored_first().find_map(|(kind, s)| {
            if !s.file.loaded {
                Some(StoreStatus::ListUnreadableNotSaved(kind))
            } else if s.file.store_error.is_some() {
                Some(StoreStatus::ListSaveFailed(kind))
            } else {
                None
            }
        });
        if !properties.loaded {
            Some(StoreStatus::PropertiesUnreadableNotSaved)
        } else if properties.store_error.is_some() {
            Some(StoreStatus::PropertiesSaveFailed)
        } else if of_lists.is_some() {
            of_lists
        } else if properties.load_error.is_some() {
            Some(StoreStatus::PropertiesReadFailed)
        } else {
            None
        }
    }

    pub fn load_startup(&mut self, requested_profile: Option<&str>) -> StartupLoadReport {
        let mut report = StartupLoadReport::default();
        let Some(dir) = self.dir.clone() else {
            return report;
        };

        let target = match requested_profile {
            Some(req) => match find_profile_name(&dir, req) {
                Some(resolved) => resolved,
                None => {
                    report.missing_profile = Some(req.to_owned());
                    DEFAULT_PROFILE.to_owned()
                }
            },
            None => DEFAULT_PROFILE.to_owned(),
        };

        self.selected = target;
        self.load_selected();
        report
    }

    /// At startup: the selected properties as their file is now. If it cannot be read (or is gone,
    /// but for Default), the settings are the defaults, not stored; the lists of programs have
    /// files of their own.
    pub fn load_selected(&mut self) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let target = self.selected.clone();
        // The error in the language of the defaults, which run then: that of the dialog telling it
        match read_profile_map(&dir, &target, self.system_lang) {
            Ok(map) => self.apply_properties(&map),
            Err(err) => {
                let config = Config::default_for_language(self.system_lang);
                self.stored_map = config.to_property_map();
                self.config = config;
                self.custom_table = CustomTableState::NotWritten;
                self.custom_read = Default::default();
                self.properties_file = FileState::unreadable(err.to_string());
            }
        }
        let lists = read_lists(&dir, &target);
        self.apply_lists(lists, false);
    }

    pub fn store(&mut self) -> io::Result<()> {
        let Some(dir) = self.dir.clone() else {
            return Ok(());
        };

        let prop_result = if self.properties_file.loaded {
            self.store_properties(&dir)
        } else {
            Ok(())
        };
        let mut lists_result = Ok(());
        for kind in ListKind::ALL {
            if self.list_loaded(kind) {
                lists_result = lists_result.and(self.store_list(&dir, kind));
            }
        }
        prop_result.and(lists_result)
    }

    /// Only the settings changed are written, in the file as it is now. The file of Default not
    /// found is written with all the settings once one has changed (the first store), not before
    /// (e.g. switched to other properties, nothing changed).
    fn store_properties(&mut self, dir: &Path) -> io::Result<()> {
        let path = profile_path(dir, &self.selected);
        let current = self.current_map();
        let changed = changed_keys(&current, &self.stored_map);
        let exists = path.exists();

        let result = if changed.is_empty() {
            Ok(())
        } else if exists {
            PropertiesFile::update_keys(&path, &current, &changed)
        } else if self.selected == DEFAULT_PROFILE {
            PropertiesFile::store_map(&path, &current)
        } else {
            Err(not_found_error(self.lang(), &self.selected))
        };

        match result {
            Ok(()) => {
                self.stored_map = current;
                self.properties_file.store_error = None;
                Ok(())
            }
            Err(err) => {
                self.properties_file.store_error = Some(err.to_string());
                Err(err)
            }
        }
    }

    /// A list written whole if it has changed, or deleted if it is its defaults
    fn store_list(&mut self, dir: &Path, kind: ListKind) -> io::Result<()> {
        let missing = !profile_path(dir, &self.selected).exists() && self.selected != DEFAULT_PROFILE;
        let not_found = missing.then(|| not_found_error(self.lang(), &self.selected));
        let path = list_path(dir, kind, &self.selected);
        let state = &mut self.lists[kind.index()];
        if !state.unstored() {
            state.file.store_error = None;
            return Ok(());
        }
        if let Some(err) = not_found {
            state.file.store_error = Some(err.to_string());
            return Err(err);
        }

        match ProgramListFile::write(&path, kind, &state.list) {
            Ok(()) => {
                state.stored = state.list.clone();
                state.rewrite = false;
                state.file.store_error = None;
                Ok(())
            }
            Err(err) => {
                state.file.store_error = Some(err.to_string());
                Err(err)
            }
        }
    }

    pub fn reload(&mut self) -> io::Result<()> {
        let Some(dir) = self.dir.clone() else {
            return Err(self.no_dir_error());
        };
        let name = self.selected.clone();
        let map = match read_profile_map(&dir, &name, self.lang()) {
            Ok(map) => map,
            Err(err) => {
                // The properties running are kept, and their changes still stored
                self.properties_file.load_error = Some(err.to_string());
                return Err(err);
            }
        };
        // The lists of programs that cannot be read (e.g. the file locked) do not keep the
        // properties from being loaded: those running are kept (see apply_loaded)
        let lists = read_lists(&dir, &name);
        self.apply_loaded(name, &map, lists);
        Ok(())
    }

    pub fn switch_profile(&mut self, name: &str) -> io::Result<()> {
        let Some(dir) = self.dir.clone() else {
            return Err(self.no_dir_error());
        };
        let map = read_profile_map(&dir, name, self.lang())?;
        let lists = read_lists(&dir, name);
        self.apply_loaded(name.to_owned(), &map, lists);
        Ok(())
    }

    pub fn add_profile(&mut self, name: &str) -> io::Result<()> {
        let Some(dir) = self.dir.clone() else {
            return Err(self.no_dir_error());
        };
        validate_new_profile_name(&dir, name).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                crate::locale::tr(self.lang(), crate::locale::profile_name_error_key(err)),
            )
        })?;

        let _ = self.store();
        let src_path = profile_path(&dir, &self.selected);
        let dest_path = profile_path(&dir, name);
        let current = self.current_map();
        let all_keys: Vec<String> = current.keys().cloned().collect();

        // The new properties, complete before their file is made: a copy of the selected ones
        // (their comments, their other keys, e.g. the custom table) with the settings running,
        // or all the settings if they have no file
        let contents = match TextFile::read(&src_path) {
            Ok(src) => PropertiesFile::updated(src, &current, &all_keys),
            Err(err) if err.kind() == io::ErrorKind::NotFound => PropertiesFile::text_of(&current),
            Err(err) => return Err(err),
        };

        // Made with them, and held until the Add is done (see NewProfileFile). Made by another
        // program since the name was checked: not replaced, the Add fails as for a name that exists
        let lang = self.lang();
        let new_file = NewProfileFile::create(&dest_path, &contents.to_bytes()).map_err(|err| {
            if err.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    crate::locale::tr(
                        lang,
                        crate::locale::profile_name_error_key(ProfileNameError::AlreadyExists),
                    ),
                )
            } else {
                err
            }
        })?;

        // The lists of programs running, always, as .NET (Ctx.addProperties): a list file of this
        // name without its properties is a leftover of earlier properties (e.g. deleted while the
        // file was locked, see delete_profile, or outside W10Wheel). It is replaced by the list,
        // or deleted if it is its defaults, so that it does not come back as the list of the new
        // properties. Each written whole or not at all (the old one stays).
        for kind in ListKind::ALL {
            let path = list_path(&dir, kind, name);
            if let Err(err) = ProgramListFile::write(&path, kind, self.list(kind)) {
                // Not left half made: the properties file made by this Add is deleted (that file,
                // held since: nothing else can be at its path), they can be added again. A list
                // written is left: it is replaced if properties of this name are added again.
                let _ = new_file.discard();
                return Err(err);
            }
        }
        drop(new_file);

        // Loaded from what was written, not read again from the files (released now)
        let map = PropertiesFile::map_of(&contents);
        let lists = ListKind::ALL.map(|kind| Ok(self.list(kind).clone()));
        self.apply_loaded(name.to_owned(), &map, lists);
        Ok(())
    }

    pub fn delete_profile(&mut self, name: &str) -> io::Result<()> {
        if name == DEFAULT_PROFILE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                crate::locale::tr(self.lang(), "Default properties cannot be deleted"),
            ));
        }
        let Some(dir) = self.dir.clone() else {
            return Err(self.no_dir_error());
        };

        // Ensure Default properties can still be read before deleting the profile (its lists of
        // programs that cannot be read are none until they can, as at startup)
        let default_map = read_profile_map(&dir, DEFAULT_PROFILE, self.lang())?;
        let default_lists = read_lists(&dir, DEFAULT_PROFILE);
        delete_profile(&dir, name)?;
        self.apply_loaded(DEFAULT_PROFILE.to_owned(), &default_map, default_lists);
        Ok(())
    }

    /// The keyboard hook could not be installed: the keyboard trigger is turned off, as the
    /// settings dialog then shows. `on_load`: it was installed for a load of the properties
    /// (startup, Reload, switching...): the file is not changed for it (the hook is tried again at
    /// the next load or startup), as .NET does. Otherwise the user turned it on and it failed:
    /// stored as off by the next store, as any change.
    pub fn turn_off_keyboard_hook(&mut self, on_load: bool) {
        self.config.keyboard_hook = false;
        if on_load {
            self.stored_map.insert(
                crate::config::keys::KEYBOARD_HOOK.to_owned(),
                false.to_string(),
            );
        }
    }

    pub fn reset_to_defaults(&mut self) -> io::Result<()> {
        let lang = self.config.ui_language;
        self.config = Config::default_for_language(lang);
        // All the settings written (one edited in the file and not reloaded would stay), the
        // other lines of the file kept. Not the custom table, which is kept (not a setting reset):
        // written only if it has been set since it was stored, else its lines stay as they are
        // (e.g. edited in the file and not reloaded).
        self.stored_map.retain(|k, _| CUSTOM_TABLE_KEYS.contains(&k.as_str()));
        // The lists back to their defaults (no program excluded): their files deleted, also if a
        // list was as its defaults (the file may have been made since it was read)
        for kind in ListKind::ALL {
            let state = &mut self.lists[kind.index()];
            state.list = kind.defaults().clone();
            state.rewrite = true;
        }
        self.store()
    }

    /// The properties of `name` applied as read (`map`), with their lists of programs. If one
    /// could not be read: at a Reload (the same properties) the list running is kept, with its
    /// changes not stored yet, as .NET does (Ctx.loadList); else (switching) there are none. Its
    /// changes are not stored until the file can be read again (list_loaded).
    fn apply_loaded(&mut self, name: String, map: &BTreeMap<String, String>, lists: ReadLists) {
        let same_profile = self.selected == name;
        self.selected = name;
        self.apply_properties(map);
        self.apply_lists(lists, same_profile);
    }

    /// The properties as read (`map`): running, and stored from now
    fn apply_properties(&mut self, map: &BTreeMap<String, String>) {
        let (config, custom_table) = Config::from_property_map(map, self.system_lang);
        self.config = config;
        self.custom_table = custom_table;
        self.custom_read = CUSTOM_TABLE_KEYS.map(|k| map.get(k).cloned());
        self.stored_map = self.current_map();
        self.properties_file = FileState::loaded();
    }

    /// The lists of programs as read, each none if it could not be: not stored then. With
    /// `keep_running` (a Reload of the same properties), the list running is kept instead, with
    /// its changes and the error of its last store.
    fn apply_lists(&mut self, lists: ReadLists, keep_running: bool) {
        for (state, read) in self.lists.iter_mut().zip(lists) {
            match read {
                Ok(list) => {
                    *state = ListState {
                        stored: list.clone(),
                        list,
                        file: FileState::loaded(),
                        rewrite: false,
                    };
                }
                Err(err) if keep_running => {
                    state.file.loaded = false;
                    state.file.load_error = Some(err.to_string());
                }
                Err(err) => {
                    *state = ListState {
                        file: FileState::unreadable(err.to_string()),
                        ..ListState::default()
                    };
                }
            }
        }
    }
}

/// Other properties than Default that do not exist (e.g. renamed or deleted outside W10Wheel), in
/// the language of the UI, as .NET says it ("Properties does not exist: name")
fn not_found_error(lang: UiLanguage, name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{}: {name}", crate::locale::tr(lang, "Properties does not exist")),
    )
}

fn read_profile_map(
    dir: &Path,
    name: &str,
    lang: UiLanguage,
) -> io::Result<BTreeMap<String, String>> {
    let path = profile_path(dir, name);
    match PropertiesFile::read_map(&path) {
        Ok(map) => Ok(map),
        Err(err) if err.kind() == io::ErrorKind::NotFound && name == DEFAULT_PROFILE => {
            Ok(BTreeMap::new())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(not_found_error(lang, name)),
        Err(err) => Err(err),
    }
}

/// The keys of the custom table in the properties
const CUSTOM_TABLE_KEYS: [&str; 2] = [keys::CUSTOM_ACCEL_THRESHOLD, keys::CUSTOM_ACCEL_MULTIPLIER];
const REVERSE_KEYS: [&str; 2] = [keys::REVERSE_SCROLL, keys::REVERSE_HORIZONTAL_SCROLL];

/// The settings changed since they were loaded or stored. Some together, also if only one has
/// changed: the thresholds and the multipliers of the custom table, one written alone could be of
/// another length than the other in the file (e.g. a row added there, and the multipliers changed in
/// W10Wheel); the two reverse scrolls, the vertical one written alone would change the horizontal one
/// too in a file without it.
fn changed_keys(
    current: &BTreeMap<String, String>,
    stored: &BTreeMap<String, String>,
) -> Vec<String> {
    let is_changed = |k: &str| current.contains_key(k) && stored.get(k) != current.get(k);
    let is_with_changed = |k: &str| {
        [CUSTOM_TABLE_KEYS, REVERSE_KEYS]
            .iter()
            .any(|together| together.contains(&k) && together.iter().any(|&other| is_changed(other)))
    };
    current
        .keys()
        .filter(|k| is_changed(k) || is_with_changed(k))
        .cloned()
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::windows::fs::{OpenOptionsExt, symlink_file};

    use super::*;
    use crate::config::{Trigger, keys};

    #[test]
    fn parse_line_handles_comments_equals_spaces_and_blanks() {
        assert_eq!(parse_line("# comment"), None);
        assert_eq!(parse_line("   "), None);
        assert_eq!(parse_line("=value"), None);
        assert_eq!(parse_line("bad key = value"), None);
        assert_eq!(parse_line("horizontalScroll = # empty"), None);
        assert_eq!(
            parse_line("  horizontalScroll = True # trailing comment"),
            Some(("horizontalScroll", "True"))
        );
        assert_eq!(
            parse_line("customAccelThreshold = 1, 2, 3"),
            Some(("customAccelThreshold", "1, 2, 3"))
        );
        assert_eq!(
            parse_line("extra = a=b=c # comment"),
            Some(("extra", "a=b=c"))
        );
    }

    /// `text` as a file in each encoding read: with its BOM, and UTF-8 also without one
    pub(crate) fn in_all_encodings(text: &str) -> [Vec<u8>; 6] {
        let with_bom = format!("\u{FEFF}{text}");
        let utf16 = |to: fn(u16) -> [u8; 2]| with_bom.encode_utf16().flat_map(to).collect();
        let utf32 = |to: fn(u32) -> [u8; 4]| with_bom.chars().flat_map(|c| to(c as u32)).collect();
        [
            text.as_bytes().to_vec(),
            with_bom.clone().into_bytes(),
            utf16(u16::to_le_bytes),
            utf16(u16::to_be_bytes),
            utf32(u32::to_le_bytes),
            utf32(u32::to_be_bytes),
        ]
    }

    #[test]
    fn a_file_is_read_in_the_encoding_of_its_bom_with_any_line_endings() {
        let lines = ["# 日本語 😀", "a=1", "", "b=2"];
        for newline in ["\r\n", "\n", "\r"] {
            // The last line ended or not: the same lines
            for text in [lines.join(newline), lines.join(newline) + newline] {
                for bytes in in_all_encodings(&text) {
                    assert_eq!(TextFile::from_bytes(&bytes).lines, lines, "{bytes:02X?}");
                }
            }
        }
        // Mixed
        assert_eq!(TextFile::from_bytes(b"a\rb\n\r\nc\n\rd").lines, ["a", "b", "", "c", "", "d"]);
        // No line, whatever the BOM
        for bytes in in_all_encodings("") {
            assert!(TextFile::from_bytes(&bytes).lines.is_empty());
        }
    }

    #[test]
    fn invalid_bytes_are_replaced_not_an_error() {
        let lines = |bytes: &[u8]| TextFile::from_bytes(bytes).lines;
        assert_eq!(lines(b"# \xFF\na=1\n"), ["# \u{FFFD}", "a=1"]);
        // A lone surrogate, and a file cut in the middle of a unit
        assert_eq!(lines(b"\xFF\xFE\x00\xD8a\x00b"), ["\u{FFFD}a\u{FFFD}"]);
        assert_eq!(lines(b"\x00\x00\xFE\xFF\x00\x11\x00\x00\x00\x00\x00a\x00"), ["\u{FFFD}a\u{FFFD}"]);
    }

    #[test]
    fn an_update_writes_utf8_without_a_bom_in_crlf_and_keeps_the_other_lines() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        let initial = "\
# 日本語コメント

customKey = keep=me # keep unknown
horizontalScroll = true # keep inline
customAccelThreshold = 1, 5, 10
customAccelMultiplier = 1.0, 2.0, 3.0
horizontalScroll = false # duplicate also updated
";
        let updated = "\
# 日本語コメント

customKey = keep=me # keep unknown
horizontalScroll=true # keep inline
customAccelThreshold = 1, 5, 10
customAccelMultiplier = 1.0, 2.0, 3.0
horizontalScroll=true # duplicate also updated
reverseScroll=true
";
        let values = BTreeMap::from([
            (keys::HORIZONTAL_SCROLL.to_owned(), "true".to_owned()),
            (keys::REVERSE_SCROLL.to_owned(), "true".to_owned()),
        ]);

        for newline in ["\r\n", "\n", "\r"] {
            for bytes in in_all_encodings(&initial.replace('\n', newline)) {
                fs::write(&path, &bytes)?;
                PropertiesFile::update_keys(
                    &path,
                    &values,
                    &[keys::HORIZONTAL_SCROLL.into(), keys::REVERSE_SCROLL.into()],
                )?;
                assert_eq!(fs::read(&path)?, updated.replace('\n', "\r\n").as_bytes());
            }
        }
        Ok(())
    }

    #[test]
    fn a_file_is_converted_only_when_a_setting_is_stored_or_properties_are_added() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        let work = profile_path(dir.path(), "Work");
        for bytes in in_all_encodings("# 日本語コメント\ncustomKey = 1\nreverseScroll = true\n") {
            fs::write(&path, &bytes)?;
            let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
            store.load_startup(None);
            assert!(store.config.reverse_scroll);
            // Read, nothing changed: left as it is
            store.store()?;
            assert_eq!(fs::read(&path)?, bytes);

            store.add_profile("Work")?;
            // The file copied from is still as it was
            assert_eq!(fs::read(&path)?, bytes);
            let check = |path: &Path, start: &str| -> io::Result<()> {
                let text = String::from_utf8(fs::read(path)?).unwrap();
                assert!(text.starts_with(start), "{text}");
                assert!(text.ends_with("\r\n"));
                assert!(!text.replace("\r\n", "").contains(['\r', '\n']));
                Ok(())
            };
            check(&work, "# 日本語コメント\r\ncustomKey = 1\r\nreverseScroll=true\r\n")?;

            store.switch_profile(DEFAULT_PROFILE)?;
            store.config.reverse_scroll = false;
            store.store()?;
            check(&path, "# 日本語コメント\r\ncustomKey = 1\r\nreverseScroll=false\r\n")?;
            fs::remove_file(&work)?;
        }
        Ok(())
    }

    #[test]
    fn write_rejects_readonly_and_cleans_up_temp_when_locked() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let ro_path = dir.path().join("ro.properties");
        let mut map = BTreeMap::new();
        map.insert("a".into(), "1".into());
        PropertiesFile::store_map(&ro_path, &map)?;

        let mut perms = fs::metadata(&ro_path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro_path, perms)?;

        map.insert("a".into(), "2".into());
        let ro_err = PropertiesFile::store_map(&ro_path, &map).unwrap_err();
        assert_eq!(ro_err.kind(), io::ErrorKind::PermissionDenied);

        #[allow(clippy::permissions_set_readonly_false)]
        {
            let mut perms = fs::metadata(&ro_path)?.permissions();
            perms.set_readonly(false);
            fs::set_permissions(&ro_path, perms)?;
        }

        let locked_path = dir.path().join("locked.properties");
        PropertiesFile::store_map(&locked_path, &map)?;
        let original = fs::read(&locked_path)?;
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked_path)?;
        map.insert("a".into(), "3".into());
        assert!(PropertiesFile::store_map(&locked_path, &map).is_err());
        drop(lock);

        assert_eq!(fs::read(&locked_path)?, original);
        assert_eq!(fs::read_dir(dir.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn write_follows_dangling_symlink_when_permitted() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("real.properties");
        let link = dir.path().join("link.properties");
        if symlink_file(&target, &link).is_err() {
            // Symlink creation can require Developer Mode or elevation on Windows.
            return Ok(());
        }
        let mut map = BTreeMap::new();
        map.insert("horizontalScroll".into(), "false".into());
        PropertiesFile::store_map(&link, &map)?;
        assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
        assert!(target.is_file());
        Ok(())
    }

    #[test]
    fn profile_discovery_and_name_validation_match_spec() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join(".W10Wheel.properties"), "")?;
        fs::write(dir.path().join(".W10Wheel.Default.properties"), "")?;
        fs::write(dir.path().join(".W10Wheel.default.properties"), "")?;
        fs::write(dir.path().join(".W10Wheel.--cmd.properties"), "")?;
        fs::write(dir.path().join(".W10Wheel.Gaming.properties"), "")?;
        fs::write(dir.path().join(".W10Wheel.Work.properties"), "")?;
        fs::create_dir(dir.path().join(".W10Wheel.Folder.properties"))?;

        assert_eq!(list_profiles(dir.path()), vec!["Gaming", "Work"]);
        assert_eq!(
            find_profile_name(dir.path(), "gaming"),
            Some("Gaming".to_owned())
        );
        assert_eq!(
            find_profile_name(dir.path(), DEFAULT_PROFILE),
            Some(DEFAULT_PROFILE.to_owned())
        );
        assert_eq!(find_profile_name(dir.path(), "Missing"), None);

        // Default is found whatever its case, not a file of that name (which is not listed)
        fs::write(dir.path().join(".W10Wheel.default.properties"), "scrollLocktime=400\r\n")?;
        for name in ["default", "DEFAULT"] {
            assert!(profile_exists(dir.path(), name));
            assert_eq!(find_profile_name(dir.path(), name).as_deref(), Some(DEFAULT_PROFILE));
            let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
            assert_eq!(store.load_startup(Some(name)).missing_profile, None);
            assert_eq!(store.selected_profile(), DEFAULT_PROFILE);
            assert_eq!(store.config().scroll_locktime, Config::default().scroll_locktime);
        }

        assert_eq!(
            validate_profile_name(" bad"),
            Err(ProfileNameError::LeadingOrTrailingSpaces)
        );
        assert_eq!(
            validate_profile_name("--test"),
            Err(ProfileNameError::StartsWithDoubleDash)
        );
        assert_eq!(
            validate_profile_name("deFaUlt"),
            Err(ProfileNameError::ReservedDefault)
        );
        assert_eq!(
            validate_profile_name("a:b"),
            Err(ProfileNameError::InvalidChars)
        );
        assert_eq!(
            validate_new_profile_name(dir.path(), "Gaming"),
            Err(ProfileNameError::AlreadyExists)
        );
        assert_eq!(validate_new_profile_name(dir.path(), "Custom"), Ok(()));
        Ok(())
    }

    #[test]
    fn a_name_from_another_program_is_looked_up_in_the_list_only() -> io::Result<()> {
        let parent = tempfile::tempdir()?;
        let dir = parent.path().join("user");
        fs::create_dir_all(dir.join(".W10Wheel.sub"))?;
        for name in ["Game", "ゲーム用", "\u{FF21}", "default"] {
            fs::write(profile_path(&dir, name), "")?;
        }
        // Files that a path made of the name would find
        fs::write(parent.path().join("x.properties"), "")?;
        fs::write(dir.join(".W10Wheel.sub").join("y.properties"), "")?;
        let find = |name: &str| find_listed_profile(Some(&dir), name);

        for (name, listed) in [
            ("Game", "Game"),
            ("gAME", "Game"),
            ("ゲーム用", "ゲーム用"),
            ("\u{FF41}", "\u{FF21}"),
            ("Default", "Default"),
            ("default", "Default"),
            ("DEFAULT", "Default"),
        ] {
            assert_eq!(find(name).as_deref(), Some(listed), "{name}");
        }
        assert!(profile_path(&dir, r"sub\..\..\x").is_file());
        for name in ["Missing", "", " ", "Game ", r"sub\..\..\x", r"..\x", r"sub\y", r"sub\..\.W10Wheel.Game", "Gam?"] {
            assert_eq!(find(name), None, "{name}");
        }

        // The folder cannot be read: Default only
        let gone = parent.path().join("gone");
        assert_eq!(find_listed_profile(Some(&gone), "default").as_deref(), Some("Default"));
        assert_eq!(find_listed_profile(Some(&gone), "Game"), None);
        assert_eq!(find_listed_profile(None, "default").as_deref(), Some("Default"));
        assert_eq!(find_listed_profile(None, "Game"), None);
        Ok(())
    }

    #[test]
    fn the_names_to_choose_from_are_default_first_then_those_of_the_files() -> io::Result<()> {
        let parent = tempfile::tempdir()?;
        let dir = parent.path().join("user");
        fs::create_dir(&dir)?;
        let mut store = ConfigStore::open_in(dir.clone(), UiLanguage::En);
        store.load_startup(None);
        assert_eq!(store.profile_names(), ["Default"]);

        for name in ["Test", "Game"] {
            fs::write(profile_path(&dir, name), "")?;
        }
        assert_eq!(store.profile_names(), ["Default", "Game", "Test"]);
        store.switch_profile("Test")?;
        // The selected ones deleted outside W10Wheel are not listed
        fs::remove_file(profile_path(&dir, "Test"))?;
        assert_eq!(store.profile_names(), ["Default", "Game"]);
        // The folder cannot be read: they are
        fs::remove_dir_all(&dir)?;
        assert_eq!(store.profile_names(), ["Default", "Test"]);
        assert_eq!(ConfigStore::session_only(UiLanguage::En, "no folder").profile_names(), ["Default"]);
        Ok(())
    }

    #[test]
    fn default_without_a_file_is_not_made_by_leaving_it_unchanged() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let default_path = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(profile_path(dir.path(), "Game"), "scrollLocktime=400\r\n")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        store.store()?;
        store.switch_profile("Game")?;
        assert_eq!(store.config().scroll_locktime, 400);
        store.store()?;
        store.switch_profile(DEFAULT_PROFILE)?;
        store.store()?;
        assert!(!default_path.exists());

        // A setting changed: all are written
        store.config_mut().scroll_locktime = 300;
        store.store()?;
        let written = PropertiesFile::read_map(&default_path)?;
        assert_eq!(written, store.config().to_property_map());
        Ok(())
    }

    #[test]
    fn properties_that_are_a_link_to_a_file_are_listed() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let others = tempfile::tempdir()?;
        let target = others.path().join("shared.properties");
        fs::write(&target, "")?;
        if symlink_file(&target, profile_path(dir.path(), "Linked")).is_err() {
            // Symlink creation can require Developer Mode or elevation on Windows.
            return Ok(());
        }
        // Not one whose file is gone: it does not exist for profile_exists either
        symlink_file(others.path().join("gone"), profile_path(dir.path(), "Gone"))?;
        assert_eq!(list_profiles(dir.path()), ["Linked"]);
        assert_eq!(find_profile_name(dir.path(), "linked").as_deref(), Some("Linked"));
        Ok(())
    }

    #[test]
    fn properties_are_listed_in_the_order_of_their_names_without_case() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        // "_" is after the capitals and before the small letters
        for name in ["cherry", "Banana", "a_b", "apple", "aXb", "\u{FF42}", "\u{FF21}"] {
            fs::write(profile_path(dir.path(), name), "")?;
        }
        assert_eq!(
            list_profiles(dir.path()),
            ["apple", "aXb", "a_b", "Banana", "cherry", "\u{FF21}", "\u{FF42}"]
        );
        Ok(())
    }

    #[test]
    fn a_profile_name_is_found_without_case_as_windows_compares_it() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let make = |name: &str| fs::write(profile_path(dir.path(), name), "");
        let find = |name: &str| find_profile_name(dir.path(), name);

        // A full-width A, typed as a small one
        make("\u{FF21}")?;
        assert!(profile_exists(dir.path(), "\u{FF41}"));
        assert_eq!(find("\u{FF41}").as_deref(), Some("\u{FF21}"));

        // The micro sign and the capital mu are two files: the small mu is the latter only (Unicode
        // case folding would take it for the micro sign too)
        make("\u{00B5}")?;
        make("\u{039C}")?;
        assert_eq!(list_profiles(dir.path()), ["\u{00B5}", "\u{039C}", "\u{FF21}"]);
        assert_eq!(find("\u{03BC}").as_deref(), Some("\u{039C}"));
        assert_eq!(find("\u{00B5}").as_deref(), Some("\u{00B5}"));
        Ok(())
    }

    #[test]
    fn the_selected_properties_are_loaded_again_as_their_file_is_then() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), "Gaming");
        let list = exclusions_path(dir.path(), "Gaming");
        fs::write(&path, "scrollLocktime=300\r\n")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(Some("gaming"));
        assert_eq!(store.config().scroll_locktime, 300);

        // Edited since, a list too; what was stored meanwhile (Do not ask again) is kept
        fs::write(&path, "scrollLocktime=400\r\n")?;
        fs::write(&list, "C:\\Games\\game.exe\r\n")?;
        store.config_mut().admin_check = false;
        store.store()?;
        store.load_selected();
        assert_eq!(store.config().scroll_locktime, 400);
        assert!(!store.config().admin_check);
        assert!(!store.list(ListKind::Exclusions).is_empty());
        assert!(!store.has_unsaved_changes());

        // Deleted since: told, the defaults run, and the file is not made again
        fs::remove_file(&path)?;
        store.load_selected();
        assert_eq!(store.selected_profile(), "Gaming");
        assert_eq!(store.load_error(), Some("Properties does not exist: Gaming"));
        assert_eq!(store.config().scroll_locktime, Config::default().scroll_locktime);
        store.config_mut().scroll_locktime = 500;
        let _ = store.store();
        assert!(!path.exists());

        // Back again: no error is left
        fs::write(&path, "scrollLocktime=400\r\n")?;
        store.load_selected();
        assert_eq!(store.load_error(), None);
        assert_eq!(store.config().scroll_locktime, 400);
        Ok(())
    }

    #[test]
    fn the_error_of_the_selected_properties_is_in_the_language_run_after_it() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), "Gaming");
        fs::write(&path, "uiLanguage=en\r\n")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::Ja);
        store.load_startup(Some("Gaming"));
        assert_eq!(store.config().ui_language, UiLanguage::En);

        // Deleted since: the language is that of Windows again, with the other defaults
        fs::remove_file(&path)?;
        store.load_selected();
        assert_eq!(store.config().ui_language, UiLanguage::Ja);
        assert_eq!(store.load_error(), Some("設定ファイルが存在しません: Gaming"));
        Ok(())
    }

    #[test]
    fn config_store_lifecycle_protects_unloaded_files_and_supports_profiles() -> io::Result<()> {
        let dir = tempfile::tempdir()?;

        // 1. Default absent at startup -> writes Default on the first store of a change.
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        let report = store.load_startup(None);
        assert_eq!(report.missing_profile, None);
        assert!(store.is_loaded());
        store.config_mut().reverse_scroll = true;
        store.store()?;
        let default_path = profile_path(dir.path(), DEFAULT_PROFILE);
        assert!(default_path.is_file());

        // 2. .NET "True"/"False" & comments -> loading and calling store without edits is a no-op.
        let dotnet_text = "# .NET comment\r\nhorizontalScroll=True\r\nfirstTrigger=RightDrag\r\n";
        fs::write(&default_path, dotnet_text)?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        store.store()?;
        assert_eq!(fs::read_to_string(&default_path)?, dotnet_text);

        // 3. Unreadable file at startup -> loaded=false, store() does not overwrite.
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&default_path)?;
        let mut locked_store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        locked_store.load_startup(None);
        assert!(!locked_store.is_loaded());
        assert!(locked_store.load_error().is_some());
        locked_store.config_mut().reverse_scroll = true;
        locked_store.store()?;
        drop(lock);
        assert_eq!(fs::read_to_string(&default_path)?, dotnet_text);

        // 4. Add profile preserves comments, switch & delete work, reset keeps ui_language.
        store.config_mut().ui_language = UiLanguage::Ja;
        store.config_mut().first_trigger = Trigger::Lr;
        store.add_profile("Gaming")?;
        assert_eq!(store.selected_profile(), "Gaming");
        let gaming_path = profile_path(dir.path(), "Gaming");
        let gaming_raw = fs::read_to_string(&gaming_path)?;
        assert!(gaming_raw.contains("# .NET comment"));

        store.reset_to_defaults()?;
        assert_eq!(store.config().ui_language, UiLanguage::Ja);
        assert_eq!(store.config().first_trigger, Trigger::RightDrag);
        assert!(fs::read_to_string(&gaming_path)?.contains("# .NET comment"));

        // Externally deleted named profile reports error on dirty store, succeeds when clean.
        fs::remove_file(&gaming_path)?;
        store.config_mut().swap_scroll = true;
        assert!(store.store().is_err());
        assert!(store.store_error().is_some());

        store.switch_profile(DEFAULT_PROFILE)?;
        assert_eq!(store.selected_profile(), DEFAULT_PROFILE);

        // Re-add and test delete_profile.
        store.add_profile("Temp")?;
        assert!(store.delete_profile(DEFAULT_PROFILE).is_err());
        store.delete_profile("Temp")?;
        assert_eq!(store.selected_profile(), DEFAULT_PROFILE);
        assert!(!profile_path(dir.path(), "Temp").exists());
        Ok(())
    }

    #[test]
    fn config_store_syncs_exclusions_with_profile_lifecycle() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let default_excl = exclusions_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&default_excl, "C:\\Apps\\game.exe\r\n")?;

        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert!(store.list_loaded(ListKind::Exclusions));
        assert_eq!(store.exclusions().entries().collect::<Vec<_>>(), &["C:\\Apps\\game.exe"]);
        assert!(!store.has_unsaved_changes());

        // Modifying exclusions marks dirty and writes back on store().
        assert!(store.exclusions_mut().add("C:\\Apps\\editor.exe"));
        assert!(store.has_unsaved_changes());
        store.store()?;
        assert!(!store.has_unsaved_changes());
        assert!(fs::read_to_string(&default_excl)?.contains("C:\\Apps\\editor.exe"));

        // add_profile copies exclusions; delete_profile removes both .properties and .exclusions.
        store.add_profile("Gaming")?;
        let gaming_excl = exclusions_path(dir.path(), "Gaming");
        assert!(gaming_excl.is_file());
        assert_eq!(ProgramListFile::read(&gaming_excl, ListKind::Exclusions)?.len(), 2);

        // Unreadable .exclusions protects existing file from overwrite.
        let excl_lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&gaming_excl)?;
        let mut locked = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        locked.load_startup(Some("Gaming"));
        assert!(locked.is_loaded());
        assert!(!locked.list_loaded(ListKind::Exclusions));
        assert!(locked.list_load_error(ListKind::Exclusions).is_some());
        locked.exclusions_mut().add("C:\\Apps\\should_not_save.exe");
        locked.store()?;
        drop(excl_lock);
        assert!(!fs::read_to_string(&gaming_excl)?.contains("should_not_save.exe"));

        // reload and reset_to_defaults clear exclusions on store().
        store.switch_profile("Gaming")?;
        store.exclusions_mut().clear();
        store.reload()?;
        assert_eq!(store.exclusions().len(), 2);
        store.reset_to_defaults()?;
        assert!(!gaming_excl.exists());

        // Writing a new exclusion on Gaming, then deleting Gaming deletes its .exclusions file too.
        assert!(store.exclusions_mut().add("C:\\Apps\\temp.exe"));
        store.store()?;
        assert!(gaming_excl.is_file());
        store.delete_profile("Gaming")?;
        assert!(!gaming_excl.exists());
        assert_eq!(store.selected_profile(), DEFAULT_PROFILE);
        assert_eq!(store.exclusions().len(), 2);

        // Recreated .exclusions while in-memory list is already empty is still removed by reset_to_defaults.
        let mut clean = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        clean.load_startup(None);
        clean.exclusions_mut().clear();
        clean.store()?;
        let default_excl = exclusions_path(dir.path(), DEFAULT_PROFILE);
        assert!(!default_excl.exists());
        fs::write(&default_excl, "C:\\Apps\\external.exe\r\n")?;
        clean.reset_to_defaults()?;
        assert!(!default_excl.exists());
        assert_eq!(clean.store_status(), None);
        Ok(())
    }

    #[test]
    fn the_hscroll_list_has_explorer_by_default_and_stays_empty_once_emptied() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let hscroll = list_path(dir.path(), ListKind::HScroll, DEFAULT_PROFILE);
        let explorer = ListKind::HScroll.defaults().entries().next().unwrap().to_owned();
        assert!(explorer.to_ascii_lowercase().ends_with("\\explorer.exe"));

        // No file: Explorer, not written
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert_eq!(store.list(ListKind::HScroll).entries().collect::<Vec<_>>(), [explorer.as_str()]);
        store.store()?;
        assert!(!hscroll.exists());

        // Explorer removed: an empty file, read as none
        assert!(store.list_mut(ListKind::HScroll).remove(&explorer));
        store.store()?;
        assert!(hscroll.is_file());
        store.reload()?;
        assert!(store.list(ListKind::HScroll).is_empty());

        // Added to properties as it runs (none), switched back: none
        store.add_profile("Work")?;
        assert!(list_path(dir.path(), ListKind::HScroll, "Work").is_file());
        store.switch_profile(DEFAULT_PROFILE)?;
        assert!(store.list(ListKind::HScroll).is_empty());

        // Reset to defaults: Explorer again, its file deleted
        store.reset_to_defaults()?;
        assert_eq!(store.list(ListKind::HScroll).entries().collect::<Vec<_>>(), [explorer.as_str()]);
        assert!(!hscroll.exists());

        // Deleting properties deletes their list too
        store.delete_profile("Work")?;
        assert!(!list_path(dir.path(), ListKind::HScroll, "Work").exists());
        Ok(())
    }

    #[test]
    fn the_settings_of_the_programs_go_with_the_properties() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let kind = ListKind::Programs;
        let path = list_path(dir.path(), kind, DEFAULT_PROFILE);
        assert!(path.ends_with(".W10Wheel.programs"));
        let work = list_path(dir.path(), kind, "Work");
        assert!(work.ends_with(".W10Wheel.Work.programs"));
        let speed = |store: &ConfigStore| store.list(kind).overrides("C:\\a.exe").vertical_scroll_speed;

        // None by default, no file
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        store.store()?;
        assert!(store.list(kind).is_empty() && !path.exists());

        // A setting changed alone is stored
        assert!(store.list_mut(kind).add("C:\\a.exe"));
        store.store()?;
        assert_eq!(fs::read_to_string(&path)?, "[C:\\a.exe]\r\n");
        store.list_mut(kind).update("C:\\a.exe", |o| o.vertical_scroll_speed = Some(50));
        assert!(store.has_unsaved_changes());
        store.store()?;
        assert_eq!(fs::read_to_string(&path)?, "[C:\\a.exe]\r\nverticalScrollSpeed=50\r\n");
        store.reload()?;
        assert_eq!(speed(&store), Some(50));

        // Copied by an Add, then apart
        store.add_profile("Work")?;
        assert_eq!(speed(&store), Some(50));
        store.list_mut(kind).update("C:\\a.exe", |o| o.vertical_scroll_speed = Some(80));
        store.store()?;
        store.switch_profile(DEFAULT_PROFILE)?;
        assert_eq!(speed(&store), Some(50));

        // Deleted with their properties
        store.delete_profile("Work")?;
        assert!(!work.exists());

        // Not read (locked) at a Reload: those running are kept, not stored, and told
        let held = lock(&path)?;
        store.reload()?;
        assert_eq!(speed(&store), Some(50));
        assert_eq!(store.store_status(), Some(StoreStatus::ListUnreadableNotSaved(kind)));
        // ... and none at a startup
        let mut other = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        other.load_startup(None);
        assert!(other.list(kind).is_empty());
        assert_eq!(other.store_status(), Some(StoreStatus::ListUnreadableNotSaved(kind)));
        drop(held);

        // Cleared by Reset to defaults, and the file gone with the last one removed
        store.reload()?;
        store.reset_to_defaults()?;
        assert!(store.list(kind).is_empty() && !path.exists());
        assert!(store.list_mut(kind).add("C:\\a.exe"));
        store.store()?;
        assert!(store.list_mut(kind).remove("C:\\a.exe"));
        store.store()?;
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn the_error_told_is_of_the_list_whose_changes_are_left() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        // Both files are directories: neither can be written
        for kind in ListKind::ALL {
            fs::create_dir(list_path(dir.path(), kind, DEFAULT_PROFILE))?;
        }
        assert!(store.list_mut(ListKind::HScroll).add("C:\\Apps\\a.exe"));
        assert!(store.store().is_err());
        assert_eq!(store.store_status(), Some(StoreStatus::ListSaveFailed(ListKind::HScroll)));
        assert_eq!(store.unsaved_reason(), store.list_store_error(ListKind::HScroll));

        // The excluded programs changed too: theirs first, in the order of the lists
        assert!(store.exclusions_mut().add("C:\\Apps\\b.exe"));
        assert!(store.store().is_err());
        assert_eq!(store.store_status(), Some(StoreStatus::ListSaveFailed(ListKind::Exclusions)));
        Ok(())
    }

    #[test]
    fn a_reset_whose_list_cannot_be_deleted_is_left_unsaved_and_told() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        // Made since it was read (its defaults, no file): a directory, not deleted
        fs::create_dir(list_path(dir.path(), ListKind::HScroll, DEFAULT_PROFILE))?;
        assert!(store.reset_to_defaults().is_err());
        assert!(store.list(ListKind::HScroll).same_entries(ListKind::HScroll.defaults()));
        assert!(store.has_unsaved_changes());
        assert_eq!(store.store_status(), Some(StoreStatus::ListSaveFailed(ListKind::HScroll)));
        assert_eq!(store.unsaved_reason(), store.list_store_error(ListKind::HScroll));
        // Deleted at the next store
        fs::remove_dir(list_path(dir.path(), ListKind::HScroll, DEFAULT_PROFILE))?;
        store.store()?;
        assert!(!store.has_unsaved_changes());
        Ok(())
    }

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, SetFileAttributesW,
    };

    fn set_attributes(path: &Path, attributes: u32) -> io::Result<()> {
        if unsafe { SetFileAttributesW(wide_path(path).as_ptr(), attributes) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// long_path with `absolute` given (a current directory of the test's own): independent of
    /// the one the tests run in
    fn long(path: &str, absolute: Option<&str>) -> String {
        let out = long_path(path.encode_utf16().collect(), |_| {
            absolute.map(|a| a.encode_utf16().collect())
        });
        String::from_utf16(&out).unwrap()
    }

    fn not_called(path: &str) -> String {
        let out = long_path(path.encode_utf16().collect(), |_| {
            panic!("made absolute: {path}")
        });
        String::from_utf16(&out).unwrap()
    }

    #[test]
    fn long_path_measures_utf16_units_with_the_nul() {
        // An absolute path of 246 units (247 with its NUL) is short, of 247 long. In Japanese:
        // one UTF-16 unit, three UTF-8 bytes.
        let at = |units: usize| format!(r"C:\{}", "あ".repeat(units - 3));
        assert_eq!(long("r.properties", Some(&at(246))), at(246));
        assert_eq!(long("r.properties", Some(&at(247))), format!(r"\\?\{}", at(247)));
        // The same boundary for the path given, short and absolute: passed with no call
        assert_eq!(not_called(&at(246)), at(246));
        assert_eq!(not_called(r"C:\a\b.properties"), r"C:\a\b.properties");
        assert_eq!(not_called("C:"), "C:");
        assert_eq!(not_called(r"\\server\share\a"), r"\\server\share\a");
        assert_eq!(not_called(""), "");
        let verbatim = format!(r"\\?\C:\{}", "x".repeat(300));
        assert_eq!(not_called(&verbatim), verbatim);
        let nt = format!(r"\??\C:\{}", "x".repeat(300));
        assert_eq!(not_called(&nt), nt);
    }

    #[test]
    fn long_path_makes_relative_paths_absolute() {
        // Long with the current directory only (Japanese in it)
        let cwd = format!(r"C:\{}", "作業".repeat(150));
        let full = format!(r"{cwd}\r.properties");
        assert_eq!(long("r.properties", Some(&full)), format!(r"\\?\{full}"));
        // Short with it: absolute, no prefix (as std)
        assert_eq!(long("r.properties", Some(r"C:\w\r.properties")), r"C:\w\r.properties");
        // Rooted on the current drive, or relative to a drive's directory: not absolute
        assert_eq!(long(r"\a.properties", Some(r"C:\a.properties")), r"C:\a.properties");
        assert_eq!(long("C:a.properties", Some(r"C:\w\a.properties")), r"C:\w\a.properties");
        // Cannot be made absolute: as it is, not prefixed
        let unnormalized = format!(r"{}\..\a.properties", "x".repeat(300));
        assert_eq!(long(&unnormalized, None), unnormalized);
    }

    #[test]
    fn wide_path_prefixes_paths_long_once_normalized() {
        let wide = |p: &str| String::from_utf16(&wide_path(Path::new(p))).unwrap();
        let long = "x".repeat(300);
        assert_eq!(wide(r"C:\a\b.properties"), "C:\\a\\b.properties\0");
        assert_eq!(wide(&format!(r"C:\{long}")), format!("\\\\?\\C:\\{long}\0"));
        assert_eq!(wide(&format!(r"C:\a\..\{long}")), format!("\\\\?\\C:\\{long}\0"));
        assert_eq!(wide(&format!(r"C:/a/{long}")), format!("\\\\?\\C:\\a\\{long}\0"));
        // Long, short once normalized: passed so
        assert_eq!(
            wide(&format!(r"C:\{long}\..\b.properties")),
            "C:\\b.properties\0"
        );
        // A file path as a device path (`\\.\`): `\\?\` if long, as it is if short
        assert_eq!(wide(&format!(r"\\.\C:\{long}")), format!("\\\\?\\C:\\{long}\0"));
        assert_eq!(wide(r"\\.\C:\a.properties"), "\\\\.\\C:\\a.properties\0");
        assert_eq!(
            wide(&format!(r"\\server\share\{long}")),
            format!("\\\\?\\UNC\\server\\share\\{long}\0")
        );
        assert_eq!(wide(&format!(r"\\?\C:\{long}")), format!("\\\\?\\C:\\{long}\0"));
    }

    /// The path as usually written, if it is a drive or a UNC path (with whether it is a drive
    /// path): `\\?\C:\…` as `C:\…`, `\\?\UNC\server\…` as `\\server\…`. None for any other, e.g.
    /// a volume GUID path (`\\?\Volume{…}\…`): with its prefix removed, it would be relative.
    fn plain_path(path: &Path) -> Option<(PathBuf, bool)> {
        use std::path::{Component, Prefix};
        let s = path.to_str()?;
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return None;
        };
        match prefix.kind() {
            Prefix::Disk(_) => Some((path.to_path_buf(), true)),
            Prefix::UNC(..) => Some((path.to_path_buf(), false)),
            Prefix::VerbatimDisk(_) => Some((PathBuf::from(s.strip_prefix(r"\\?\")?), true)),
            Prefix::VerbatimUNC(..) => {
                let rest = s.strip_prefix(r"\\?\UNC\")?;
                Some((PathBuf::from(format!(r"\\{rest}")), false))
            }
            _ => None,
        }
    }

    #[test]
    fn plain_path_converts_drive_and_unc_paths_only() {
        let plain = |p: &str| plain_path(Path::new(p)).map(|(p, d)| (p.display().to_string(), d));
        assert_eq!(plain(r"C:\t\a"), Some((r"C:\t\a".into(), true)));
        assert_eq!(plain(r"\\?\C:\t\a"), Some((r"C:\t\a".into(), true)));
        assert_eq!(plain(r"\\s\sh\a"), Some((r"\\s\sh\a".into(), false)));
        assert_eq!(plain(r"\\?\UNC\s\sh\a"), Some((r"\\s\sh\a".into(), false)));
        let volume = r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\t\a";
        assert_eq!(plain(volume), None);
        assert_eq!(plain(r"\\.\C:\t\a"), None);
    }

    #[test]
    fn write_replaces_a_file_under_a_long_path() -> io::Result<()> {
        // Deeper than MAX_PATH: std creates it, ReplaceFileW needs the `\\?\` prefix
        let dir = tempfile::tempdir()?;
        let mut deep = dir.path().to_path_buf();
        for idx in 0..6 {
            deep.push(format!("{idx}-{}", "d".repeat(50)));
        }
        fs::create_dir_all(&deep)?;
        let path = deep.join("long.properties");
        assert!(path.as_os_str().len() > 300);
        fs::write(&path, "a=0\r\n")?;
        let temporary = deep.join("long.properties.tmp");
        fs::write(&temporary, "a=1\r\n")?;
        replace_existing(&temporary, &path)?;
        assert_eq!(fs::read_to_string(&path)?, "a=1\r\n");
        assert!(!temporary.exists());

        // The same file as a device path (`\\.\`), and through `..` (long, short once
        // normalized): replaced, not left to the direct write. Built from the directory as
        // usually written: TMP may be verbatim (`\\?\`), before which `\\.\` cannot be put and
        // where `..` is not resolved. Only for a drive or a UNC path: another (e.g. a volume GUID
        // path) has no such form, and the `\\.\` one only for a drive path.
        let Some((plain, drive)) = plain_path(dir.path()) else {
            return Ok(());
        };
        if drive {
            // As a string: join would replace `\\.\` by the absolute path
            let device = PathBuf::from(format!(
                r"\\.\{}",
                plain.join(path.strip_prefix(dir.path()).unwrap()).display()
            ));
            fs::write(&temporary, "a=2\r\n")?;
            replace_existing(&temporary, &device)?;
            assert_eq!(fs::read_to_string(&path)?, "a=2\r\n");
        }
        let short = dir.path().join("short.properties");
        fs::write(&short, "b=0\r\n")?;
        let mut detour = plain;
        for _ in 0..60 {
            detour.push("x");
            detour.push("..");
        }
        let detour = detour.join("short.properties");
        assert!(detour.as_os_str().len() > 300);
        let short_tmp = dir.path().join("short.properties.tmp");
        fs::write(&short_tmp, "b=1\r\n")?;
        replace_existing(&short_tmp, &detour)?;
        assert_eq!(fs::read_to_string(&short)?, "b=1\r\n");
        assert!(!short_tmp.exists());
        Ok(())
    }

    #[test]
    fn a_file_gone_during_its_replacement_is_still_written() -> io::Result<()> {
        // As ReplaceFile can leave it: the file existed, only the temporary one is left
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("gone.properties");
        let temporary = dir.path().join("gone.properties.tmp");
        let payload = b"a=1\r\n";
        fs::write(&temporary, payload)?;
        replace_or_write_direct(&temporary, &path, true, payload)?;
        assert_eq!(fs::read(&path)?, payload);
        assert!(!temporary.exists());

        // The temporary one cannot be moved either (e.g. being scanned): written directly
        fs::remove_file(&path)?;
        fs::write(&temporary, payload)?;
        let scanned = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2) // FILE_SHARE_READ | FILE_SHARE_WRITE
            .open(&temporary)?;
        replace_or_write_direct(&temporary, &path, true, payload)?;
        assert_eq!(fs::read(&path)?, payload);

        // No file before the write: not written directly, the error is told
        fs::remove_file(&path)?;
        assert!(replace_or_write_direct(&temporary, &path, false, payload).is_err());
        assert!(!path.exists());
        drop(scanned);
        Ok(())
    }

    #[test]
    fn write_keeps_hidden_attribute_and_falls_back_to_direct_write() -> io::Result<()> {
        use std::os::windows::fs::MetadataExt;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("hidden.properties");
        let mut map = BTreeMap::new();
        map.insert("a".into(), "1".into());
        PropertiesFile::store_map(&path, &map)?;

        // A hidden file stays hidden (ReplaceFile keeps the attributes)
        set_attributes(&path, FILE_ATTRIBUTE_HIDDEN)?;
        map.insert("a".into(), "22".into());
        PropertiesFile::store_map(&path, &map)?;
        assert_ne!(fs::metadata(&path)?.file_attributes() & FILE_ATTRIBUTE_HIDDEN, 0);
        assert_eq!(PropertiesFile::read_map(&path)?.get("a").map(String::as_str), Some("22"));

        // Open in a program that shares reading and writing but not deleting: it cannot be
        // replaced, so it is written directly (truncated, still hidden)
        let open = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2) // FILE_SHARE_READ | FILE_SHARE_WRITE
            .open(&path)?;
        map.insert("a".into(), "3".into());
        PropertiesFile::store_map(&path, &map)?;
        drop(open);
        assert_eq!(fs::read(&path)?, b"a=3\r\n");
        assert_ne!(fs::metadata(&path)?.file_attributes() & FILE_ATTRIBUTE_HIDDEN, 0);
        // No temporary file left
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn unreadable_exclusions_do_not_keep_properties_from_loading() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert!(store.exclusions_mut().add("C:\\Apps\\a.exe"));
        store.store()?;
        store.add_profile("Work")?;
        store.switch_profile(DEFAULT_PROFILE)?;

        let default_prop = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&default_prop, "firstTrigger=MiddleTrigger\r\n")?;
        let default_excl = exclusions_path(dir.path(), DEFAULT_PROFILE);
        let lock = OpenOptions::new().read(true).share_mode(0).open(&default_excl)?;

        // Reload: the properties are loaded, the excluded programs running are kept (not stored)
        store.reload()?;
        assert_eq!(store.config().first_trigger, Trigger::Middle);
        assert_eq!(store.exclusions().len(), 1);
        assert!(!store.list_loaded(ListKind::Exclusions));
        assert_eq!(store.store_status(), Some(StoreStatus::ListUnreadableNotSaved(ListKind::Exclusions)));

        // Switching to other properties and back: none until the file can be read
        store.switch_profile("Work")?;
        assert!(store.list_loaded(ListKind::Exclusions));
        store.switch_profile(DEFAULT_PROFILE)?;
        assert!(store.exclusions().is_empty());
        assert!(!store.list_loaded(ListKind::Exclusions));
        drop(lock);

        store.reload()?;
        assert!(store.list_loaded(ListKind::Exclusions));
        assert_eq!(store.exclusions().len(), 1);
        Ok(())
    }

    #[test]
    fn deleting_with_locked_exclusions_completes_and_the_leftover_never_comes_back() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        store.add_profile("Work")?;
        assert!(store.exclusions_mut().add("C:\\Apps\\old.exe"));
        store.store()?;
        let work_prop = profile_path(dir.path(), "Work");
        let work_excl = exclusions_path(dir.path(), "Work");
        assert!(work_excl.is_file());

        // The exclusions locked: the deletion still completes, and Default is selected
        let lock = OpenOptions::new().read(true).share_mode(0).open(&work_excl)?;
        store.delete_profile("Work")?;
        drop(lock);
        assert!(!work_prop.exists());
        assert_eq!(store.selected_profile(), DEFAULT_PROFILE);
        // The list left behind is never loaded: no properties of its name
        assert!(work_excl.is_file());
        assert!(store.switch_profile("Work").is_err());

        // Added again with no excluded programs: the leftover is deleted, not taken back
        assert!(store.exclusions().is_empty());
        store.add_profile("Work")?;
        assert!(store.exclusions().is_empty());
        assert!(!work_excl.exists());
        Ok(())
    }

    #[test]
    fn adding_properties_replaces_a_leftover_exclusions_file_with_the_list_running() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert!(store.exclusions_mut().add("C:\\Apps\\current.exe"));
        store.store()?;

        // A leftover of earlier properties named Work (their .properties gone)
        let work_excl = exclusions_path(dir.path(), "Work");
        fs::write(&work_excl, "C:\\Apps\\leftover.exe\r\n")?;

        store.add_profile("Work")?;
        assert_eq!(store.exclusions().entries().collect::<Vec<_>>(), ["C:\\Apps\\current.exe"]);
        assert_eq!(
            ProgramListFile::read(&work_excl, ListKind::Exclusions)?.entries().collect::<Vec<_>>(),
            ["C:\\Apps\\current.exe"]
        );

        // Cannot be replaced (locked): the Add fails as a whole, no properties left half made
        let dir2 = tempfile::tempdir()?;
        let mut store2 = ConfigStore::open_in(dir2.path().to_path_buf(), UiLanguage::En);
        store2.load_startup(None);
        let locked_excl = exclusions_path(dir2.path(), "Home");
        fs::write(&locked_excl, "C:\\Apps\\leftover.exe\r\n")?;
        let lock = OpenOptions::new().read(true).share_mode(0).open(&locked_excl)?;
        assert!(store2.add_profile("Home").is_err());
        drop(lock);
        assert!(!profile_path(dir2.path(), "Home").exists());
        assert_eq!(store2.selected_profile(), DEFAULT_PROFILE);
        Ok(())
    }

    #[test]
    fn a_properties_file_made_by_another_program_meanwhile_is_not_replaced() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        // Made by another program after the name was checked
        let dest = profile_path(dir.path(), "Work");
        fs::write(&dest, "# theirs\r\n")?;
        let err = NewProfileFile::create(&dest, b"# mine\r\n").err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&dest)?, "# theirs\r\n");
        Ok(())
    }

    #[test]
    fn the_new_properties_file_cannot_be_replaced_while_held_and_discard_deletes_only_it()
    -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), "Work");
        let mine = b"# mine\r\nreverseScroll=true\r\n";
        let new_file = NewProfileFile::create(&path, mine)?;

        // While held, no other program can open it: not even to read it (and map it into memory,
        // which would keep Windows from deleting it), nor replace it (also with the same contents:
        // another file), write into it, rename it or delete it
        assert!(fs::read(&path).is_err());
        let other = dir.path().join("other.properties");
        fs::write(&other, mine)?;
        assert!(fs::rename(&other, &path).is_err());
        assert!(PropertiesFile::store_map(&path, &BTreeMap::new()).is_err());
        assert!(OpenOptions::new().write(true).open(&path).is_err());
        assert!(fs::rename(&path, dir.path().join("moved.properties")).is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(path.is_file());

        // The Add failed: this file is deleted (nothing else can be at its path)
        new_file.discard()?;
        assert!(!path.exists());
        assert!(other.is_file());

        // The Add done: the file stays with its contents, free again
        let kept = NewProfileFile::create(&path, mine)?;
        drop(kept);
        assert_eq!(fs::read(&path)?, mine);
        fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn added_properties_are_a_copy_with_the_settings_running() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let default_prop = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(
            &default_prop,
            "# my comment\r\ncustomAccelThreshold=1, 5\r\ncustomAccelMultiplier=1.0, 2.0\r\n",
        )?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        store.config_mut().reverse_scroll = true;
        store.add_profile("Work")?;

        let text = fs::read_to_string(profile_path(dir.path(), "Work"))?;
        assert!(text.starts_with("# my comment\r\ncustomAccelThreshold=1, 5\r\n"));
        assert!(text.contains("reverseScroll=true\r\n"));
        assert_eq!(store.selected_profile(), "Work");
        assert!(store.config().reverse_scroll);
        assert!(matches!(store.custom_table(), CustomTableState::Loaded { .. }));
        assert!(!store.has_unsaved_changes());
        Ok(())
    }

    #[test]
    fn a_custom_table_set_is_stored_and_its_lines_read_are_not_written_again() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        store.set_custom_table(vec![1, 5, 10], vec![1.0, 2.5, 4.0]);
        store.config_mut().custom_accel_table = true;
        assert!(store.has_unsaved_changes());
        store.store()?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("customAccelThreshold=1, 5, 10\r\n"));
        assert!(text.contains("customAccelMultiplier=1.0, 2.5, 4.0\r\n"));

        // Read back as the same table
        store.reload()?;
        assert_eq!(
            store.custom_table(),
            &CustomTableState::Loaded { thresholds: vec![1, 5, 10], multipliers: vec![1.0, 2.5, 4.0] }
        );

        // The lines as written in the file (their spaces, a comment) stay when another setting
        // is stored, valid or not
        for threshold in ["1,5,10 # mine", "10,5,1 # mine"] {
            fs::write(&path, format!("customAccelThreshold={threshold}\r\ncustomAccelMultiplier=1.0,2.5,4.0\r\n"))?;
            store.reload()?;
            assert!(!store.has_unsaved_changes());
            store.config_mut().poll_timeout = 300;
            store.store()?;
            let text = fs::read_to_string(&path)?;
            assert!(text.contains(&format!("customAccelThreshold={threshold}\r\n")));
            assert!(text.contains("customAccelMultiplier=1.0,2.5,4.0\r\n"));
            assert!(text.contains("pollTimeout=300"));
        }

        // Set again: written in place of the lines (the comment kept)
        store.set_custom_table(vec![0, 20], vec![0.5, 3.25]);
        store.store()?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("customAccelThreshold=0, 20 # mine\r\n"));
        assert!(text.contains("customAccelMultiplier=0.5, 3.25\r\n"));
        assert!(store.store_status().is_none());
        Ok(())
    }

    #[test]
    fn the_thresholds_and_the_multipliers_of_the_custom_table_are_written_together() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&path, "customAccelThreshold=1,3\r\ncustomAccelMultiplier=1.0,2.0\r\n")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        // Invalid: edited from its numbers as read
        fs::write(&path, "customAccelThreshold=3, 1\r\ncustomAccelMultiplier=1.0, x\r\n")?;
        store.reload()?;
        assert_eq!(
            store.custom_table_texts(),
            Some((vec!["3".into(), "1".into()], vec!["1.0".into(), "x".into()]))
        );
        fs::write(&path, "customAccelThreshold=1,3\r\ncustomAccelMultiplier=1,2\r\n")?;
        store.reload()?;
        assert_eq!(
            store.custom_table_texts(),
            Some((vec!["1".into(), "3".into()], vec!["1.0".into(), "2.0".into()]))
        );
        // A row added in the file, then the multipliers only changed in W10Wheel
        fs::write(&path, "customAccelThreshold=1,3,5\r\ncustomAccelMultiplier=1.0,2.0\r\n")?;
        store.set_custom_table(vec![1, 3], vec![1.0, 4.0]);
        store.store()?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("customAccelThreshold=1, 3\r\n"));
        assert!(text.contains("customAccelMultiplier=1.0, 4.0\r\n"));
        Ok(())
    }

    #[test]
    fn one_reverse_scroll_changed_in_a_file_with_reverse_scroll_only_stays_so() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        for before in [true, false] {
            for (vertical, horizontal) in [(!before, before), (before, !before), (!before, !before)] {
                let text = format!("# mine\r\nreverseScroll={before} # both\r\n");
                fs::write(&path, &text)?;
                store.reload()?;
                // Not changed: nothing written for the one not in the file
                store.store()?;
                assert_eq!(fs::read_to_string(&path)?, text);

                store.config_mut().reverse_scroll = vertical;
                store.config_mut().reverse_horizontal_scroll = horizontal;
                store.store()?;
                assert_eq!(
                    fs::read_to_string(&path)?,
                    format!(
                        "# mine\r\nreverseScroll={vertical} # both\r\nreverseHorizontalScroll={horizontal}\r\n"
                    )
                );
                store.reload()?;
                let config = store.config();
                assert_eq!((config.reverse_scroll, config.reverse_horizontal_scroll), (vertical, horizontal));
            }
        }
        Ok(())
    }

    #[test]
    fn reset_to_defaults_sets_back_the_speeds_and_both_reverse_scrolls() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&path, "reverseScroll=true\r\nverticalScrollSpeed=50\r\nhorizontalScrollSpeed=200\r\n")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert!(store.config().reverse_horizontal_scroll);
        store.reset_to_defaults()?;
        assert_eq!(*store.config(), Config::default());
        store.reload()?;
        assert_eq!(*store.config(), Config::default());
        Ok(())
    }

    #[test]
    fn reset_to_defaults_keeps_the_custom_table_of_the_file() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&path, "customAccelThreshold=1,3\r\ncustomAccelMultiplier=1.0,2.0\r\n")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        // Edited in the file and not reloaded: kept, as the other keys that are not settings
        let edited = "customAccelThreshold=1,3,5 # mine\r\ncustomAccelMultiplier=1.0,2.0,3.0\r\n";
        fs::write(&path, edited)?;
        store.reset_to_defaults()?;
        let text = fs::read_to_string(&path)?;
        assert!(text.starts_with(edited));
        assert!(text.contains("pollTimeout="));

        // Set and not stored yet (the file could not be written): written by the reset
        store.reload()?;
        {
            let _locked = lock(&path)?;
            store.set_custom_table(vec![2, 4], vec![1.5, 2.5]);
            assert!(store.store().is_err());
        }
        store.reset_to_defaults()?;
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("customAccelThreshold=2, 4 # mine\r\n"));
        assert!(text.contains("customAccelMultiplier=1.5, 2.5\r\n"));
        assert!(store.store_status().is_none());
        Ok(())
    }

    #[test]
    fn store_errors_are_in_the_ui_language() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::Ja);
        store.load_startup(None);
        assert_eq!(store.config().ui_language, UiLanguage::Ja);

        // Properties deleted outside W10Wheel, then switched to
        let err = store.switch_profile("Gone").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(err.to_string(), "設定ファイルが存在しません: Gone");
        assert!(!err.to_string().contains("Properties does not exist"));

        // A read-only file: Windows' own error (access denied), not an English text of W10Wheel
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        store.config_mut().reverse_scroll = true;
        store.store()?;
        let mut perms = fs::metadata(&path)?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms)?;
        store.config_mut().reverse_scroll = false;
        let err = store.store().unwrap_err();
        assert_eq!(err.raw_os_error(), Some(ERROR_ACCESS_DENIED));
        set_attributes(&path, FILE_ATTRIBUTE_NORMAL)?;
        Ok(())
    }

    #[test]
    fn keyboard_hook_failure_turns_the_setting_off_stored_or_not() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&path, "keyboardHook=true\r\n")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert!(store.config().keyboard_hook);

        // At a load: off, the file not changed (tried again at the next startup)
        store.turn_off_keyboard_hook(true);
        assert!(!store.config().keyboard_hook);
        assert!(!store.has_unsaved_changes());
        store.store()?;
        assert_eq!(fs::read_to_string(&path)?, "keyboardHook=true\r\n");

        // Turned on in the dialog and failed: stored as off
        store.config_mut().keyboard_hook = true;
        store.store()?;
        store.turn_off_keyboard_hook(false);
        store.store()?;
        assert_eq!(
            PropertiesFile::read_map(&path)?.get(keys::KEYBOARD_HOOK).map(String::as_str),
            Some("false")
        );
        Ok(())
    }

    fn lock(path: &Path) -> io::Result<fs::File> {
        OpenOptions::new().read(true).share_mode(0).open(path)
    }

    #[test]
    fn no_settings_folder_stores_nothing_and_says_so() -> io::Result<()> {
        let mut store = ConfigStore::session_only(UiLanguage::En, "no folder");
        assert!(!store.is_loaded());
        assert_eq!(store.load_error(), Some("no folder"));
        assert_eq!(store.store_status(), Some(StoreStatus::PropertiesUnreadableNotSaved));
        store.config_mut().reverse_scroll = true;
        store.store()?;
        assert_eq!(store.unsaved_reason(), Some("no folder"));
        // The lists are their defaults (Explorer for H-Scroll Compatibility), nothing left
        for kind in ListKind::ALL {
            assert!(store.list(kind).same_entries(kind.defaults()));
        }
        assert!(!store.lists.iter().any(ListState::unstored));
        Ok(())
    }

    #[test]
    fn a_reload_that_fails_keeps_the_properties_stored_and_says_why() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&path, "")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);

        // The file locked: the Reload fails, the properties running are kept and still stored
        let held = lock(&path)?;
        assert!(store.reload().is_err());
        assert!(store.is_loaded());
        let load_error = store.load_error().map(str::to_owned);
        assert!(load_error.is_some());
        assert_eq!(store.store_status(), Some(StoreStatus::PropertiesReadFailed));
        store.config_mut().reverse_scroll = true;
        assert_eq!(store.unsaved_reason(), load_error.as_deref());

        // Stored while still locked: the error of the store first
        assert!(store.store().is_err());
        assert_eq!(store.store_status(), Some(StoreStatus::PropertiesSaveFailed));
        assert_eq!(store.unsaved_reason(), store.store_error());
        drop(held);

        // Stored again: the store error goes, the load error stays until a load succeeds
        store.store()?;
        assert_eq!(store.store_error(), None);
        assert_eq!(store.store_status(), Some(StoreStatus::PropertiesReadFailed));
        store.reload()?;
        assert_eq!(store.store_status(), None);
        assert!(store.config().reverse_scroll);
        Ok(())
    }

    #[test]
    fn the_exclusions_keep_their_store_error_through_a_reload_that_cannot_read_them() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert!(store.exclusions_mut().add("C:\\Apps\\a.exe"));
        store.store()?;
        let excl = exclusions_path(dir.path(), DEFAULT_PROFILE);

        // Changed and stored while the file is locked: the store fails
        let held = lock(&excl)?;
        assert!(store.exclusions_mut().add("C:\\Apps\\b.exe"));
        assert!(store.store().is_err());
        assert_eq!(store.store_status(), Some(StoreStatus::ListSaveFailed(ListKind::Exclusions)));
        let store_error = store.list_store_error(ListKind::Exclusions).map(str::to_owned);
        assert!(store_error.is_some());

        // Reloaded while still locked: the list running is kept, not stored, and the reason of
        // the changes left is still the store error (the settings have none)
        store.reload()?;
        assert!(!store.list_loaded(ListKind::Exclusions));
        assert!(store.list_load_error(ListKind::Exclusions).is_some());
        assert_eq!(store.list_store_error(ListKind::Exclusions), store_error.as_deref());
        assert_eq!(store.exclusions().len(), 2);
        assert_eq!(store.store_status(), Some(StoreStatus::ListUnreadableNotSaved(ListKind::Exclusions)));
        assert!(store.has_unsaved_changes());
        assert_eq!(store.unsaved_reason(), store_error.as_deref());
        store.store()?;
        drop(held);
        assert!(!fs::read_to_string(&excl)?.contains("b.exe"));

        // Read again: all is as in the file, and nothing is left
        store.reload()?;
        assert!(store.list_loaded(ListKind::Exclusions));
        assert_eq!(store.exclusions().len(), 1);
        assert_eq!(store.list_store_error(ListKind::Exclusions), None);
        assert_eq!(store.store_status(), None);
        assert_eq!(store.unsaved_reason(), None);
        Ok(())
    }

    #[test]
    fn the_reason_of_unsaved_changes_is_of_the_file_changed_first() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let prop = profile_path(dir.path(), DEFAULT_PROFILE);
        fs::write(&prop, "")?;
        let mut store = ConfigStore::open_in(dir.path().to_path_buf(), UiLanguage::En);
        store.load_startup(None);
        assert!(store.exclusions_mut().add("C:\\Apps\\a.exe"));
        store.store()?;
        let excl = exclusions_path(dir.path(), DEFAULT_PROFILE);

        // Both fail to be stored
        let held = (lock(&prop)?, lock(&excl)?);
        store.config_mut().reverse_scroll = !store.config().reverse_scroll;
        assert!(store.exclusions_mut().add("C:\\Apps\\b.exe"));
        assert!(store.store().is_err());
        let of_settings = store.store_error().map(str::to_owned);
        let of_exclusions = store.list_store_error(ListKind::Exclusions).map(str::to_owned);
        assert!(of_settings.is_some() && of_exclusions.is_some());
        // The settings are checked first in the status, and in the reason while they are changed
        assert_eq!(store.store_status(), Some(StoreStatus::PropertiesSaveFailed));
        assert_eq!(store.unsaved_reason(), of_settings.as_deref());
        // The settings as stored again: the reason is of the excluded programs
        store.config_mut().reverse_scroll = !store.config().reverse_scroll;
        assert_eq!(store.unsaved_reason(), of_exclusions.as_deref());
        drop(held);
        Ok(())
    }
}
