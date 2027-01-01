//! The settings of the devices (mice, trackballs...), as .NET (DeviceSettings.fs): whether each is
//! turned on (W10Wheel is used with it: neither its triggers nor its remapping work if not), and its
//! remapping (see remap). Common to all the profiles. Only those that differ from the default are in
//! the settings file (`Document` writes them), each device by its hardware ID.

use serde_json::Value;

use crate::remap::DeviceMapping;

pub(crate) const ID: &str = "id";
pub(crate) const SCROLL: &str = "scroll";

/// A device is that of an entry if its first hardware ID is the same text (not parsed), in any case
pub fn same_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The ID of an element of the devices of the settings file, None if it has no valid one
pub(crate) fn id_of(element: &Value) -> Option<&str> {
    element.as_object()?.get(ID)?.as_str().filter(|id| !id.trim().is_empty())
}

/// An element with a setting known here: another one is ignored, but kept
pub(crate) fn is_used(element: &Value) -> bool {
    id_of(element).is_some()
        && std::iter::once(SCROLL).chain(DeviceMapping::KEYS).any(|key| element.get(key).is_some())
}

/// The settings of a device
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceEntry {
    pub id: String,
    /// Whether it is turned on
    pub is_scroll: bool,
    pub(crate) mapping: DeviceMapping,
    /// Of the targets of its own mapping: it does not work then
    pub(crate) has_invalid_target: bool,
}

/// The devices that have settings, in the order of the file
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceEntries(Vec<DeviceEntry>);

impl DeviceEntries {
    /// The devices of the settings file (an array): the first element of each
    pub fn read(devices: &Value) -> Self {
        let mut entries = Self::default();
        for element in devices.as_array().into_iter().flatten().filter(|element| is_used(element)) {
            if let (Some(id), Some(device)) = (id_of(element), element.as_object())
                && entries.get(id).is_none()
            {
                let (mapping, has_invalid_target) = DeviceMapping::read(device);
                entries.0.push(DeviceEntry {
                    id: id.to_owned(),
                    // Yes if it is not set, or not valid
                    is_scroll: device.get(SCROLL).and_then(Value::as_bool).unwrap_or(true),
                    mapping,
                    has_invalid_target,
                });
            }
        }
        entries
    }

    pub fn iter(&self) -> impl Iterator<Item = &DeviceEntry> {
        self.0.iter()
    }

    pub fn get(&self, id: &str) -> Option<&DeviceEntry> {
        self.0.iter().find(|entry| same_id(&entry.id, id))
    }

    /// Whether the device of an ID is turned off, and whether some device is
    pub fn is_excluded(&self, id: &str) -> bool {
        self.get(id).is_some_and(|entry| !entry.is_scroll)
    }

    pub fn has_excluded(&self) -> bool {
        self.0.iter().any(|entry| !entry.is_scroll)
    }
}
