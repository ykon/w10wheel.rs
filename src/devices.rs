//! Which device (a mouse, a trackball...) an input is of, as .NET (Devices.fs). The mouse hook does
//! not tell it, Raw Input does, but cannot suppress the input: the two are put together. The
//! WM_INPUT of a button is in the queue before its hook is called (as measured, not documented),
//! with the same time: the hook takes the inputs in the queue until that of its button
//! (`has_record`, see lib.rs). If it has not come, the device is taken to be the last one used.
//!
//! Only while a device is not used for scrolling (device_settings), or does not use the common
//! mapping (remap), or the devices are shown, is Raw Input received always: else in scroll mode
//! only, as without these settings, and nothing here is done.
//!
//! A device is known by its hDevice (0: other software, or some touchpads); its settings are found
//! by its hardware ID.

use std::collections::HashMap;

use crate::device_settings::{DeviceEntries, same_id};
use crate::sender::MouseButton;
use crate::trigger::TriggerHost;

/// The most records kept
const MAX_RECORDS: usize = 64;
/// How far the time of a record can be from that of the hook, in ms: provisional, the same time was
/// measured. Not to take a record whose hook was not called for a later click.
const MATCH_MS: u32 = 50;

/// usButtonFlags: the down of the left, right, middle, X1 and X2 buttons, each followed by its up
const BUTTON_FLAGS: u16 = 0x3FF;

/// A mouse input of WM_INPUT
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawMouse {
    /// Its hDevice
    pub device: usize,
    /// Its move is a position
    pub absolute: bool,
    /// usButtonFlags
    pub buttons: u16,
    pub x: i32,
    pub y: i32,
}

impl RawMouse {
    /// A position is a move, whatever it is
    pub fn is_move(&self) -> bool {
        self.absolute || self.x != 0 || self.y != 0
    }
}

/// A device connected, for the dialog
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedDevice {
    /// None: not known yet, or it could not be read
    pub id: Option<String>,
    /// That of its interface
    pub path: String,
    pub is_last_used: bool,
    /// Its ID is being read
    pub is_looked_up: bool,
}

/// When Raw Input is received
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Registration {
    #[default]
    Off,
    /// In scroll mode only
    Scroll,
    /// Always, with the devices connected and removed
    Always,
}

struct Device {
    path: String,
    id: Option<String>,
    is_looked_up: bool,
}

/// A down or an up received, until its hook takes it
#[derive(Clone, Copy)]
struct Record {
    button: MouseButton,
    is_down: bool,
    device: usize,
    time: u32,
}

impl Record {
    fn is_of(&self, button: MouseButton, is_down: bool) -> bool {
        self.button == button && self.is_down == is_down
    }

    /// Of a button sent by other software (W10Wheel too): either of the left and the right, as
    /// whether the exchange of the buttons is applied to it is not known
    fn is_sent(&self, button: MouseButton, is_down: bool) -> bool {
        let is_main = |button| matches!(button, MouseButton::Left | MouseButton::Right);
        self.device == 0
            && self.is_down == is_down
            && (self.button == button || (is_main(self.button) && is_main(button)))
    }
}

#[derive(Default)]
pub(crate) struct Devices {
    registration: Registration,
    // What needs the input (see update)
    scrolling: bool,
    shown: bool,
    paused: bool,
    /// Some settings of the devices need them told apart
    needed: bool,
    /// The IDs of the devices not used for scrolling
    excluded: Vec<String>,
    connected: HashMap<usize, Device>,
    /// The IDs found, by path: a device connected again is known at once
    known_ids: HashMap<String, String>,
    /// The last device used (a move, a button or the wheel), and the last moved: 0 if none
    last_used: usize,
    last_moved: usize,
    /// In their order
    records: Vec<Record>,
}

impl Devices {
    pub fn is_always(&self) -> bool {
        self.registration == Registration::Always
    }

    pub fn is_scrolling_received(&self) -> bool {
        self.registration != Registration::Off
    }

