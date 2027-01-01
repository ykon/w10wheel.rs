//! Button remapping, as .NET (Remap.fs, 2.11.0): each physical button can be replaced with another
//! button or disabled. The settings are common to all the profiles. A device can have a mapping of
//! its own instead of the common one, or none (device_settings); none works on a device turned off.
//! This module has the settings, and how they are read in the settings file; the engine replaces the
//! buttons.

use serde_json::{Map, Value};

use crate::config::Trigger;
use crate::device_settings::{DeviceEntries, DeviceEntry, same_id};
use crate::sender::MouseButton;

pub(crate) const KEY_ENABLED: &str = "enabled";
/// By button index (MouseButton::index)
pub(crate) const BUTTON_KEYS: [&str; MouseButton::COUNT] = ["left", "right", "middle", "x1", "x2"];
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
    pub const fn name(self) -> &'static str {
        match self {
            Self::NoChange => NO_CHANGE,
            Self::Button(button) => BUTTON_NAMES[button.index()],
            Self::Disabled => DISABLED,
        }
    }

    /// Ignoring case
    pub fn from_name(value: &str) -> Option<Self> {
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

    /// Those of the settings file: what is not there is false and NoChange. None if a value is not
    /// valid, or if it is enabled with no Left or Right.
    pub(crate) fn read(remap: &Map<String, Value>) -> Option<Self> {
        let enabled = remap.get(KEY_ENABLED).map_or(Some(false), Value::as_bool)?;
        let (targets, has_invalid) = read_targets(remap);
        // Not with the trigger, which may be changed after: a conflict with it pauses the mapping
        (!has_invalid && (!enabled || check(&targets, None).is_ok())).then(|| Self::new(enabled, targets))
    }

    /// All the values, as they are written in the settings file
    pub(crate) fn values(&self) -> impl Iterator<Item = (String, Value)> {
        let targets = BUTTON_KEYS.into_iter().zip(self.targets).map(|(key, target)| (key.to_owned(), target.name().into()));
        std::iter::once((KEY_ENABLED.to_owned(), self.enabled.into())).chain(targets)
    }
}

