//! The settings files of the versions before .W10Wheel.json, made a document of (`Document`) if it is
//! not there: a .properties file and three lists of programs for each profile, and the button
//! remapping. They are only read: an older version can still use them.
//!
//! The settings must work as before: only what is in the files is written in the document, and what is
//! not valid there is as not set.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Map, Value};

use crate::atomic_file;
use crate::config::{Config, custom_table_of_texts, parse_bool};
use crate::program_list::{ListKind, ProgramList, ntfs_upcase_utf16};
use crate::program_settings;
use crate::remap::{BUTTON_KEYS, KEY_ENABLED, RemapConfig};
use crate::settings::{DEFAULT_PROFILE, Document, LoadError, is_profile_name};

/// The files: .W10Wheel.<ext> (Default, and the remapping), .W10Wheel.<name>.<ext>
const PREFIX: &str = ".W10Wheel.";
const PROPERTIES: &str = "properties";
const REMAP: &str = "remap";

fn file_name(profile: &str, ext: &str) -> String {
    if profile == DEFAULT_PROFILE { format!("{PREFIX}{ext}") } else { format!("{PREFIX}{profile}.{ext}") }
}

/// The lines of a text, each ended by CRLF, LF or CR, as .NET File.ReadAllLines (str::lines does not
/// end one at a CR alone)
fn split_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.replace("\r\n", "\n").split(['\r', '\n']).map(str::to_owned).collect();
    // What is after the last end, if nothing is
    lines.pop_if(|line| line.is_empty());
    lines
}

/// The name and the value of a line (key=value) of the properties: "#" starts a comment
fn parse_line(line: &str) -> Option<(&str, &str)> {
    let without_comment = line.split_once('#').map_or(line, |(before, _)| before).trim();
    let (key, value) = without_comment.split_once('=')?;
    let key = key.trim();
    let value = value.trim();
    if key.is_empty() || key.chars().any(char::is_whitespace) || value.is_empty() {
        return None;
    }
    Some((key, value))
}

/// The last one of a name
fn parse_properties(lines: &[String]) -> BTreeMap<String, String> {
    lines.iter().filter_map(|line| parse_line(line)).map(|(key, value)| (key.to_owned(), value.to_owned())).collect()
}

/// None: not found. The other errors stop the migration: what is in a file that cannot be read would be
/// lost without a word. By reading it: another way to look for it may not tell one that cannot be
/// accessed from none (the others would be migrated without it).
fn read_lines(path: &Path) -> Result<Option<Vec<String>>, LoadError> {
    match fs::read(path) {
        // The older versions replaced the invalid bytes too
        Ok(bytes) => Ok(Some(split_lines(&atomic_file::decode_with_replacement(&bytes).0))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(LoadError::NotRead { path: path.to_owned(), error: err.to_string() }),
    }
}

/// Those of the files but Default, in the order of their names. Not those that cannot be the name of a
/// profile (e.g. only spaces), nor Default, whatever its case: a file of this name was never one of a
/// profile.
fn profile_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str()
            && let Some(name) = name.strip_prefix(PREFIX)
            && let Some(name) = name.strip_suffix(PROPERTIES)
            && let Some(name) = name.strip_suffix('.')
            && name != DEFAULT_PROFILE
            && is_profile_name(name)
            && !entry.path().is_dir()
        {
            names.push(name.to_owned());
        }
    }
    names.sort_by_cached_key(|name| (ntfs_upcase_utf16(name), name.clone()));
    Ok(names)
}

/// Whether there was a file of the profile
fn migrate_profile(dir: &Path, name: &str, document: &mut Document) -> Result<bool, LoadError> {
    let properties = read_lines(&dir.join(file_name(name, PROPERTIES)))?;
    let mut lists = Vec::new();
    for kind in [ListKind::Programs, ListKind::Exclusions, ListKind::HScroll] {
        if let Some(lines) = read_lines(&dir.join(file_name(name, kind.key())))? {
            let list = if kind == ListKind::Programs {
                program_settings::parse(&lines)
            } else {
                ProgramList::from_lines(lines)
            };
            lists.push((kind, list));
        }
    }
    if properties.is_none() && lists.is_empty() {
        return Ok(false);
    }
    // An empty one: there is none of its name to copy yet
    document.add_profile(name, name);
    if let Some(lines) = properties {
        let texts = parse_properties(&lines);
        document.set_settings(name, Config::settings_of_texts(&texts));
        document.set_settings(name, custom_table_of_texts(&texts));
    }
    for (kind, list) in lists {
        document.set_list(name, kind, &list);
    }
    Ok(true)
}

/// Whether there was one. Not migrated if a value is not valid: remapping was off then too.
fn migrate_remap(dir: &Path, document: &mut Document) -> Result<bool, LoadError> {
    let Some(lines) = read_lines(&dir.join(file_name(DEFAULT_PROFILE, REMAP)))? else {
        return Ok(false);
    };
    let texts = parse_properties(&lines);
    let mut values: Map<String, Value> = Map::new();
    if let Some(text) = texts.get(KEY_ENABLED) {
        // Null is not valid
        values.insert(KEY_ENABLED.to_owned(), parse_bool(text).into());
    }
    for key in BUTTON_KEYS {
        values.extend(texts.get(key).map(|text| (key.to_owned(), text.as_str().into())));
    }
    if RemapConfig::read(&values).is_some() {
        document.set_remap_values(values);
    }
    Ok(true)
}

/// The document made of the files, None if there are none. An error if one of them cannot be read: all
/// of them are tried again at the next load. The settings of the devices are not among them: they were
/// never in a file of a released version.
pub(crate) fn migrate(dir: &Path) -> Result<Option<Document>, LoadError> {
    let mut document = Document::default();
    let mut is_found = migrate_remap(dir, &mut document)?;
    let names =
        profile_names(dir).map_err(|err| LoadError::NotRead { path: dir.to_owned(), error: err.to_string() })?;
    for name in std::iter::once(DEFAULT_PROFILE).chain(names.iter().map(String::as_str)) {
        is_found |= migrate_profile(dir, name, &mut document)?;
    }
    Ok(is_found.then_some(document))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_end_at_any_line_end() {
        for newline in ["\r\n", "\n", "\r"] {
            let text = ["a", "", "b"].join(newline);
            assert_eq!(split_lines(&text), ["a", "", "b"]);
            assert_eq!(split_lines(&(text + newline)), ["a", "", "b"]);
        }
        assert_eq!(split_lines("a\rb\n\r\nc\n\rd"), ["a", "b", "", "c", "", "d"]);
        assert!(split_lines("").is_empty());
    }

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

    #[test]
    fn a_file_that_cannot_be_read_stops_the_migration() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir()?;
        assert_eq!(migrate(dir.path()), Ok(None));
        fs::write(dir.path().join(".W10Wheel.properties"), "accelTable=false")?;
        // Not one of a profile without its properties
        fs::write(dir.path().join(".W10Wheel.Test.exclusions"), "C:\\a.exe")?;
        let path = dir.path().join(".W10Wheel.hscroll");
        fs::write(&path, "")?;
        let locked = fs::OpenOptions::new().read(true).share_mode(0).open(&path)?;
        assert!(matches!(migrate(dir.path()), Err(LoadError::NotRead { path: p, .. }) if p == path));
        drop(locked);
        let document = migrate(dir.path()).unwrap().unwrap();
        assert_eq!(document.profile_names(), [DEFAULT_PROFILE]);
        assert!(document.list(DEFAULT_PROFILE, ListKind::HScroll).is_empty());
        Ok(())
    }
}
