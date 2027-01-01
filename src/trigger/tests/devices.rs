//! The input of two devices, a trackball turned on and a mouse turned off, as it comes from the hook
//! and from Raw Input; and their mappings (as .NET, DeviceFilterTests and
//! DeviceRemapTests)

use super::HookDecision::{Pass, Suppress};
use super::MouseButton::{Left, Middle, Right, X1, X2};
use super::*;
use crate::remap::{MappingStopped, RemapError};
use crate::settings::Document;

use serde_json::{Value, json};

/// What the host tells of the devices, and the inputs in the queue
#[derive(Default)]
pub(super) struct DeviceInput {
    /// Connected: the hDevice and the path
    pub mice: Vec<(usize, String)>,
    pub look_ups: Vec<(usize, String)>,
    pub buttons_swapped: bool,
    /// The last told to the dialog
    pub shown: Vec<ConnectedDevice>,
    queue: VecDeque<(RawMouse, u32)>,
    /// The inputs taken by a hook
    taken: usize,
}

const BALL: usize = 101;
const MOUSE: usize = 202;
const OTHER: usize = 303;
const VK_LMENU: u32 = 0xA4;

fn id(device: usize) -> String {
    format!("HID\\VID_{device:04}")
}

fn raw(device: usize, buttons: u16, x: i32, y: i32) -> RawMouse {
    RawMouse { device, absolute: false, buttons, x, y }
}

/// The flag of a button in an input
fn flag(button: MouseButton, is_down: bool) -> u16 {
    1 << (2 * button.index() + usize::from(!is_down))
}

struct Rig {
    engine: TriggerEngine,
    host: MockHost,
    settings: Document,
}

impl Rig {
    fn new(trigger: Trigger) -> Self {
        Self::with(trigger, |_| ())
    }

    fn with(trigger: Trigger, edit: impl FnOnce(&mut Config)) -> Self {
        let (engine, _, host) = engine_with(trigger, edit);
        let mut rig = Self { engine, host, settings: Document::default() };
        rig.connect(BALL);
        rig.connect(MOUSE);
        rig
    }

    /// Both connected, the mouse turned off
    fn filtering(trigger: Trigger) -> Self {
        Self::filtering_with(trigger, |_| ())
    }

    fn filtering_with(trigger: Trigger, edit: impl FnOnce(&mut Config)) -> Self {
        let mut rig = Self::with(trigger, edit);
        rig.exclude(&[MOUSE]);
        rig.host.take_calls();
        rig
    }

    // The devices

    fn connect(&mut self, device: usize) {
        self.host.input.mice.push((device, format!("path {device}")));
        self.engine.on_device_arrived(device, &mut self.host);
        self.look_up();
    }

    fn look_up(&mut self) {
        for (device, path) in std::mem::take(&mut self.host.input.look_ups) {
            let id = path.strip_prefix("path ").map(|n| id(n.parse().unwrap()));
            self.engine.on_device_id(device, path, id, &mut self.host);
        }
    }

    fn disconnect_silently(&mut self, device: usize) {
        self.host.input.mice.retain(|&(d, _)| d != device);
    }

    fn disconnect(&mut self, device: usize) {
        self.disconnect_silently(device);
        self.engine.on_device_removed(device, &mut self.host);
    }

    fn change(&mut self, change: impl FnOnce(&mut Document)) {
        change(&mut self.settings);
        self.engine.set_device_settings(self.settings.devices(), &mut self.host);
        self.look_up();
    }

    fn exclude(&mut self, devices: &[usize]) {
        self.change(|settings| {
            *settings = Document::default();
            for device in devices {
                settings.set_scroll(&id(*device), false);
            }
        });
    }

    /// Both turned on, still told apart: by a third one that is not
    fn use_both(&mut self) {
        self.connect(OTHER);
        self.exclude(&[OTHER]);
    }

    fn set_common(&mut self, enabled: bool, pairs: &[(MouseButton, MouseButton)]) {
        let mut config = RemapConfig::new(enabled, Default::default());
        for (button, target) in pairs {
            config.set_target(*button, RemapTarget::Button(*target));
        }
        self.engine.set_remap(config, &mut self.host);
        self.look_up();
    }

    fn set_devices(&mut self, devices: &Value) {
        self.change(|settings| *settings = Document::of_devices(devices));
    }

    fn set_trigger(&mut self, trigger: Trigger) {
        let mut config = self.engine.config.clone();
        config.trigger.first_trigger = trigger;
        self.engine.set_config(config, &mut self.host);
    }

    // The input

    fn hook(&mut self, event: HookMouseEvent) -> HookDecision {
        while self.engine.wants_raw_input(&event) && self.take_raw() {
            self.host.input.taken += 1;
        }
        self.engine.handle_mouse(event, &mut self.host)
    }

    fn take_raw(&mut self) -> bool {
        let Some((mouse, time)) = self.host.input.queue.pop_front() else {
            return false;
        };
        self.engine.on_raw_input(mouse, time, &mut self.host);
        true
    }

    fn deliver(&mut self) {
        while self.take_raw() {}
    }

    fn queue(&mut self, mouse: RawMouse, time: u32) {
        self.host.input.queue.push_back((mouse, time));
    }

    fn queue_button(&mut self, device: usize, button: MouseButton, is_down: bool, time: u32) {
        self.queue(raw(device, flag(button, is_down), 0, 0), time);
    }

    fn down(&mut self, button: MouseButton, time: u32) -> HookDecision {
        self.hook(phys_mouse(HookMouseKind::Down(button), 10, 10, time))
    }

    fn up(&mut self, button: MouseButton, time: u32) -> HookDecision {
        self.hook(phys_mouse(HookMouseKind::Up(button), 10, 10, time))
    }

    fn down_by(&mut self, device: usize, button: MouseButton, time: u32) -> HookDecision {
        self.queue_button(device, button, true, time);
        self.down(button, time)
    }

    fn up_by(&mut self, device: usize, button: MouseButton, time: u32) -> HookDecision {
        self.queue_button(device, button, false, time);
        self.up(button, time)
    }

    /// A move in the hook only
    fn moved(&mut self, x: i32, y: i32, time: u32) -> HookDecision {
        self.hook(phys_mouse(HookMouseKind::Move, x, y, time))
    }

    /// A move from the point of the buttons: its input comes after its hook
    fn move_by(&mut self, device: usize, dx: i32, dy: i32, time: u32) -> HookDecision {
        let decision = self.moved(10 + dx, 10 + dy, time);
        self.queue(raw(device, 0, dx, dy), time);
        self.deliver();
        decision
    }

    /// The buttons sent since the last look (a click: its down and its up), taken for all of them
    /// (the moves too)
    fn sent(&mut self) -> Vec<(MouseButton, bool)> {
        let calls = self.host.take_calls();
        let sent = calls.iter().flat_map(|call| match *call {
            HostCall::Down(button, ..) => vec![(button, true)],
            HostCall::Up(button, ..) => vec![(button, false)],
            HostCall::Click(button, ..) | HostCall::DiffClick(button, ..) => vec![(button, true), (button, false)],
            _ => vec![],
        });
        sent.collect()
    }

