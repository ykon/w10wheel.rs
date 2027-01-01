//! All the settings in one file (.W10Wheel.json), shared with the Java and .NET versions: the
//! profiles, each with its settings and its three lists of programs, and the button remapping and the
//! settings of the devices, common to them. Read whole into a document (`Document`), in which only
//! what the user changes is written: what is not known here (e.g. of a newer version), or not valid,
//! stays as it was read. What is not in it has its default value.
//!
//! How the values are read must be the same in the three versions: they share the samples of the tests
//! (tests/settings-samples).

use std::collections::HashMap;
use std::env;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::atomic_file;
use crate::config::{Config, UiLanguage, keys};
use crate::device_settings::{self, DeviceEntries, same_id};
use crate::old_settings;
use crate::program_list::{ListKind, ProgramList, normalize_program_entry, ntfs_upcase_utf16};
use crate::program_settings::Overrides;
use crate::remap::{DeviceMapping, RemapConfig};

pub const PROGRAM_NAME: &str = "W10Wheel";
pub const FILE_NAME: &str = ".W10Wheel.json";
pub const DEFAULT_PROFILE: &str = "Default";

const VERSION: i64 = 1;

const VERSION_KEY: &str = "version";
const REMAP: &str = "remap";
const DEVICES: &str = "devices";
const PROFILES: &str = "profiles";
const SETTINGS: &str = "settings";
const PROGRAM: &str = "program";

/// The longest name that a command can send (--sendLoadProp), in UTF-16 code units
const NAME_MAX: usize = 255;
const INVALID_FILE_CHARS: &str = "\"<>|:*?\\/";

/// Why the file cannot be read: nothing is stored until it can (it would lose what the file has)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    NewerVersion,
    /// `path`: the file, or that of an older version (old_settings)
    NotRead { path: PathBuf, error: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileNameError {
    LeadingOrTrailingSpaces,
    StartsWithDoubleDash,
    ReservedDefault,
    InvalidChars,
    TooLong,
    AlreadyExists,
}

fn is_default_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_PROFILE)
}

/// A name that a profile other than Default can have
pub(crate) fn validate_profile_name(name: &str) -> Result<(), ProfileNameError> {
    if name.trim().is_empty() {
        Err(ProfileNameError::LeadingOrTrailingSpaces)
    } else if name.starts_with("--") {
        Err(ProfileNameError::StartsWithDoubleDash)
    } else if is_default_name(name) {
        Err(ProfileNameError::ReservedDefault)
    } else if name.chars().any(|c| c < ' ' || INVALID_FILE_CHARS.contains(c)) {
        Err(ProfileNameError::InvalidChars)
    } else if name.encode_utf16().count() > NAME_MAX {
        Err(ProfileNameError::TooLong)
    } else {
        Ok(())
    }
}

/// Whether a name is that of a profile: another one in the file (e.g. not possible as an argument) is
/// kept as what is not known here
pub(crate) fn is_profile_name(name: &str) -> bool {
    name == DEFAULT_PROFILE || validate_profile_name(name).is_ok()
}

/// The name of a profile among those listed, whatever the case of the one given: the same one first.
/// Default always exists.
pub fn find_profile<'a>(names: &'a [String], name: &str) -> Option<&'a str> {
    if is_default_name(name) {
        return Some(DEFAULT_PROFILE);
    }
    let key = ntfs_upcase_utf16(name);
    names
        .iter()
        .find(|n| *n == name)
        .or_else(|| names.iter().find(|n| ntfs_upcase_utf16(n) == key))
        .map(String::as_str)
}

/// The object of a name, made if it is not there
fn object_in<'a>(parent: &'a mut Map<String, Value>, name: &str) -> &'a mut Map<String, Value> {
    parent.entry(name).or_insert_with(|| Value::Object(Map::new())).as_object_mut().expect("checked when it was read")
}

fn array_in<'a>(parent: &'a mut Map<String, Value>, name: &str) -> &'a mut Vec<Value> {
    parent.entry(name).or_insert_with(|| Value::Array(Vec::new())).as_array_mut().expect("checked when it was read")
}

/// The entry of an element of a list, None if it is not one: ignored, but kept
fn entry_of(kind: ListKind, element: &Value) -> Option<String> {
    let text = if kind == ListKind::Programs { element.as_object()?.get(PROGRAM)? } else { element };
    normalize_program_entry(text.as_str()?)
}

fn new_element(kind: ListKind, entry: &str) -> Value {
    if kind == ListKind::Programs { Map::from_iter([(PROGRAM.to_owned(), entry.into())]).into() } else { entry.into() }
}