    /// The device of each button is looked for: some devices have settings of their own, or are
    /// given them now (shown): also for a button pressed before they are
    pub fn is_matching(&self) -> bool {
        self.is_always() && !self.paused
    }

    /// One of them is not used for scrolling: the moves are told apart too
    pub fn is_filtering(&self) -> bool {
        self.is_matching() && !self.excluded.is_empty()
    }

    // `update` is to be called after these

    pub fn set_scrolling(&mut self, scrolling: bool) {
        self.scrolling = scrolling;
    }

    pub fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn set_settings(&mut self, entries: &DeviceEntries, needed_by_maps: bool) {
        self.excluded = entries.iter().filter(|entry| !entry.is_scroll).map(|entry| entry.id.clone()).collect();
        self.needed = needed_by_maps || !self.excluded.is_empty();
    }

    /// The one place where Raw Input is registered, from all that needs it. If it cannot be always,
    /// still in scroll mode, with no device told apart. True if it is always from now on: the
    /// devices connected are to be read.
    pub fn update(&mut self, host: &mut impl TriggerHost) -> bool {
        let was_always = self.is_always();
        let always = self.shown || (self.needed && !self.paused);
        if always {
            self.register(Registration::Always, host);
        }
        if !always || !self.is_always() {
            self.register(if self.scrolling { Registration::Scroll } else { Registration::Off }, host);
        }
        if was_always && !self.is_always() {
            self.connected.clear();
            self.records.clear();
            (self.last_used, self.last_moved) = (0, 0);
        }
        self.is_always() && !was_always
    }

    /// As before if it fails
    fn register(&mut self, wanted: Registration, host: &mut impl TriggerHost) {
        let ok = match wanted {
            _ if wanted == self.registration => false,
            Registration::Off => {
                host.stop_raw_input();
                true
            }
            Registration::Scroll => host.start_raw_input(),
            Registration::Always => host.start_device_input(),
        };
        if ok {
            self.registration = wanted;
        }
    }

    // The devices connected

    pub fn id_of(&self, device: usize) -> Option<&str> {
        self.connected.get(&device)?.id.as_deref()
    }

    /// Used for scrolling until its ID is known
    pub fn is_excluded(&self, device: usize) -> bool {
        self.id_of(device).is_some_and(|id| self.excluded.iter().any(|excluded| same_id(excluded, id)))
    }

    pub fn last_moved(&self) -> usize {
        self.last_moved
    }

    pub fn path_of(&self, device: usize) -> Option<&str> {
        self.connected.get(&device).map(|device| device.path.as_str())
    }

    pub fn handles(&self) -> Vec<usize> {
        self.connected.keys().copied().collect()
    }

    /// Its ID is read on another thread (a slow one would hold the hooks), told by `id_found`; read
    /// again when the devices are if it could not be
    pub fn arrived(&mut self, device: usize, path: String, host: &mut impl TriggerHost) {
        let known_id = self.known_ids.get(&path).cloned();
        let d = self.connected.entry(device).or_insert(Device { path, id: known_id, is_looked_up: false });
        if d.id.is_none() && !d.is_looked_up {
            d.is_looked_up = true;
            host.look_up_device(device, d.path.clone());
        }
        self.tell(host);
    }

    pub fn id_found(&mut self, device: usize, path: String, id: Option<String>, host: &mut impl TriggerHost) {
        // Not if it has been removed meanwhile
        if let Some(d) = self.connected.get_mut(&device)
            && d.path == path
        {
            d.is_looked_up = false;
            d.id.clone_from(&id);
        }
        if let Some(id) = id {
            self.known_ids.insert(path, id);
        }
        self.tell(host);
    }

    /// Its hDevice can be given to another device later
    pub fn removed(&mut self, device: usize, host: &mut impl TriggerHost) {
        self.connected.remove(&device);
        for last in [&mut self.last_used, &mut self.last_moved] {
            if *last == device {
                *last = 0;
            }
        }
        self.records.retain(|r| r.device != device);
        self.tell(host);
    }