    fn scrolled(&mut self) -> bool {
        self.host.take_calls().iter().any(|call| matches!(call, HostCall::Wheel(_)))
    }

    /// The downs and the ups sent, back to the hook
    fn receive_sent(&mut self, time: u32) -> Vec<HookDecision> {
        let calls = self.host.take_calls();
        let mut decisions = Vec::new();
        for call in calls {
            let (kind, is_down, button, extra) = match call {
                HostCall::Down(button, _, extra) => (HookMouseKind::Down(button), true, button, extra),
                HostCall::Up(button, _, extra) => (HookMouseKind::Up(button), false, button, extra),
                _ => continue,
            };
            self.queue_button(0, button, is_down, time);
            decisions.push(self.hook(inj_mouse(kind, 10, 10, time, extra)));
        }
        decisions
    }

    fn is_scrolling(&self) -> bool {
        self.engine.is_scrolling()
    }

    fn registration(&self) -> crate::devices::Registration {
        self.engine.devices.registration()
    }

    fn stopped(&self, device: usize) -> Option<MappingStopped> {
        self.engine.maps.device(&id(device)).unwrap().stopped
    }
}

use crate::devices::Registration::{Always, Off, Scroll};

// The registration

#[test]
fn with_no_device_set_raw_input_is_registered_in_scroll_mode_only_and_no_queue_is_looked_in() {
    let mut rig = Rig::new(Trigger::Middle);
    assert_eq!(rig.registration(), Off);
    assert_eq!(rig.down_by(BALL, Middle, 1000), Suppress);
    assert_eq!(rig.registration(), Scroll);
    assert_eq!(rig.up_by(BALL, Middle, 2000), Suppress);
    assert_eq!(rig.registration(), Off);
    assert_eq!(rig.host.input.taken, 0);
}

#[test]
fn raw_input_is_received_always_while_a_device_is_turned_off_not_while_paused() {
    let mut rig = Rig::filtering(Trigger::Middle);
    assert_eq!(rig.registration(), Always);
    // Scroll mode does not change it
    assert_eq!(rig.down_by(BALL, Middle, 1000), Suppress);
    assert!(rig.is_scrolling());
    assert_eq!(rig.registration(), Always);
    rig.up_by(BALL, Middle, 2000);
    assert_eq!(rig.registration(), Always);
    rig.engine.set_paused(true, &mut rig.host);
    assert_eq!(rig.registration(), Off);
    rig.engine.set_paused(false, &mut rig.host);
    assert_eq!(rig.registration(), Always);
    rig.exclude(&[]);
    assert_eq!(rig.registration(), Off);
}

#[test]
fn raw_input_is_received_always_while_the_devices_are_shown() {
    let mut rig = Rig::new(Trigger::Middle);
    rig.engine.show_devices(true, &mut rig.host);
    assert_eq!(rig.registration(), Always);
    rig.engine.set_paused(true, &mut rig.host);
    assert_eq!(rig.registration(), Always);
    // The last one used is told also then
    rig.look_up();
    rig.queue(raw(MOUSE, 0, 1, 1), 100);
    rig.deliver();
    let last = |rig: &Rig| rig.host.input.shown.iter().find(|d| d.is_last_used).and_then(|d| d.id.clone());
    assert_eq!(last(&rig), Some(id(MOUSE)));
    rig.engine.set_paused(false, &mut rig.host);
    rig.down_by(BALL, Middle, 1000);
    assert_eq!(last(&rig), Some(id(BALL)));
    // Closed in scroll mode: still received for it
    rig.engine.show_devices(false, &mut rig.host);
    assert_eq!(rig.registration(), Scroll);
    rig.engine.show_devices(true, &mut rig.host);
    assert_eq!(rig.registration(), Always);
    rig.engine.show_devices(false, &mut rig.host);
    rig.up(Middle, 2000);
    assert_eq!(rig.registration(), Off);
}

#[test]
fn if_raw_input_cannot_be_registered_the_devices_are_not_told_apart() {
    let mut rig = Rig::new(Trigger::Middle);
    rig.host.raw_input_fails = true;
    rig.exclude(&[MOUSE]);
    // As without the devices: the trigger passes (scroll mode does not start)
    assert_eq!(rig.down_by(MOUSE, Middle, 1000), Pass);
    assert_eq!(rig.up_by(MOUSE, Middle, 1050), Pass);
    rig.host.input.queue.clear();
    rig.host.raw_input_fails = false;
    // Registered again at the next change
    assert_eq!(rig.down(Middle, 2000), Suppress);
    assert_eq!(rig.registration(), Always);
    assert_eq!(rig.up(Middle, 3000), Suppress);
}

// The buttons

#[test]
fn the_trigger_works_on_the_trackball_and_is_a_button_of_the_mouse_one_after_the_other() {
    let mut rig = Rig::filtering(Trigger::Middle);
    for time in [1000, 5000] {
        assert_eq!(rig.down_by(MOUSE, Middle, time), Pass);
        assert!(!rig.is_scrolling());
        assert_eq!(rig.up_by(MOUSE, Middle, time + 100), Pass);
        assert_eq!(rig.down_by(BALL, Middle, time + 1000), Suppress);
        assert!(rig.is_scrolling());
        assert_eq!(rig.move_by(BALL, 0, 30, time + 1100), Suppress);
        assert_eq!(rig.up_by(BALL, Middle, time + 2000), Suppress);
        assert!(!rig.is_scrolling() && rig.scrolled());
    }
}

#[test]
fn a_device_not_known_is_taken_to_be_turned_on() {
    let mut rig = Rig::filtering(Trigger::Middle);
    // Its ID cannot be read, or its input has no device (a touchpad)
    rig.host.input.mice.push((OTHER, "none".into()));
    rig.engine.on_device_arrived(OTHER, &mut rig.host);
    rig.look_up();
    for device in [OTHER, 0] {
        assert_eq!(rig.down_by(device, Middle, 1000), Suppress);
        assert!(rig.is_scrolling());
        assert_eq!(rig.move_by(device, 0, 30, 1100), Suppress);
        assert_eq!(rig.up_by(device, Middle, 2000), Suppress);
        assert!(!rig.is_scrolling() && rig.scrolled());
    }
}

#[test]
fn the_moves_and_the_buttons_of_the_mouse_are_dropped_in_scroll_mode() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.down_by(BALL, Middle, 1000);
    assert_eq!(rig.move_by(MOUSE, 0, 50, 1100), Suppress);
    assert!(!rig.scrolled());
    assert_eq!(rig.down_by(MOUSE, Left, 1200), Suppress);
    assert_eq!(rig.up_by(MOUSE, Left, 1300), Suppress);
    assert!(rig.is_scrolling());
    // A button pressed now is dropped to its end, also after the scroll
    assert_eq!(rig.down_by(MOUSE, Right, 1400), Suppress);
    rig.move_by(BALL, 0, 30, 1500);
    assert!(rig.scrolled());
    rig.up_by(BALL, Middle, 2000);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.up_by(MOUSE, Right, 2100), Suppress);
    // Then they pass
    assert_eq!(rig.down_by(MOUSE, Right, 2200), Pass);
    assert_eq!(rig.up_by(MOUSE, Right, 2300), Pass);
    assert_eq!(rig.sent(), []);
}