fn read_list(kind: ListKind, elements: &[Value]) -> ProgramList {
    let mut list = ProgramList::new();
    for element in elements {
        // The first element of each
        if let Some(entry) = entry_of(kind, element)
            && list.add(&entry)
            && kind == ListKind::Programs
            && let Some(program) = element.as_object()
        {
            list.update(&entry, |overrides| *overrides = Overrides::read(program));
        }
    }
    list
}

/// What the file has
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    root: Map<String, Value>,
}

impl Default for Document {
    fn default() -> Self {
        Self { root: Map::from_iter([(VERSION_KEY.to_owned(), VERSION.into())]) }
    }
}

impl Document {
    /// `path` is for its error
    pub(crate) fn parse(path: &Path, text: &str) -> Result<Self, LoadError> {
        let not_read = |error: String| LoadError::NotRead { path: path.to_owned(), error };
        let root = match serde_json::from_str(text) {
            Ok(Value::Object(root)) => root,
            Ok(_) => return Err(not_read("Not a JSON object".to_owned())),
            Err(err) => return Err(not_read(err.to_string())),
        };
        match root.get(VERSION_KEY).and_then(Value::as_i64) {
            Some(VERSION) => {}
            Some(version) if version > VERSION => return Err(LoadError::NewerVersion),
            _ => return Err(not_read(format!("Not valid: {VERSION_KEY}"))),
        }
        let document = Self { root };
        match document.invalid_part() {
            None => Ok(document),
            Some(name) => Err(not_read(format!("Not valid: {name}"))),
        }
    }

