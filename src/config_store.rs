//! The settings in use: those of the selected profile, and the common ones, made of the document of
//! the settings file (`SettingsFile`). What the user changes is written in the document, and stored.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Map;

use crate::config::{Config, CustomTableState, UiLanguage, custom_table_texts, multiplier_text};
use crate::device_settings::DeviceEntries;
use crate::locale::{profile_name_error_key, tr};
use crate::program_list::{ListKind, ProgramList};
use crate::remap::{self, DeviceChange, RemapConfig, RemapError, RemapMaps};
use crate::settings::{
    DEFAULT_PROFILE, Document, LoadError, ProfileNameError, SettingsFile, find_profile, is_profile_name,
    validate_profile_name,
};

/// Why the changes are not in the file, for the dialogs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreStatus {
    NotRead,
    NewerVersion,
    NotStored,
}

/// Why Apply did not apply the mappings: nothing has changed
#[derive(Debug)]
pub enum RemapApplyError {
    /// Left or Right would not be assigned (with the trigger)
    Invalid(RemapError),
    NotStored(io::Error),
}

pub struct ConfigStore {
    file: SettingsFile,
    system_lang: UiLanguage,
    selected: String,
    config: Config,
    /// The settings as the document has them, but for the keyboard hook (turn_off_keyboard_hook):
    /// those that differ from them are written
    written: Config,
    /// The keyboard hook could not be installed though the document has it on
    is_hook_kept_on: bool,
    custom_table: CustomTableState,
    /// By ListKind::index
    lists: [ProgramList; ListKind::ALL.len()],
    remap: RemapConfig,
    is_remap_valid: bool,
    devices: DeviceEntries,
}

impl ConfigStore {
    /// With the default values, until it is loaded
    pub fn new(dir: Option<PathBuf>, system_lang: UiLanguage) -> Self {
        let config = Config::default_for_language(system_lang);
        Self {
            file: SettingsFile::new(dir),
            system_lang,
            selected: DEFAULT_PROFILE.to_owned(),
            written: config.clone(),
            config,
            is_hook_kept_on: false,
            custom_table: CustomTableState::NotWritten,
            lists: ListKind::ALL.map(|kind| kind.defaults().clone()),
            remap: RemapConfig::default(),
            is_remap_valid: true,
            devices: DeviceEntries::default(),
        }
    }

    /// At startup: the profile of this name is selected. The name is returned if there is none
    /// (Default is then selected). That is not known if the file could not be read, unless no profile
    /// can have the name: the default values are used then, under it.
    pub fn load_startup(&mut self, requested_profile: Option<&str>) -> Option<String> {
        let requested = requested_profile.unwrap_or(DEFAULT_PROFILE);
        let is_loaded = self.file.load().is_ok();
        let found = match find_profile(&self.file.document().profile_names(), requested) {
            Some(name) => Some(name.to_owned()),
            None => (!is_loaded && is_profile_name(requested)).then(|| requested.to_owned()),
        };
        self.selected = found.clone().unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
        self.apply_document();
        if found.is_none() { Some(requested.to_owned()) } else { None }
    }

    /// The file read again, whole. If it cannot be, nothing in use changes, and nothing is stored
    /// until it can.
    pub fn reload(&mut self) -> Result<(), LoadError> {
        self.file.load()?;
        let names = self.file.document().profile_names();
        self.selected = find_profile(&names, &self.selected).unwrap_or(DEFAULT_PROFILE).to_owned();
        self.apply_document();
        Ok(())
    }

    /// The values of the document, in use from now
    fn apply_document(&mut self) {
        self.apply_profile();
        let document = self.file.document();
        let remap = document.remap();
        self.is_remap_valid = remap.is_some();
        self.remap = remap.unwrap_or_default();
        self.devices = document.devices();
    }

    fn apply_profile(&mut self) {
        let document = self.file.document();
        let none = Map::new();
        let settings = document.settings(&self.selected).unwrap_or(&none);
        self.config = Config::from_settings(settings, self.system_lang);
        self.custom_table = CustomTableState::from_settings(settings);
        self.lists = ListKind::ALL.map(|kind| document.list(&self.selected, kind));
        self.written = self.config.clone();
        self.is_hook_kept_on = false;
    }

