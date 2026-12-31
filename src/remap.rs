//! Button remapping, as .NET (Remap.fs, 2.11.0): each physical button can be replaced with another
//! button or disabled. The settings are shared by all the properties (and with the .NET version),
//! in `.W10Wheel.remap` in the user directory. A device can have a mapping of its own instead of
//! that one, or none, in the file of the devices (device_settings). This module has the settings
//! and their file; the engine replaces the buttons.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::config::{Trigger, UiLanguage};
use crate::device_settings::{DeviceEntries, DeviceEntry, DeviceStore, same_id};
use crate::locale::remap_error_text;
use crate::properties::PropertiesFile;
use crate::sender::MouseButton;

pub const REMAP_FILE_NAME: &str = ".W10Wheel.remap";

const KEY_ENABLED: &str = "enabled";
/// By button index (MouseButton::index)
const BUTTON_KEYS: [&str; MouseButton::COUNT] = ["left", "right", "middle", "x1", "x2"];
const BUTTON_NAMES: [&str; MouseButton::COUNT] = ["Left", "Right", "Middle", "X1", "X2"];
const NO_CHANGE: &str = "NoChange";
const DISABLED: &str = "Disabled";

/// What a physical button becomes
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemapTarget {
    /// The button as it is
    #[default]
    NoChange,
    Button(MouseButton),
    /// Does nothing: its down and up are dropped
    Disabled,
}

impl RemapTarget {
    pub const fn as_property_value(self) -> &'static str {
        match self {
            Self::NoChange => NO_CHANGE,
            Self::Button(button) => BUTTON_NAMES[button.index()],
            Self::Disabled => DISABLED,
        }
    }

    /// Ignoring case and the spaces around it, as .NET
    pub fn from_property_value(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case(NO_CHANGE) {
            Some(Self::NoChange)
        } else if value.eq_ignore_ascii_case(DISABLED) {
            Some(Self::Disabled)
        } else {
            BUTTON_NAMES
                .iter()
                .position(|name| value.eq_ignore_ascii_case(name))
                .map(|i| Self::Button(MouseButton::ALL[i]))
        }
    }

    /// The button that the events of `physical` are sent as, None if disabled
    pub const fn output_of(self, physical: MouseButton) -> Option<MouseButton> {
        match self {
            Self::NoChange => Some(physical),
            Self::Button(button) => Some(button),
            Self::Disabled => None,
        }
    }

    /// The button itself is NoChange
    fn normalized_for(self, physical: MouseButton) -> Self {
        match self {
            Self::Button(button) if button == physical => Self::NoChange,
            other => other,
        }
    }
}

/// By button index (MouseButton::index)
pub type RemapTargets = [RemapTarget; MouseButton::COUNT];

/// Why a mapping cannot be applied: no button would be Left or Right (both are needed to use
/// Windows). Their texts: locale::remap_error_text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapError {
    LeftAndRightNotAssigned,
    LeftNotAssigned,
    RightNotAssigned,
    /// Left or Right is assigned only to this button, of the Middle, X1 or X2 trigger, which
    /// scrolls
    ConflictsWithTrigger(MouseButton),
}

/// Whether the mapping replaces the buttons, with a trigger (see RemapConfig::state)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemapState {
    /// Not enabled, or nothing is replaced: the buttons pass as before remapping existed
    #[default]
    Off,
    Active,
    /// The trigger's button (this one) is the only one assigned to Left or Right: off until the
    /// trigger is changed back
    Paused(MouseButton),
}

/// The remap settings, normalized: a button assigned to itself is NoChange
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemapConfig {
    pub enabled: bool,
    targets: RemapTargets,
}

impl RemapConfig {
    /// By button index (MouseButton::index)
    pub fn new(enabled: bool, targets: RemapTargets) -> Self {
        Self {
            enabled,
            targets: normalized(targets),
        }
    }

    pub fn target(&self, button: MouseButton) -> RemapTarget {
        self.targets[button.index()]
    }

    pub fn set_target(&mut self, button: MouseButton, target: RemapTarget) {
        self.targets[button.index()] = target.normalized_for(button);
    }

    /// By button index
    pub fn targets(&self) -> RemapTargets {
        self.targets
    }

    /// The settings the buttons are replaced with: off unless W10Wheel runs as administrator, as
    /// .NET (Remap.isActive). Not elevated, its downs and ups sent as other buttons could not reach
    /// the windows of administrators, where its physical ones would still be suppressed.
    pub fn effective(self, elevated: bool) -> Self {
        if elevated { self } else { Self::default() }
    }

    /// Enabled, and some button is replaced
    pub fn has_mapping(&self) -> bool {
        self.enabled && has_target(&self.targets)
    }

    pub fn state(&self, trigger: Trigger) -> RemapState {
        if !self.has_mapping() {
            RemapState::Off
        } else {
            match check(&self.targets, consumed_button(trigger)) {
                Ok(()) => RemapState::Active,
                Err(RemapError::ConflictsWithTrigger(button)) => RemapState::Paused(button),
                // Not valid anyway (as applied, it is)
                Err(_) => RemapState::Off,
            }
        }
    }

    /// The settings of the properties of a file: the keys not in it are false and NoChange. Err
    /// with the reason for a value that is not valid.
    pub fn from_map(map: &BTreeMap<String, String>) -> Result<Self, String> {
        let enabled = match map.get(KEY_ENABLED) {
            None => false,
            Some(value) if value.trim().eq_ignore_ascii_case("true") => true,
            Some(value) if value.trim().eq_ignore_ascii_case("false") => false,
            Some(value) => return Err(format!("Invalid {KEY_ENABLED} value: {value}")),
        };
        let mut targets = [RemapTarget::NoChange; MouseButton::COUNT];
        for (target, key) in targets.iter_mut().zip(BUTTON_KEYS) {
            if let Some(value) = map.get(key) {
                *target = RemapTarget::from_property_value(value)
                    .ok_or_else(|| format!("Invalid {key} value: {value}"))?;
            }
        }
        Ok(Self::new(enabled, targets))
    }

