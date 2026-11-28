//! Button remapping, as .NET (Remap.fs, 2.11.0): each physical button can be replaced with another
//! button or disabled. The settings are shared by all the properties (and with the .NET version),
//! in `.W10Wheel.remap` in the user directory. This module has the settings and their file; the
//! engine replaces the buttons.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::config::Trigger;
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

/// Why a mapping cannot be applied: no button would be Left or Right (both are needed to use
/// Windows). The messages are the keys of their texts (locale).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapError {
    LeftAndRightNotAssigned,
    LeftNotAssigned,
    RightNotAssigned,
    /// Left or Right is assigned only to the button of the Middle, X1 or X2 trigger, which scrolls
    OnlyOnScrollTrigger,
}

impl RemapError {
    pub const fn message(self) -> &'static str {
        match self {
            Self::LeftAndRightNotAssigned => "Left and Right buttons are not assigned",
            Self::LeftNotAssigned => "Left button is not assigned",
            Self::RightNotAssigned => "Right button is not assigned",
            Self::OnlyOnScrollTrigger => "Left/Right button is assigned only to the scroll trigger",
        }
    }
}

/// Whether the mapping replaces the buttons, with a trigger (see RemapConfig::state)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemapState {
    /// Not enabled, or nothing is replaced: the buttons pass as before remapping existed
    Off,
    Active,
    /// The trigger's button is the only one assigned to Left or Right: off until the trigger is
    /// changed back
    Paused,
}

/// The remap settings, normalized: a button assigned to itself is NoChange
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemapConfig {
    pub enabled: bool,
    targets: [RemapTarget; MouseButton::COUNT],
}

impl RemapConfig {
    /// By button index (MouseButton::index)
    pub fn new(enabled: bool, targets: [RemapTarget; MouseButton::COUNT]) -> Self {
        let mut config = Self {
            enabled,
            targets: [RemapTarget::NoChange; MouseButton::COUNT],
        };
        for button in MouseButton::ALL {
            config.set_target(button, targets[button.index()]);
        }
        config
    }

    pub fn target(&self, button: MouseButton) -> RemapTarget {
        self.targets[button.index()]
    }

    pub fn set_target(&mut self, button: MouseButton, target: RemapTarget) {
        self.targets[button.index()] = target.normalized_for(button);
    }

    /// By button index
    pub fn targets(&self) -> [RemapTarget; MouseButton::COUNT] {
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
        self.enabled && self.targets.iter().any(|&t| t != RemapTarget::NoChange)
    }

    /// Whether it can be applied with the trigger (the dialog's Apply): always if not enabled
    pub fn validate(&self, trigger: Trigger) -> Result<(), RemapError> {
        if self.enabled {
            self.check(consumed_button(trigger))
        } else {
            Ok(())
        }
    }

    pub fn state(&self, trigger: Trigger) -> RemapState {
        if !self.has_mapping() {
            RemapState::Off
        } else if self.check(consumed_button(trigger)).is_err() {
            RemapState::Paused
        } else {
            RemapState::Active
        }
    }

