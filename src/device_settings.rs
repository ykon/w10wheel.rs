//! The settings of the devices (mice, trackballs...), as .NET (DeviceSettings.fs): whether each is
//! used for scrolling, and its remapping (see remap). Common to all the properties, in
//! `.W10Wheel.devices` in the user directory. Only those that differ from the default are in the
//! file, each device by its hardware ID in brackets, then its settings (key=value).
//!
//! What is not known here, or not valid, is written back as it was read (e.g. the settings of a
//! newer version): only the lines of a setting that is changed are.

use std::io;
use std::path::{Path, PathBuf};

use crate::properties::TextFile;

pub const DEVICES_FILE_NAME: &str = ".W10Wheel.devices";

const SCROLL: &str = "scroll";

/// A device is that of an entry if its first hardware ID is the same text (not parsed), in any case
pub fn same_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The name and the value of a line (key=value)
fn setting_of(line: &str) -> Option<(&str, &str)> {
    line.split_once('=').map(|(name, value)| (name.trim(), value.trim()))
}

fn is_line_of(line: &str, name: &str) -> bool {
    setting_of(line).is_some_and(|(key, _)| key == name)
}

/// The lines of a device as they are in the file (trimmed)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceEntry {
    pub id: String,
    lines: Vec<String>,
}

impl DeviceEntry {
    /// The value of a setting: the last one of a name, as in the properties file
    pub fn value_of(&self, name: &str) -> Option<&str> {
        self.lines.iter().rev().filter_map(|line| setting_of(line)).find(|(key, _)| *key == name).map(|(_, value)| value)
    }

    /// Whether the device is used for scrolling: yes if it is not set, or not valid
    pub fn is_scroll(&self) -> bool {
        !self.value_of(SCROLL).is_some_and(|value| value.eq_ignore_ascii_case("false"))
    }
}

/// The devices that have settings, in the order of the file
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceEntries(Vec<DeviceEntry>);

impl DeviceEntries {
    /// The sections as those of the programs (program_settings::parse): the lines after a device
    /// already in, a line in brackets that is not valid, or before the first device, are dropped. A
    /// device with nothing set is not kept.
    pub fn parse(lines: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut entries = Self::default();
        let mut in_device = false;
        for line in lines {
            let line = line.as_ref().trim();
            if let Some(rest) = line.strip_prefix('[') {
                let id = rest.strip_suffix(']').unwrap_or_default().trim();
                in_device = !id.is_empty() && entries.get(id).is_none();
                if in_device {
                    entries.0.push(DeviceEntry { id: id.to_owned(), lines: Vec::new() });
                }
            } else if in_device
                && !line.is_empty()
                && let Some(entry) = entries.0.last_mut()
            {
                entry.lines.push(line.to_owned());
            }
        }
        entries.0.retain(|entry| !entry.lines.is_empty());
        entries
    }

    /// The lines written, an empty one between the devices. A device with nothing set is not written.
    pub fn to_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for entry in self.0.iter().filter(|entry| !entry.lines.is_empty()) {
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!("[{}]", entry.id));
            lines.extend(entry.lines.iter().cloned());
        }
        lines
    }

    pub fn iter(&self) -> impl Iterator<Item = &DeviceEntry> {
        self.0.iter()
    }

    pub fn get(&self, id: &str) -> Option<&DeviceEntry> {
        self.0.iter().find(|entry| same_id(&entry.id, id))
    }

    /// Whether the device of an ID is not used for scrolling, and whether some device is not
    pub fn is_excluded(&self, id: &str) -> bool {
        self.get(id).is_some_and(|entry| !entry.is_scroll())
    }

    pub fn has_excluded(&self) -> bool {
        self.0.iter().any(|entry| !entry.is_scroll())
    }

    /// Whether a device is used for scrolling: the default is not written
    pub fn set_scroll(&mut self, id: &str, scroll: bool) {
        self.change(id, |entry| {
            if entry.is_scroll() != scroll {
                entry.lines.retain(|line| !is_line_of(line, SCROLL));
                if !scroll {
                    entry.lines.insert(0, format!("{SCROLL}=false"));
                }
            }
        });
    }

    /// Settings of a device (`names`) replaced by others (`lines`; its remapping: see remap)
    pub(crate) fn set_lines(&mut self, id: &str, names: &[&str], lines: impl IntoIterator<Item = String>) {
        self.change(id, |entry| {
            entry.lines.retain(|line| !names.iter().any(|name| is_line_of(line, name)));
            entry.lines.extend(lines);
        });
    }

    /// Whatever is set for the device
    pub fn remove(&mut self, id: &str) {
        self.0.retain(|entry| !same_id(&entry.id, id));
    }

    fn change(&mut self, id: &str, change: impl FnOnce(&mut DeviceEntry)) {
        let i = self.0.iter().position(|entry| same_id(&entry.id, id)).unwrap_or_else(|| {
            self.0.push(DeviceEntry { id: id.to_owned(), lines: Vec::new() });
            self.0.len() - 1
        });
        change(&mut self.0[i]);
        self.0.retain(|entry| !entry.lines.is_empty());
    }
}