    /// All the keys, as .NET writes them (True / False)
    pub fn to_map(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        map.insert(
            KEY_ENABLED.to_owned(),
            if self.enabled { "True" } else { "False" }.to_owned(),
        );
        for (target, key) in self.targets.iter().zip(BUTTON_KEYS) {
            map.insert(key.to_owned(), target.as_property_value().to_owned());
        }
        map
    }
}

fn has_target(targets: &RemapTargets) -> bool {
    targets.iter().any(|&t| t != RemapTarget::NoChange)
}

/// Left and Right are each the output of some button other than `consumed`
fn check(targets: &RemapTargets, consumed: Option<MouseButton>) -> Result<(), RemapError> {
    let (mut left, mut right) = (false, false);
    for button in MouseButton::ALL {
        if Some(button) == consumed {
            continue;
        }
        match targets[button.index()].output_of(button) {
            Some(MouseButton::Left) => left = true,
            Some(MouseButton::Right) => right = true,
            _ => {}
        }
    }
    match (left, right) {
        (true, true) => Ok(()),
        _ if let Some(button) = consumed
            && check(targets, None).is_ok() =>
        {
            Err(RemapError::ConflictsWithTrigger(button))
        }
        (false, false) => Err(RemapError::LeftAndRightNotAssigned),
        (false, true) => Err(RemapError::LeftNotAssigned),
        (true, false) => Err(RemapError::RightNotAssigned),
    }
}

/// The button of the Middle, X1 or X2 trigger: it scrolls, so it is not counted as Left or Right
fn consumed_button(trigger: Trigger) -> Option<MouseButton> {
    MouseButton::single_from_trigger(trigger)
}

fn normalized(targets: RemapTargets) -> RemapTargets {
    // ALL is in the order of the indices
    std::array::from_fn(|i| targets[i].normalized_for(MouseButton::ALL[i]))
}

/// The settings of a device (device_settings) that are its mapping, with BUTTON_KEYS
const KEY_REMAP: &str = "remap";

/// The mapping a device uses
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemapChoice {
    /// That of all the devices (.W10Wheel.remap)
    #[default]
    Common,
    /// Its own, in the file of the devices
    Own,
    /// None: its buttons are not replaced
    Off,
}

/// The mapping of a device: its choice, and its targets if they are its own
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceMapping {
    pub choice: RemapChoice,
    targets: RemapTargets,
}

impl DeviceMapping {
    pub fn new(choice: RemapChoice, targets: RemapTargets) -> Self {
        let targets = if choice == RemapChoice::Own { normalized(targets) } else { RemapTargets::default() };
        Self { choice, targets }
    }

    pub fn targets(&self) -> RemapTargets {
        self.targets
    }

    /// As in the entry of the device: the common one if it is not set, or not valid. With whether a
    /// value of its targets is not valid.
    fn read(entry: &DeviceEntry) -> (Self, bool) {
        let choice = match entry.value_of(KEY_REMAP) {
            Some(value) if value.eq_ignore_ascii_case("own") => RemapChoice::Own,
            Some(value) if value.eq_ignore_ascii_case("none") => RemapChoice::Off,
            _ => RemapChoice::Common,
        };
        let mut invalid = false;
        let targets = BUTTON_KEYS.map(|key| {
            let read = entry.value_of(key).map(RemapTarget::from_property_value);
            invalid |= read == Some(None);
            read.flatten().unwrap_or_default()
        });
        (Self::new(choice, targets), invalid && choice == RemapChoice::Own)
    }

    fn write(&self, id: &str, entries: &mut DeviceEntries) {
        let mut names = vec![KEY_REMAP];
        names.extend(BUTTON_KEYS);
        let choice = match self.choice {
            RemapChoice::Common => None,
            RemapChoice::Own => Some(format!("{KEY_REMAP}=own")),
            RemapChoice::Off => Some(format!("{KEY_REMAP}=none")),
        };
        let targets = self.targets.iter().zip(BUTTON_KEYS).filter(|(target, _)| **target != RemapTarget::NoChange);
        let targets = targets.map(|(target, key)| format!("{key}={}", target.as_property_value()));
        entries.set_lines(id, &names, choice.into_iter().chain(targets));
    }
}

/// Why the mapping of a device does not work while remapping is on
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MappingStopped {
    /// The trigger's button is the only one assigned to Left or Right on it
    ByTrigger(MouseButton),
    /// A value of the file is not valid, or no button is Left or Right
    InvalidFile,
}

/// A device that does not use the common mapping
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceMap {
    pub id: String,
    pub mapping: DeviceMapping,
    pub has_invalid_value: bool,
    pub stopped: Option<MappingStopped>,
    pub is_active: bool,
}

/// The mappings in use, and whether each works: made from the common one, the entries of the
/// devices and the trigger (by the engine and by the dialogs, each from its own)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemapMaps {
    common: RemapConfig,
    common_state: RemapState,
    devices: Vec<DeviceMap>,
}