#[test]
fn a_button_of_the_mouse_pressed_before_scroll_mode_is_released_in_it() {
    let mut rig = Rig::filtering(Trigger::Middle);
    assert_eq!(rig.down_by(MOUSE, Left, 1000), Pass);
    assert_eq!(rig.down_by(BALL, Middle, 1100), Suppress);
    assert_eq!(rig.up_by(MOUSE, Left, 1200), Pass);
    assert!(rig.is_scrolling());
    rig.up_by(BALL, Middle, 2000);
    assert!(!rig.is_scrolling());
}

#[test]
fn the_locked_scroll_mode_ends_by_a_button_of_the_mouse_its_click_dropped() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.down_by(BALL, Middle, 1000);
    rig.up_by(BALL, Middle, 1050);
    assert!(rig.is_scrolling());
    assert_eq!(rig.down_by(MOUSE, Left, 1500), Suppress);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.up_by(MOUSE, Left, 1600), Suppress);
    assert_eq!(rig.down_by(MOUSE, Left, 1700), Pass);
    assert_eq!(rig.up_by(MOUSE, Left, 1800), Pass);
}

#[test]
fn the_keyboard_trigger_scrolls_by_the_trackball_only() {
    let mut rig = Rig::filtering_with(Trigger::Middle, |c| {
        c.keyboard_hook = true;
        c.target_vk_code = TriggerKey::VkLmenu;
    });
    rig.engine.handle_key(key(VK_LMENU, KeyAction::Down, 1000), &mut rig.host);
    assert!(rig.is_scrolling());
    assert_eq!(rig.move_by(MOUSE, 0, 50, 1100), Suppress);
    assert!(!rig.scrolled());
    assert_eq!(rig.move_by(BALL, 0, 50, 1200), Suppress);
    assert!(rig.scrolled());
    // Not ended by a device removed
    assert_eq!(rig.down_by(MOUSE, X1, 1300), Suppress);
    rig.disconnect(BALL);
    rig.disconnect(MOUSE);
    assert!(rig.is_scrolling());
    rig.engine.handle_key(key(VK_LMENU, KeyAction::Up, 2000), &mut rig.host);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.move_by(MOUSE, 0, 50, 2100), Pass);
}

#[test]
fn send_middle_click_does_not_work_with_the_mouse() {
    let mut rig = Rig::filtering_with(Trigger::Middle, |c| c.send_middle_click = true);
    rig.host.modifier_down = true;
    assert_eq!(rig.down_by(MOUSE, Middle, 1000), Pass);
    assert_eq!(rig.up_by(MOUSE, Middle, 1100), Pass);
    assert_eq!(rig.sent(), []);
    assert_eq!(rig.down_by(BALL, Middle, 1200), Suppress);
    assert_eq!(rig.up_by(BALL, Middle, 1300), Suppress);
    assert_eq!(rig.sent(), [(Middle, true), (Middle, false)]);
}

#[test]
fn a_button_of_the_mouse_released_with_esc_initializes_the_state_passed_as_its_down_was() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.down_by(MOUSE, Left, 1000);
    rig.down_by(BALL, Middle, 1100);
    rig.down_by(MOUSE, Right, 1200);
    rig.host.escape_down = true;
    assert_eq!(rig.up_by(MOUSE, Right, 1300), Suppress);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.up_by(MOUSE, Left, 1400), Pass);
}

// The double trigger

#[test]
fn the_wait_of_the_double_trigger_goes_on_with_the_mouse_moved_and_clicked() {
    let mut rig = Rig::filtering(Trigger::Lr);
    assert_eq!(rig.down_by(BALL, Left, 1000), Suppress);
    assert_eq!(rig.move_by(MOUSE, 2, 4, 1020), Suppress);
    assert_eq!(rig.down_by(MOUSE, X1, 1040), Suppress);
    assert_eq!(rig.up_by(MOUSE, X1, 1060), Suppress);
    // The other button of the pair, on the mouse
    assert_eq!(rig.down_by(MOUSE, Right, 1070), Suppress);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.up_by(MOUSE, Right, 1080), Suppress);
    assert_eq!(rig.sent(), []);
    assert_eq!(rig.down_by(BALL, Right, 1100), Suppress);
    assert!(rig.is_scrolling());
    assert_eq!(rig.up_by(BALL, Left, 2000), Suppress);
    assert_eq!(rig.up_by(BALL, Right, 2010), Suppress);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.sent(), []);
}

#[test]
fn the_wait_of_the_double_trigger_ends_by_a_move_of_the_trackball() {
    let mut rig = Rig::filtering(Trigger::Lr);
    rig.down_by(BALL, Left, 1000);
    // Suppressed, and decided when its input comes: an input with no move decides nothing
    assert_eq!(rig.moved(12, 14, 1020), Suppress);
    rig.queue(raw(BALL, 0, 0, 0), 1020);
    rig.deliver();
    assert!(rig.engine.pair_wait.is_some());
    rig.queue(raw(BALL, 0, 2, 4), 1020);
    rig.deliver();
    assert!(rig.engine.pair_wait.is_none());
    assert_eq!(rig.receive_sent(1030), [Pass]);
    assert_eq!(rig.move_by(BALL, 8, 6, 1040), Pass);
    assert_eq!(rig.up_by(BALL, Left, 1100), Pass);
}

#[test]
fn a_move_received_with_none_held_back_does_not_end_the_wait() {
    let mut rig = Rig::filtering(Trigger::Lr);
    rig.down_by(BALL, Left, 1000);
    // Moved before the down, received after its hook
    rig.queue(raw(BALL, 0, 1, 1), 999);
    rig.deliver();
    assert!(rig.engine.pair_wait.is_some());
    // A position is a move, whatever it is
    rig.moved(12, 14, 1020);
    rig.queue(RawMouse { absolute: true, ..raw(BALL, 0, 0, 0) }, 1030);
    rig.deliver();
    assert!(rig.engine.pair_wait.is_none());
}

#[test]
fn the_wait_past_its_time_is_over_for_a_button_of_the_mouse() {
    let mut rig = Rig::filtering(Trigger::Lr);
    rig.down_by(BALL, Left, 1000);
    assert_eq!(rig.down_by(MOUSE, X1, 1300), Pass);
    assert_eq!(rig.sent(), [(Left, true)]);
    assert_eq!(rig.up_by(MOUSE, X1, 1400), Pass);
}

#[test]
fn the_pair_on_the_mouse_starts_nothing() {
    let mut rig = Rig::filtering(Trigger::Lr);
    for (button, time) in [(Left, 1000), (Right, 1050)] {
        assert_eq!(rig.down_by(MOUSE, button, time), Pass);
    }
    assert!(!rig.is_scrolling());
    for (button, time) in [(Left, 1100), (Right, 1150)] {
        assert_eq!(rig.up_by(MOUSE, button, time), Pass);
    }
}

