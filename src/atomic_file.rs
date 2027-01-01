//! The settings file read and written whole. It is never written directly: it has all the settings,
//! and a write that is interrupted would leave it empty or half written. A temporary file in its
//! folder replaces it instead, and what it had before stays under one of two names, the file's or the
//! backup's, whatever fails.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_CANT_RESOLVE_FILENAME, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
};
use windows_sys::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};

/// The name of the file replaced until its replacement is done (ReplaceFile), after that of the file.
/// Not that of a backup that the user could have made (.bak): it is overwritten and deleted.
const BACKUP_SUFFIX: &str = ".replace-backup";

const TRIES: usize = 3;
const RETRY_DELAY: Duration = Duration::from_millis(10);

/// The file that a path leads to: that of a symbolic link, which stays one (its file is replaced). The
/// file may not exist.
fn target_of(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&current)?;
                // An absolute one replaces the folder
                current = current.parent().map_or(target.clone(), |folder| folder.join(&target));
            }
            Ok(_) => return Ok(current),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from_raw_os_error(ERROR_CANT_RESOLVE_FILENAME as i32))
}

fn backup_of(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(BACKUP_SUFFIX);
    name.into()
}

fn if_found<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// What the file has, or its backup if only that is there (nothing renamed): None if neither is
pub(crate) fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let target = target_of(path)?;
    match if_found(fs::read(&target))? {
        Some(bytes) => Ok(Some(bytes)),
        None => if_found(fs::read(backup_of(&target))),
    }
}

/// The backup gets the name of the file back if only the backup is there (W10Wheel or Windows ended
/// between the two renames of a replacement). An error if it cannot.
pub(crate) fn recover(path: &Path) -> io::Result<()> {
    let target = target_of(path)?;
    if !target.try_exists()? {
        if_found(fs::rename(backup_of(&target), &target))?;
    }
    Ok(())
}

/// Once the file is there, whole: a backup left would come back after the file is deleted (recover).
/// Not an error if it cannot be: tried again at the next load or store. Never the only one of the two.
pub(crate) fn delete_backup(path: &Path) {
    if let Ok(target) = target_of(path)
        && matches!(target.try_exists(), Ok(true))
    {
        let _ = fs::remove_file(backup_of(&target));
    }
}

/// The whole contents written: an error leaves what the file had. The attributes and the permissions
/// of the file are kept (ReplaceFile), and a read-only file is not replaced. Tried 3 times, for a file
/// open for a moment in another program (e.g. scanned).
pub(crate) fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_with(path, contents, replace_file)
}

/// `replace`: replace_file, another one in the tests
fn write_with(
    path: &Path,
    contents: &[u8],
    mut replace: impl FnMut(&Path, &Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let target = target_of(path)?;
    // Windows' own error (in its language)
    if let Some(meta) = if_found(fs::metadata(&target))?
        && (meta.is_dir() || meta.permissions().readonly())
    {
        return Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32));
    }
    let (temporary, mut file) = create_temp_file(&target)?;
    let written = file.write_all(contents).and_then(|()| file.sync_all());
    drop(file);
    let replaced = written.and_then(|()| replace_target(&target, &temporary, &mut replace));
    // Not left behind, whatever failed
    let _ = fs::remove_file(&temporary);
    replaced?;
    delete_backup(path);
    Ok(())
}

fn replace_target(
    target: &Path,
    temporary: &Path,
    replace: &mut impl FnMut(&Path, &Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let backup = backup_of(target);
    let mut tries = 0;
    loop {
        // Not there: a backup left is not the file (it may be older), and is deleted after
        let replaced = match target.try_exists() {
            Ok(false) => fs::rename(temporary, target),
            _ => replace(target, temporary, &backup),
        };
        let Err(err) = replaced else {
            return Ok(());
        };
        // It failed with the file under the name of its backup. Its other errors leave the file as it
        // was, if it is given a backup. An error here ends the write: recover does it at the next load.
        if err.raw_os_error() == Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 as i32) {
            fs::rename(&backup, target)?;
        }
        tries += 1;
        if tries == TRIES {
            return Err(err);
        }
        thread::sleep(RETRY_DELAY);
    }
}