    /// The parts must be objects or arrays: the whole file is not read otherwise. A profile without a
    /// name of one is not looked at.
    fn invalid_part(&self) -> Option<&str> {
        fn check<'a>(parent: &Map<String, Value>, name: &'a str, is_part: fn(&Value) -> bool) -> Option<&'a str> {
            parent.get(name).is_some_and(|part| !is_part(part)).then_some(name)
        }
        check(&self.root, REMAP, Value::is_object)
            .or_else(|| check(&self.root, DEVICES, Value::is_array))
            .or_else(|| check(&self.root, PROFILES, Value::is_object))
            .or_else(|| {
                let profiles = self.root.get(PROFILES)?.as_object()?;
                profiles.iter().filter(|(name, _)| is_profile_name(name)).find_map(|(name, profile)| {
                    let Some(profile) = profile.as_object() else {
                        return Some(name.as_str());
                    };
                    check(profile, SETTINGS, Value::is_object).or_else(|| {
                        ListKind::ALL.into_iter().find_map(|kind| check(profile, kind.key(), Value::is_array))
                    })
                })
            })
    }

    pub(crate) fn to_text(&self) -> String {
        serde_json::to_string_pretty(&self.root).expect("JSON values have a text")
    }

    /// Default first (always: with its default values if it is not in the file), then the others in
    /// the order of their names
    pub fn profile_names(&self) -> Vec<String> {
        let profiles = self.root.get(PROFILES).and_then(Value::as_object);
        let mut others: Vec<String> = profiles
            .into_iter()
            .flat_map(Map::keys)
            .filter(|name| *name != DEFAULT_PROFILE && is_profile_name(name))
            .cloned()
            .collect();
        others.sort_by_cached_key(|name| (ntfs_upcase_utf16(name), name.encode_utf16().collect::<Vec<_>>()));
        others.insert(0, DEFAULT_PROFILE.to_owned());
        others
    }

    /// None: a profile with nothing set (Default not in the file)
    fn profile(&self, name: &str) -> Option<&Map<String, Value>> {
        self.root.get(PROFILES)?.get(name)?.as_object()
    }

    fn profile_to_change(&mut self, name: &str) -> &mut Map<String, Value> {
        object_in(object_in(&mut self.root, PROFILES), name)
    }

    /// The settings of a profile as they are in the file
    pub fn settings(&self, profile: &str) -> Option<&Map<String, Value>> {
        self.profile(profile)?.get(SETTINGS)?.as_object()
    }

    /// Settings replaced by these, or added
    pub fn set_settings(&mut self, profile: &str, values: impl IntoIterator<Item = (String, Value)>) {
        let mut values = values.into_iter().peekable();
        if values.peek().is_some() {
            object_in(self.profile_to_change(profile), SETTINGS).extend(values);
        }
    }

    pub fn set_custom_table(&mut self, profile: &str, thresholds: &[i32], multipliers: &[f64]) {
        self.set_settings(
            profile,
            [
                (keys::CUSTOM_ACCEL_THRESHOLD.to_owned(), thresholds.into()),
                (keys::CUSTOM_ACCEL_MULTIPLIER.to_owned(), multipliers.into()),
            ],
        );
    }

    /// A copy of another one, with what is not known here. Nothing set if that one is not in the file.
    pub fn add_profile(&mut self, source: &str, name: &str) {
        let copy = match self.profile(source) {
            Some(profile) => profile.clone(),
            None => Map::from_iter([(SETTINGS.to_owned(), Map::new().into())]),
        };
        object_in(&mut self.root, PROFILES).insert(name.to_owned(), copy.into());
    }

    pub fn remove_profile(&mut self, name: &str) {
        if let Some(Value::Object(profiles)) = self.root.get_mut(PROFILES) {
            profiles.shift_remove(name);
        }
    }

    /// The settings and the lists of a profile back to their default values: the language and the
    /// numbers of the custom table are kept, and what is not known here in the settings
    pub fn reset_profile(&mut self, name: &str) {
        let Some(Value::Object(profile)) = self.root.get_mut(PROFILES).and_then(|profiles| profiles.get_mut(name))
        else {
            return;
        };
        if let Some(Value::Object(settings)) = profile.get_mut(SETTINGS) {
            let known = Config::default().to_settings();
            settings.retain(|key, _| key == keys::UI_LANGUAGE || !known.contains_key(key));
        }
        for kind in ListKind::ALL {
            profile.shift_remove(kind.key());
        }
    }

    /// The entries of a list in its order, with the settings of the programs
    pub fn list(&self, profile: &str, kind: ListKind) -> ProgramList {
        match self.profile(profile).and_then(|profile| profile.get(kind.key())?.as_array()) {
            Some(elements) => read_list(kind, elements),
            None => kind.defaults().clone(),
        }
    }

    /// A list with these entries: the elements of the others are removed (with those ignored as they
    /// are already in), and those not in it are added at its end. It is not written if it has only its
    /// default entries. Of the settings of the programs, only those that change are written.
    pub fn set_list(&mut self, profile: &str, kind: ListKind, list: &ProgramList) {
        let current = self.list(profile, kind);
        if current.len() != list.len() || current.entries().any(|entry| !list.contains(entry)) {
            let profile = self.profile_to_change(profile);
            let elements = array_in(profile, kind.key());
            elements.retain(|element| entry_of(kind, element).is_none_or(|entry| list.contains(&entry)));
            let kept = read_list(kind, elements);
            elements.extend(list.entries().filter(|entry| !kept.contains(entry)).map(|entry| new_element(kind, entry)));
            if read_list(kind, elements).same_entries(kind.defaults())
                && elements.iter().all(|element| entry_of(kind, element).is_some())
            {
                profile.shift_remove(kind.key());
            }
        }
        if kind == ListKind::Programs && self.list(profile, kind) != *list {
            self.set_overrides(profile, list);
        }
    }

    /// The elements of a program after its first one are removed if that one changes: they would be
    /// used once it is not there any more
    fn set_overrides(&mut self, profile: &str, programs: &ProgramList) {
        let kind = ListKind::Programs;
        let mut is_changed: HashMap<Box<[u16]>, bool> = HashMap::new();
        array_in(self.profile_to_change(profile), kind.key()).retain_mut(|element| {
            let Some(entry) = entry_of(kind, element) else {
                return true;
            };
            let Some(program) = element.as_object_mut() else {
                return true;
            };
            let key = ntfs_upcase_utf16(&entry);
            if let Some(is_changed) = is_changed.get(&key) {
                return !is_changed;
            }
            is_changed.insert(key, programs.overrides(&entry).write(program));
            true
        });
    }

    /// The common mapping of the buttons: None if it is not valid
    pub fn remap(&self) -> Option<RemapConfig> {
        match self.root.get(REMAP).and_then(Value::as_object) {
            Some(remap) => RemapConfig::read(remap),
            None => Some(RemapConfig::default()),
        }
    }

    pub fn set_remap(&mut self, config: &RemapConfig) {
        object_in(&mut self.root, REMAP).extend(config.values());
    }

    /// As they are (old_settings)
    pub(crate) fn set_remap_values(&mut self, values: Map<String, Value>) {
        if !values.is_empty() {
            self.root.insert(REMAP.to_owned(), values.into());
        }
    }

    pub fn devices(&self) -> DeviceEntries {
        self.root.get(DEVICES).map(DeviceEntries::read).unwrap_or_default()
    }

    /// Whether a device is used for scrolling: the default is not written
    pub fn set_scroll(&mut self, id: &str, scroll: bool) {
        if self.devices().is_excluded(id) == scroll {
            let value = (!scroll).then(|| (device_settings::SCROLL, false.into()));
            self.set_device(id, &[device_settings::SCROLL], value.into_iter().collect());
        }
    }

    pub fn set_device_remap(&mut self, id: &str, mapping: &DeviceMapping) {
        self.set_device(id, &DeviceMapping::KEYS, mapping.values());
    }

    /// Settings of a device (`keys`) replaced by others (`values`). Written in its element: the first
    /// one used, else the first of those ignored (a newer version, which knows what they have, would
    /// use it, not one added after it), else a new one. The others used are removed: the next one
    /// would be used instead of the first once it is not there any more. An element with nothing left
    /// but its ID is removed.
    fn set_device(&mut self, id: &str, keys: &[&str], values: Vec<(&'static str, Value)>) {
        let elements = array_in(&mut self.root, DEVICES);
        let is_of_id = |element: &Value| device_settings::id_of(element).is_some_and(|other| same_id(other, id));
        let of_id = (0..elements.len()).filter(|&i| is_of_id(&elements[i]));
        let (used, ignored): (Vec<_>, Vec<_>) = of_id.partition(|&i| device_settings::is_used(&elements[i]));
        let first = used.first().or(ignored.first()).copied().unwrap_or(elements.len());
        if !used.is_empty() || !values.is_empty() {
            if first == elements.len() {
                elements.push(Map::from_iter([(device_settings::ID.to_owned(), id.into())]).into());
            }
            let device = elements[first].as_object_mut().expect("it has an ID");
            device.retain(|key, _| !keys.contains(&key.as_str()) || values.iter().any(|(k, _)| k == key));
            device.extend(values.into_iter().map(|(key, value)| (key.to_owned(), value)));
            let is_empty = device.len() == 1;
            let mut i = 0..;
            elements.retain(|_| {
                let i = i.next();
                !(i == Some(first) && is_empty || used.iter().skip(1).any(|&other| i == Some(other)))
            });
        }
        self.remove_devices_if_empty();
    }

    /// Whatever is set for it here: its elements ignored stay
    pub fn remove_device(&mut self, id: &str) {
        array_in(&mut self.root, DEVICES).retain(|element| {
            !(device_settings::is_used(element) && device_settings::id_of(element).is_some_and(|other| same_id(other, id)))
        });
        self.remove_devices_if_empty();
    }

    fn remove_devices_if_empty(&mut self) {
        if self.root.get(DEVICES).and_then(Value::as_array).is_some_and(Vec::is_empty) {
            self.root.shift_remove(DEVICES);
        }
    }
}