// The drag triggers

#[test]
fn a_click_of_the_drag_trigger_is_a_click_with_the_mouse_moved() {
    let mut rig = Rig::filtering_with(Trigger::RightDrag, |c| c.drag_threshold = 3);
    rig.down_by(BALL, Right, 1000);
    rig.move_by(MOUSE, 50, 50, 1050);
    rig.up_by(BALL, Right, 1100);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    // A move within the threshold of the trackball, one past it of the mouse
    rig.down_by(BALL, Right, 2000);
    rig.move_by(BALL, 2, 0, 2010);
    rig.move_by(MOUSE, 50, 50, 2020);
    rig.up_by(BALL, Right, 2100);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
}

#[test]
fn a_drag_of_the_trackball_scrolls_from_the_move_that_passes_the_threshold() {
    let mut rig = Rig::filtering_with(Trigger::RightDrag, |c| c.drag_threshold = 30);
    rig.down_by(BALL, Right, 1000);
    rig.move_by(BALL, 0, 20, 1010);
    assert!(!rig.scrolled());
    rig.move_by(BALL, 0, 20, 1020);
    assert!(rig.scrolled());
    rig.up_by(BALL, Right, 2000);
    assert_eq!(rig.sent(), []);
}

#[test]
fn several_moves_held_back_are_decided_by_one_input_added_up() {
    let mut rig = Rig::filtering_with(Trigger::RightDrag, |c| c.drag_threshold = 5);
    rig.down_by(BALL, Right, 1000);
    for time in 1001..=1003 {
        assert_eq!(rig.moved(12, 10, time), Suppress);
    }
    rig.queue(raw(BALL, 0, 6, 0), 1003);
    rig.deliver();
    rig.up_by(BALL, Right, 1100);
    assert_eq!(rig.sent(), []);
}

#[test]
fn a_drag_released_before_the_input_of_its_move_is_a_drag_not_a_click() {
    let mut rig = Rig::filtering_with(Trigger::RightDrag, |c| c.dragged_lock = false);
    // Its move in the queue at the up: taken before it
    rig.down_by(BALL, Right, 1000);
    rig.moved(10, 40, 1050);
    rig.queue(raw(BALL, 0, 0, 30), 1050);
    rig.up_by(BALL, Right, 1060);
    assert!(!rig.is_scrolling());
    let calls = rig.host.take_calls();
    assert!(calls.iter().any(|call| matches!(call, HostCall::Wheel(_))));
    assert!(!calls.iter().any(|call| matches!(call, HostCall::Click(..))));
    // Not come at all: of the last device moved
    rig.down_by(BALL, Right, 2000);
    rig.moved(10, 40, 2050);
    rig.up_by(BALL, Right, 2060);
    assert_eq!(rig.sent(), []);
    // The mouse, the last moved
    assert_eq!(rig.move_by(MOUSE, 1, 1, 2900), Pass);
    rig.down_by(BALL, Right, 3000);
    rig.moved(10, 40, 3050);
    rig.up_by(BALL, Right, 3060);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
}

#[test]
fn the_moves_held_back_in_a_scroll_are_not_those_of_the_next() {
    let mut rig = Rig::filtering(Trigger::RightDrag);
    rig.down_by(BALL, Right, 1000);
    rig.moved(10, 40, 1050);
    rig.engine.init_state(&mut rig.host);
    rig.down_by(BALL, Right, 2000);
    rig.up_by(BALL, Right, 2060);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    // Those sent by other software in scroll mode are not held back
    rig.down_by(BALL, Right, 3000);
    assert_eq!(rig.hook(inj_mouse(HookMouseKind::Move, 10, 60, 3050, 0)), Suppress);
    rig.up_by(BALL, Right, 3100);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
}

#[test]
fn the_moves_before_the_trigger_do_not_scroll_those_before_its_up_do() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.queue(raw(BALL, 0, 0, 30), 999);
    rig.down_by(BALL, Middle, 1000);
    assert!(!rig.scrolled());
    rig.queue(raw(BALL, 0, 0, 30), 1500);
    rig.up_by(BALL, Middle, 2000);
    assert!(rig.scrolled());
    // One after it stays in the queue
    rig.queue_button(BALL, Middle, true, 3000);
    rig.queue(raw(BALL, 0, 0, 30), 3001);
    rig.down(Middle, 3000);
    assert_eq!(rig.host.input.queue.len(), 1);
    rig.deliver();
    assert!(rig.scrolled());
}

// Which device a button is of

#[test]
fn a_button_is_of_its_device_not_of_the_last_one_moved() {
    let mut rig = Rig::filtering(Trigger::Middle);
    // The mouse shaken just after the trackball's button was pressed
    rig.queue_button(BALL, Middle, true, 1000);
    rig.queue(raw(MOUSE, 0, 1, 1), 1000);
    rig.deliver();
    assert_eq!(rig.down(Middle, 1000), Suppress);
    assert!(rig.is_scrolling());
    rig.up_by(BALL, Middle, 2000);
    // And the other way
    assert_eq!(rig.move_by(BALL, 0, 10, 2900), Pass);
    assert_eq!(rig.down_by(MOUSE, Middle, 3000), Pass);
    assert_eq!(rig.up_by(MOUSE, Middle, 3100), Pass);
}

#[test]
fn a_button_with_no_input_of_its_own_is_of_the_last_device_used() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.move_by(MOUSE, 0, 10, 1000);
    assert_eq!(rig.down(Middle, 1100), Pass);
    assert_eq!(rig.up(Middle, 1200), Pass);
    // Used by a button, not moved
    rig.down_by(BALL, Left, 1300);
    rig.up_by(BALL, Left, 1400);
    assert_eq!(rig.down(Middle, 1500), Suppress);
    assert_eq!(rig.up(Middle, 2500), Suppress);
    // The wheel
    rig.queue(raw(MOUSE, 0x400, 0, 0), 2600);
    rig.deliver();
    assert_eq!(rig.down(Middle, 2700), Pass);
    assert_eq!(rig.up(Middle, 2800), Pass);
}

#[test]
fn an_old_input_is_not_taken_for_a_later_button() {
    let mut rig = Rig::filtering(Trigger::Middle);
    // The hook was not called for it (e.g. on the secure desktop)
    rig.queue_button(MOUSE, Middle, true, 1000);
    rig.deliver();
    rig.move_by(BALL, 0, 10, 1500);
    assert_eq!(rig.down(Middle, 2000), Suppress);
    rig.up_by(BALL, Middle, 3000);
    // One at the same time received before the one taken goes with it
    for (is_down, time) in [(true, 4000), (false, 4000), (true, 4010)] {
        rig.queue_button(BALL, Middle, is_down, time);
    }
    rig.deliver();
    assert_eq!(rig.down(Middle, 4010), Suppress);
    assert_eq!(rig.engine.devices.record_count(), 1);
}