impl RemapMaps {
    pub fn of(common: RemapConfig, entries: &DeviceEntries, trigger: Trigger) -> Self {
        let enabled = common.enabled;
        let device_map = |entry: &DeviceEntry| {
            let (mapping, has_invalid_value) = DeviceMapping::read(entry);
            if mapping.choice == RemapChoice::Common {
                return None;
            }
            // Left and Right are looked for only while remapping is on, as in the file of the
            // common mapping
            let checked = |consumed| !enabled || check(&mapping.targets, consumed).is_ok();
            let consumed = consumed_on(entries, &entry.id, trigger);
            let stopped = if has_invalid_value || !checked(None) {
                Some(MappingStopped::InvalidFile)
            } else {
                consumed.filter(|_| !checked(consumed)).map(MappingStopped::ByTrigger)
            };
            Some(DeviceMap {
                id: entry.id.clone(),
                is_active: enabled && stopped.is_none() && has_target(&mapping.targets),
                mapping,
                has_invalid_value,
                stopped,
            })
        };
        Self {
            common_state: common.state(trigger),
            devices: entries.iter().filter_map(device_map).collect(),
            common,
        }
    }

    pub fn common(&self) -> RemapConfig {
        self.common
    }

    /// Whether the common mapping works
    pub fn common_state(&self) -> RemapState {
        self.common_state
    }

    /// The devices that do not use the common mapping, connected or not
    pub fn devices(&self) -> &[DeviceMap] {
        &self.devices
    }

    pub fn device(&self, id: &str) -> Option<&DeviceMap> {
        self.devices.iter().find(|device| same_id(&device.id, id))
    }

    /// Some mapping works
    pub fn is_active(&self) -> bool {
        self.common_state() == RemapState::Active || self.devices.iter().any(|device| device.is_active)
    }

    /// Whether the devices are to be told apart for the mappings: some do not use the common one
    pub fn needs_devices(&self) -> bool {
        !self.devices.is_empty() && self.is_active()
    }

    /// What a button of a device is replaced with (its ID, None if not known: the common mapping)
    pub fn target(&self, id: Option<&str>, button: MouseButton) -> RemapTarget {
        match id.and_then(|id| self.device(id)) {
            Some(device) if device.is_active => device.mapping.targets[button.index()],
            None if self.common_state() == RemapState::Active => self.common.target(button),
            _ => RemapTarget::NoChange,
        }
    }

    /// The same mappings work (the presses held as other buttons go on)
    pub fn same_active(&self, other: &Self) -> bool {
        let is_active = |maps: &Self, id: &str| maps.device(id).is_some_and(|device| device.is_active);
        let is_in = |a: &Self, b: &Self| a.devices.iter().all(|device| !device.is_active || is_active(b, &device.id));
        (self.common_state() == RemapState::Active) == (other.common_state() == RemapState::Active)
            && is_in(self, other)
            && is_in(other, self)
    }

    /// The button of the trigger that stops the mapping of a device (not that of which)
    pub fn device_paused(&self) -> Option<MouseButton> {
        self.devices.iter().find_map(|device| match device.stopped {
            Some(MappingStopped::ByTrigger(button)) => Some(button),
            _ => None,
        })
    }
}

/// The button the trigger takes on a device: none on one not used for scrolling
fn consumed_on(entries: &DeviceEntries, id: &str, trigger: Trigger) -> Option<MouseButton> {
    consumed_button(trigger).filter(|_| !entries.is_excluded(id))
}

/// The mapping of a device changed in the dialog
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceChange {
    pub id: String,
    pub mapping: DeviceMapping,
}

pub fn remap_path(dir: &Path) -> PathBuf {
    dir.join(REMAP_FILE_NAME)
}

/// Why the file gave the default settings (remapping off)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemapLoadError {
    /// It could not be read (e.g. locked by another program)
    Read(String),
    /// It has a value that is not valid, or a mapping with no Left or Right
    Invalid(String),
}

pub struct RemapFile;

impl RemapFile {
    /// The settings of the file (at startup, not by Reload): the default (remapping off) if there
    /// is none, or with the error if it cannot be read or is not valid
    pub fn read(path: &Path) -> (RemapConfig, Option<RemapLoadError>) {
        let map = match PropertiesFile::read_map(path) {
            Ok(map) => map,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return (RemapConfig::default(), None);
            }
            Err(err) => return (RemapConfig::default(), Some(RemapLoadError::Read(err.to_string()))),
        };
        // Not with the trigger, which may be changed after: a conflict with it pauses the mapping
        let checked = RemapConfig::from_map(&map).and_then(|config| {
            if config.enabled {
                check(&config.targets, None).map_err(|err| remap_error_text(UiLanguage::En, err))?;
            }
            Ok(config)
        });
        match checked {
            Ok(config) => (config, None),
            Err(reason) => (RemapConfig::default(), Some(RemapLoadError::Invalid(reason))),
        }
    }

    /// A new file with all the keys (as .NET: comments and other keys are not kept)
    pub fn write(path: &Path, config: &RemapConfig) -> io::Result<()> {
        PropertiesFile::store_map(path, &config.to_map())
    }
}

/// Why Apply did not apply the settings, or not all
#[derive(Debug)]
pub enum RemapApplyError {
    /// Left or Right would not be assigned (with the trigger)
    Invalid(RemapError),
    /// The file of the devices could not be written: nothing is applied
    DevicesNotStored(io::Error),
    /// The file of the common mapping could not be written: that applied before is kept, and those
    /// of the devices are used with it (`has_applied_devices`: some were changed)
    CommonNotStored { error: io::Error, has_applied_devices: bool },
}

/// The remap settings applied, and their file in the user directory (as .NET Remap.load and
/// applyAndSave): read at startup only, written by Apply
#[derive(Debug)]
pub struct RemapStore {
    /// None without a user directory: nothing can be saved
    path: Option<PathBuf>,
    config: RemapConfig,
    load_error: Option<RemapLoadError>,
}

impl RemapStore {
    pub fn load(dir: Option<&Path>) -> Self {
        let path = dir.map(remap_path);
        let (config, load_error) = path
            .as_deref()
            .map_or((RemapConfig::default(), None), RemapFile::read);
        Self {
            path,
            config,
            load_error,
        }
    }