/// The targets of a mapping of the settings file, with whether one is not valid (NoChange)
fn read_targets(values: &Map<String, Value>) -> (RemapTargets, bool) {
    let mut has_invalid = false;
    let targets = BUTTON_KEYS.map(|key| {
        let target = values.get(key).map(|value| value.as_str().and_then(RemapTarget::from_name));
        has_invalid |= target == Some(None);
        target.flatten().unwrap_or_default()
    });
    (targets, has_invalid)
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

/// The choice of a device (device_settings), with BUTTON_KEYS
const KEY_REMAP: &str = "remap";
const OWN: &str = "own";
const NONE: &str = "none";

/// The mapping a device uses
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemapChoice {
    /// That of all the devices
    #[default]
    Common,
    /// Its own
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
    /// The settings of a device that are its mapping
    pub(crate) const KEYS: [&str; 1 + MouseButton::COUNT] = {
        let [left, right, middle, x1, x2] = BUTTON_KEYS;
        [KEY_REMAP, left, right, middle, x1, x2]
    };

    pub fn new(choice: RemapChoice, targets: RemapTargets) -> Self {
        let targets = if choice == RemapChoice::Own { normalized(targets) } else { RemapTargets::default() };
        Self { choice, targets }
    }

    pub fn targets(&self) -> RemapTargets {
        self.targets
    }

    /// That of a device of the settings file: the common one if it is not set, or not valid. With
    /// whether a target of its own is not valid.
    pub(crate) fn read(device: &Map<String, Value>) -> (Self, bool) {
        let choice = match device.get(KEY_REMAP).and_then(Value::as_str) {
            Some(value) if value.eq_ignore_ascii_case(OWN) => RemapChoice::Own,
            Some(value) if value.eq_ignore_ascii_case(NONE) => RemapChoice::Off,
            _ => RemapChoice::Common,
        };
        let (targets, has_invalid) = read_targets(device);
        (Self::new(choice, targets), has_invalid && choice == RemapChoice::Own)
    }

    /// As they are written in the settings file: nothing for the common one
    pub(crate) fn values(&self) -> Vec<(&'static str, Value)> {
        let choice = match self.choice {
            RemapChoice::Common => None,
            RemapChoice::Own => Some(OWN),
            RemapChoice::Off => Some(NONE),
        };
        let targets = BUTTON_KEYS.into_iter().zip(self.targets).filter(|(_, target)| *target != RemapTarget::NoChange);
        let choice = choice.map(|choice| (KEY_REMAP, choice.into()));
        choice.into_iter().chain(targets.map(|(key, target)| (key, target.name().into()))).collect()
    }
}

/// Why the mapping of a device does not work while remapping is on
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MappingStopped {
    /// No button is Left or Right: the trigger takes it (it works again with another trigger), or
    /// none is assigned (applied while it was not checked, or changed in the file: until it is
    /// applied again)
    NoButton(RemapError),
    /// A value of the settings file is not valid (until it is applied again)
    InvalidFile,
}

/// A device that does not use the common mapping
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceMap {
    pub id: String,
    pub mapping: DeviceMapping,
    pub has_invalid_target: bool,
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
    /// The IDs of the devices turned off: no mapping works on them
    excluded: Vec<String>,
}

impl RemapMaps {
    pub fn of(common: RemapConfig, entries: &DeviceEntries, trigger: Trigger) -> Self {
        let enabled = common.enabled;
        let device_map = |entry: &DeviceEntry| {
            let DeviceEntry { mapping, has_invalid_target, is_scroll, .. } = *entry;
            if mapping.choice == RemapChoice::Common {
                return None;
            }
            // That of a device turned off is kept, but does not work. Left and Right are looked for
            // only where it would.
            let is_used = enabled && is_scroll;
            let stopped = if has_invalid_target {
                Some(MappingStopped::InvalidFile)
            } else if is_used {
                // What is missing whatever the trigger is told first, without the button it takes
                let checked = check(&mapping.targets, None)
                    .and_then(|()| check(&mapping.targets, consumed_button(trigger)));
                checked.err().map(MappingStopped::NoButton)
            } else {
                None
            };
            Some(DeviceMap {
                id: entry.id.clone(),
                is_active: is_used && stopped.is_none() && has_target(&mapping.targets),
                mapping,
                has_invalid_target,
                stopped,
            })
        };
        Self {
            common_state: common.state(trigger),
            devices: entries.iter().filter_map(device_map).collect(),
            excluded: entries.iter().filter(|entry| !entry.is_scroll).map(|entry| entry.id.clone()).collect(),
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

    fn is_excluded(&self, id: &str) -> bool {
        self.excluded.iter().any(|excluded| same_id(excluded, id))
    }

    /// What a button of a device is replaced with (its ID, None if not known: the common mapping):
    /// nothing on one turned off
    pub fn target(&self, id: Option<&str>, button: MouseButton) -> RemapTarget {
        if id.is_some_and(|id| self.is_excluded(id)) {
            return RemapTarget::NoChange;
        }
        match id.and_then(|id| self.device(id)) {
            Some(device) if device.is_active => device.mapping.targets[button.index()],
            None if self.common_state() == RemapState::Active => self.common.target(button),
            _ => RemapTarget::NoChange,
        }
    }

    /// The same mappings work, the common one on the same devices (the presses held as other buttons
    /// go on)
    pub fn same_active(&self, other: &Self) -> bool {
        let is_active = |maps: &Self, id: &str| maps.device(id).is_some_and(|device| device.is_active);
        let is_in = |a: &Self, b: &Self| a.devices.iter().all(|device| !device.is_active || is_active(b, &device.id));
        let is_excluded_in = |a: &Self, b: &Self| a.excluded.iter().all(|id| b.is_excluded(id));
        let is_common_active = self.common_state() == RemapState::Active;
        is_common_active == (other.common_state() == RemapState::Active)
            && (!is_common_active || (is_excluded_in(self, other) && is_excluded_in(other, self)))
            && is_in(self, other)
            && is_in(other, self)
    }

    /// The conflict with the trigger that stops the mapping of a device (not that of which)
    pub fn device_paused(&self) -> Option<RemapError> {
        self.devices.iter().find_map(|device| match device.stopped {
            Some(MappingStopped::NoButton(err @ RemapError::ConflictsWithTrigger(_))) => Some(err),
            _ => None,
        })
    }

    /// Whatever stops the mapping of a device that is turned on, while remapping is on. With several
    /// stopped, that of the device `first` first.
    pub fn device_stopped(&self, first: Option<&str>) -> Option<MappingStopped> {
        let reason = |device: &DeviceMap| {
            device.stopped.filter(|_| self.common.enabled && !self.is_excluded(&device.id))
        };
        let of_first = first.and_then(|id| self.device(id)).and_then(reason);
        of_first.or_else(|| self.devices.iter().find_map(reason))
    }
}

/// The mapping of a device changed in the dialog
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceChange {
    pub id: String,
    pub mapping: DeviceMapping,
}

/// Why the changes cannot be applied, each with the ID of its device (None: the common
/// mapping). Those not changed are not looked at (one may be stopped by the trigger: it stays
/// so), but when remapping is turned on: all of them then, except a device whose values in the
/// settings file are not valid (it stays stopped). Nor is a device turned off: its mapping does not
/// work.
pub(crate) fn validate(
    in_use: RemapConfig,
    config: RemapConfig,
    changes: &[DeviceChange],
    devices: &DeviceEntries,
    trigger: Trigger,
) -> Vec<(Option<String>, RemapError)> {
    if !config.enabled {
        return Vec::new();
    }
    let enabling = !in_use.enabled;
    let mut errors = Vec::new();
    if (enabling || changes.is_empty() || config.targets != in_use.targets)
        && let Err(err) = check(&config.targets, consumed_button(trigger))
    {
        errors.push((None, err));
    }
    let changed = changes.iter().map(|change| (&change.id, change.mapping));
    let maps = RemapMaps::of(in_use, devices, trigger);
    let others = maps.devices.iter().filter(|device| {
        enabling && !device.has_invalid_target && !changes.iter().any(|change| same_id(&change.id, &device.id))
    });
    for (id, mapping) in changed.chain(others.map(|device| (&device.id, device.mapping))) {
        if mapping.choice == RemapChoice::Own
            && !devices.is_excluded(id)
            && let Err(err) = check(&mapping.targets, consumed_button(trigger))
        {
            errors.push((Some(id.clone()), err));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config_store::{ConfigStore, RemapApplyError};
    use crate::settings::Document;
    use RemapTarget::{Button, Disabled, NoChange};
    use crate::sender::MouseButton::{Left, Middle, Right, X1, X2};

    fn config(targets: [RemapTarget; MouseButton::COUNT]) -> RemapConfig {
        RemapConfig::new(true, targets)
    }

    /// Whether it can be turned on with the trigger
    fn validate(config: RemapConfig, trigger: Trigger) -> Result<(), RemapError> {
        let errors = super::validate(RemapConfig::default(), config, &[], &DeviceEntries::default(), trigger);
        errors.first().map_or(Ok(()), |(_, err)| Err(*err))
    }

    #[test]
    fn targets_parse_ignoring_case_not_spaces_and_write_their_names() {
        assert_eq!(RemapTarget::from_name("nochange"), Some(NoChange));
        assert_eq!(RemapTarget::from_name("DISABLED"), Some(Disabled));
        assert_eq!(RemapTarget::from_name("middle"), Some(Button(Middle)));
        assert_eq!(RemapTarget::from_name("x2"), Some(Button(X2)));
        assert_eq!(RemapTarget::from_name(" Disabled"), None);
        assert_eq!(RemapTarget::from_name("X3"), None);
        assert_eq!(RemapTarget::from_name(""), None);
        for target in [NoChange, Disabled, Button(Left), Button(Right), Button(Middle), Button(X1), Button(X2)] {
            assert_eq!(RemapTarget::from_name(target.name()), Some(target));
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
    fn the_common_mapping_is_off_if_it_is_not_valid_not_if_it_conflicts_with_a_trigger() {
        let read = |remap: Value| Document::with(json!({ "remap": remap })).remap();
        // Not enabled: kept as it is (it is checked when enabled in the dialog)
        assert_eq!(read(json!({ "left": "middle" })).unwrap().target(Left), Button(Middle));
        for remap in [
            json!({ "enabled": true, "left": "Middle" }),
            json!({ "enabled": "true" }),
            json!({ "enabled": null }),
            json!({ "x2": "Back" }),
            json!({ "x2": null }),
        ] {
            assert_eq!(read(remap.clone()), None, "{remap}");
        }
        let on_trigger = read(json!({ "enabled": true, "right": "Middle", "middle": "Right" })).unwrap();
        assert_eq!(on_trigger.state(Trigger::Middle), RemapState::Paused(Middle));
    }

    // The mappings of the devices

    const BALL: &str = "HID\\VID_0001&PID_0001&REV_0100";
    const MOUSE: &str = "HID\\VID_0002&PID_0002&REV_0100";
    const LR: Trigger = Trigger::Lr;

    /// The settings read at a start
    fn store(remap: Value, devices: Value) -> (tempfile::TempDir, ConfigStore) {
        let dir = tempfile::tempdir().unwrap();
        let document = Document::with(json!({ "remap": remap, "devices": devices }));
        std::fs::write(dir.path().join(crate::settings::FILE_NAME), document.to_text()).unwrap();
        let store = loaded(&dir, LR);
        (dir, store)
    }

    fn loaded(dir: &tempfile::TempDir, trigger: Trigger) -> ConfigStore {
        let mut store = ConfigStore::new(Some(dir.path().to_owned()), Default::default());
        assert_eq!(store.load_startup(None), None);
        store.config_mut().first_trigger = trigger;
        store
    }

    /// The parts of the file
    fn parts(dir: &tempfile::TempDir) -> [Value; 2] {
        let text = std::fs::read_to_string(dir.path().join(crate::settings::FILE_NAME)).unwrap();
        let document = Document::parse(dir.path(), &text).unwrap();
        ["remap", "devices"].map(|name| document.part(name).cloned().unwrap_or_default())
    }

    fn set_readonly(dir: &tempfile::TempDir, readonly: bool) {
        let path = dir.path().join(crate::settings::FILE_NAME);
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(readonly);
        std::fs::set_permissions(path, permissions).unwrap();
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

    fn maps(common: Value, devices: Value, trigger: Trigger) -> RemapMaps {
        let document = Document::with(json!({ "remap": common, "devices": devices }));
        RemapMaps::of(document.remap().unwrap(), &document.devices(), trigger)
    }

    #[test]
    fn each_device_has_its_mapping() {
        let devices = json!([
            { "id": BALL, "remap": "OWN", "left": "right", "right": "LEFT", "x1": "disabled", "x2": "X2" },
            { "id": MOUSE, "remap": "none", "left": "Right" }
        ]);
        let maps = maps(json!({ "enabled": true }), devices, LR);
        let ball = maps.device(&BALL.to_lowercase()).unwrap();
        let expected = targets(&[(Left, Button(Right)), (Right, Button(Left)), (X1, Disabled)]);
        assert_eq!(ball.mapping, DeviceMapping::new(RemapChoice::Own, expected));
        assert!(ball.is_active && maps.is_active() && maps.needs_devices());
        let mouse = maps.device(MOUSE).unwrap();
        assert_eq!(mouse.mapping, choose(MOUSE, RemapChoice::Off).mapping);
        assert!(!mouse.is_active);
        assert_eq!(maps.target(Some(BALL), Left), Button(Right));
        assert_eq!(maps.target(Some(MOUSE), Left), NoChange);
    }

    #[test]
    fn a_device_not_valid_is_not_remapped_the_common_mapping_and_the_others_are() {
        let devices = json!([
            { "id": BALL, "remap": "own", "right": "Midle", "middle": "Right" },
            { "id": MOUSE, "remap": "yes", "left": "Right" },
            { "id": "ID3", "remap": "own", "left": "Right" }
        ]);
        let maps = maps(json!({ "enabled": true, "x1": "Right" }), devices, LR);
        let ball = maps.device(BALL).unwrap();
        assert!(ball.has_invalid_target && ball.stopped == Some(MappingStopped::InvalidFile));
        let third = maps.device("ID3").unwrap();
        assert!(!third.has_invalid_target);
        assert_eq!(third.stopped, Some(MappingStopped::NoButton(RemapError::LeftNotAssigned)));
        // The choice not valid: as if not set
        assert_eq!(maps.devices().len(), 2);
        assert_eq!(maps.target(Some(BALL), Middle), NoChange);
        assert_eq!(maps.target(Some(BALL), X1), NoChange);
        assert_eq!(maps.target(Some(MOUSE), X1), Button(Right));
        assert_eq!(maps.target(None, X1), Button(Right));
    }

    #[test]
    fn a_trigger_stops_only_the_mappings_that_need_its_button() {
        let ball = |scroll: bool| json!([{ "id": BALL, "scroll": scroll, "remap": "own", "left": "Middle", "middle": "Left" }]);
        let of = |trigger| maps(json!({ "enabled": true, "x1": "Right" }), ball(true), trigger);
        let stopped = of(Trigger::Middle);
        let conflict = RemapError::ConflictsWithTrigger(Middle);
        assert_eq!(stopped.device(BALL).unwrap().stopped, Some(MappingStopped::NoButton(conflict)));
        assert_eq!((stopped.common_state(), stopped.device_paused()), (RemapState::Active, Some(conflict)));
        let others = of(LR);
        assert_eq!(others.device_paused(), None);
        assert!(!stopped.same_active(&others) && !others.same_active(&stopped) && stopped.same_active(&stopped));

        // One with no Left whatever the trigger: only that is told, not the Right on its button too
        let no_left = json!([{ "id": BALL, "remap": "own", "left": "Disabled", "right": "Disabled", "middle": "Right" }]);
        for trigger in [LR, Trigger::Middle] {
            let maps = maps(json!({ "enabled": true }), no_left.clone(), trigger);
            let stopped = maps.device(BALL).unwrap().stopped;
            assert_eq!(stopped, Some(MappingStopped::NoButton(RemapError::LeftNotAssigned)), "{trigger:?}");
        }

        // The mapping of a device turned off is not stopped, it does not work; the common mapping is
        // always without the button of the trigger
        let common = json!({ "enabled": true, "left": "Middle", "middle": "Left" });
        let maps = maps(common, ball(false), Trigger::Middle);
        assert_eq!((maps.common_state(), maps.device_paused()), (RemapState::Paused(Middle), None));
        assert!(maps.device(BALL).unwrap().stopped.is_none() && !maps.is_active());
    }

    #[test]
    fn no_mapping_works_on_a_device_turned_off() {
        let common = json!({ "enabled": true, "x1": "Right" });
        let of = |mouse: Value| maps(common.clone(), json!([mouse]), LR);
        let on = of(json!({ "id": "ID3", "scroll": false }));
        for mapping in [json!({}), json!({ "remap": "own", "x1": "Left" }), json!({ "remap": "none" })] {
            let mut mouse = mapping;
            mouse["id"] = json!(MOUSE);
            mouse["scroll"] = json!(false);
            let off = of(mouse);
            assert_eq!(off.target(Some(&MOUSE.to_lowercase()), X1), NoChange);
            assert_eq!((off.target(Some(BALL), X1), off.target(None, X1)), (Button(Right), Button(Right)));
            // The common mapping works on other devices: what they hold is released
            assert!(!off.same_active(&on) && !on.same_active(&off) && off.same_active(&off));
        }
        // It works on none: the same
        let of = |id: &str| maps(json!({}), json!([{ "id": id, "scroll": false }]), LR);
        assert!(of(BALL).same_active(&of(MOUSE)));
    }

    #[test]
    fn with_several_mappings_stopped_that_of_the_device_turned_on_last_is_told() {
        let of = |enabled: bool, ball: bool, mouse: bool| {
            let devices = json!([
                { "id": BALL, "scroll": ball, "remap": "own", "left": "Middle", "middle": "Left" },
                { "id": MOUSE, "scroll": mouse, "remap": "own", "right": "Left" },
                { "id": "ID3", "scroll": false, "remap": "own", "left": "what" }
            ]);
            maps(json!({ "enabled": enabled }), devices, Trigger::Middle)
        };
        let conflict = Some(MappingStopped::NoButton(RemapError::ConflictsWithTrigger(Middle)));
        let no_right = Some(MappingStopped::NoButton(RemapError::RightNotAssigned));
        let both = of(true, true, true);
        assert_eq!(both.device_stopped(None), conflict);
        assert_eq!(both.device_stopped(Some(BALL)), conflict);
        assert_eq!(both.device_stopped(Some(&MOUSE.to_lowercase())), no_right);
        // The one turned on last does not hide the other once it is turned off
        assert_eq!(of(true, true, false).device_stopped(Some(MOUSE)), conflict);
        assert_eq!(of(true, false, true).device_stopped(Some(BALL)), no_right);
        assert_eq!(of(true, false, false).device_stopped(Some(BALL)), None);
        assert_eq!(of(false, true, true).device_stopped(None), None);
        // A value not valid is told too, unless nothing is remapped
        let invalid = |enabled: bool| {
            maps(json!({ "enabled": enabled }), json!([{ "id": BALL, "remap": "own", "left": "what" }]), LR)
        };
        assert_eq!(invalid(true).device_stopped(None), Some(MappingStopped::InvalidFile));
        assert_eq!(invalid(false).device_stopped(None), None);
    }

    #[test]
    fn left_and_right_are_not_looked_for_while_remapping_is_off() {
        let (_dir, mut store) = store(json!({}), json!([{ "id": BALL, "remap": "own", "left": "Right" }]));
        assert_eq!(store.remap_maps().device(BALL).unwrap().stopped, None);
        // Turned on: all are looked at
        let on = config([NoChange; 5]);
        assert_eq!(store.validate_remap(on, &[]), [(Some(BALL.to_owned()), RemapError::LeftNotAssigned)]);
        assert!(matches!(store.apply_remap(on, &[]), Err(RemapApplyError::Invalid(_))));
        let swap = own(BALL, &[(Left, Button(Right)), (Right, Button(Left))]);
        store.apply_remap(on, &[swap]).unwrap();
        assert!(store.remap_maps().device(BALL).unwrap().is_active);
    }

    #[test]
    fn only_the_changes_of_a_mapping_are_written() {
        let common = json!({ "enabled": true, "x1": "Right" });
        let other = json!({ "id": "ID3", "remap": "own", "left": "what", "new": 1 });
        let (dir, mut store) = store(common.clone(), json!([other, { "id": BALL, "scroll": false, "x2": "what", "new": 2 }]));
        let in_use = store.remap();
        let ball = own(BALL, &[(Right, Button(Middle)), (Middle, Button(Right)), (X1, Button(X1))]);
        store.apply_remap(in_use, &[ball, own(MOUSE, &[])]).unwrap();
        // The common one has not changed: not written
        assert_eq!(
            parts(&dir),
            [
                common.clone(),
                json!([
                    other,
                    { "id": BALL, "scroll": false, "new": 2, "remap": "own", "right": "Middle", "middle": "Right" },
                    { "id": MOUSE, "remap": "own" }
                ])
            ]
        );
        // No own mapping any more: its targets are not kept
        let changes = [choose(BALL, RemapChoice::Off), choose(MOUSE, RemapChoice::Common)];
        store.apply_remap(in_use, &changes).unwrap();
        assert_eq!(parts(&dir), [common, json!([other, { "id": BALL, "scroll": false, "new": 2, "remap": "none" }])]);
        assert_eq!(loaded(&dir, LR).devices(), store.devices());
    }

    #[test]
    fn a_common_mapping_not_valid_is_written_only_when_it_is_applied() {
        let bad = json!({ "enabled": true, "left": "Bad" });
        let (dir, mut store) = store(bad.clone(), json!([]));
        assert!(!store.is_remap_valid() && store.remap() == RemapConfig::default());
        store.apply_remap(RemapConfig::default(), &[choose(BALL, RemapChoice::Off)]).unwrap();
        assert!(!store.is_remap_valid() && parts(&dir)[0] == bad);
        store.apply_remap(RemapConfig::default(), &[]).unwrap();
        assert!(store.is_remap_valid());
        let none = "NoChange";
        assert_eq!(
            parts(&dir)[0],
            json!({ "enabled": false, "left": none, "right": none, "middle": none, "x1": none, "x2": none })
        );
    }

    #[test]
    fn nothing_is_applied_if_the_file_cannot_be_written() {
        let (dir, mut store) = store(json!({ "enabled": false }), json!([{ "id": BALL, "remap": "own", "x1": "Left" }]));
        let before = (parts(&dir), store.devices().clone());
        let on = config(targets(&[(X1, Button(Right))]));
        let changes = [own(BALL, &[(Middle, Button(X1))])];
        set_readonly(&dir, true);
        assert!(matches!(store.apply_remap(on, &changes), Err(RemapApplyError::NotStored(_))));
        assert!(!store.remap().enabled && *store.devices() == before.1 && parts(&dir) == before.0);
        // A device changed is in use, and written with the next change
        store.set_device_scroll(MOUSE, false);
        assert!(store.devices().is_excluded(MOUSE) && store.store_error().is_some() && store.is_unstored());
        set_readonly(&dir, false);
        store.apply_remap(on, &changes).unwrap();
        assert!(store.remap().enabled && store.store_error().is_none() && !store.is_unstored());
        assert!(loaded(&dir, LR).devices().is_excluded(MOUSE));
        store.remove_device(BALL);
        assert_eq!(parts(&dir)[1], json!([{ "id": MOUSE, "scroll": false }]));
    }

    #[test]
    fn what_stops_the_changes_is_found_for_each_device_not_what_was_not_changed() {
        let devices = json!([
            { "id": BALL, "remap": "own", "left": "Middle", "middle": "Left" },
            { "id": "ID3", "remap": "own", "left": "what" }
        ]);
        let (_dir, mut store) = store(json!({ "enabled": true, "left": "X1", "x1": "Left" }), devices);
        let common = store.remap();
        let no_left = config(targets(&[(Left, Button(Right))]));
        let ball_paused = (Some(BALL.to_owned()), RemapError::ConflictsWithTrigger(Middle));
        let check = |store: &mut ConfigStore, config, changes: &[DeviceChange], trigger| {
            store.config_mut().first_trigger = trigger;
            store.validate_remap(config, changes)
        };
        // The ball is stopped, not changed
        assert_eq!(check(&mut store, common, &[own(MOUSE, &[(X1, Button(Right))])], Trigger::Middle), []);
        assert_eq!(
            check(&mut store, common, &[own(MOUSE, &[(Left, Button(Right))])], Trigger::Middle),
            [(Some(MOUSE.to_owned()), RemapError::LeftNotAssigned)]
        );
        let ball = own(BALL, &[(Left, Button(Middle)), (Middle, Button(Left))]);
        assert_eq!(
            check(&mut store, no_left, &[ball], Trigger::Middle),
            [(None, RemapError::LeftNotAssigned), ball_paused.clone()]
        );
        let off = RemapConfig::new(false, no_left.targets());
        assert_eq!(check(&mut store, off, &[own(BALL, &[(Left, Button(Middle))])], Trigger::Middle), []);
        // The common one stopped, not changed either
        assert_eq!(check(&mut store, common, &[own(MOUSE, &[(Middle, Button(Right))])], Trigger::X1), []);
        // Turned on: all but the one not valid
        store.apply_remap(RemapConfig::new(false, common.targets()), &[]).unwrap();
        assert_eq!(check(&mut store, common, &[], Trigger::X1), [(None, RemapError::ConflictsWithTrigger(X1))]);
        assert_eq!(check(&mut store, common, &[], Trigger::Middle), [ball_paused]);
        assert_eq!(check(&mut store, common, &[choose(BALL, RemapChoice::Off)], Trigger::Middle), []);
        // Nor one turned off, changed or not
        store.set_device_scroll(BALL, false);
        assert_eq!(check(&mut store, common, &[], Trigger::Middle), []);
        let no_left = own(BALL, &[(Left, Button(Right))]);
        assert_eq!(check(&mut store, common, std::slice::from_ref(&no_left), Trigger::Middle), []);
        store.apply_remap(common, &[no_left]).unwrap();
        store.set_device_scroll(BALL, true);
        let stopped = store.remap_maps().device(BALL).unwrap().stopped;
        assert_eq!(stopped, Some(MappingStopped::NoButton(RemapError::LeftNotAssigned)));
    }
}