pub fn devices_path(dir: &Path) -> PathBuf {
    dir.join(DEVICES_FILE_NAME)
}

/// The settings of the devices in use, and their file: read at startup only, whatever the
/// properties. If it could not be read (e.g. locked), nothing is set, and nothing is stored (it
/// would replace the file).
#[derive(Debug, Default)]
pub struct DeviceStore {
    /// None without a user directory: nothing can be saved
    path: Option<PathBuf>,
    entries: DeviceEntries,
    /// The lines of the file
    stored: Vec<String>,
    loaded: bool,
    store_error: Option<String>,
}

impl DeviceStore {
    pub fn load(dir: Option<&Path>) -> Self {
        let Some(path) = dir.map(devices_path) else {
            return Self::default();
        };
        let (entries, loaded) = match TextFile::read(&path) {
            Ok(file) => (DeviceEntries::parse(file.lines), true),
            Err(err) => (DeviceEntries::default(), err.kind() == io::ErrorKind::NotFound),
        };
        Self { path: Some(path), stored: entries.to_lines(), entries, loaded, store_error: None }
    }

    pub fn entries(&self) -> &DeviceEntries {
        &self.entries
    }

    /// In use at once, stored by `store`
    pub fn entries_mut(&mut self) -> &mut DeviceEntries {
        &mut self.entries
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Why the last changes are not in the file
    pub fn store_error(&self) -> Option<&str> {
        self.store_error.as_deref()
    }

    pub fn is_unstored(&self) -> bool {
        self.loaded && self.entries.to_lines() != self.stored
    }

    /// Only if they have changed since they were read or stored. If they could not be, they stay in
    /// use, and are stored the next time.
    pub fn store(&mut self) {
        if !self.is_unstored() {
            // As stored (e.g. a change that could not be stored, undone)
            self.store_error = None;
        } else if let Err(err) = self.write(self.entries.to_lines()) {
            self.store_error = Some(err.to_string());
        }
    }

    /// Entries written before they are in use, whole: with what could not be stored before. If they
    /// cannot be, nothing has changed.
    pub fn try_store(&mut self, entries: DeviceEntries) -> io::Result<()> {
        if !self.loaded {
            return Err(io::Error::other("The devices file has not been read"));
        }
        self.write(entries.to_lines())?;
        self.entries = entries;
        Ok(())
    }

    /// The file is deleted when nothing is set
    fn write(&mut self, lines: Vec<String>) -> io::Result<()> {
        let path = self.path.as_deref().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "USERPROFILE"))?;
        if lines.is_empty() {
            TextFile::remove(path)?;
        } else {
            TextFile::write(path, &TextFile { lines: lines.clone() })?;
        }
        self.stored = lines;
        self.store_error = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    const A: &str = "HID\\VID_260D&PID_1001&REV_0200&MI_01&Col01";
    const B: &str = "HID\\VID_046D&PID_C52B&REV_1201";

    fn parse(text: &str) -> DeviceEntries {
        DeviceEntries::parse(text.lines())
    }

    fn text(entries: &DeviceEntries) -> String {
        entries.to_lines().join("\n")
    }

    fn set_readonly(path: &Path, readonly: bool) -> io::Result<()> {
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(path, permissions)
    }

    #[test]
    fn a_device_is_used_for_scrolling_unless_its_scroll_is_false() {
        let scrolls = |lines: &str| !parse(&format!("[{A}]\n{lines}")).is_excluded(A);
        for lines in ["scroll=false", " scroll = FALSE ", "scroll=true\nscroll=false"] {
            assert!(!scrolls(lines), "{lines}");
        }
        for lines in ["", "scroll=true", "scroll=no", "scroll=", "scroll", "Scroll=false", "scroll=false\nscroll=x"] {
            assert!(scrolls(lines), "{lines}");
        }
    }

    #[test]
    fn the_lines_after_a_device_already_in_or_not_valid_are_not_given_to_another() {
        for bad in ["[]", "[ ]", "[", &format!("[{B}"), &format!("[{}]", A.to_lowercase())] {
            let entries = parse(&format!("scroll=false\n[{A}]\nremap=none\n{bad}\nscroll=false"));
            assert_eq!(text(&entries), format!("[{A}]\nremap=none"), "{bad}");
        }
    }