    pub fn config(&self) -> RemapConfig {
        self.config
    }

    /// Why the file gave the default settings at startup, until settings are applied
    pub fn load_error(&self) -> Option<&RemapLoadError> {
        self.load_error.as_ref()
    }

    /// The mappings in use, with the entries of the devices and the trigger
    pub fn maps(&self, devices: &DeviceStore, trigger: Trigger) -> RemapMaps {
        RemapMaps::of(self.config, devices.entries(), trigger)
    }

    /// Why the changes cannot be applied, each with the ID of its device (None: the common
    /// mapping). Those not changed are not looked at (one may be stopped by the trigger: it stays
    /// so), but when remapping is turned on: all of them then, except a device whose values in the
    /// file are not valid (it stays stopped).
    pub fn validate(
        &self,
        config: RemapConfig,
        changes: &[DeviceChange],
        devices: &DeviceStore,
        trigger: Trigger,
    ) -> Vec<(Option<String>, RemapError)> {
        if !config.enabled {
            return Vec::new();
        }
        let enabling = !self.config.enabled;
        let mut errors = Vec::new();
        if (enabling || changes.is_empty() || config.targets != self.config.targets)
            && let Err(err) = check(&config.targets, consumed_button(trigger))
        {
            errors.push((None, err));
        }
        let changed = changes.iter().map(|change| (&change.id, change.mapping));
        let maps = self.maps(devices, trigger);
        let others = maps.devices.iter().filter(|device| {
            enabling && !device.has_invalid_value && !changes.iter().any(|change| same_id(&change.id, &device.id))
        });
        for (id, mapping) in changed.chain(others.map(|device| (&device.id, device.mapping))) {
            if mapping.choice == RemapChoice::Own
                && let Err(err) = check(&mapping.targets, consumed_on(devices.entries(), id, trigger))
            {
                errors.push((Some(id.clone()), err));
            }
        }
        errors
    }