    /// The changes of the settings and of the lists since they were read or written
    fn write_changes(&mut self) {
        let document = self.file.document_mut();
        let written = self.written.to_settings();
        let changed = self.config.to_settings().into_iter().filter(|(key, value)| written.get(key) != Some(value));
        document.set_settings(&self.selected, changed);
        for (kind, list) in ListKind::ALL.into_iter().zip(&self.lists) {
            document.set_list(&self.selected, kind, list);
        }
        if self.written.keyboard_hook && !self.config.keyboard_hook {
            self.is_hook_kept_on = false;
        }
        self.written = self.config.clone();
    }

    /// The changes stored, if the file could be read. If they cannot be (`store_error`), they stay in
    /// use, and are with the next ones.
    pub fn store(&mut self) {
        self.write_changes();
        self.file.store();
    }

    pub fn dir(&self) -> Option<&Path> {
        self.file.dir()
    }

    pub fn selected_profile(&self) -> &str {
        &self.selected
    }

    /// The names of the profiles to choose from, Default first. Only the selected one if the file was
    /// never read: they are not known.
    pub fn profile_names(&self) -> Vec<String> {
        if self.file.is_ever_loaded() { self.file.document().profile_names() } else { vec![self.selected.clone()] }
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

    /// The custom table made in the settings (valid: checked there), stored by `store`
    pub fn set_custom_table(&mut self, thresholds: Vec<i32>, multipliers: Vec<f64>) {
        debug_assert!(!thresholds.is_empty() && crate::config::check_custom_table(&thresholds, &multipliers).is_none());
        self.file.document_mut().set_custom_table(&self.selected, &thresholds, &multipliers);
        self.custom_table = CustomTableState::Loaded { thresholds, multipliers };
    }

    /// The custom table as texts (the thresholds, the multipliers), to be edited: as it is used, or
    /// its values as read if it is not valid (to be fixed). None if not written.
    pub fn custom_table_texts(&self) -> Option<(Vec<String>, Vec<String>)> {
        match &self.custom_table {
            CustomTableState::NotWritten => None,
            CustomTableState::Loaded { thresholds, multipliers } => Some((
                thresholds.iter().map(i32::to_string).collect(),
                multipliers.iter().map(|&d| multiplier_text(d)).collect(),
            )),
            CustomTableState::Invalid(_) => self.file.document().settings(&self.selected).map(custom_table_texts),
        }
    }

    pub fn list(&self, kind: ListKind) -> &ProgramList {
        &self.lists[kind.index()]
    }

    pub fn list_mut(&mut self, kind: ListKind) -> &mut ProgramList {
        &mut self.lists[kind.index()]
    }

    pub fn exclusions(&self) -> &ProgramList {
        self.list(ListKind::Exclusions)
    }

    /// Whether the changes can be stored: the file was read, and not failed to be since
    pub fn is_loaded(&self) -> bool {
        self.file.is_loaded()
    }

    /// Whether the profiles are known, to switch to them
    pub fn is_ever_loaded(&self) -> bool {
        self.file.is_ever_loaded()
    }

    pub fn load_error(&self) -> Option<&LoadError> {
        self.file.load_error()
    }

    pub fn store_error(&self) -> Option<&str> {
        self.file.store_error()
    }

    /// How many times the file was written
    pub fn writes(&self) -> u32 {
        self.file.writes()
    }

    /// The changes made are not in the file
    pub fn is_unstored(&self) -> bool {
        self.file.is_unstored()
    }

    pub fn store_status(&self) -> Option<StoreStatus> {
        match self.file.load_error() {
            Some(LoadError::NewerVersion) => Some(StoreStatus::NewerVersion),
            Some(LoadError::NotRead { .. }) => Some(StoreStatus::NotRead),
            None => self.file.store_error().map(|_| StoreStatus::NotStored),
        }
    }

    /// To one of `profile_names`, as it is in the document: the file is not read again. false if there
    /// is none of this name any more.
    pub fn switch_profile(&mut self, name: &str) -> bool {
        if !self.profile_names().iter().any(|n| n == name) {
            return false;
        }
        self.store();
        self.selected = name.to_owned();
        self.apply_profile();
        true
    }

    /// Whether a new profile can have this name
    pub fn validate_new_profile_name(&self, name: &str) -> Result<(), ProfileNameError> {
        validate_profile_name(name)?;
        if name.trim() != name {
            return Err(ProfileNameError::LeadingOrTrailingSpaces);
        }
        match find_profile(&self.profile_names(), name) {
            Some(_) => Err(ProfileNameError::AlreadyExists),
            None => Ok(()),
        }
    }

    /// A copy of the selected profile, selected once it is stored: nothing has changed if it cannot be
    pub fn add_profile(&mut self, name: &str) -> io::Result<()> {
        self.validate_new_profile_name(name).map_err(|err| {
            io::Error::new(io::ErrorKind::InvalidInput, tr(self.config.ui_language, profile_name_error_key(err)))
        })?;
        self.write_changes();
        let selected = &self.selected;
        self.file.try_store(|document| document.add_profile(selected, name))?;
        self.selected = name.to_owned();
        self.apply_profile();
        Ok(())
    }

    /// The selected profile, then Default is: nothing has changed if it cannot be stored
    pub fn delete_profile(&mut self) -> io::Result<()> {
        if self.selected == DEFAULT_PROFILE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr(self.config.ui_language, "The default profile cannot be deleted"),
            ));
        }
        self.write_changes();
        let selected = &self.selected;
        self.file.try_store(|document| document.remove_profile(selected))?;
        self.selected = DEFAULT_PROFILE.to_owned();
        self.apply_profile();
        Ok(())
    }

    /// The keyboard hook could not be installed: the keyboard trigger is turned off, as the settings
    /// dialog then shows. The document is as before it was turned on: if it has it on (`on_load`: it
    /// was installed for the settings read), it still does, for the next start or Reload to try again.
    pub fn turn_off_keyboard_hook(&mut self, on_load: bool) {
        self.config.keyboard_hook = false;
        self.is_hook_kept_on |= on_load;
        if self.is_hook_kept_on {
            self.written.keyboard_hook = false;
        }
    }

    /// The settings and the lists of the selected profile. The language and the custom table are kept.
    pub fn reset_to_defaults(&mut self) {
        self.write_changes();
        self.file.document_mut().reset_profile(&self.selected);
        self.apply_profile();
        self.file.store();
    }

    /// The common mapping in use
    pub fn remap(&self) -> RemapConfig {
        self.remap
    }

    /// Whether the common mapping of the file is valid: remapping is off if it is not
    pub fn is_remap_valid(&self) -> bool {
        self.is_remap_valid
    }

    pub fn devices(&self) -> &DeviceEntries {
        &self.devices
    }

    /// The mappings in use, with the devices and the trigger
    pub fn remap_maps(&self) -> RemapMaps {
        RemapMaps::of(self.remap, &self.devices, self.config.first_trigger)
    }

    /// Why the changes cannot be applied, each with the ID of its device (None: the common mapping)
    pub fn validate_remap(&self, config: RemapConfig, changes: &[DeviceChange]) -> Vec<(Option<String>, RemapError)> {
        remap::validate(self.remap, config, changes, &self.devices, self.config.first_trigger)
    }

    /// Validated with the trigger and stored, then in use (the dialog's Apply): all of them or none
    pub fn apply_remap(&mut self, config: RemapConfig, changes: &[DeviceChange]) -> Result<(), RemapApplyError> {
        if let Some((_, err)) = self.validate_remap(config, changes).into_iter().next() {
            return Err(RemapApplyError::Invalid(err));
        }
        // Only the devices changed: a common one that is not valid stays as it is
        let is_common_written = changes.is_empty() || config != self.remap;
        let change = |document: &mut Document| {
            if is_common_written {
                document.set_remap(&config);
            }
            for change in changes {
                document.set_device_remap(&change.id, &change.mapping);
            }
        };
        self.write_changes();
        self.file.try_store(change).map_err(RemapApplyError::NotStored)?;
        if is_common_written {
            self.remap = config;
            self.is_remap_valid = true;
        }
        self.devices = self.file.document().devices();
        Ok(())
    }

    /// Whether a device is used for scrolling: in use at once, stored if it can be
    pub fn set_device_scroll(&mut self, id: &str, scroll: bool) {
        self.change_devices(|document| document.set_scroll(id, scroll));
    }

    /// All the settings of a device
    pub fn remove_device(&mut self, id: &str) {
        self.change_devices(|document| document.remove_device(id));
    }

    fn change_devices(&mut self, change: impl FnOnce(&mut Document)) {
        change(self.file.document_mut());
        self.devices = self.file.document().devices();
        self.store();
    }
}

