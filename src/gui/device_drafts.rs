//! The mappings as edited in the dialog of the devices, until Apply: the common one, and those of
//! the devices touched (as .NET, DeviceForm.fs)

use w10wheel::MouseButton;
use w10wheel::device_settings::same_id;
use w10wheel::remap::{DeviceChange, DeviceMapping, RemapChoice, RemapConfig, RemapMaps, RemapTarget, RemapTargets};

/// That of a device: its own is kept while another choice is selected
#[derive(Clone, Copy, Default)]
struct Draft {
    choice: RemapChoice,
    own: Option<RemapTargets>,
}

impl Draft {
    fn mapping(&self) -> DeviceMapping {
        DeviceMapping::new(self.choice, self.own.unwrap_or_default())
    }
}

/// `maps`, everywhere: the mappings applied
#[derive(Default)]
pub(super) struct Drafts {
    pub enabled: bool,
    common: RemapTargets,
    devices: Vec<(String, Draft)>,
    /// The device whose mapping is shown, None: the common one
    selected: Option<String>,
}

impl Drafts {
    /// The changes given up, or applied
    pub fn load(&mut self, maps: &RemapMaps) {
        self.enabled = maps.common().enabled;
        self.common = maps.common().targets();
        self.devices.clear();
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, id: Option<String>) {
        self.selected = id;
    }

    fn draft_of(&self, id: &str, maps: &RemapMaps) -> Draft {
        if let Some((_, draft)) = self.devices.iter().find(|(of, _)| same_id(of, id)) {
            return *draft;
        }
        maps.device(id).map_or(Draft::default(), |device| Draft {
            choice: device.mapping.choice,
            own: (device.mapping.choice == RemapChoice::Own).then(|| device.mapping.targets()),
        })
    }

    fn set_draft(&mut self, id: &str, draft: Draft) {
        self.remove(id);
        self.devices.push((id.to_owned(), draft));
    }

    /// What was changed for a device given up
    pub fn remove(&mut self, id: &str) {
        self.devices.retain(|(of, _)| !same_id(of, id));
    }

    /// Those of all the devices given up, or applied
    pub fn remove_devices(&mut self) {
        self.devices.clear();
    }

    // The mapping shown

    pub fn choice(&self, maps: &RemapMaps) -> RemapChoice {
        self.selected.as_ref().map_or(RemapChoice::Common, |id| self.draft_of(id, maps).choice)
    }

    pub fn targets(&self, maps: &RemapMaps) -> RemapTargets {
        let Some(id) = &self.selected else {
            return self.common;
        };
        let draft = self.draft_of(id, maps);
        match draft.choice {
            RemapChoice::Common => self.common,
            RemapChoice::Own => draft.own.unwrap_or_default(),
            RemapChoice::Off => RemapTargets::default(),
        }
    }

    /// Its own starts as the common one is now
    pub fn choose(&mut self, choice: RemapChoice, maps: &RemapMaps) {
        if let Some(id) = self.selected.clone() {
            let mut draft = self.draft_of(&id, maps);
            if draft.choice != choice {
                draft.choice = choice;
                if choice == RemapChoice::Own {
                    draft.own.get_or_insert(self.common);
                }
                self.set_draft(&id, draft);
            }
        }
    }

    fn set_targets(&mut self, targets: RemapTargets, maps: &RemapMaps) {
        match self.selected.clone() {
            None => self.common = targets,
            Some(id) => {
                let draft = Draft { own: Some(targets), ..self.draft_of(&id, maps) };
                self.set_draft(&id, draft);
            }
        }
    }

    pub fn set_target(&mut self, button: MouseButton, target: RemapTarget, maps: &RemapMaps) {
        let mut targets = self.targets(maps);
        targets[button.index()] = target;
        self.set_targets(targets, maps);
    }

    pub fn clear_targets(&mut self, maps: &RemapMaps) {
        self.set_targets(RemapTargets::default(), maps);
    }

    // The changes

    pub fn config(&self) -> RemapConfig {
        RemapConfig::new(self.enabled, self.common)
    }

    /// Whether the mapping of a device is not as applied. One whose values in the file are not valid
    /// is changed once it is touched, whatever is shown.
    pub fn is_device_changed(&self, id: &str, maps: &RemapMaps) -> bool {
        self.devices.iter().any(|(of, draft)| {
            same_id(of, id)
                && match maps.device(id) {
                    Some(device) => device.has_invalid_value || draft.mapping() != device.mapping,
                    None => draft.choice != RemapChoice::Common,
                }
        })
    }