    /// Validated with the trigger and saved, then in use (the dialog's Apply): what is in use is
    /// always what is in the files. The file of the devices first: the common one first could turn
    /// remapping on with the mappings of the devices as they were before.
    pub fn apply(
        &mut self,
        config: RemapConfig,
        changes: &[DeviceChange],
        devices: &mut DeviceStore,
        trigger: Trigger,
    ) -> Result<(), RemapApplyError> {
        if let Some((_, err)) = self.validate(config, changes, devices, trigger).into_iter().next() {
            return Err(RemapApplyError::Invalid(err));
        }
        if !changes.is_empty() {
            let mut entries = devices.entries().clone();
            for change in changes {
                change.mapping.write(&change.id, &mut entries);
            }
            devices.try_store(entries).map_err(RemapApplyError::DevicesNotStored)?;
            // Only the devices changed: the common one is not written
            if config == self.config {
                return Ok(());
            }
        }
        self.path
            .as_deref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "USERPROFILE"))
            .and_then(|path| RemapFile::write(path, &config))
            .map_err(|error| RemapApplyError::CommonNotStored { error, has_applied_devices: !changes.is_empty() })?;
        self.config = config;
        self.load_error = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::device_settings::devices_path;
    use RemapTarget::{Button, Disabled, NoChange};
    use crate::sender::MouseButton::{Left, Middle, Right, X1, X2};

    fn config(targets: [RemapTarget; MouseButton::COUNT]) -> RemapConfig {
        RemapConfig::new(true, targets)
    }

    /// Whether it can be turned on with the trigger
    fn validate(config: RemapConfig, trigger: Trigger) -> Result<(), RemapError> {
        let store = RemapStore::load(None);
        store.validate(config, &[], &DeviceStore::default(), trigger).first().map_or(Ok(()), |(_, err)| Err(*err))
    }

    /// Only the common mapping
    fn apply(store: &mut RemapStore, config: RemapConfig, trigger: Trigger) -> Result<(), RemapApplyError> {
        store.apply(config, &[], &mut DeviceStore::default(), trigger)
    }

    fn map_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn targets_parse_ignoring_case_and_spaces_and_write_their_names() {
        assert_eq!(RemapTarget::from_property_value("nochange"), Some(NoChange));
        assert_eq!(RemapTarget::from_property_value(" DISABLED "), Some(Disabled));
        assert_eq!(RemapTarget::from_property_value("middle"), Some(Button(Middle)));
        assert_eq!(RemapTarget::from_property_value("x2"), Some(Button(X2)));
        assert_eq!(RemapTarget::from_property_value("Disable"), None);
        assert_eq!(RemapTarget::from_property_value("X3"), None);
        assert_eq!(RemapTarget::from_property_value(""), None);
        for target in [NoChange, Disabled, Button(Left), Button(Right), Button(Middle), Button(X1), Button(X2)] {
            assert_eq!(RemapTarget::from_property_value(target.as_property_value()), Some(target));
        }
    }

    #[test]
    fn output_is_the_target_button_the_button_itself_or_none() {
        assert_eq!(NoChange.output_of(X1), Some(X1));
        assert_eq!(Button(Left).output_of(X1), Some(Left));
        assert_eq!(Disabled.output_of(X1), None);
    }

    #[test]
    fn a_button_assigned_to_itself_is_no_change() {
        let c = config([Button(Left), Button(Middle), Button(Right), Button(X1), Disabled]);
        assert_eq!(c.targets(), [NoChange, Button(Middle), Button(Right), NoChange, Disabled]);

        let mut c = RemapConfig::default();
        c.set_target(Right, Button(Right));
        assert_eq!(c.target(Right), NoChange);
    }

    #[test]
    fn the_default_is_off() {
        let c = RemapConfig::default();
        assert!(!c.enabled);
        assert_eq!(c.targets(), [NoChange; MouseButton::COUNT]);
        assert_eq!(c.state(Trigger::RightDrag), RemapState::Off);
        assert_eq!(validate(c, Trigger::Middle), Ok(()));
    }

    #[test]
    fn it_is_off_when_not_enabled_or_nothing_is_replaced() {
        let mapped = [Button(Middle), Button(Left), Button(Right), NoChange, NoChange];
        assert_eq!(RemapConfig::new(false, mapped).state(Trigger::RightDrag), RemapState::Off);
        assert_eq!(config([NoChange; 5]).state(Trigger::RightDrag), RemapState::Off);
        assert_eq!(config(mapped).state(Trigger::RightDrag), RemapState::Active);
    }

    #[test]
    fn left_and_right_must_each_be_assigned() {
        // Swapped
        assert_eq!(validate(config([Button(Right), Button(Left), NoChange, NoChange, NoChange]), Trigger::RightDrag), Ok(()));
        // Moved to other buttons
        assert_eq!(validate(config([Button(Middle), Button(X1), Button(Left), NoChange, Button(Right)]), Trigger::RightDrag), Ok(()));
        assert_eq!(
            validate(config([Button(Middle), NoChange, NoChange, NoChange, NoChange]), Trigger::RightDrag),
            Err(RemapError::LeftNotAssigned)
        );
        assert_eq!(
            validate(config([NoChange, Disabled, NoChange, NoChange, NoChange]), Trigger::RightDrag),
            Err(RemapError::RightNotAssigned)
        );
        assert_eq!(
            validate(config([Disabled, Button(X1), NoChange, NoChange, NoChange]), Trigger::RightDrag),
            Err(RemapError::LeftAndRightNotAssigned)
        );
        // Not enabled: anything can be saved
        assert_eq!(
            validate(RemapConfig::new(false, [Disabled, Disabled, NoChange, NoChange, NoChange]), Trigger::RightDrag),
            Ok(())
        );
    }

    #[test]
    fn the_button_of_a_middle_x1_or_x2_trigger_is_not_counted() {
        // Right only on the middle button
        let c = config([NoChange, Button(Middle), Button(Right), NoChange, NoChange]);
        assert_eq!(validate(c, Trigger::RightDrag), Ok(()));
        assert_eq!(c.state(Trigger::RightDrag), RemapState::Active);
        assert_eq!(validate(c, Trigger::Middle), Err(RemapError::ConflictsWithTrigger(Middle)));
        assert_eq!(c.state(Trigger::Middle), RemapState::Paused(Middle));
        // Drag triggers and the others do not take the button
        for trigger in [
            Trigger::MiddleDrag,
            Trigger::Lr,
            Trigger::Left,
            Trigger::Right,
            Trigger::Lx1,
            Trigger::Lx2,
            Trigger::Rx1,
            Trigger::Rx2,
            Trigger::None,
        ] {
            assert_eq!(c.state(trigger), RemapState::Active, "{trigger:?}");
        }

        // Left only on X1, X2 trigger
        let c = config([Button(X2), NoChange, NoChange, Button(Left), NoChange]);
        assert_eq!(c.state(Trigger::X1), RemapState::Paused(X1));
        assert_eq!(c.state(Trigger::X2), RemapState::Active);

        // Also on another button: not paused
        let c = config([NoChange, Button(Middle), Button(Right), Button(Right), NoChange]);
        assert_eq!(c.state(Trigger::Middle), RemapState::Active);

        // Missing whatever the trigger: the error of the mapping itself
        let c = config([Button(Middle), Button(Middle), NoChange, NoChange, NoChange]);
        assert_eq!(validate(c, Trigger::Middle), Err(RemapError::LeftAndRightNotAssigned));
    }

    #[test]
    fn from_map_reads_the_keys_present_and_ignores_the_others() {
        let c = RemapConfig::from_map(&map_of(&[
            ("enabled", "true"),
            ("right", "middle"),
            ("middle", "Right"),
            ("x1", "Disabled"),
            ("other", "x"),
        ]))
        .unwrap();
        assert!(c.enabled);
        assert_eq!(c.targets(), [NoChange, Button(Middle), Button(Right), Disabled, NoChange]);

        assert_eq!(RemapConfig::from_map(&BTreeMap::new()), Ok(RemapConfig::default()));
        let c = RemapConfig::from_map(&map_of(&[("enabled", "FALSE"), ("left", "Left")])).unwrap();
        assert_eq!(c, RemapConfig::default());
    }

    #[test]
    fn from_map_rejects_values_that_are_not_valid() {
        assert_eq!(
            RemapConfig::from_map(&map_of(&[("enabled", "yes")])),
            Err("Invalid enabled value: yes".to_owned())
        );
        assert_eq!(
            RemapConfig::from_map(&map_of(&[("enabled", "True"), ("x2", "Back")])),
            Err("Invalid x2 value: Back".to_owned())
        );
    }

    #[test]
    fn to_map_writes_all_the_keys_as_dotnet() {
        let c = config([NoChange, Button(Middle), Button(Right), Disabled, Button(X1)]);
        assert_eq!(
            c.to_map(),
            map_of(&[
                ("enabled", "True"),
                ("left", "NoChange"),
                ("right", "Middle"),
                ("middle", "Right"),
                ("x1", "Disabled"),
                ("x2", "X1"),
            ])
        );
        assert_eq!(RemapConfig::default().to_map()["enabled"], "False");
    }

    #[test]
    fn no_file_is_the_default_with_no_error() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(RemapFile::read(&remap_path(dir.path())), (RemapConfig::default(), None));
        Ok(())
    }

    #[test]
    fn the_file_is_written_sorted_and_read_back() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = remap_path(dir.path());
        assert!(path.ends_with(".W10Wheel.remap"));

        let c = config([Button(Right), Button(Left), Disabled, NoChange, Button(Middle)]);
        RemapFile::write(&path, &c)?;
        assert_eq!(
            fs::read_to_string(&path)?,
            "enabled=True\r\nleft=Right\r\nmiddle=Disabled\r\nright=Left\r\nx1=NoChange\r\nx2=Middle\r\n"
        );
        assert_eq!(RemapFile::read(&path), (c, None));
        Ok(())
    }

    #[test]
    fn a_file_not_valid_turns_remapping_off() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = remap_path(dir.path());

        fs::write(&path, "enabled=True\r\nright=Back\r\n")?;
        assert_eq!(
            RemapFile::read(&path),
            (RemapConfig::default(), Some(RemapLoadError::Invalid("Invalid right value: Back".to_owned())))
        );

        // No Left
        fs::write(&path, "enabled=True\nleft=Middle\n")?;
        assert_eq!(
            RemapFile::read(&path),
            (RemapConfig::default(), Some(RemapLoadError::Invalid("No Left button".to_owned())))
        );

        // Not enabled: kept as it is (it is checked when enabled in the dialog)
        fs::write(&path, "enabled=False\nleft=Middle\n")?;
        let (c, err) = RemapFile::read(&path);
        assert_eq!(err, None);
        assert_eq!(c.target(Left), Button(Middle));

        // A conflict with a trigger is not an error of the file (the mapping is paused)
        fs::write(&path, "enabled=True\nright=Middle\nmiddle=Right\n")?;
        let (c, err) = RemapFile::read(&path);
        assert_eq!(err, None);
        assert_eq!(c.state(Trigger::Middle), RemapState::Paused(Middle));
        Ok(())
    }

    #[test]
    fn the_store_applies_only_what_it_could_validate_and_save() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = remap_path(dir.path());
        fs::write(&path, "enabled=True\nleft=Bad\n")?;
        let mut store = RemapStore::load(Some(dir.path()));
        assert_eq!(store.config(), RemapConfig::default());
        assert!(matches!(store.load_error(), Some(RemapLoadError::Invalid(_))));

        // No Left: not saved nor applied
        let bad = config([Button(Middle), NoChange, NoChange, NoChange, NoChange]);
        assert!(matches!(
            apply(&mut store, bad, Trigger::RightDrag),
            Err(RemapApplyError::Invalid(RemapError::LeftNotAssigned))
        ));
        // Right only on the button of the Middle trigger
        let on_trigger = config([NoChange, Button(Middle), Button(Right), NoChange, NoChange]);
        assert!(matches!(
            apply(&mut store, on_trigger, Trigger::Middle),
            Err(RemapApplyError::Invalid(RemapError::ConflictsWithTrigger(Middle)))
        ));
        assert_eq!(fs::read_to_string(&path)?, "enabled=True\nleft=Bad\n");

        apply(&mut store, on_trigger, Trigger::RightDrag).unwrap();
        assert_eq!(store.config(), on_trigger);
        assert_eq!(store.load_error(), None);
        assert_eq!(RemapStore::load(Some(dir.path())).config(), on_trigger);

        // Cannot be written (a directory in its place): kept as it was
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(matches!(
            apply(&mut store, RemapConfig::default(), Trigger::RightDrag),
            Err(RemapApplyError::CommonNotStored { has_applied_devices: false, .. })
        ));
        assert_eq!(store.config(), on_trigger);
        Ok(())
    }

    #[test]
    fn the_store_without_a_user_directory_cannot_save() {
        let mut store = RemapStore::load(None);
        assert_eq!(store.config(), RemapConfig::default());
        assert_eq!(store.load_error(), None);
        assert!(matches!(
            apply(&mut store, RemapConfig::default(), Trigger::RightDrag),
            Err(RemapApplyError::CommonNotStored { has_applied_devices: false, .. })
        ));
    }

    #[test]
    fn a_file_that_cannot_be_read_turns_remapping_off() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = remap_path(dir.path());
        // A directory in its place
        fs::create_dir(&path)?;
        let (c, err) = RemapFile::read(&path);
        assert_eq!(c, RemapConfig::default());
        assert!(matches!(err, Some(RemapLoadError::Read(_))), "{err:?}");
        Ok(())
    }

    // The mappings of the devices

    const BALL: &str = "HID\\VID_0001&PID_0001&REV_0100";
    const MOUSE: &str = "HID\\VID_0002&PID_0002&REV_0100";
    const BALL_OWN: &str = "[HID\\VID_0001&PID_0001&REV_0100]\nremap=own\nright=Middle\nmiddle=Right\n";

    /// The stores of files with these lines, read as at a start (empty: no file)
    fn stores(common: &str, devices: &str) -> io::Result<(tempfile::TempDir, RemapStore, DeviceStore)> {
        let dir = tempfile::tempdir()?;
        for (path, text) in [(remap_path(dir.path()), common), (devices_path(dir.path()), devices)] {
            if !text.is_empty() {
                fs::write(path, text)?;
            }
        }
        let (remap, devices) = (RemapStore::load(Some(dir.path())), DeviceStore::load(Some(dir.path())));
        Ok((dir, remap, devices))
    }

    fn targets(pairs: &[(MouseButton, RemapTarget)]) -> RemapTargets {
        let mut targets = RemapTargets::default();
        for (button, target) in pairs {
            targets[button.index()] = *target;
        }
        targets
    }

    fn own(id: &str, pairs: &[(MouseButton, RemapTarget)]) -> DeviceChange {
        DeviceChange { id: id.to_owned(), mapping: DeviceMapping::new(RemapChoice::Own, targets(pairs)) }
    }

    fn choose(id: &str, choice: RemapChoice) -> DeviceChange {
        DeviceChange { id: id.to_owned(), mapping: DeviceMapping::new(choice, RemapTargets::default()) }
    }

    fn set_readonly(path: &Path, readonly: bool) -> io::Result<()> {
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(path, permissions)
    }

    const LR: Trigger = Trigger::Lr;

    #[test]
    fn the_mapping_of_a_device_is_read_in_any_case_the_last_one_of_a_name() -> io::Result<()> {
        let devices = format!(
            "[{BALL}]\nremap=OWN\nleft=right\nright=Middle\nright = LEFT\nx1=disabled\nx2=X2\n[{MOUSE}]\nremap=none\nleft=Right"
        );
        let (_dir, remap, devices) = stores("enabled=true", &devices)?;
        let maps = remap.maps(&devices, LR);
        let ball = maps.device(&BALL.to_lowercase()).unwrap();
        let expected = targets(&[(Left, Button(Right)), (Right, Button(Left)), (X1, Disabled)]);
        assert_eq!(ball.mapping, DeviceMapping::new(RemapChoice::Own, expected));
        assert!(ball.is_active && maps.is_active() && maps.needs_devices());
        let mouse = maps.device(MOUSE).unwrap();
        assert_eq!(mouse.mapping, choose(MOUSE, RemapChoice::Off).mapping);
        assert!(!mouse.is_active);
        assert_eq!(maps.target(Some(BALL), Left), Button(Right));
        assert_eq!(maps.target(Some(MOUSE), Left), NoChange);
        Ok(())
    }

    #[test]
    fn a_device_not_valid_is_not_remapped_the_common_mapping_and_the_others_are() -> io::Result<()> {
        let devices = format!(
            "[{BALL}]\nremap=own\nright=Midle\nmiddle=Right\n[{MOUSE}]\nremap=yes\nleft=Right\n[ID3]\nremap=own\nleft=Right"
        );
        let (_dir, remap, devices) = stores("enabled=true\nx1=Right", &devices)?;
        let maps = remap.maps(&devices, LR);
        let ball = maps.device(BALL).unwrap();
        assert!(ball.has_invalid_value && ball.stopped == Some(MappingStopped::InvalidFile));
        let third = maps.device("ID3").unwrap();
        assert!(!third.has_invalid_value && third.stopped == Some(MappingStopped::InvalidFile));
        // The choice not valid: as if not set
        assert_eq!(maps.devices().len(), 2);
        assert_eq!(maps.target(Some(BALL), Middle), NoChange);
        assert_eq!(maps.target(Some(BALL), X1), NoChange);
        assert_eq!(maps.target(Some(MOUSE), X1), Button(Right));
        assert_eq!(maps.target(None, X1), Button(Right));
        Ok(())
    }

    #[test]
    fn a_trigger_stops_only_the_mappings_that_need_its_button() -> io::Result<()> {
        let ball = |scroll: &str| format!("[{BALL}]\n{scroll}remap=own\nleft=Middle\nmiddle=Left");
        let (_dir, remap, devices) = stores("enabled=true\nx1=Right", &ball(""))?;
        let maps = remap.maps(&devices, Trigger::Middle);
        assert_eq!(maps.device(BALL).unwrap().stopped, Some(MappingStopped::ByTrigger(Middle)));
        assert_eq!((maps.common_state(), maps.device_paused()), (RemapState::Active, Some(Middle)));
        let others = remap.maps(&devices, LR);
        assert_eq!(others.device_paused(), None);
        assert!(!maps.same_active(&others) && !others.same_active(&maps) && maps.same_active(&maps));

        // The button is left to a device not used for scrolling; the common mapping is always
        // without it
        let (_dir, remap, devices) = stores("enabled=true\nleft=Middle\nmiddle=Left", &ball("scroll=false\n"))?;
        let maps = remap.maps(&devices, Trigger::Middle);
        assert_eq!((maps.common_state(), maps.device_paused()), (RemapState::Paused(Middle), None));
        assert!(maps.device(BALL).unwrap().is_active && maps.is_active());
        Ok(())
    }

    #[test]
    fn left_and_right_are_not_looked_for_while_remapping_is_off() -> io::Result<()> {
        let (_dir, mut remap, mut devices) = stores("", &format!("[{BALL}]\nremap=own\nleft=Right"))?;
        assert_eq!(remap.maps(&devices, LR).device(BALL).unwrap().stopped, None);
        // Turned on: all are looked at
        let on = config([NoChange; 5]);
        assert_eq!(remap.validate(on, &[], &devices, LR), [(Some(BALL.to_owned()), RemapError::LeftNotAssigned)]);
        assert!(matches!(remap.apply(on, &[], &mut devices, LR), Err(RemapApplyError::Invalid(_))));
        let swap = own(BALL, &[(Left, Button(Right)), (Right, Button(Left))]);
        remap.apply(on, &[swap], &mut devices, LR).unwrap();
        assert!(remap.maps(&devices, LR).device(BALL).unwrap().is_active);
        Ok(())
    }

    #[test]
    fn only_the_changes_of_a_mapping_are_written() -> io::Result<()> {
        let others = "[ID3]\r\nremap=own\r\nleft=what\r\nnew=1\r\n";
        let (dir, mut remap, mut devices) =
            stores("enabled=true\nx1=Right", &format!("{others}\r\n[{BALL}]\r\nscroll=false\r\nx2=what\r\nnew=2"))?;
        let file = devices_path(dir.path());
        let config = remap.config();
        let ball = own(BALL, &[(Right, Button(Middle)), (Middle, Button(Right)), (X1, Button(X1))]);
        remap.apply(config, &[ball, own(MOUSE, &[])], &mut devices, LR).unwrap();
        assert_eq!(
            fs::read_to_string(&file)?,
            format!(
                "{others}\r\n[{BALL}]\r\nscroll=false\r\nnew=2\r\nremap=own\r\nright=Middle\r\nmiddle=Right\r\n\r\n[{MOUSE}]\r\nremap=own\r\n"
            )
        );
        // The common one has not changed: not written
        assert_eq!(fs::read_to_string(remap_path(dir.path()))?, "enabled=true\nx1=Right");
        // No own mapping any more: its targets are not kept
        let changes = [choose(BALL, RemapChoice::Off), choose(MOUSE, RemapChoice::Common)];
        remap.apply(config, &changes, &mut devices, LR).unwrap();
        assert_eq!(
            fs::read_to_string(&file)?,
            format!("{others}\r\n[{BALL}]\r\nscroll=false\r\nnew=2\r\nremap=none\r\n")
        );
        // As read at a start
        assert_eq!(DeviceStore::load(Some(dir.path())).entries(), devices.entries());
        Ok(())
    }

    #[test]
    fn nothing_is_applied_if_the_file_of_the_devices_cannot_be_written() -> io::Result<()> {
        let (dir, mut remap, mut devices) = stores("enabled=false", BALL_OWN)?;
        let file = devices_path(dir.path());
        set_readonly(&file, true)?;
        let (before, on) = (devices.entries().clone(), config(targets(&[(X1, Button(Right))])));
        let changes = [own(BALL, &[(Middle, Button(X1))])];
        let result = remap.apply(on, &changes, &mut devices, LR);
        assert!(matches!(result, Err(RemapApplyError::DevicesNotStored(_))), "{result:?}");
        assert!(!remap.config().enabled && *devices.entries() == before);
        assert_eq!(fs::read_to_string(remap_path(dir.path()))?, "enabled=false");
        set_readonly(&file, false)?;
        remap.apply(on, &changes, &mut devices, LR).unwrap();
        assert!(remap.config().enabled);
        Ok(())
    }

    #[test]
    fn if_only_the_common_mapping_cannot_be_written_those_of_the_devices_are_used() -> io::Result<()> {
        let (dir, mut remap, mut devices) = stores("enabled=true\nx1=Right", "")?;
        let file = remap_path(dir.path());
        set_readonly(&file, true)?;
        // To be turned off, with a mapping valid only then
        let changes = [own(BALL, &[(Left, Button(Right))]), own(MOUSE, &[(X1, Button(Middle))])];
        let result = remap.apply(RemapConfig::default(), &changes, &mut devices, LR);
        assert!(matches!(result, Err(RemapApplyError::CommonNotStored { has_applied_devices: true, .. })));
        assert_eq!(remap.config(), config(targets(&[(X1, Button(Right))])));
        // By the same rules as at a load
        let maps = remap.maps(&devices, LR);
        assert_eq!(maps.device(BALL).unwrap().stopped, Some(MappingStopped::InvalidFile));
        assert!(maps.device(MOUSE).unwrap().is_active);
        assert!(fs::read_to_string(devices_path(dir.path()))?.contains("left=Right"));
        set_readonly(&file, false)?;
        Ok(())
    }

    #[test]
    fn what_stops_the_changes_is_found_for_each_device_not_what_was_not_changed() -> io::Result<()> {
        let devices = format!("[{BALL}]\nremap=own\nleft=Middle\nmiddle=Left\n[ID3]\nremap=own\nleft=what");
        let (_dir, mut remap, mut devices) = stores("enabled=true\nleft=X1\nx1=Left", &devices)?;
        let common = remap.config();
        let no_left = config(targets(&[(Left, Button(Right))]));
        let mouse = Some(MOUSE.to_owned());
        let ball_paused = (Some(BALL.to_owned()), RemapError::ConflictsWithTrigger(Middle));
        let check = |remap: &RemapStore, devices: &DeviceStore, config, changes: &[DeviceChange], trigger| {
            remap.validate(config, changes, devices, trigger)
        };
        // The ball is stopped, not changed
        assert_eq!(check(&remap, &devices, common, &[own(MOUSE, &[(X1, Button(Right))])], Trigger::Middle), []);
        assert_eq!(
            check(&remap, &devices, common, &[own(MOUSE, &[(Left, Button(Right))])], Trigger::Middle),
            [(mouse, RemapError::LeftNotAssigned)]
        );
        let ball = own(BALL, &[(Left, Button(Middle)), (Middle, Button(Left))]);
        assert_eq!(
            check(&remap, &devices, no_left, &[ball], Trigger::Middle),
            [(None, RemapError::LeftNotAssigned), ball_paused.clone()]
        );
        let off = RemapConfig::new(false, no_left.targets());
        assert_eq!(check(&remap, &devices, off, &[own(BALL, &[(Left, Button(Middle))])], Trigger::Middle), []);
        // The common one stopped, not changed either
        assert_eq!(check(&remap, &devices, common, &[own(MOUSE, &[(Middle, Button(Right))])], Trigger::X1), []);
        // Turned on: all but the one not valid
        remap.apply(RemapConfig::new(false, common.targets()), &[], &mut devices, Trigger::Middle).unwrap();
        assert_eq!(
            check(&remap, &devices, common, &[], Trigger::X1),
            [(None, RemapError::ConflictsWithTrigger(X1))]
        );
        assert_eq!(check(&remap, &devices, common, &[], Trigger::Middle), [ball_paused]);
        assert_eq!(check(&remap, &devices, common, &[choose(BALL, RemapChoice::Off)], Trigger::Middle), []);
        Ok(())
    }
}