    /// Left and Right are each the output of some button other than `consumed`
    fn check(&self, consumed: Option<MouseButton>) -> Result<(), RemapError> {
        let (mut left, mut right) = (false, false);
        for button in MouseButton::ALL {
            if Some(button) == consumed {
                continue;
            }
            match self.target(button).output_of(button) {
                Some(MouseButton::Left) => left = true,
                Some(MouseButton::Right) => right = true,
                _ => {}
            }
        }
        match (left, right) {
            (true, true) => Ok(()),
            _ if consumed.is_some() && self.check(None).is_ok() => {
                Err(RemapError::OnlyOnScrollTrigger)
            }
            (false, false) => Err(RemapError::LeftAndRightNotAssigned),
            (false, true) => Err(RemapError::LeftNotAssigned),
            (true, false) => Err(RemapError::RightNotAssigned),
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

/// The button of the Middle, X1 or X2 trigger: it scrolls, so it is not counted as Left or Right
fn consumed_button(trigger: Trigger) -> Option<MouseButton> {
    MouseButton::single_from_trigger(trigger)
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
                config.check(None).map_err(|err| err.message().to_owned())?;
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

/// Why Apply did not apply the settings
#[derive(Debug)]
pub enum RemapApplyError {
    /// Left or Right would not be assigned (with the trigger)
    Invalid(RemapError),
    /// The file could not be written: the settings applied before are kept
    Store(io::Error),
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

    /// Validated with the trigger and saved, then applied (the dialog's Apply): kept as they were
    /// if they cannot be
    pub fn apply(&mut self, config: RemapConfig, trigger: Trigger) -> Result<(), RemapApplyError> {
        config.validate(trigger).map_err(RemapApplyError::Invalid)?;
        let path = self.path.as_deref().ok_or_else(|| {
            RemapApplyError::Store(io::Error::new(io::ErrorKind::NotFound, "USERPROFILE"))
        })?;
        RemapFile::write(path, &config).map_err(RemapApplyError::Store)?;
        self.config = config;
        self.load_error = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use RemapTarget::{Button, Disabled, NoChange};
    use crate::sender::MouseButton::{Left, Middle, Right, X1, X2};

    static SEQUENCE: AtomicU32 = AtomicU32::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> io::Result<Self> {
            let path = env::temp_dir().join(format!(
                "w10wheel-remap-test-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn config(targets: [RemapTarget; MouseButton::COUNT]) -> RemapConfig {
        RemapConfig::new(true, targets)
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
        assert_eq!(c.validate(Trigger::Middle), Ok(()));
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
        assert_eq!(config([Button(Right), Button(Left), NoChange, NoChange, NoChange]).validate(Trigger::RightDrag), Ok(()));
        // Moved to other buttons
        assert_eq!(config([Button(Middle), Button(X1), Button(Left), NoChange, Button(Right)]).validate(Trigger::RightDrag), Ok(()));
        assert_eq!(
            config([Button(Middle), NoChange, NoChange, NoChange, NoChange]).validate(Trigger::RightDrag),
            Err(RemapError::LeftNotAssigned)
        );
        assert_eq!(
            config([NoChange, Disabled, NoChange, NoChange, NoChange]).validate(Trigger::RightDrag),
            Err(RemapError::RightNotAssigned)
        );
        assert_eq!(
            config([Disabled, Button(X1), NoChange, NoChange, NoChange]).validate(Trigger::RightDrag),
            Err(RemapError::LeftAndRightNotAssigned)
        );
        // Not enabled: anything can be saved
        assert_eq!(
            RemapConfig::new(false, [Disabled, Disabled, NoChange, NoChange, NoChange]).validate(Trigger::RightDrag),
            Ok(())
        );
    }

    #[test]
    fn the_button_of_a_middle_x1_or_x2_trigger_is_not_counted() {
        // Right only on the middle button
        let c = config([NoChange, Button(Middle), Button(Right), NoChange, NoChange]);
        assert_eq!(c.validate(Trigger::RightDrag), Ok(()));
        assert_eq!(c.state(Trigger::RightDrag), RemapState::Active);
        assert_eq!(c.validate(Trigger::Middle), Err(RemapError::OnlyOnScrollTrigger));
        assert_eq!(c.state(Trigger::Middle), RemapState::Paused);
        // Drag triggers and the others do not take the button
        for trigger in [Trigger::MiddleDrag, Trigger::Lr, Trigger::Left, Trigger::Right, Trigger::None] {
            assert_eq!(c.state(trigger), RemapState::Active, "{trigger:?}");
        }

        // Left only on X1, X2 trigger
        let c = config([Button(X2), NoChange, NoChange, Button(Left), NoChange]);
        assert_eq!(c.state(Trigger::X1), RemapState::Paused);
        assert_eq!(c.state(Trigger::X2), RemapState::Active);

        // Also on another button: not paused
        let c = config([NoChange, Button(Middle), Button(Right), Button(Right), NoChange]);
        assert_eq!(c.state(Trigger::Middle), RemapState::Active);

        // Missing whatever the trigger: the error of the mapping itself
        let c = config([Button(Middle), Button(Middle), NoChange, NoChange, NoChange]);
        assert_eq!(c.validate(Trigger::Middle), Err(RemapError::LeftAndRightNotAssigned));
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
        let dir = TestDir::new()?;
        assert_eq!(RemapFile::read(&remap_path(&dir.0)), (RemapConfig::default(), None));
        Ok(())
    }

    #[test]
    fn the_file_is_written_sorted_and_read_back() -> io::Result<()> {
        let dir = TestDir::new()?;
        let path = remap_path(&dir.0);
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
        let dir = TestDir::new()?;
        let path = remap_path(&dir.0);

        fs::write(&path, "enabled=True\r\nright=Back\r\n")?;
        assert_eq!(
            RemapFile::read(&path),
            (RemapConfig::default(), Some(RemapLoadError::Invalid("Invalid right value: Back".to_owned())))
        );

        // No Left
        fs::write(&path, "enabled=True\nleft=Middle\n")?;
        assert_eq!(
            RemapFile::read(&path),
            (RemapConfig::default(), Some(RemapLoadError::Invalid("Left button is not assigned".to_owned())))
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
        assert_eq!(c.state(Trigger::Middle), RemapState::Paused);
        Ok(())
    }

    #[test]
    fn the_store_applies_only_what_it_could_validate_and_save() -> io::Result<()> {
        let dir = TestDir::new()?;
        let path = remap_path(&dir.0);
        fs::write(&path, "enabled=True\nleft=Bad\n")?;
        let mut store = RemapStore::load(Some(&dir.0));
        assert_eq!(store.config(), RemapConfig::default());
        assert!(matches!(store.load_error(), Some(RemapLoadError::Invalid(_))));

        // No Left: not saved nor applied
        let bad = config([Button(Middle), NoChange, NoChange, NoChange, NoChange]);
        assert!(matches!(
            store.apply(bad, Trigger::RightDrag),
            Err(RemapApplyError::Invalid(RemapError::LeftNotAssigned))
        ));
        // Right only on the button of the Middle trigger
        let on_trigger = config([NoChange, Button(Middle), Button(Right), NoChange, NoChange]);
        assert!(matches!(
            store.apply(on_trigger, Trigger::Middle),
            Err(RemapApplyError::Invalid(RemapError::OnlyOnScrollTrigger))
        ));
        assert_eq!(fs::read_to_string(&path)?, "enabled=True\nleft=Bad\n");

        store.apply(on_trigger, Trigger::RightDrag).unwrap();
        assert_eq!(store.config(), on_trigger);
        assert_eq!(store.load_error(), None);
        assert_eq!(RemapStore::load(Some(&dir.0)).config(), on_trigger);

        // Cannot be written (a directory in its place): kept as it was
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(matches!(store.apply(RemapConfig::default(), Trigger::RightDrag), Err(RemapApplyError::Store(_))));
        assert_eq!(store.config(), on_trigger);
        Ok(())
    }

    #[test]
    fn the_store_without_a_user_directory_cannot_save() {
        let mut store = RemapStore::load(None);
        assert_eq!(store.config(), RemapConfig::default());
        assert_eq!(store.load_error(), None);
        assert!(matches!(store.apply(RemapConfig::default(), Trigger::RightDrag), Err(RemapApplyError::Store(_))));
    }

    #[test]
    fn a_file_that_cannot_be_read_turns_remapping_off() -> io::Result<()> {
        let dir = TestDir::new()?;
        let path = remap_path(&dir.0);
        // A directory in its place
        fs::create_dir(&path)?;
        let (c, err) = RemapFile::read(&path);
        assert_eq!(c, RemapConfig::default());
        assert!(matches!(err, Some(RemapLoadError::Read(_))), "{err:?}");
        Ok(())
    }
}