#[test]
fn the_time_of_the_events_starting_again_from_0_is_followed() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.queue_button(MOUSE, Middle, true, 3u32.wrapping_neg());
    rig.queue(raw(BALL, 0, 1, 1), 2u32.wrapping_neg());
    rig.deliver();
    assert_eq!(rig.down(Middle, 4), Pass);
    assert_eq!(rig.up_by(MOUSE, Middle, 100), Pass);
}

#[test]
fn a_click_sent_by_other_software_is_not_taken_for_one_of_a_device() {
    let mut rig = Rig::filtering(Trigger::Middle);
    // Its own hook takes its input away
    rig.queue_button(0, Middle, true, 1000);
    assert_eq!(rig.hook(inj_mouse(HookMouseKind::Down(Middle), 10, 10, 1000, 0)), Pass);
    assert_eq!(rig.engine.devices.record_count(), 0);
    // Still there: the hook of the mouse takes the input of the mouse, after it in the queue
    rig.queue_button(0, Middle, false, 1010);
    rig.queue_button(MOUSE, Middle, true, 1010);
    rig.queue_button(0, Middle, true, 1010);
    assert_eq!(rig.down(Middle, 1010), Pass);
    assert_eq!(rig.up_by(MOUSE, Middle, 1100), Pass);
    assert!(!rig.is_scrolling());
}

#[test]
fn the_buttons_exchanged_in_windows_are_those_of_the_hook() {
    let mut rig = Rig::filtering(Trigger::RightDrag);
    rig.host.input.buttons_swapped = true;
    // The left button of the device is the right one of Windows
    rig.queue_button(BALL, Left, true, 1000);
    assert_eq!(rig.down(Right, 1000), Suppress);
    assert!(rig.is_scrolling());
    rig.queue_button(BALL, Left, false, 2000);
    rig.up(Right, 2000);
    rig.queue_button(MOUSE, Left, true, 3000);
    assert_eq!(rig.down(Right, 3000), Pass);
    rig.queue_button(MOUSE, Left, false, 3100);
    assert_eq!(rig.up(Right, 3100), Pass);
    // Sent by other software: either of the two is taken away
    for button in [Left, Right] {
        rig.queue_button(0, button, true, 4000);
        rig.hook(inj_mouse(HookMouseKind::Down(Right), 10, 10, 4000, 0));
        assert_eq!(rig.engine.devices.record_count(), 0);
    }
}

#[test]
fn the_same_button_pressed_on_both_leaves_nothing_pressed() {
    let mut rig = Rig::filtering(Trigger::Middle);
    // The trackball holds the scroll, the mouse presses the same button: each up is of its own down
    rig.down_by(BALL, Middle, 1000);
    assert_eq!(rig.down_by(MOUSE, Middle, 1100), Suppress);
    assert_eq!(rig.up_by(MOUSE, Middle, 1200), Suppress);
    assert!(rig.is_scrolling());
    assert_eq!(rig.up_by(BALL, Middle, 2000), Suppress);
    assert!(!rig.is_scrolling());
    // The mouse first, then the trackball: the earlier press is over
    assert_eq!(rig.down_by(MOUSE, Middle, 3000), Pass);
    assert_eq!(rig.down_by(BALL, Middle, 3100), Suppress);
    assert!(rig.is_scrolling());
    rig.up_by(MOUSE, Middle, 3200);
    rig.up_by(BALL, Middle, 4000);
    // Pressed again, all is as at first
    assert_eq!(rig.down_by(BALL, Middle, 5000), Suppress);
    assert_eq!(rig.up_by(BALL, Middle, 6000), Suppress);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.down_by(MOUSE, Middle, 7000), Pass);
    assert_eq!(rig.up_by(MOUSE, Middle, 7100), Pass);
}

// The settings changed

#[test]
fn a_device_turned_off_or_on_ends_scroll_mode_and_the_wait() {
    let mut rig = Rig::filtering(Trigger::Middle);
    let set = |rig: &mut Rig, scroll| rig.change(|settings| settings.set_scroll(&id(BALL), scroll));
    rig.down_by(BALL, Middle, 1000);
    set(&mut rig, false);
    assert!(!rig.is_scrolling());
    // Its up is that of a down suppressed
    assert_eq!(rig.up_by(BALL, Middle, 1100), Suppress);
    assert_eq!(rig.down_by(BALL, Middle, 1200), Pass);
    // Passed, and then on: its up passes too
    set(&mut rig, true);
    assert_eq!(rig.up_by(BALL, Middle, 1300), Pass);
    assert_eq!(rig.down_by(BALL, Middle, 1400), Suppress);
    assert_eq!(rig.up_by(BALL, Middle, 2400), Suppress);

    let mut rig = Rig::filtering(Trigger::Lr);
    rig.down_by(BALL, Left, 1000);
    set(&mut rig, false);
    assert_eq!(rig.sent(), [(Left, true)]);
}

#[test]
fn a_reload_ends_scroll_mode_and_the_wait_whatever_changed() {
    let read = |excluded: &[usize]| {
        let mut settings = Document::default();
        excluded.iter().for_each(|device| settings.set_scroll(&id(*device), false));
        settings.devices()
    };
    for excluded in [&[BALL, MOUSE][..], &[MOUSE]] {
        let mut rig = Rig::filtering(Trigger::Lr);
        rig.down_by(BALL, Left, 1000);
        // Apply does not
        rig.engine.set_mappings(rig.engine.remap, read(&[MOUSE]), &mut rig.host);
        assert!(rig.engine.pair_wait.is_some());
        rig.engine.load_mappings(rig.engine.remap, read(excluded), &mut rig.host);
        assert!(rig.engine.pair_wait.is_none());
        // The down is sent again
        assert_eq!(rig.receive_sent(1050), [Pass]);
        assert_eq!(rig.up_by(BALL, Left, 1100), Pass);

        let mut rig = Rig::filtering(Trigger::Middle);
        rig.down_by(BALL, Middle, 1000);
        rig.engine.load_mappings(rig.engine.remap, read(excluded), &mut rig.host);
        assert!(!rig.is_scrolling());
        assert_eq!(rig.up_by(BALL, Middle, 1100), Suppress);
    }
}

#[test]
fn a_down_dropped_has_its_up_dropped_with_no_device_told_apart_any_more() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.down_by(BALL, Middle, 1000);
    rig.down_by(MOUSE, Left, 1100);
    rig.exclude(&[]);
    assert_eq!(rig.up(Left, 1200), Suppress);
    assert_eq!(rig.down(Left, 1300), Pass);
    assert_eq!(rig.up(Left, 1400), Pass);
}

// The devices