    /// The dialog told of the devices, while it shows them
    pub fn tell(&self, host: &mut impl TriggerHost) {
        if self.shown {
            let devices = self.connected.iter().map(|(&device, d)| ConnectedDevice {
                id: d.id.clone(),
                path: d.path.clone(),
                is_last_used: device == self.last_used,
                is_looked_up: d.is_looked_up,
            });
            host.show_devices(devices.collect());
        }
    }

    // The input

    /// An input received, whoever takes it from the queue
    pub fn received(&mut self, mouse: &RawMouse, time: u32, host: &mut impl TriggerHost) {
        // Not those of other software (0): W10Wheel's own wheel would change it
        if mouse.device != 0 && (mouse.is_move() || mouse.buttons != 0) {
            if mouse.is_move() {
                self.last_moved = mouse.device;
            }
            if self.last_used != mouse.device {
                self.last_used = mouse.device;
                self.tell(host);
            }
        }
        if mouse.buttons & BUTTON_FLAGS == 0 {
            return;
        }
        // Raw Input tells the physical button, the hook the one after the exchange of Windows (read
        // each time: it can be changed), of the left and the right
        let swapped = mouse.buttons & 0xF != 0 && host.are_buttons_swapped();
        for (i, &physical) in MouseButton::ALL.iter().enumerate() {
            let button = match physical {
                MouseButton::Left if swapped => MouseButton::Right,
                MouseButton::Right if swapped => MouseButton::Left,
                other => other,
            };
            for is_down in [true, false] {
                if mouse.buttons & (1 << (2 * i + usize::from(!is_down))) != 0 {
                    self.add_record(Record { button, is_down, device: mouse.device, time });
                }
            }
        }
    }

    fn add_record(&mut self, record: Record) {
        self.records.retain(|old| record.time.wrapping_sub(old.time) as i32 <= MATCH_MS as i32);
        if self.records.len() >= MAX_RECORDS {
            self.records.remove(0);
        }
        self.records.push(record);
    }

    /// The record nearest to a time (the first received of equal ones)
    fn nearest(&self, time: u32, is_match: impl Fn(&Record) -> bool) -> Option<usize> {
        // Signed: the time starts again from 0 after about 50 days
        let distance = |r: &Record| (time.wrapping_sub(r.time) as i32).unsigned_abs();
        let matching = self.records.iter().enumerate().filter(|(_, r)| distance(r) <= MATCH_MS && is_match(r));
        matching.min_by_key(|(_, r)| distance(r)).map(|(i, _)| i)
    }

    /// Whether the input of a button in its hook has been received: else the next in the queue is to
    /// be taken first. `sent`: by other software. Of a device, else: the input of a click sent by
    /// other software may be there before it.
    pub fn has_record(&self, button: MouseButton, is_down: bool, time: u32, sent: bool) -> bool {
        let found = if sent {
            self.nearest(time, |r| r.is_sent(button, is_down))
        } else {
            self.nearest(time, |r| r.is_of(button, is_down) && r.device != 0)
        };
        found.is_some()
    }

    /// The device of a physical button in its hook: 0 if not known
    pub fn take_device(&mut self, button: MouseButton, is_down: bool, time: u32) -> usize {
        let of_device = self.nearest(time, |r| r.is_of(button, is_down) && r.device != 0);
        let Some(found) = of_device.or_else(|| self.nearest(time, |r| r.is_of(button, is_down))) else {
            return self.last_used;
        };
        let device = self.records[found].device;
        // With those of the same kind received before it: their hooks were not called
        let mut i = 0;
        self.records.retain(|r| {
            i += 1;
            i > found + 1 || !r.is_of(button, is_down)
        });
        device
    }

    /// The hook of a button sent by other software: its record taken away, not to be taken for a
    /// physical one
    pub fn drop_sent(&mut self, button: MouseButton, is_down: bool, time: u32) {
        if let Some(i) = self.nearest(time, |r| r.is_sent(button, is_down)) {
            self.records.remove(i);
        }
    }

    #[cfg(test)]
    pub fn registration(&self) -> Registration {
        self.registration
    }