    #[test]
    fn only_the_scroll_of_the_device_changed_is_written() {
        let read = format!("[{A}]\nremap=own\nright=Midle\nnew=1\n\n[{B}]\nscroll=maybe\nremap=none");
        let mut entries = parse(&read);
        assert_eq!(text(&entries), read);
        entries.set_scroll(&A.to_lowercase(), false);
        assert!(entries.is_excluded(&A.to_uppercase()) && !entries.is_excluded(B) && entries.has_excluded());
        assert_eq!(
            text(&entries),
            format!("[{A}]\nscroll=false\nremap=own\nright=Midle\nnew=1\n\n[{B}]\nscroll=maybe\nremap=none")
        );
        // On again: as it was
        entries.set_scroll(A, true);
        // Not changed: a value not valid stays
        entries.set_scroll(B, true);
        assert_eq!(text(&entries), read);
        entries.set_scroll(B, false);
        assert!(text(&entries).ends_with(&format!("[{B}]\nscroll=false\nremap=none")));
        entries.remove(&A.to_lowercase());
        assert_eq!(text(&entries), format!("[{B}]\nscroll=false\nremap=none"));
    }

    #[test]
    fn a_device_with_nothing_set_is_not_kept() {
        let mut entries = DeviceEntries::default();
        entries.set_scroll(A, true);
        assert_eq!(entries, DeviceEntries::default());
        entries.set_scroll(A, false);
        entries.set_scroll(A, true);
        assert_eq!(entries, DeviceEntries::default());
        // Nor read: it would be listed, and its deletion would change nothing to store
        assert_eq!(parse(&format!("[{A}]\n[{B}]")), DeviceEntries::default());
        // The lines of the same device after it are dropped still
        assert_eq!(parse(&format!("[{A}]\n[{B}]\n[{A}]\nscroll=false")), DeviceEntries::default());
    }

    #[test]
    fn the_file_is_written_when_a_device_is_changed_and_deleted_when_none_is_set() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = devices_path(dir.path());
        let mut store = DeviceStore::load(Some(dir.path()));
        assert!(store.is_loaded() && !store.is_unstored());
        store.entries_mut().set_scroll(A, false);
        assert!(store.is_unstored());
        store.store();
        assert!(!store.is_unstored());
        assert_eq!(fs::read_to_string(&path)?, format!("[{A}]\r\nscroll=false\r\n"));

        let mut store = DeviceStore::load(Some(dir.path()));
        assert!(store.entries().is_excluded(A));
        store.entries_mut().set_scroll(A, true);
        store.store();
        assert!(!path.exists() && store.store_error().is_none());
        Ok(())
    }

    #[test]
    fn nothing_is_stored_if_the_file_could_not_be_read() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = devices_path(dir.path());
        let written = format!("[{A}]\nscroll=false");
        fs::write(&path, &written)?;
        let locked = OpenOptions::new().read(true).share_mode(0).open(&path)?;
        let mut store = DeviceStore::load(Some(dir.path()));
        drop(locked);
        assert!(!store.is_loaded() && !store.entries().has_excluded());
        store.entries_mut().set_scroll(B, false);
        store.store();
        assert!(!store.is_unstored());
        assert!(store.try_store(DeviceEntries::default()).is_err());
        assert_eq!(fs::read_to_string(&path)?, written);
        Ok(())
    }

    #[test]
    fn a_change_that_could_not_be_stored_stays_and_is_stored_the_next_time() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = devices_path(dir.path());
        fs::write(&path, format!("[{A}]\nremap=none"))?;
        let mut store = DeviceStore::load(Some(dir.path()));
        set_readonly(&path, true)?;
        store.entries_mut().set_scroll(A, false);
        store.store();
        assert!(store.store_error().is_some() && store.is_unstored() && store.entries().is_excluded(A));
        // Nor whole: nothing is changed
        assert!(store.try_store(DeviceEntries::default()).is_err());
        assert!(store.entries().is_excluded(A));
        // Undone: nothing left to store
        store.entries_mut().set_scroll(A, true);
        store.store();
        assert!(store.store_error().is_none());

        store.entries_mut().set_scroll(A, false);
        store.store();
        set_readonly(&path, false)?;
        store.store();
        assert!(store.store_error().is_none());
        assert_eq!(fs::read_to_string(&path)?, format!("[{A}]\r\nscroll=false\r\nremap=none\r\n"));
        Ok(())
    }
}