#[test]
fn a_device_is_taken_to_be_turned_on_until_its_id_is_found() {
    let mut rig = Rig::filtering(Trigger::Middle);
    // Connected again (the same path): known at once
    rig.disconnect(MOUSE);
    assert!(!rig.engine.devices.is_excluded(MOUSE));
    rig.host.input.mice.push((MOUSE, format!("path {MOUSE}")));
    rig.engine.on_device_arrived(MOUSE, &mut rig.host);
    assert!(rig.host.input.look_ups.is_empty() && rig.engine.devices.is_excluded(MOUSE));

    rig.exclude(&[MOUSE, OTHER]);
    let arrive = |rig: &mut Rig| {
        rig.host.input.mice.push((OTHER, format!("path {OTHER}")));
        rig.engine.on_device_arrived(OTHER, &mut rig.host);
    };
    arrive(&mut rig);
    assert!(!rig.engine.devices.is_excluded(OTHER));
    // Removed while it was looked up: not used
    let look_ups = rig.host.input.look_ups.clone();
    rig.disconnect(OTHER);
    rig.look_up();
    assert!(!rig.engine.devices.is_excluded(OTHER));
    arrive(&mut rig);
    assert!(rig.engine.devices.is_excluded(OTHER));
    assert_eq!(look_ups.len(), 1);
}

#[test]
fn an_id_that_could_not_be_read_is_looked_up_again_when_the_devices_are_read_again() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.exclude(&[OTHER]);
    let path = format!("path {OTHER}");
    rig.host.input.mice.push((OTHER, path.clone()));
    rig.engine.on_device_arrived(OTHER, &mut rig.host);
    // Not twice while it is looked up
    rig.engine.refresh_devices(&mut rig.host);
    assert_eq!(std::mem::take(&mut rig.host.input.look_ups).len(), 1);
    rig.engine.on_device_id(OTHER, path, None, &mut rig.host);
    assert!(rig.host.input.look_ups.is_empty());
    rig.engine.show_devices(true, &mut rig.host);
    rig.look_up();
    assert!(rig.engine.devices.is_excluded(OTHER));
}

#[test]
fn the_devices_removed_or_replaced_with_no_notice_are_found_again() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.down_by(BALL, Middle, 1000);
    rig.disconnect_silently(BALL);
    assert!(rig.is_scrolling());
    rig.engine.refresh_devices(&mut rig.host);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.engine.devices.handles(), [MOUSE]);
    // The hDevice given to another device
    rig.host.input.mice = vec![(MOUSE, format!("path {BALL}"))];
    rig.engine.refresh_devices(&mut rig.host);
    assert_eq!(rig.engine.devices.id_of(MOUSE), Some(id(BALL).as_str()));
}

// A device removed

#[test]
fn the_trackball_removed_in_its_scroll_mode_ends_it_the_mouse_removed_does_not() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.down_by(BALL, Middle, 1000);
    rig.disconnect(MOUSE);
    assert!(rig.is_scrolling());
    rig.connect(MOUSE);
    rig.disconnect(BALL);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.move_by(MOUSE, 0, 10, 1100), Pass);
    assert_eq!(rig.down_by(MOUSE, Middle, 1200), Pass);
    assert_eq!(rig.up_by(MOUSE, Middle, 1300), Pass);
    rig.connect(BALL);
    rig.down_by(BALL, Middle, 2000);
    rig.up_by(BALL, Middle, 2050);
    // Locked: it ends too
    assert!(rig.is_scrolling());
    rig.disconnect(BALL);
    assert!(!rig.is_scrolling());
}

#[test]
fn the_trackball_removed_during_the_wait_cancels_it() {
    let mut rig = Rig::filtering(Trigger::Lr);
    rig.down_by(BALL, Left, 1000);
    rig.disconnect(BALL);
    assert!(rig.engine.pair_wait.is_none());
    assert_eq!(rig.sent(), []);
    assert_eq!(rig.down_by(MOUSE, Left, 1100), Pass);
    assert_eq!(rig.up_by(MOUSE, Left, 1200), Pass);
}

#[test]
fn a_down_resent_by_the_wait_is_released_when_its_device_is_removed() {
    for received in [true, false] {
        let mut rig = Rig::filtering(Trigger::Lr);
        rig.down_by(BALL, Left, 1000);
        rig.engine.on_poll_timeout(&mut rig.host);
        if received {
            assert_eq!(rig.receive_sent(1210), [Pass]);
            rig.disconnect(BALL);
            assert_eq!(rig.receive_sent(1220), [Pass]);
        } else {
            rig.disconnect(BALL);
            assert_eq!(rig.receive_sent(1220), [Pass, Pass]);
        }
        // Released once
        rig.connect(BALL);
        rig.down_by(BALL, Left, 2000);
        rig.up_by(BALL, Left, 2050);
        assert_eq!(rig.sent(), [(Left, true), (Left, false)]);
    }
}

#[test]
fn a_down_resent_by_the_wait_is_released_also_after_the_state_was_initialized() {
    for received in [true, false] {
        let mut rig = Rig::filtering(Trigger::Lr);
        rig.down_by(BALL, Left, 1000);
        rig.engine.on_poll_timeout(&mut rig.host);
        let mut decisions = Vec::new();
        if received {
            decisions.extend(rig.receive_sent(1210));
        }
        // Another button released with Esc, the left one still pressed
        rig.down_by(BALL, X1, 1300);
        rig.host.escape_down = true;
        rig.up_by(BALL, X1, 1400);
        rig.host.escape_down = false;
        rig.disconnect(BALL);
        // Its down, and its up
        decisions.extend(rig.receive_sent(1500));
        assert_eq!(decisions, [Pass, Pass], "received: {received}");
    }
}

#[test]
fn a_remapped_button_is_released_when_its_device_is_removed_those_of_the_other_are_not() {
    let mut rig = Rig::filtering(Trigger::Middle);
    rig.use_both();
    rig.set_common(true, &[(X1, Right), (X2, Left)]);
    assert_eq!(rig.down_by(MOUSE, X1, 1000), Suppress);
    assert_eq!(rig.down_by(BALL, X2, 1100), Suppress);
    assert_eq!(rig.sent(), [(Right, true), (Left, true)]);
    rig.disconnect(MOUSE);
    assert_eq!(rig.sent(), [(Right, false)]);
    rig.up_by(BALL, X2, 1200);
    assert_eq!(rig.sent(), [(Left, false)]);
}

#[test]
fn only_the_button_of_the_press_now_is_released_when_its_device_is_removed() {
    let mut rig = Rig::filtering(Trigger::Lx1);
    rig.use_both();
    // Resent alone, the state initialized before its up, which passes: nothing is left of it
    rig.down_by(BALL, X1, 1000);
    rig.engine.on_poll_timeout(&mut rig.host);
    assert_eq!(rig.receive_sent(1210), [Pass]);
    rig.engine.init_state(&mut rig.host);
    assert_eq!(rig.up_by(BALL, X1, 1500), Pass);
    // The same button of the mouse, remapped (not held back by the trigger)
    rig.set_trigger(Trigger::Lr);
    rig.set_common(true, &[(X1, Right)]);
    rig.down_by(MOUSE, X1, 2000);
    rig.disconnect(MOUSE);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
}