/// The document, and the file it is read from and stored in
#[derive(Debug)]
pub struct SettingsFile {
    /// None without a user directory: never read, so never stored
    dir: Option<PathBuf>,
    document: Document,
    /// Read, and not failed to be since: only then it is stored
    is_loaded: bool,
    /// Read once: the document is what the file had then (else it has the default values only)
    is_ever_loaded: bool,
    load_error: Option<LoadError>,
    store_error: Option<String>,
    /// How many times the file was written, for the dialogs: whether it could be since an error
    writes: u32,
    /// The text of the document as it was read or stored, not that of the file (another version writes
    /// the same values in another way). None: not stored yet (made of the files of an older version).
    stored: Option<String>,
}

pub fn user_profile_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE").map(PathBuf::from).filter(|path| path.is_absolute())
}

impl SettingsFile {
    /// Not read yet
    pub fn new(dir: Option<PathBuf>) -> Self {
        let document = Document::default();
        Self {
            dir,
            stored: Some(document.to_text()),
            document,
            is_loaded: false,
            is_ever_loaded: false,
            load_error: None,
            store_error: None,
            writes: 0,
        }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    fn path(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(FILE_NAME))
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    /// In use at once, stored by `store`
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub fn is_loaded(&self) -> bool {
        self.is_loaded
    }

    pub fn is_ever_loaded(&self) -> bool {
        self.is_ever_loaded
    }

    pub fn load_error(&self) -> Option<&LoadError> {
        self.load_error.as_ref()
    }

    /// Why the last changes are not in the file
    pub fn store_error(&self) -> Option<&str> {
        self.store_error.as_deref()
    }

    pub fn writes(&self) -> u32 {
        self.writes
    }

    /// Also the changes made while the file cannot be read
    pub fn is_unstored(&self) -> bool {
        self.stored.as_ref() != Some(&self.document.to_text())
    }

    /// `recover`: only a load does (see atomic_file::recover), before the files of an older version
    /// are looked for, as the backup has the last settings
    fn read(&self, recover: bool) -> Result<Option<Document>, LoadError> {
        let Some(path) = self.path() else {
            return Err(LoadError::NotRead { path: FILE_NAME.into(), error: "USERPROFILE".to_owned() });
        };
        let bytes = if recover { atomic_file::recover(&path) } else { Ok(()) }.and_then(|()| atomic_file::read(&path));
        match bytes.and_then(|bytes| bytes.as_deref().map(atomic_file::decode).transpose()) {
            Ok(text) => text.map(|text| Document::parse(&path, &text)).transpose(),
            Err(err) => Err(LoadError::NotRead { path, error: err.to_string() }),
        }
    }

    fn migrate(&self) -> Result<Option<Document>, LoadError> {
        self.dir.as_deref().map_or(Ok(None), old_settings::migrate)
    }

    /// The document as `load` would read it, but nothing is written, renamed or kept: before the lock of
    /// the second instance (e.g. the language of its error)
    pub fn peek(&self) -> Result<Document, LoadError> {
        match self.read(false)? {
            Some(document) => Ok(document),
            None => Ok(self.migrate()?.unwrap_or_default()),
        }
    }

    /// At startup (after the lock) and at a Reload. If it cannot be read: the document stays (that of
    /// the default values at startup), not stored until it can. None of the files: nothing is written
    /// before the first change.
    pub fn load(&mut self) -> Result<(), LoadError> {
        let read = self.read(true).and_then(|document| match document {
            Some(document) => Ok((document, true)),
            None => Ok(match self.migrate()? {
                Some(document) => (document, false),
                None => (Document::default(), true),
            }),
        });
        match read {
            Ok((document, is_stored)) => {
                self.stored = is_stored.then(|| document.to_text());
                self.document = document;
                self.is_loaded = true;
                self.is_ever_loaded = true;
                self.load_error = None;
                self.store_error = None;
                if let Some(path) = self.path() {
                    atomic_file::delete_backup(&path);
                }
                self.store();
                Ok(())
            }
            Err(err) => {
                self.is_loaded = false;
                self.load_error = Some(err.clone());
                Err(err)
            }
        }
    }

    /// Writes the document if it has changed since it was read or stored. If it cannot be written: with
    /// the next change.
    pub fn store(&mut self) {
        if self.is_loaded {
            let text = self.document.to_text();
            // As stored (e.g. a change that could not be stored, undone): no error any more
            self.store_error = self.write(text).err().map(|err| err.to_string());
        }
    }

    /// A change that is made only if it can be stored, with what could not be before
    pub fn try_store(&mut self, change: impl FnOnce(&mut Document)) -> io::Result<()> {
        if !self.is_loaded {
            return Err(io::Error::other("The settings file has not been read"));
        }
        let mut document = self.document.clone();
        change(&mut document);
        self.write(document.to_text())?;
        self.document = document;
        self.store_error = None;
        Ok(())
    }

    /// Not if it is as stored
    fn write(&mut self, text: String) -> io::Result<()> {
        if self.stored.as_ref() == Some(&text) {
            return Ok(());
        }
        let path = self.path().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "USERPROFILE"))?;
        atomic_file::write(&path, text.as_bytes())?;
        self.writes += 1;
        self.stored = Some(text);
        Ok(())
    }
}

/// The language of a profile (that of the system if it is not set) before the settings are loaded
pub fn peek_language(dir: Option<PathBuf>, profile: Option<&str>, system_lang: UiLanguage) -> UiLanguage {
    let Ok(document) = SettingsFile::new(dir).peek() else {
        return system_lang;
    };
    let names = document.profile_names();
    let name = profile.and_then(|name| find_profile(&names, name)).unwrap_or(DEFAULT_PROFILE);
    document.settings(name).map_or(system_lang, |settings| Config::from_settings(settings, system_lang).ui_language)
}

#[cfg(test)]
impl Document {
    /// With these parts (`json!`) beside its version
    pub(crate) fn with(parts: Value) -> Self {
        let mut document = Self::default();
        if let Value::Object(parts) = parts {
            document.root.extend(parts);
        }
        assert_eq!(document.invalid_part(), None);
        document
    }

    pub(crate) fn of_devices(devices: &Value) -> Self {
        Self::with(serde_json::json!({ DEVICES: devices }))
    }

    pub(crate) fn part(&self, name: &str) -> Option<&Value> {
        self.root.get(name)
    }
}

#[cfg(test)]
mod tests;