    #[cfg(test)]
    pub fn record_count(&self) -> usize {
        self.records.len()
    }
}

/// A device in the dialog
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedDevice {
    pub id: String,
    /// The path of one of its devices (its name is read from it), None if none is connected
    pub path: Option<String>,
    pub is_last_used: bool,
}

/// The virtual mouse of Remote Desktop: not one of the user. Listed only if it is set (by hand in
/// the file), to be changed: e.g. its mapping can keep remapping from being turned on.
const HIDDEN_ID: &str = "ROOT\\RDP_MOU";

/// The devices connected whose ID is known (those of the same ID as one), then those set and not
/// connected, each in the order of their IDs
pub fn list_devices(connected: &[ConnectedDevice], entries: &DeviceEntries) -> Vec<ListedDevice> {
    let mut list: Vec<ListedDevice> = Vec::new();
    for device in connected {
        let Some(id) = &device.id else {
            continue;
        };
        if let Some(listed) = list.iter_mut().find(|listed| same_id(&listed.id, id)) {
            listed.is_last_used |= device.is_last_used;
        } else if !same_id(id, HIDDEN_ID) || entries.get(id).is_some() {
            let path = Some(device.path.clone());
            list.push(ListedDevice { id: id.clone(), path, is_last_used: device.is_last_used });
        }
    }
    for entry in entries.iter() {
        if !list.iter().any(|listed| same_id(&listed.id, &entry.id)) {
            list.push(ListedDevice { id: entry.id.clone(), path: None, is_last_used: false });
        }
    }
    list.sort_by_cached_key(|device| (device.path.is_none(), device.id.to_ascii_uppercase()));
    list
}

/// Whether a device of an ID is connected, or may be: one whose ID is being read (it has just
/// arrived)
pub fn may_be_connected(connected: &[ConnectedDevice], id: &str) -> bool {
    connected.iter().any(|device| device.id.as_ref().map_or(device.is_looked_up, |known| same_id(known, id)))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn connected(id: Option<&str>, path: &str, is_last_used: bool) -> ConnectedDevice {
        ConnectedDevice { id: id.map(str::to_owned), path: path.to_owned(), is_last_used, is_looked_up: false }
    }

    #[test]
    fn the_devices_are_listed_once_for_each_id_those_set_and_not_connected_too() {
        let devices = [
            connected(Some("HID\\B"), "1", false),
            connected(Some("hid\\b"), "2", true),
            connected(Some("HID\\A"), "3", false),
            connected(Some("ROOT\\RDP_MOU"), "4", false),
            connected(None, "5", false),
        ];
        let list = |devices: &[ConnectedDevice], ids: &[&str]| {
            let entries: Value = ids.iter().map(|id| json!({ "id": id, "scroll": false })).collect();
            let list = list_devices(devices, &DeviceEntries::read(&entries));
            list.into_iter().map(|d| (d.id, d.path.is_some(), d.is_last_used)).collect::<Vec<_>>()
        };
        let of = |id: &str, connected, last| (id.to_owned(), connected, last);
        assert_eq!(
            list(&devices, &["HID\\GONE", "HID\\b", "0"]),
            [of("HID\\A", true, false), of("HID\\B", true, true), of("0", false, false), of("HID\\GONE", false, false)]
        );
        // That of Remote Desktop, set by hand in the file: as the others, connected or not
        assert_eq!(list(&devices[3..], &["ROOT\\rdp_mou"]), [of("ROOT\\RDP_MOU", true, false)]);
        assert_eq!(list(&[], &["ROOT\\rdp_mou"]), [of("ROOT\\rdp_mou", false, false)]);

        assert!(may_be_connected(&devices[..1], "hid\\B") && !may_be_connected(&devices[..1], "HID\\A"));
        // Its ID could not be read, or is being read
        let unknown = connected(None, "5", false);
        assert!(!may_be_connected(std::slice::from_ref(&unknown), "HID\\A"));
        assert!(may_be_connected(&[ConnectedDevice { is_looked_up: true, ..unknown }], "HID\\A"));
    }
}