/// As .NET File.Replace: if the attributes or the permissions cannot be merged (e.g. a file system
/// without them), the file is still replaced
fn replace_file(target: &Path, replacement: &Path, backup: &Path) -> io::Result<()> {
    let (target, replacement, backup) = (wide_path(target), wide_path(replacement), wide_path(backup));
    let ok = unsafe {
        ReplaceFileW(
            target.as_ptr(),
            replacement.as_ptr(),
            backup.as_ptr(),
            REPLACEFILE_IGNORE_MERGE_ERRORS,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// In the folder of `target`
fn create_temp_file(target: &Path) -> io::Result<(PathBuf, fs::File)> {
    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let name = target.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    loop {
        let suffix = format!("-{}-{}.tmp", std::process::id(), SEQUENCE.fetch_add(1, Ordering::Relaxed));
        // At most 255 characters, as any file name
        let prefix = truncate_utf16_prefix(&name, 255 - suffix.len());
        let temporary = target.with_file_name(format!("{prefix}{suffix}"));
        match OpenOptions::new().write(true).create_new(true).open(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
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

/// The text of a file, without its BOM, in the encoding that it tells (none: UTF-8). A byte not valid
/// is an error, not replaced: the next store would lose what it was.
pub(crate) fn decode(bytes: &[u8]) -> io::Result<String> {
    let (text, is_valid) = decode_with_replacement(bytes);
    if is_valid { Ok(text) } else { Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid character encoding")) }
}

/// What is not valid as U+FFFD, and whether all is
pub(crate) fn decode_with_replacement(bytes: &[u8]) -> (String, bool) {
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
        (String::from_utf8_lossy(rest).into_owned(), str::from_utf8(rest).is_ok())
    }
}

fn decode_utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> (String, bool) {
    let (units, rest) = bytes.as_chunks::<2>();
    collect_chars(char::decode_utf16(units.iter().copied().map(read)).map(Result::ok), rest)
}

fn decode_utf32(bytes: &[u8], read: fn([u8; 4]) -> u32) -> (String, bool) {
    let (units, rest) = bytes.as_chunks::<4>();
    collect_chars(units.iter().map(|unit| char::from_u32(read(*unit))), rest)
}

/// `rest`: the bytes of a unit cut at the end
fn collect_chars(chars: impl Iterator<Item = Option<char>>, rest: &[u8]) -> (String, bool) {
    let mut is_valid = true;
    let cut = (!rest.is_empty()).then_some(None);
    let text = chars
        .chain(cut)
        .map(|c| {
            is_valid &= c.is_some();
            c.unwrap_or(char::REPLACEMENT_CHARACTER)
        })
        .collect();
    (text, is_valid)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt, symlink_file};

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_SHARE_READ, FILE_SHARE_WRITE, SetFileAttributesW,
    };

    use super::*;

    fn set_readonly(path: &Path, readonly: bool) -> io::Result<()> {
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(path, permissions)
    }

    /// The names of the files of a folder
    fn files(dir: &Path) -> io::Result<Vec<String>> {
        let mut names: Vec<_> =
            fs::read_dir(dir)?.map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned())).collect::<io::Result<_>>()?;
        names.sort();
        Ok(names)
    }

    #[test]
    fn a_file_is_made_then_replaced_and_keeps_its_attributes() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("a.json");
        write(&path, b"1")?;
        let wide = wide_path(&path);
        assert_ne!(unsafe { SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_HIDDEN) }, 0);
        write(&path, b"22")?;
        assert_eq!(fs::read(&path)?, b"22");
        assert_ne!(fs::metadata(&path)?.file_attributes() & FILE_ATTRIBUTE_HIDDEN, 0);
        assert_eq!(files(dir.path())?, ["a.json"]);
        Ok(())
    }

    #[test]
    fn a_file_that_cannot_be_replaced_stays_as_it_was() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("a.json");
        write(&path, b"1")?;
        set_readonly(&path, true)?;
        assert_eq!(write(&path, b"2").unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        set_readonly(&path, false)?;
        // Open in a program that does not share its deletion: not written directly
        let open = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(&path)?;
        assert!(write(&path, b"2").is_err());
        drop(open);
        assert_eq!(fs::read(&path)?, b"1");
        assert_eq!(files(dir.path())?, ["a.json"]);
        write(&path, b"2")?;
        assert_eq!(fs::read(&path)?, b"2");
        Ok(())
    }

    /// As ReplaceFile when it fails midway: the file is under the name of its backup
    fn fail_midway(target: &Path, _: &Path, backup: &Path) -> io::Result<()> {
        fs::rename(target, backup)?;
        Err(io::Error::from_raw_os_error(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 as i32))
    }

    #[test]
    fn a_file_left_under_the_name_of_its_backup_gets_its_own_back() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("a.json");
        write(&path, b"1")?;
        let mut tries = 0;
        let result = write_with(&path, b"2", |target, temporary, backup| {
            tries += 1;
            assert_eq!(fs::read(target)?, b"1");
            fail_midway(target, temporary, backup)
        });
        assert!(result.is_err() && tries == TRIES);
        assert_eq!(fs::read(&path)?, b"1");
        assert_eq!(files(dir.path())?, ["a.json"]);

        // The next try can
        let mut tries = 0;
        write_with(&path, b"2", |target, temporary, backup| {
            tries += 1;
            if tries == 1 { fail_midway(target, temporary, backup) } else { replace_file(target, temporary, backup) }
        })?;
        assert_eq!(fs::read(&path)?, b"2");
        assert_eq!(files(dir.path())?, ["a.json"]);
        Ok(())
    }

    #[test]
    fn a_backup_left_alone_is_read_and_renamed_back_and_deleted_beside_the_file() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("a.json");
        let backup = backup_of(&path);
        assert_eq!(read(&path)?, None);
        recover(&path)?;
        fs::write(&backup, "1")?;
        // Never the only one of the two
        delete_backup(&path);
        assert_eq!(read(&path)?.as_deref(), Some(&b"1"[..]));
        assert_eq!(files(dir.path())?, ["a.json.replace-backup"]);

        // Open in another program: it cannot be renamed
        let open = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(&backup)?;
        assert!(recover(&path).is_err());
        drop(open);
        recover(&path)?;
        assert_eq!(files(dir.path())?, ["a.json"]);

        // Older than the file
        fs::write(&backup, "0")?;
        recover(&path)?;
        assert_eq!(read(&path)?.as_deref(), Some(&b"1"[..]));
        delete_backup(&path);
        assert_eq!(files(dir.path())?, ["a.json"]);

        // Left without the file at a write: not renamed back, deleted after
        fs::rename(&path, &backup)?;
        write(&path, b"2")?;
        assert_eq!(fs::read(&path)?, b"2");
        assert_eq!(files(dir.path())?, ["a.json"]);

        // Made by a write and opened in another program at once: written all the same
        let mut open = None;
        write_with(&path, b"3", |target, temporary, backup| {
            replace_file(target, temporary, backup)?;
            open = Some(OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(backup)?);
            Ok(())
        })?;
        assert!(open.is_some());
        assert_eq!(fs::read(&path)?, b"3");
        assert_eq!(files(dir.path())?, ["a.json", "a.json.replace-backup"]);
        Ok(())
    }

    #[test]
    fn a_link_stays_one_and_its_file_is_replaced() -> io::Result<()> {
        let (dir, links) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let (target, link) = (dir.path().join("real.json"), links.path().join("link.json"));
        if symlink_file(&target, &link).is_err() {
            // Creating one can need the Developer Mode or elevation
            return Ok(());
        }
        for contents in [b"1", b"2"] {
            write(&link, contents)?;
            assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
            assert_eq!(fs::read(&target)?, contents);
        }
        fs::rename(&target, backup_of(&target))?;
        assert_eq!(read(&link)?.as_deref(), Some(&b"2"[..]));
        recover(&link)?;
        assert_eq!(files(dir.path())?, ["real.json"]);
        Ok(())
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
    fn a_file_is_read_in_the_encoding_of_its_bom() {
        for text in ["日本語 😀\r\n", ""] {
            for bytes in in_all_encodings(text) {
                assert_eq!(decode(&bytes).unwrap(), text, "{bytes:02X?}");
            }
        }
    }

    #[test]
    fn a_byte_not_valid_is_an_error_or_replaced() {
        // A lone surrogate, and a file cut in the middle of a unit
        for (bytes, replaced) in [
            (&b"\xFFa"[..], "\u{FFFD}a"),
            (b"\xEF\xBB\xBF\xFFa", "\u{FFFD}a"),
            (b"\xFF\xFE\x00\xD8a\x00b", "\u{FFFD}a\u{FFFD}"),
            (b"\x00\x00\xFE\xFF\x00\x11\x00\x00\x00\x00\x00a\x00", "\u{FFFD}a\u{FFFD}"),
        ] {
            assert_eq!(decode(bytes).unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(decode_with_replacement(bytes), (replaced.to_owned(), false));
        }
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
        assert_eq!(long("r.json", Some(&at(246))), at(246));
        assert_eq!(long("r.json", Some(&at(247))), format!(r"\\?\{}", at(247)));
        // The same boundary for the path given, short and absolute: passed with no call
        assert_eq!(not_called(&at(246)), at(246));
        assert_eq!(not_called(r"C:\a\b.json"), r"C:\a\b.json");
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
        let full = format!(r"{cwd}\r.json");
        assert_eq!(long("r.json", Some(&full)), format!(r"\\?\{full}"));
        // Short with it: absolute, no prefix (as std)
        assert_eq!(long("r.json", Some(r"C:\w\r.json")), r"C:\w\r.json");
        // Rooted on the current drive, or relative to a drive's directory: not absolute
        assert_eq!(long(r"\a.json", Some(r"C:\a.json")), r"C:\a.json");
        assert_eq!(long("C:a.json", Some(r"C:\w\a.json")), r"C:\w\a.json");
        // Cannot be made absolute: as it is, not prefixed
        let unnormalized = format!(r"{}\..\a.json", "x".repeat(300));
        assert_eq!(long(&unnormalized, None), unnormalized);
    }

    #[test]
    fn wide_path_prefixes_paths_long_once_normalized() {
        let wide = |p: &str| String::from_utf16(&wide_path(Path::new(p))).unwrap();
        let long = "x".repeat(300);
        assert_eq!(wide(r"C:\a\b.json"), "C:\\a\\b.json\0");
        assert_eq!(wide(&format!(r"C:\{long}")), format!("\\\\?\\C:\\{long}\0"));
        assert_eq!(wide(&format!(r"C:\a\..\{long}")), format!("\\\\?\\C:\\{long}\0"));
        assert_eq!(wide(&format!(r"C:/a/{long}")), format!("\\\\?\\C:\\a\\{long}\0"));
        // Long, short once normalized: passed so
        assert_eq!(
            wide(&format!(r"C:\{long}\..\b.json")),
            "C:\\b.json\0"
        );
        // A file path as a device path (`\\.\`): `\\?\` if long, as it is if short
        assert_eq!(wide(&format!(r"\\.\C:\{long}")), format!("\\\\?\\C:\\{long}\0"));
        assert_eq!(wide(r"\\.\C:\a.json"), "\\\\.\\C:\\a.json\0");
        assert_eq!(
            wide(&format!(r"\\server\share\{long}")),
            format!("\\\\?\\UNC\\server\\share\\{long}\0")
        );
        assert_eq!(wide(&format!(r"\\?\C:\{long}")), format!("\\\\?\\C:\\{long}\0"));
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
        let path = deep.join("long.json");
        assert!(path.as_os_str().len() > 300);
        for contents in [b"0", b"1"] {
            write(&path, contents)?;
            assert_eq!(fs::read(&path)?, contents);
        }
        assert_eq!(files(&deep)?, ["long.json"]);
        // A name of the longest length: the temporary file has another
        let path = dir.path().join("x".repeat(200) + ".json");
        write(&path, b"1")?;
        write(&path, b"2")?;
        assert_eq!(fs::read(&path)?, b"2");
        Ok(())
    }
}