#[test]
fn the_scroll_mode_of_a_pair_pressed_on_two_devices_ends_when_either_is_removed() {
    for (removed, left) in [(BALL, MOUSE), (MOUSE, BALL)] {
        let mut rig = Rig::new(Trigger::Lr);
        rig.use_both();
        rig.down_by(BALL, Left, 1000);
        rig.down_by(MOUSE, Right, 1050);
        assert!(rig.is_scrolling());
        rig.disconnect(OTHER);
        assert!(rig.is_scrolling());
        rig.disconnect(removed);
        assert!(!rig.is_scrolling());
        // The other button, still pressed, then clicks of the device that remains
        assert_eq!(rig.up_by(left, if left == MOUSE { Right } else { Left }, 2000), Suppress);
        assert_eq!(rig.down_by(left, Middle, 3000), Pass);
        assert_eq!(rig.up_by(left, Middle, 3050), Pass);
        // The trigger works on it alone
        rig.down_by(left, Left, 4000);
        rig.down_by(left, Right, 4050);
        assert!(rig.is_scrolling());
        rig.up_by(left, Left, 5000);
        rig.up_by(left, Right, 5050);
        assert!(!rig.is_scrolling());
        assert_eq!(rig.sent(), []);
    }
}

#[test]
fn the_scroll_mode_ends_by_its_own_button_also_after_another_device_was_removed() {
    for (trigger, buttons) in
        [(Trigger::Middle, &[Middle][..]), (Trigger::RightDrag, &[Right]), (Trigger::Lr, &[Left, Right])]
    {
        let mut rig = Rig::filtering_with(trigger, |c| c.dragged_lock = false);
        rig.connect(OTHER);
        for (i, &button) in (0..).zip(buttons) {
            assert_eq!(rig.down_by(BALL, button, 1000 + 50 * i), Suppress);
        }
        rig.move_by(BALL, 30, 30, 1100);
        assert_eq!(rig.down_by(OTHER, X1, 1200), Pass);
        rig.disconnect(OTHER);
        assert!(rig.is_scrolling());
        for (i, &button) in (0..).zip(buttons) {
            assert_eq!(rig.up_by(BALL, button, 3000 + 50 * i), Suppress);
        }
        assert!(!rig.is_scrolling());
        assert_eq!(rig.move_by(BALL, 10, 10, 3200), Pass);
        assert_eq!(rig.sent(), []);
    }
}

#[test]
fn the_button_pressed_now_is_not_released_for_a_press_that_ended_while_not_told_apart() {
    for reopened in [false, true] {
        let mut rig = Rig::filtering(Trigger::Middle);
        rig.engine.show_devices(true, &mut rig.host);
        rig.set_common(true, &[(X1, Right)]);
        rig.down_by(BALL, X1, 1000);
        // The last device turned off is turned on
        rig.exclude(&[]);
        if reopened {
            rig.engine.show_devices(false, &mut rig.host);
        }
        rig.up_by(BALL, X1, 1500);
        rig.host.input.queue.clear();
        rig.down_by(MOUSE, X1, 2000);
        assert_eq!(rig.sent(), [(Right, true), (Right, false), (Right, true)]);
        rig.engine.show_devices(true, &mut rig.host);
        rig.disconnect(BALL);
        assert_eq!(rig.sent(), []);
        rig.up_by(MOUSE, X1, 3000);
        assert_eq!(rig.sent(), [(Right, false)]);
    }
}

// The mappings of the devices

/// The devices of the settings file: only this one
fn only(device: usize, scroll: bool, mapping: &[(&str, &str)]) -> Value {
    let mut entry = json!({ "id": id(device), "scroll": scroll });
    for (key, value) in mapping {
        entry[*key] = json!(value);
    }
    json!([entry])
}

/// Right and Middle exchanged on the ball, X1 a right click on the others
fn ball_own() -> Value {
    only(BALL, true, &[("remap", "own"), ("right", "Middle"), ("middle", "Right")])
}

fn remapping(trigger: Trigger, devices: &Value) -> Rig {
    let mut rig = Rig::new(trigger);
    rig.set_common(true, &[(X1, Right)]);
    rig.set_devices(devices);
    rig.host.take_calls();
    rig
}

#[test]
fn raw_input_is_received_always_while_a_device_has_no_common_mapping_only_when_a_mapping_works() {
    let mut rig = Rig::new(Trigger::Lr);
    rig.set_common(true, &[(X1, Right)]);
    assert_eq!(rig.registration(), Off);
    rig.set_devices(&ball_own());
    assert_eq!(rig.registration(), Always);
    rig.engine.set_paused(true, &mut rig.host);
    assert_eq!(rig.registration(), Off);
    rig.engine.set_paused(false, &mut rig.host);
    // Off, as when not running as administrator
    rig.set_common(false, &[(X1, Right)]);
    assert_eq!(rig.registration(), Off);
    rig.set_common(true, &[]);
    assert_eq!(rig.registration(), Always);
    // The device that is not remapped, and nothing else is
    rig.set_devices(&only(BALL, true, &[("remap", "none")]));
    assert_eq!(rig.registration(), Off);
    rig.set_common(true, &[(X1, Right)]);
    assert_eq!(rig.registration(), Always);
}

#[test]
fn each_device_has_its_mapping_used_in_turn() {
    let mut rig = remapping(Trigger::None, &ball_own());
    for t in [1000, 3000] {
        assert_eq!(rig.down_by(BALL, Right, t), Suppress);
        assert_eq!(rig.up_by(BALL, Right, t + 50), Suppress);
        assert_eq!(rig.sent(), [(Middle, true), (Middle, false)]);
        // The common mapping: only X1
        assert_eq!(rig.down_by(MOUSE, Right, t + 500), Pass);
        assert_eq!(rig.up_by(MOUSE, Right, t + 550), Pass);
        assert_eq!(rig.down_by(MOUSE, X1, t + 600), Suppress);
        assert_eq!(rig.up_by(MOUSE, X1, t + 650), Suppress);
        assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
        // Not mixed with the common one
        assert_eq!(rig.down_by(BALL, X1, t + 1000), Pass);
        assert_eq!(rig.up_by(BALL, X1, t + 1050), Pass);
    }
    // One not known (0, a precision touchpad): the common mapping
    assert_eq!(rig.down_by(0, X1, 6000), Suppress);
    assert_eq!(rig.up_by(0, X1, 6050), Suppress);
    // Not remapped
    rig.set_devices(&only(BALL, true, &[("remap", "none")]));
    assert_eq!(rig.down_by(BALL, X1, 7000), Pass);
    assert_eq!(rig.up_by(BALL, X1, 7050), Pass);
}

#[test]
fn the_up_releases_what_the_down_sent_whichever_device_it_is_taken_for() {
    let mut rig = remapping(Trigger::None, &ball_own());
    rig.down_by(BALL, Middle, 1000);
    assert_eq!(rig.up_by(MOUSE, Middle, 1200), Suppress);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    // The other device presses the same button meanwhile: the target held is released first
    rig.down_by(BALL, Middle, 2000);
    assert_eq!(rig.down_by(MOUSE, Middle, 2200), Pass);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    assert_eq!(rig.up_by(MOUSE, Middle, 2300), Pass);
}