    pub fn changes(&self, maps: &RemapMaps) -> Vec<DeviceChange> {
        let changed = self.devices.iter().filter(|(id, _)| self.is_device_changed(id, maps));
        changed.map(|(id, draft)| DeviceChange { id: id.clone(), mapping: draft.mapping() }).collect()
    }

    pub fn is_enabled_changed(&self, maps: &RemapMaps) -> bool {
        self.enabled != maps.common().enabled
    }

    pub fn is_common_changed(&self, maps: &RemapMaps) -> bool {
        self.common != maps.common().targets()
    }

    pub fn is_changed(&self, maps: &RemapMaps) -> bool {
        self.is_enabled_changed(maps) || self.is_common_changed(maps) || !self.changes(maps).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use w10wheel::MouseButton::{Left, Middle, Right, X1, X2};
    use w10wheel::config::Trigger;
    use w10wheel::device_settings::DeviceEntries;

    use super::*;

    const BALL: &str = "HID\\VID_0001";
    const MOUSE: &str = "HID\\VID_0002";

    fn maps(devices: &str) -> RemapMaps {
        let mut common = RemapConfig::new(true, RemapTargets::default());
        common.set_target(X1, RemapTarget::Button(Right));
        RemapMaps::of(common, &DeviceEntries::parse(devices.lines()), Trigger::Lr)
    }

    fn drafts(maps: &RemapMaps) -> Drafts {
        let mut drafts = Drafts::default();
        drafts.load(maps);
        drafts
    }

    #[test]
    fn an_own_mapping_starts_as_the_common_one_is_now_and_is_kept_by_the_other_choices() {
        let maps = maps("");
        let mut drafts = drafts(&maps);
        drafts.set_target(X2, RemapTarget::Button(Left), &maps);
        let common = drafts.targets(&maps);
        drafts.select(Some(BALL.into()));
        assert_eq!((drafts.choice(&maps), drafts.targets(&maps)), (RemapChoice::Common, common));
        drafts.choose(RemapChoice::Own, &maps);
        assert_eq!(drafts.targets(&maps), common);
        drafts.set_target(Middle, RemapTarget::Disabled, &maps);
        let own = drafts.targets(&maps);
        assert_ne!(own, common);
        drafts.choose(RemapChoice::Off, &maps);
        assert_eq!(drafts.targets(&maps), RemapTargets::default());
        drafts.choose(RemapChoice::Own, &maps);
        assert_eq!(drafts.targets(&maps), own);
        // The others are as they were
        drafts.select(Some(MOUSE.into()));
        assert_eq!(drafts.choice(&maps), RemapChoice::Common);
        drafts.select(None);
        assert_eq!(drafts.targets(&maps), common);
        assert_eq!(
            drafts.changes(&maps),
            [DeviceChange { id: BALL.into(), mapping: DeviceMapping::new(RemapChoice::Own, own) }]
        );
    }

    #[test]
    fn a_mapping_changed_back_is_not_a_change() {
        let maps = maps(&format!("[{BALL}]\nremap=own\nleft=Right\nright=Left"));
        let mut drafts = drafts(&maps);
        assert!(!drafts.is_changed(&maps));
        // In another case
        drafts.select(Some(BALL.to_lowercase()));
        assert_eq!(drafts.choice(&maps), RemapChoice::Own);
        drafts.set_target(Left, RemapTarget::NoChange, &maps);
        assert!(drafts.is_device_changed(BALL, &maps) && drafts.is_changed(&maps));
        drafts.set_target(Left, RemapTarget::Button(Right), &maps);
        assert!(!drafts.is_changed(&maps));
        drafts.choose(RemapChoice::Common, &maps);
        assert_eq!(drafts.changes(&maps).len(), 1);
        drafts.remove(BALL);
        assert!(!drafts.is_changed(&maps));
        drafts.select(Some(MOUSE.into()));
        drafts.choose(RemapChoice::Off, &maps);
        drafts.choose(RemapChoice::Common, &maps);
        assert!(!drafts.is_changed(&maps));
        drafts.enabled = false;
        assert!(drafts.is_enabled_changed(&maps) && drafts.is_changed(&maps));
        drafts.load(&maps);
        assert!(!drafts.is_changed(&maps));
    }

    #[test]
    fn a_device_not_valid_in_the_file_is_changed_once_it_is_touched() {
        let maps = maps(&format!("[{BALL}]\nremap=own\nleft=what"));
        let mut drafts = drafts(&maps);
        drafts.select(Some(BALL.into()));
        assert!(!drafts.is_changed(&maps));
        drafts.clear_targets(&maps);
        assert!(drafts.is_changed(&maps));
    }
}