#[cfg(test)]
mod tests {
    //! Those of the mappings and of the devices are in remap.rs

    use std::fs;

    use super::*;
    use crate::settings::FILE_NAME;

    struct Dir(tempfile::TempDir);

    impl Dir {
        /// With a file of this text
        fn with(text: &str) -> Self {
            let dir = Self(tempfile::tempdir().unwrap());
            dir.write(text);
            dir
        }

        fn write(&self, text: &str) {
            fs::write(self.0.path().join(FILE_NAME), text).unwrap();
        }

        fn text(&self) -> String {
            fs::read_to_string(self.0.path().join(FILE_NAME)).unwrap()
        }

        fn set_readonly(&self, readonly: bool) {
            let path = self.0.path().join(FILE_NAME);
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_readonly(readonly);
            fs::set_permissions(path, permissions).unwrap();
        }

        /// As at startup, with the profile asked for that is missing
        fn load(&self, profile: Option<&str>) -> (ConfigStore, Option<String>) {
            let mut store = ConfigStore::new(Some(self.0.path().to_owned()), UiLanguage::En);
            let missing = store.load_startup(profile);
            (store, missing)
        }

        fn store(&self, profile: &str) -> ConfigStore {
            let (store, missing) = self.load(Some(profile));
            assert_eq!(missing, None);
            store
        }
    }