#[test]
fn a_click_held_back_by_the_double_trigger_is_resent_by_the_mapping_of_its_device() {
    let swapped = only(BALL, true, &[("remap", "own"), ("left", "Right"), ("right", "Left")]);
    let mut rig = remapping(Trigger::Lr, &swapped);
    // By a move, of the other one too
    rig.down_by(BALL, Left, 1000);
    rig.move_by(MOUSE, 1, 0, 1010);
    assert_eq!(rig.sent(), [(Right, true)]);
    rig.up_by(BALL, Left, 1400);
    assert_eq!(rig.sent(), [(Right, false)]);
    // By the timeout
    rig.down_by(BALL, Left, 2000);
    rig.engine.on_poll_timeout(&mut rig.host);
    rig.up_by(BALL, Left, 2400);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    // The whole click
    rig.down_by(BALL, Left, 3000);
    rig.up_by(BALL, Left, 3050);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    rig.down_by(MOUSE, Left, 4000);
    rig.up_by(MOUSE, Left, 4050);
    assert_eq!(rig.sent(), [(Left, true), (Left, false)]);
    // By the mapping applied meanwhile
    rig.down_by(BALL, Left, 5000);
    let applied = DeviceEntries::read(&only(BALL, true, &[("remap", "own"), ("left", "Middle"), ("x1", "Left")]));
    rig.engine.set_mappings(rig.engine.remap, applied, &mut rig.host);
    rig.engine.on_poll_timeout(&mut rig.host);
    assert_eq!(rig.sent(), [(Middle, true)]);
    // Sent: what was sent is released, whatever the mapping is
    rig.engine.set_mappings(rig.engine.remap, DeviceEntries::default(), &mut rig.host);
    assert_eq!(rig.sent(), [(Middle, false)]);
    assert_eq!(rig.up_by(BALL, Left, 5400), Suppress);
    assert_eq!(rig.sent(), []);
}

#[test]
fn the_click_of_a_drag_trigger_is_resent_by_the_mapping_of_its_device() {
    let mut rig = remapping(Trigger::MiddleDrag, &ball_own());
    rig.down_by(BALL, Middle, 1000);
    rig.up_by(BALL, Middle, 1100);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    rig.down_by(MOUSE, Middle, 2000);
    rig.up_by(MOUSE, Middle, 2100);
    assert_eq!(rig.sent(), [(Middle, true), (Middle, false)]);
}

#[test]
fn a_device_turned_off_is_not_remapped_by_its_own_mapping_or_the_common_one() {
    let own = [("remap", "own"), ("middle", "X1"), ("x1", "Middle")];
    for mapping in [&[][..], &own, &[("remap", "none")]] {
        let mut rig = remapping(Trigger::Middle, &only(MOUSE, false, mapping));
        for button in [X1, Middle] {
            assert_eq!(rig.down_by(MOUSE, button, 1000), Pass);
            assert!(!rig.is_scrolling());
            assert_eq!(rig.up_by(MOUSE, button, 1100), Pass);
        }
        assert_eq!(rig.sent(), []);
        // The others are
        assert_eq!(rig.down_by(BALL, X1, 1500), Suppress);
        assert_eq!(rig.up_by(BALL, X1, 1600), Suppress);
        assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    }
    let mut rig = remapping(Trigger::Middle, &only(MOUSE, false, &own));
    rig.down_by(BALL, Middle, 2000);
    assert!(rig.is_scrolling());
    // Dropped, not remapped
    assert_eq!(rig.down_by(MOUSE, Middle, 2100), Suppress);
    assert_eq!(rig.up_by(MOUSE, Middle, 2150), Suppress);
    rig.up_by(BALL, Middle, 2900);
    assert!(!rig.is_scrolling());
    assert_eq!(rig.sent(), []);
}

#[test]
fn what_a_device_holds_is_released_when_it_is_turned_off_and_it_is_remapped_again_when_turned_on() {
    let turn = |rig: &mut Rig, on| rig.change(|settings| settings.set_scroll(&id(BALL), on));
    for (devices, button) in [(json!([]), X1), (ball_own(), Middle)] {
        let mut rig = remapping(Trigger::Lr, &devices);
        assert_eq!(rig.down_by(BALL, button, 1000), Suppress);
        assert_eq!(rig.sent(), [(Right, true)]);
        turn(&mut rig, false);
        assert_eq!(rig.sent(), [(Right, false)]);
        assert_eq!(rig.up_by(BALL, button, 1100), Suppress);
        // Pressed while it is off, released after: as it was pressed
        assert_eq!(rig.down_by(BALL, button, 2000), Pass);
        turn(&mut rig, true);
        assert_eq!(rig.up_by(BALL, button, 2100), Pass);
        assert_eq!(rig.sent(), []);
        assert_eq!(rig.down_by(BALL, button, 3000), Suppress);
        assert_eq!(rig.up_by(BALL, button, 3100), Suppress);
        assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    }
}

#[test]
fn with_raw_input_that_cannot_be_registered_all_the_devices_have_the_common_mapping() {
    let mut rig = Rig::new(Trigger::None);
    rig.host.raw_input_fails = true;
    rig.set_common(true, &[(X1, Right)]);
    rig.set_devices(&ball_own());
    assert_eq!(rig.down(X1, 1000), Suppress);
    assert_eq!(rig.up(X1, 1050), Suppress);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    assert_eq!(rig.down(Middle, 2000), Pass);
    assert_eq!(rig.up(Middle, 2050), Pass);
}

#[test]
fn a_trigger_that_takes_the_left_button_of_a_device_stops_only_its_mapping() {
    let mut rig = remapping(Trigger::None, &only(BALL, true, &[("remap", "own"), ("left", "Middle"), ("middle", "Left")]));
    rig.down_by(BALL, Left, 1000);
    rig.set_trigger(Trigger::Middle);
    // What it holds is released, and its up dropped
    assert_eq!(rig.sent(), [(Middle, true), (Middle, false)]);
    assert_eq!(rig.up_by(BALL, Left, 1100), Suppress);
    let by_trigger = Some(MappingStopped::NoButton(RemapError::ConflictsWithTrigger(Middle)));
    assert_eq!(rig.stopped(BALL), by_trigger);
    assert_eq!(rig.down_by(BALL, Left, 2000), Pass);
    assert_eq!(rig.up_by(BALL, Left, 2100), Pass);
    rig.down_by(MOUSE, X1, 2200);
    rig.up_by(MOUSE, X1, 2300);
    assert_eq!(rig.sent(), [(Right, true), (Right, false)]);
    // Turned off: not stopped, it does not work
    rig.change(|settings| settings.set_scroll(&id(BALL), false));
    assert_eq!(rig.stopped(BALL), None);
    assert_eq!(rig.down_by(BALL, Middle, 3000), Pass);
    assert_eq!(rig.up_by(BALL, Middle, 3100), Pass);
    rig.change(|settings| settings.set_scroll(&id(BALL), true));
    assert_eq!(rig.stopped(BALL), by_trigger);
    assert_eq!(rig.sent(), []);
    rig.set_trigger(Trigger::Lr);
    assert_eq!(rig.stopped(BALL), None);
}