    const TWO: &str = r#"{ "version": 1, "profiles": {
        "Default": { "settings": { "verticalScrollSpeed": 50 } },
        "Game": { "settings": { "verticalScrollSpeed": 60, "keyboardHook": true } } } }"#;

    fn speed(store: &ConfigStore) -> i32 {
        store.config().vertical_scroll_speed
    }

    #[test]
    fn the_profile_asked_for_at_startup_is_selected_if_there_is_one() {
        let dir = Dir::with(TWO);
        let (store, missing) = dir.load(Some("gAME"));
        assert_eq!((store.selected_profile(), speed(&store), missing), ("Game", 60, None));
        let (store, missing) = dir.load(Some("None"));
        assert_eq!((store.selected_profile(), speed(&store), missing), (DEFAULT_PROFILE, 50, Some("None".into())));
        let (store, missing) = dir.load(None);
        assert_eq!((store.selected_profile(), store.profile_names().len(), missing), (DEFAULT_PROFILE, 2, None));
    }

    #[test]
    fn a_file_never_read_has_only_the_profile_asked_for_with_the_default_values() {
        let dir = Dir::with("{");
        let (mut store, missing) = dir.load(Some("Game"));
        assert_eq!((store.selected_profile(), speed(&store), missing), ("Game", 100, None));
        assert_eq!((store.profile_names(), store.is_ever_loaded()), (vec!["Game".to_owned()], false));
        assert!(!store.switch_profile(DEFAULT_PROFILE));
        store.config_mut().vertical_scroll_speed = 70;
        store.store();
        assert!(store.add_profile("New").is_err() && store.delete_profile().is_err());
        assert_eq!((store.store_status(), store.is_unstored()), (Some(StoreStatus::NotRead), true));
        assert_eq!(dir.text(), "{");
        // One that no profile can have
        assert_eq!(dir.load(Some("a*b")).1.as_deref(), Some("a*b"));

        dir.write(TWO);
        store.reload().unwrap();
        assert_eq!((store.selected_profile(), speed(&store), store.store_status()), ("Game", 60, None));
        // Not there any more
        dir.write(r#"{ "version": 1 }"#);
        store.reload().unwrap();
        assert_eq!((store.selected_profile(), speed(&store)), (DEFAULT_PROFILE, 100));
    }

    #[test]
    fn a_switch_stores_the_changes_and_does_not_read_the_file() {
        let dir = Dir::with(TWO);
        let mut store = dir.store(DEFAULT_PROFILE);
        store.config_mut().vertical_scroll_speed = 70;
        assert!(store.switch_profile("Game") && speed(&store) == 60);
        assert_eq!(speed(&dir.store(DEFAULT_PROFILE)), 70);
        // Those that cannot be stored are with the next ones
        dir.set_readonly(true);
        store.config_mut().vertical_scroll_speed = 80;
        assert!(store.switch_profile(DEFAULT_PROFILE) && speed(&store) == 70);
        assert_eq!(store.store_status(), Some(StoreStatus::NotStored));
        assert!(store.switch_profile("Game") && speed(&store) == 80);
        dir.set_readonly(false);
        store.store();
        assert_eq!((store.store_status(), speed(&dir.store("Game"))), (None, 80));
    }

    #[test]
    fn a_file_not_read_again_changes_nothing_in_use() {
        let dir = Dir::with(TWO);
        let mut store = dir.store("Game");
        for (text, status) in [("{", StoreStatus::NotRead), (r#"{ "version": 2 }"#, StoreStatus::NewerVersion)] {
            dir.write(text);
            store.config_mut().vertical_scroll_speed = 70;
            assert!(store.reload().is_err());
            assert_eq!((store.selected_profile(), speed(&store)), ("Game", 70));
            assert_eq!(store.store_status(), Some(status));
            assert!(store.switch_profile(DEFAULT_PROFILE) && speed(&store) == 50);
            assert!(store.switch_profile("Game") && speed(&store) == 70);
            assert_eq!(dir.text(), text);
        }
    }

    #[test]
    fn a_profile_is_added_as_a_copy_and_deleted_only_if_it_can_be_stored() {
        let dir = Dir::with(TWO);
        let mut store = dir.store("Game");
        store.config_mut().vertical_scroll_speed = 70;
        store.list_mut(ListKind::Exclusions).add("C:\\a.exe");
        for name in ["GAME", "default", " a", "--a", "a/b", ""] {
            assert!(store.add_profile(name).is_err(), "{name}");
        }
        store.add_profile("New").unwrap();
        // With the changes not stored before, in one write
        assert_eq!((store.selected_profile(), speed(&store), store.writes()), ("New", 70, 1));
        let read = dir.store("New");
        assert_eq!((speed(&read), read.exclusions().entries().collect::<Vec<_>>()), (70, vec!["C:\\a.exe"]));

        dir.set_readonly(true);
        assert!(store.add_profile("Other").is_err() && store.delete_profile().is_err());
        assert_eq!((store.selected_profile(), store.profile_names().len()), ("New", 3));
        dir.set_readonly(false);
        store.delete_profile().unwrap();
        assert_eq!((store.selected_profile(), speed(&store)), (DEFAULT_PROFILE, 50));
        assert_eq!(dir.store(DEFAULT_PROFILE).profile_names(), [DEFAULT_PROFILE, "Game"]);
        assert!(store.delete_profile().is_err());
    }

    #[test]
    fn a_keyboard_hook_not_installed_for_the_settings_read_stays_on_in_the_file() {
        let dir = Dir::with(TWO);
        let mut store = dir.store("Game");
        store.turn_off_keyboard_hook(true);
        store.config_mut().vertical_scroll_speed = 70;
        store.store();
        assert!(!store.config().keyboard_hook && dir.store("Game").config().keyboard_hook);
        assert_eq!(speed(&dir.store("Game")), 70);
        // Turned on by the user, and not installed again
        store.config_mut().keyboard_hook = true;
        store.store();
        store.turn_off_keyboard_hook(false);
        store.store();
        assert!(dir.store("Game").config().keyboard_hook);

        // Off in the file before
        assert!(store.switch_profile(DEFAULT_PROFILE));
        store.config_mut().keyboard_hook = true;
        store.store();
        store.turn_off_keyboard_hook(false);
        store.store();
        assert!(!dir.store(DEFAULT_PROFILE).config().keyboard_hook);
    }

    #[test]
    fn a_reset_keeps_the_language_and_the_custom_table() {
        let dir = Dir::with(TWO);
        let mut store = dir.store("Game");
        store.config_mut().ui_language = UiLanguage::Ja;
        store.set_custom_table(vec![1, 2], vec![1.0, 1.5]);
        store.list_mut(ListKind::Exclusions).add("C:\\a.exe");
        store.reset_to_defaults();
        for store in [&store, &dir.store("Game")] {
            assert_eq!((speed(store), store.config().keyboard_hook), (100, false));
            assert_eq!(store.config().ui_language, UiLanguage::Ja);
            assert!(matches!(store.custom_table(), CustomTableState::Loaded { thresholds, .. } if thresholds == &[1, 2]));
            assert_eq!(store.exclusions().entries().len(), 0);
        }
    }
}
