mod device_filter;

use std::collections::VecDeque;

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};

use crate::config::{Config, CustomTableState, NotchSoundKind, Trigger, TriggerKey};
use crate::device_settings::DeviceEntries;
use crate::devices::{ConnectedDevice, Devices, RawMouse};
use crate::inertia::{Clock, Inertia};
use crate::notch_sound::NotchSoundConfig;
use crate::program_list::{ListKind, ProgramMap, ProgramMatcher};
use crate::program_settings::Overrides;
use crate::properties::ConfigStore;
use crate::remap::{RemapConfig, RemapMaps, RemapTarget};
use crate::scroll::{ScrollAxis, ScrollConfig, ScrollSession, WheelEvent};
use crate::sender::{MouseButton, PRESS_ID_MASK, Point, ResendKind, ResendTags, ResentInfo};

const KEY_COUNT: usize = 256;
/// More presses than a sender held back that long could have queued
const MAX_RELEASES_QUEUED: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerConfig {
    pub first_trigger: Trigger,
    pub poll_timeout_ms: u32,
    pub scroll_locktime_ms: u32,
    pub dragged_lock: bool,
    /// The move (pixels, each axis added up) that the press of a drag trigger must pass to be a
    /// drag: 0, any move
    pub drag_threshold: u32,
    pub send_middle_click: bool,
    /// The modifier keys that, down at the down of a drag trigger, keep it from being one
    /// (ignoreDragWith*: is_ignore_drag_key_down)
    pub ignore_drag_with_shift: bool,
    pub ignore_drag_with_ctrl: bool,
    pub ignore_drag_with_alt: bool,
    pub ignore_drag_with_win: bool,
    pub keyboard_hook: bool,
    pub target_vk_code: TriggerKey,
}

impl TriggerConfig {
    pub fn from_config(config: &Config) -> Self {
        Self {
            first_trigger: config.first_trigger,
            poll_timeout_ms: config.poll_timeout.clamp(50, 500) as u32,
            scroll_locktime_ms: config.scroll_locktime.clamp(150, 500) as u32,
            dragged_lock: config.dragged_lock,
            drag_threshold: config.drag_threshold.clamp(0, 500) as u32,
            send_middle_click: config.send_middle_click,
            ignore_drag_with_shift: config.ignore_drag_with_shift,
            ignore_drag_with_ctrl: config.ignore_drag_with_ctrl,
            ignore_drag_with_alt: config.ignore_drag_with_alt,
            ignore_drag_with_win: config.ignore_drag_with_win,
            keyboard_hook: config.keyboard_hook,
            target_vk_code: config.target_vk_code,
        }
    }

    pub fn keyboard_enabled(&self) -> bool {
        self.keyboard_hook && self.target_vk_code != TriggerKey::None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EngineConfig {
    pub scroll: ScrollConfig,
    pub trigger: TriggerConfig,
    pub exclusions: ProgramMatcher,
    /// The programs of H-Scroll Compatibility
    pub hscroll: ProgramMatcher,
    /// The settings of the scroll by program
    pub programs: ProgramMap<Overrides>,
    pub notch_sound: NotchSoundConfig,
}

impl EngineConfig {
    pub fn from_config(config: &Config, custom_table: &CustomTableState) -> Self {
        Self {
            scroll: ScrollConfig::from_config(config, custom_table),
            trigger: TriggerConfig::from_config(config),
            exclusions: ProgramMatcher::default(),
            hscroll: ProgramMatcher::default(),
            programs: ProgramMap::default(),
            notch_sound: NotchSoundConfig::from_config(config),
        }
    }

    pub fn with_exclusions(mut self, exclusions: ProgramMatcher) -> Self {
        self.exclusions = exclusions;
        self
    }

    pub fn with_hscroll(mut self, hscroll: ProgramMatcher) -> Self {
        self.hscroll = hscroll;
        self
    }

    pub fn with_programs(mut self, programs: ProgramMap<Overrides>) -> Self {
        self.programs = programs;
        self
    }

    pub fn from_store(store: &ConfigStore) -> Self {
        Self::from_config(store.config(), store.custom_table())
            .with_exclusions(store.exclusions().to_matcher())
            .with_hscroll(store.list(ListKind::HScroll).to_matcher())
            .with_programs(store.list(ListKind::Programs).to_settings())
    }

    pub fn trigger_summary(&self) -> String {
        let mouse = self.trigger.first_trigger.as_property_value();
        if self.trigger.keyboard_enabled() {
            format!("{mouse} + {}", self.trigger.target_vk_code.as_property_value())
        } else {
            mouse.to_owned()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookDecision {
    Pass,
    Suppress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookMouseKind {
    Move,
    Down(MouseButton),
    Up(MouseButton),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookMouseEvent {
    pub kind: HookMouseKind,
    pub point: Point,
    pub time: u32,
    pub injected: bool,
    pub extra_info: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookKeyEvent {
    pub vk_code: u32,
    pub action: KeyAction,
    pub time: u32,
}

pub trait TriggerHost {
    /// Registers Raw Input for scroll mode: false if Windows refused (scroll mode does not start).
    fn start_raw_input(&mut self) -> bool;
    fn stop_raw_input(&mut self);
    /// As start_raw_input, always: the devices are told apart (see devices), with their arrivals and
    /// removals
    fn start_device_input(&mut self) -> bool;
    /// The mice connected (their hDevice): None if the list cannot be read
    fn raw_mice(&self) -> Option<Vec<usize>>;
    /// The path of a device (of its interface): None if it cannot be read (e.g. removed)
    fn device_path(&self, device: usize) -> Option<String>;
    /// The hardware ID of a device read from its path on another thread, not waited for: told by
    /// TriggerEngine::on_device_id
    fn look_up_device(&mut self, device: usize, path: String);
    /// The left and the right buttons are exchanged in Windows
    fn are_buttons_swapped(&self) -> bool;
    /// The devices connected, for the dialog that shows them (TriggerEngine::show_devices)
    fn show_devices(&mut self, devices: Vec<ConnectedDevice>);
    fn set_poll_timer(&mut self, timeout_ms: u32);
    fn kill_poll_timer(&mut self);
    /// The timer of the inertial scroll (TriggerEngine::on_glide_tick), until killed
    fn set_glide_timer(&mut self);
    fn kill_glide_timer(&mut self);
    /// The time now, for the inertial scroll
    fn clock(&self) -> Clock;
    fn update_cursor(&mut self, axis: Option<ScrollAxis>);
    fn notify_scroll_activity(&mut self);
    /// The window at the point where scroll mode starts (0: none), found once for that scroll, and
    /// only if a list needs it
    fn window_at(&mut self, point: Point) -> usize;
    /// The settings of the program of a window (`window_at`): None if it is not in the list
    fn program_settings(&self, window: usize, programs: &ProgramMap<Overrides>) -> Option<Overrides>;
    /// When scroll mode starts: the horizontal scroll sent as WM_HSCROLL if the window is of a
    /// program of H-Scroll Compatibility (`listed`: None if the horizontal scroll is not used, the
    /// list is empty or the point is not known), else as WM_MOUSEHWHEEL
    fn begin_hscroll(&mut self, listed: Option<(usize, &ProgramMatcher)>);
    /// `count` of the same delta (more than one: the notches of a move in Real Wheel Mode), each
    /// an input of the wheel
    fn send_wheels(&mut self, event: WheelEvent, count: u32, generation: u64);
    /// The clicks of `count` notches of the vertical wheel sent in Real Wheel Mode, when the notch
    /// sound is enabled (notch_sound::play)
    fn play_notches(&mut self, count: u32, kind: NotchSoundKind, volume: i32);
    fn send_click(&mut self, button: MouseButton, point: Point, extra_info: usize);
    fn send_diff_point_click(
        &mut self,
        button: MouseButton,
        down_point: Point,
        up_point: Point,
        extra_info: usize,
    );
    fn send_down(&mut self, button: MouseButton, point: Point, extra_info: usize);
    fn send_up(&mut self, button: MouseButton, point: Point, extra_info: usize);
    fn set_sender_paused(&mut self, paused: bool);
    fn set_sender_generation(&mut self, generation: u64);
    /// None if it cannot be read
    fn cursor_pos(&self) -> Option<Point>;
    fn is_escape_down(&self) -> bool;
    fn is_modifier_down(&self) -> bool;
    /// Whether the key is down now (GetAsyncKeyState)
    fn is_key_down(&self, vk_code: u32) -> bool;
    fn is_excluded(&self, point: Point, exclusions: &ProgramMatcher) -> bool;
}

/// What reached the application of a button's latest physical press, so that no down reaches it
/// alone (the button left down there) and no up alone (of a down it never had)
#[derive(Clone, Debug, Default)]
struct Press {
    /// The id of the press, told by its resent events (ResendTags)
    id: u32,
    /// The device that made it, 0 if not known: its mapping is that of the press, also when its down
    /// or its click is resent later
    device: usize,
    /// Its physical down was suppressed
    down_suppressed: bool,
    /// The id of the press whose down reached the application (physical, or resent), 0 when none
    /// did or its up reached it too
    down_passed_id: u32,
    /// Its up has passed (or was dropped as a lone up, or may have been missed): a down of it
    /// resent later is dropped
    up_passed: bool,
    /// The ids of the presses whose resent up (ResendKind::Release) is queued for their down
    /// resent alone, in order until each up reaches the hook (evicting the oldest past
    /// MAX_RELEASES_QUEUED), and whether they were sent as another button (remapped). Those of
    /// this button are cleared if a later physical down passes directly to the application, so a
    /// stale resent click cannot break or reorder after that press. Those sent as another button
    /// are kept (as .NET): they do not touch this button, and their click would be lost.
    releases_queued: VecDeque<(u32, bool)>,
    /// The press whose down was resent as the button itself (0: none). Unlike UpOwner::Resent, kept
    /// when the state is initialized: released if its device is removed (is_resent_down).
    resent_id: u32,
    /// The press whose down was sent as another button (remapped: directly, or resent), and that
    /// button, until the up of that button is sent for it (at its physical up, or at a reset)
    remapped: Option<(u32, MouseButton)>,
    /// The press whose down sent as another button reached the application, until its up does (0:
    /// none). Apart from down_passed_id, which a physical down passed meanwhile (the mapping turned
    /// off, or paused by the trigger) sets: that button's up would be dropped, and it stay pressed. One is
    /// enough: the events sent come in their order.
    remapped_passed_id: u32,
    /// Its down was sent as another button, released at a reset (release_all_remapped): its
    /// physical up is dropped (no down of its button reached the application)
    drop_up: bool,
}

#[derive(Default)]
struct ButtonTracker {
    last_press_id: u32,
    presses: [Press; MouseButton::COUNT],
}

impl ButtonTracker {
    fn press(&self, button: MouseButton) -> &Press {
        &self.presses[button.index()]
    }

    fn press_mut(&mut self, button: MouseButton) -> &mut Press {
        &mut self.presses[button.index()]
    }

    /// `source`: the physical button the resent event is for (see ResendTags::encode), whatever
    /// button it is
    fn drop_resent(&mut self, source: MouseButton, is_down: bool, kind: ResendKind, press_id: u32) -> bool {
        let p = self.press_mut(source);
        match (is_down, kind) {
            (true, ResendKind::Down) => {
                (press_id != p.id || p.up_passed) && !p.has_queued_release(press_id)
            }
            (false, ResendKind::Release) => {
                p.remove_queued_release(press_id);
                press_id != p.down_passed_id && press_id != p.remapped_passed_id
            }
            _ => false,
        }
    }

    fn on_before_physical(&mut self, button: MouseButton, is_down: bool, device: usize) {
        if !is_down {
            return;
        }
        self.last_press_id = (self.last_press_id % PRESS_ID_MASK) + 1;
        let id = self.last_press_id;
        let p = self.press_mut(button);
        p.id = id;
        p.device = device;
        p.up_passed = false;
        p.down_suppressed = false;
        p.drop_up = false;
    }

    fn current_press_id(&self, button: MouseButton) -> u32 {
        self.press(button).id
    }

    /// Not of a press held as another button: its up is that button's (release_remapped), even
    /// before its down sent has reached the hook (as .NET, Windows.isLoneUp)
    fn would_drop_lone_up(&self, button: MouseButton) -> bool {
        let p = self.press(button);
        p.remapped.is_none() && p.down_suppressed && p.down_passed_id != p.id
    }

    fn drop_lone_up(&mut self, button: MouseButton) -> bool {
        if self.would_drop_lone_up(button) {
            self.press_mut(button).up_passed = true;
            true
        } else {
            false
        }
    }

    /// The buttons' ups may have been missed (no hook saw them; the physical up reached the
    /// application then). The suppressed downs are forgotten, so the up of a press made meanwhile
    /// (which reached the application too) is not suppressed as theirs. A resent down still
    /// queued for a press whose release was not queued is dropped when it comes (as after a
    /// passed up), or it would reach the application alone and the button stay down; ones whose
    /// release is queued pass with it (the clicks are whole). The press ids are kept (resent
    /// events in flight are still told).
    fn forget_presses(&mut self) {
        for p in &mut self.presses {
            p.down_suppressed = false;
            // Its up may have been missed and it pressed again meanwhile: the up seen now is of
            // that press, whose down reached the application
            p.drop_up = false;
            if !p.has_queued_release(p.id) {
                p.up_passed = true;
            }
        }
    }

    /// `remapped`: the up is sent as another button
    fn mark_release_queued(&mut self, button: MouseButton, press_id: u32, remapped: bool) {
        self.press_mut(button).queue_release(press_id, remapped);
    }

    /// After a physical event, passed or suppressed
    fn on_after_physical(&mut self, button: MouseButton, is_down: bool, passed: bool) {
        let p = self.press_mut(button);
        match (is_down, passed) {
            (true, true) => {
                p.down_passed_id = p.id;
                p.releases_queued.retain(|&(_, remapped)| remapped);
            }
            (true, false) => p.down_suppressed = true,
            (false, true) => {
                p.down_passed_id = 0;
                p.up_passed = true;
                p.down_suppressed = false;
            }
            (false, false) => p.down_suppressed = false,
        }
    }

    /// After a resent event of ours that passed (one dropped by drop_resent did not): `remapped`
    /// if it is another button than its source
    fn on_after_resent(
        &mut self,
        source: MouseButton,
        is_down: bool,
        kind: ResendKind,
        press_id: u32,
        remapped: bool,
    ) {
        let p = self.press_mut(source);
        match (is_down, kind, remapped) {
            (true, ResendKind::Down, false) => p.down_passed_id = press_id,
            (true, ResendKind::Down, true) => p.remapped_passed_id = press_id,
            (false, ResendKind::Release, false) => p.down_passed_id = 0,
            (false, ResendKind::Release, true) if p.remapped_passed_id == press_id => {
                p.remapped_passed_id = 0;
            }
            _ => {}
        }
    }
}

impl Press {
    /// The down of this press was resent as the button itself, and its up has not come
    fn is_resent_down(&self) -> bool {
        self.id != 0 && self.resent_id == self.id && !self.up_passed
    }

    fn queue_release(&mut self, id: u32, remapped: bool) {
        self.remove_queued_release(id);
        self.releases_queued.push_back((id, remapped));
        while self.releases_queued.len() > MAX_RELEASES_QUEUED {
            self.releases_queued.pop_front();
        }
    }

    fn remove_queued_release(&mut self, id: u32) {
        self.releases_queued.retain(|&(queued, _)| queued != id);
    }

    fn has_queued_release(&self, id: u32) -> bool {
        self.releases_queued.iter().any(|&(queued, _)| queued == id)
    }
}

/// Who has the up of a button's down, from the down to its up (or a reset): kept by the triggers,
/// beside what reached the application (ButtonTracker). Set at most for the press of the down:
/// none is left at the next physical down, nor after the physical up (finish_physical_mouse).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum UpOwner {
    /// No trigger: the up is handled as it comes
    #[default]
    None,
    /// A trigger suppressed its down: its up is suppressed too, and is the trigger's (it may end
    /// or release the scroll)
    Trigger,
    /// Its down was resent (the pair wait ended with no pair): its up passes, or its release is
    /// resent if the up is dropped as a lone up
    Resent,
}

#[derive(Default)]
struct UpOwners([UpOwner; MouseButton::COUNT]);

impl UpOwners {
    fn get(&self, button: MouseButton) -> UpOwner {
        self.0[button.index()]
    }

    fn set(&mut self, button: MouseButton, owner: UpOwner) {
        self.0[button.index()] = owner;
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    /// The trigger changed: the ups of the downs resent are still theirs (see MouseRecords::Reset)
    fn reset_of_triggers(&mut self) {
        for owner in &mut self.0 {
            if *owner == UpOwner::Trigger {
                *owner = UpOwner::None;
            }
        }
    }

    /// The owner of the up, none after this (the up has come)
    fn take(&mut self, button: MouseButton) -> UpOwner {
        std::mem::take(&mut self.0[button.index()])
    }
}

/// What is known of a key's press, for its repeats and its up
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum KeyState {
    /// Not pressed, as far as is known: its next down is a new press
    #[default]
    Idle,
    /// Its down was suppressed: its repeats and its up are too
    Suppressed,
    /// Its down passed: its repeats and its up pass too
    Passed,
    /// Its down was suppressed, then the triggers were reset (init_state): its up alone is still
    /// suppressed, a new down is a new press
    LoneUp,
}

struct KeyStates([KeyState; KEY_COUNT]);

impl Default for KeyStates {
    fn default() -> Self {
        Self([KeyState::Idle; KEY_COUNT])
    }
}

impl KeyStates {
    fn get(&self, vk: usize) -> KeyState {
        self.0[vk]
    }

    fn set(&mut self, vk: usize, state: KeyState) {
        self.0[vk] = state;
    }

    fn suppressed_to_lone_up(&mut self) {
        for state in &mut self.0 {
            if *state == KeyState::Suppressed {
                *state = KeyState::LoneUp;
            }
        }
    }

    /// The keyboard hook is removed, or keys were not seen (the session locked): the ups will not
    /// be seen, or were missed
    fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Copy, Debug)]
struct PairWait {
    button: MouseButton,
    /// The device that started it (0: not known)
    device: usize,
    /// Moves were held back in it (see device_filter)
    move_held: bool,
    point: Point,
    press_id: u32,
    // The time of the waiting down (of the hook): a button later than pollTimeout after it is not
    // its pair, whether WM_TIMER has come yet or not (see expire_pair_wait_if_due)
    time: u32,
    /// pollTimeout when the wait started, as its timer: a change applies from the next wait
    timeout_ms: u32,
    /// The scroll of the keyboard trigger was on when the wait started: the pair was pressed to end
    /// it (see on_physical_down)
    keyboard_scroll: bool,
}

/// The trigger that started a scroll, and what is kept of it until its up
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollKind {
    /// A single trigger (Middle, X1, X2): its up releases the scroll within the locktime
    Single(MouseButton),
    /// A drag trigger: its up releases the scroll if it moved (draggedLock), or ends it (with the
    /// click resent if it did not)
    Drag {
        button: MouseButton,
        start: Point,
        /// A move away from the start seen by the hook while pressed (past dragThreshold), or a
        /// scroll
        moved: bool,
        /// The moves seen by the hook added up by axis (the distances of each from the start: the
        /// cursor stays there), until one of them is more than dragThreshold
        moves: (u32, u32),
    },
    /// The pair of a double trigger: the second up releases the scroll within the
    /// locktime
    Double { first_up_seen: bool },
    /// The keyboard trigger: its up releases the scroll within the locktime
    Keyboard,
}

impl ScrollKind {
    /// The button of a single or drag trigger
    fn button(self) -> Option<MouseButton> {
        match self {
            Self::Single(button) | Self::Drag { button, .. } => Some(button),
            Self::Double { .. } | Self::Keyboard => None,
        }
    }
}

struct ActiveScroll {
    kind: ScrollKind,
    /// The trigger was released within the locktime (or after a drag, draggedLock): the scroll
    /// goes on until a next down
    released: bool,
    /// The time of the trigger's down: an earlier move (Raw Input) is not of the scroll
    started_at: u32,
    /// The devices that started it, which hold it (0: not known): the double trigger may be pressed
    /// on two. None by the keyboard.
    devices: Option<[usize; 2]>,
    /// The distances from the start, by axis, of the moves held back (see device_filter)
    held_moves: Option<(u32, u32)>,
    session: ScrollSession,
    /// The scroll settings when it started: a change applies from the next scroll, but for those
    /// read each time (ScrollConfig::update_in_scroll), as .NET (Windows.initScroll)
    config: ScrollConfig,
    /// Made when the scroll starts (start_scroll), if it has it
    inertia: Option<Inertia>,
}

impl ActiveScroll {
    fn new_immediate(kind: ScrollKind, started_at: u32, config: &ScrollConfig) -> Self {
        let mut session = ScrollSession::new(config);
        session.on_immediate_scroll_start(config);
        Self {
            kind,
            released: false,
            started_at,
            devices: None,
            held_moves: None,
            session,
            config: config.clone(),
            inertia: None,
        }
    }

    fn new_drag(button: MouseButton, start: Point, started_at: u32, config: &ScrollConfig) -> Self {
        Self {
            kind: ScrollKind::Drag {
                button,
                start,
                moved: false,
                moves: (0, 0),
            },
            released: false,
            started_at,
            devices: None,
            held_moves: None,
            session: ScrollSession::new(config),
            config: config.clone(),
            inertia: None,
        }
    }

    fn started_by(mut self, devices: [usize; 2]) -> Self {
        self.devices = Some(devices);
        self
    }

    fn is_keyboard(&self) -> bool {
        self.kind == ScrollKind::Keyboard
    }

    /// The distances of a move from the start of the drag trigger, by axis (0 for another trigger)
    fn drag_distance(&self, point: Point) -> (u32, u32) {
        match self.kind {
            ScrollKind::Drag { start, .. } => (start.x.abs_diff(point.x), start.y.abs_diff(point.y)),
            _ => (0, 0),
        }
    }

    /// The trigger's up at `time` is within the locktime of its down: a short press. Signed, as the
    /// pair wait (expire_pair_wait_if_due): a time a little before the start is not a long press.
    fn is_within_locktime(&self, time: u32, locktime_ms: u32) -> bool {
        time.wrapping_sub(self.started_at) as i32 <= locktime_ms as i32
    }
}

/// The scroll a reset ends, if one is going on
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EndScroll {
    /// Started by a mouse trigger
    Mouse,
    /// Started by the keyboard trigger
    Keyboard,
    Any,
}

/// What a reset does with the records of the mouse buttons
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MouseRecords {
    Keep,
    /// The pair wait is ended, and the buttons taken by the triggers (UpOwner::Trigger) are
    /// theirs no more. The presses are still known (ButtonTracker): the up of a suppressed down is
    /// still suppressed. The downs resent are kept (UpOwner::Resent): one still queued at its up
    /// has its release resent, or the click would be lost (as .NET, 9697eda).
    Reset,
    /// As Reset, but the downs resent are forgotten too (one still queued at its up is dropped),
    /// and the buttons held as others are released, as Apply releases them: their physical ups,
    /// still to come, are dropped (release_all_remapped). The wheel events still queued are dropped
    /// too (reset).
    Release,
    /// As Release, but the presses are forgotten (ButtonTracker::forget_presses): their ups may
    /// have been missed.
    Forget,
}

/// What a reset does with the records of the keys (KeyStates)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyRecords {
    Keep,
    /// The up of a suppressed key is still suppressed, alone (KeyState::LoneUp)
    LoneUp,
    /// All forgotten: the ups may have been missed, or will not be seen
    Clear,
}

/// What an event ends and forgets, all in one place:
///
/// | Reset               | scroll   | mouse   | keys   |
/// |---------------------|----------|---------|--------|
/// | INIT_STATE          | Any      | Release | LoneUp |
/// | TRIGGER_CHANGED     | Mouse    | Reset   | Keep   |
/// | TRIGGER_KEY_CHANGED | Keyboard | Keep    | Keep   |
/// | INPUT_LOST          | Any      | Forget  | Clear  |
/// | PAUSE               | Any      | Forget  | Clear  |
/// | MOUSE_HOOK_LOST     | Mouse    | Forget  | Keep   |
/// | KEYBOARD_HOOK_GONE  | Keyboard | Keep    | Clear  |
/// | LOAD                | Any      | Keep    | Keep   |
#[derive(Clone, Copy, Debug)]
struct Reset {
    scroll: EndScroll,
    mouse: MouseRecords,
    keys: KeyRecords,
}

impl Reset {
    /// init_state: all is ended, and the buttons held as others are released. The up of the
    /// button pressed may have been missed (e.g. released over a window of a higher integrity
    /// level), and the button sent for it would stay pressed.
    const INIT_STATE: Self = Self {
        scroll: EndScroll::Any,
        mouse: MouseRecords::Release,
        keys: KeyRecords::LoneUp,
    };
    /// set_config with another mouse trigger: what the old one started is ended (its up would not
    /// be taken as the trigger's), and nothing seen was missed (a button held as another is
    /// released at its physical up, unless the trigger pauses the mapping). The keyboard trigger
    /// goes on, as .NET (EventHandler.changeTrigger).
    const TRIGGER_CHANGED: Self = Self {
        scroll: EndScroll::Mouse,
        mouse: MouseRecords::Reset,
        keys: KeyRecords::Keep,
    };
    /// set_config with another trigger key: the scroll of the old one is ended (as above). The old
    /// key still held is suppressed until its up, its repeats too, as any key suppressed. The mouse
    /// triggers go on, as .NET (KEventHandler.changeTrigger).
    const TRIGGER_KEY_CHANGED: Self = Self {
        scroll: EndScroll::Keyboard,
        mouse: MouseRecords::Keep,
        keys: KeyRecords::Keep,
    };
    /// on_input_lost: a lock, an unlock, a suspend or a resume (none of the input was seen)
    const INPUT_LOST: Self = Self {
        scroll: EndScroll::Any,
        mouse: MouseRecords::Forget,
        keys: KeyRecords::Clear,
    };
    /// set_paused(true): the hooks are removed while paused, none of the ups will be seen (as
    /// INPUT_LOST; the buttons held as others are released, see MouseRecords::Forget)
    const PAUSE: Self = Self {
        scroll: EndScroll::Any,
        mouse: MouseRecords::Forget,
        keys: KeyRecords::Clear,
    };
    /// on_mouse_hook_lost: Windows had removed the mouse hook (its events were missed)
    const MOUSE_HOOK_LOST: Self = Self {
        scroll: EndScroll::Mouse,
        mouse: MouseRecords::Forget,
        keys: KeyRecords::Keep,
    };
    /// on_keyboard_hook_lost and on_keyboard_hook_removed: no keyboard hook saw the keys, or will
    /// see them
    const KEYBOARD_HOOK_GONE: Self = Self {
        scroll: EndScroll::Keyboard,
        mouse: MouseRecords::Keep,
        keys: KeyRecords::Clear,
    };
    /// end_scroll_after_load: the scroll settings apply from the next scroll; the trigger's up is
    /// still suppressed, and the pair wait goes on (unless over a program excluded now)
    const LOAD: Self = Self {
        scroll: EndScroll::Any,
        mouse: MouseRecords::Keep,
        keys: KeyRecords::Keep,
    };
}

pub struct TriggerEngine {
    config: EngineConfig,
    tags: ResendTags,
    paused: bool,
    generation: u64,
    tracker: ButtonTracker,
    up_owners: UpOwners,
    keys: KeyStates,
    pair_wait: Option<PairWait>,
    scroll: Option<ActiveScroll>,
    /// The timer of the inertial scroll runs (sync_glide_timer)
    glide_timer: bool,
    active_cursor_axis: Option<ScrollAxis>,
    /// The remap settings and those of the devices (see set_mappings), and the mappings made from
    /// them (update_maps)
    remap: RemapConfig,
    device_settings: DeviceEntries,
    maps: RemapMaps,
    devices: Devices,
    device_presses: device_filter::DevicePresses,
}

impl TriggerEngine {
    pub fn new(config: EngineConfig, tags: ResendTags) -> Self {
        Self {
            config,
            tags,
            paused: false,
            generation: 0,
            tracker: ButtonTracker::default(),
            up_owners: UpOwners::default(),
            keys: KeyStates::default(),
            pair_wait: None,
            scroll: None,
            glide_timer: false,
            active_cursor_axis: None,
            remap: RemapConfig::default(),
            device_settings: DeviceEntries::default(),
            maps: RemapMaps::default(),
            devices: Devices::default(),
            device_presses: device_filter::DevicePresses::default(),
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_scrolling(&self) -> bool {
        self.scroll.is_some()
    }

    /// Whether the keyboard hook is to be installed: the keyboard trigger is on, and not paused
    /// (no keyboard hook while paused: nothing of the keyboard is seen nor kept then)
    pub fn keyboard_hook_enabled(&self) -> bool {
        self.config.trigger.keyboard_enabled() && !self.paused
    }

    pub fn handle_mouse(
        &mut self,
        event: HookMouseEvent,
        host: &mut impl TriggerHost,
    ) -> HookDecision {
        let pass = match event.kind {
            HookMouseKind::Move => self.handle_mouse_move(event, host),
            HookMouseKind::Down(btn) => self.handle_mouse_button(btn, true, event, host),
            HookMouseKind::Up(btn) => self.handle_mouse_button(btn, false, event, host),
        };
        if pass {
            HookDecision::Pass
        } else {
            HookDecision::Suppress
        }
    }

    fn handle_mouse_move(&mut self, event: HookMouseEvent, host: &mut impl TriggerHost) -> bool {
        if self.paused {
            return true;
        }
        if self.holds_move(event) {
            self.hold_move(event.point);
            return false;
        }
        // In a scroll first, also with a button waiting for its pair (the keyboard trigger's scroll):
        // the cursor does not move, so the move does not end the wait, as .NET (EventHandler.move).
        if let Some(scroll) = &self.scroll {
            if !event.injected {
                let distance = scroll.drag_distance(event.point);
                self.add_drag_move(distance, host);
            }
            return false;
        }
        // Not expire_pair_wait_if_due: a move later than the timeout (WM_TIMER not handled yet) would
        // pass before the down resent for the timeout (the sender sends it later), and a drag would
        // start from the point moved to. It ends the wait as a move in it does (the down resent,
        // the move suppressed), even later than the timeout.
        if let Some(wait) = self.pair_wait {
            if !event.injected && event.point != wait.point {
                self.end_pair_wait(host);
                self.resend_waiting_down(wait, host);
                return false;
            }
            return true;
        }
        true
    }

    /// A drag once the moves added up by axis pass dragThreshold (e.g. the slight drift of a pointing
    /// stick is not): until then nothing is scrolled (on_raw_motion), and the up resends the click
    fn add_drag_move(&mut self, (x, y): (u32, u32), host: &mut impl TriggerHost) {
        if let Some(scroll) = &mut self.scroll
            && !scroll.released
            && let ScrollKind::Drag { moved, moves, .. } = &mut scroll.kind
            && !*moved
            && (x, y) != (0, 0)
        {
            moves.0 = moves.0.saturating_add(x);
            moves.1 = moves.1.saturating_add(y);
            let threshold = self.config.trigger.drag_threshold;
            if moves.0 > threshold || moves.1 > threshold {
                *moved = true;
                scroll.session.on_drag_cursor_move(&scroll.config);
                self.sync_cursor(host);
            }
        }
    }

    fn handle_mouse_button(
        &mut self,
        btn: MouseButton,
        is_down: bool,
        event: HookMouseEvent,
        host: &mut impl TriggerHost,
    ) -> bool {
        if event.injected {
            if self.devices.is_matching() {
                self.devices.drop_sent(btn, is_down, event.time);
            }
            return match self.tags.decode(event.extra_info) {
                Some(ResentInfo::Click) => true,
                // Of the press of its source button (remapped, it is another button's event)
                Some(ResentInfo::Button { kind, source, press_id }) => {
                    if self.tracker.drop_resent(source, is_down, kind, press_id) {
                        false
                    } else {
                        self.tracker.on_after_resent(source, is_down, kind, press_id, btn != source);
                        true
                    }
                }
                None => true,
            };
        }

        // Whose button it is, first: the moves before it are handled
        let device = self.device_of_button(btn, is_down, event.time, host);
        // Before this event, as the timer would have been: it comes after the wait has timed out
        self.expire_pair_wait_if_due(event.time, host);
        let action = self.action_of_button(btn, is_down, device, host);
        // Not recorded as a press: the button may be pressed on a device used for scrolling
        if action == device_filter::Action::Drop {
            return false;
        }

        // A down again while the earlier press is still held as another button (its up was
        // missed): that button is released first
        if is_down {
            self.release_remapped(btn, event.point, host);
            // A button pressed stops the inertial scroll, and acts as always
            if let Some(inertia) = self.scroll.as_mut().and_then(|scroll| scroll.inertia.as_mut()) {
                inertia.stop(event.time);
                self.sync_glide_timer(host);
            }
        }
        self.tracker.on_before_physical(btn, is_down, device);
        if action == device_filter::Action::Pass {
            if is_down {
                self.up_owners.take(btn);
            }
            return self.finish_physical_mouse(btn, is_down, event.point, true, host);
        }

        if !is_down && host.is_escape_down() {
            self.init_state(host);
            return self.finish_physical_mouse(btn, false, event.point, true, host);
        }

        // The mouse hook is removed while paused (HookApp::set_paused): none comes here then, but
        // if one did, it would pass
        if self.paused {
            return self.finish_physical_mouse(btn, is_down, event.point, true, host);
        }

        let passed = if is_down {
            self.on_physical_down(btn, event.point, event.time, host)
        } else {
            self.on_physical_up(btn, event.point, event.time, host)
        };
        self.finish_physical_mouse(btn, is_down, event.point, passed, host)
    }

    fn finish_physical_mouse(
        &mut self,
        btn: MouseButton,
        is_down: bool,
        point: Point,
        mut passed: bool,
        host: &mut impl TriggerHost,
    ) -> bool {
        if is_down {
            if passed {
                passed = self.remap_down(btn, point, host);
            }
        } else {
            let owner = self.up_owners.take(btn);
            if self.release_remapped(btn, point, host) {
                // Its down was sent as another button: the up is that button's, whatever the
                // triggers did with it
                passed = false;
            } else if std::mem::take(&mut self.tracker.press_mut(btn).drop_up) {
                passed = false;
                self.tracker.press_mut(btn).up_passed = true;
            } else if passed && self.tracker.drop_lone_up(btn) {
                passed = false;
                if owner == UpOwner::Resent {
                    let press_id = self.tracker.current_press_id(btn);
                    self.tracker.mark_release_queued(btn, press_id, false);
                    host.send_up(btn, point, self.tags.encode(ResendKind::Release, btn, press_id));
                }
            }
        }
        self.tracker.on_after_physical(btn, is_down, passed);
        passed
    }

    /// What the mapping makes of a button now: nothing while paused, nor while the mapping is
    /// not active (off, or paused by the trigger). That of the device of its press, as it is now.
    fn remap_target(&self, btn: MouseButton) -> RemapTarget {
        if self.paused {
            RemapTarget::NoChange
        } else {
            self.maps.target(self.devices.id_of(self.tracker.press(btn).device), btn)
        }
    }

    /// A physical down that passes the triggers, as the mapping makes it: true to pass it as it
    /// is. Sent as another button, it is suppressed (its up is then sent as that button, see
    /// release_remapped); disabled, it is suppressed (and its up dropped as a lone up).
    fn remap_down(&mut self, btn: MouseButton, point: Point, host: &mut impl TriggerHost) -> bool {
        match self.remap_target(btn) {
            RemapTarget::NoChange => true,
            RemapTarget::Disabled => false,
            RemapTarget::Button(output) => {
                let press_id = self.tracker.current_press_id(btn);
                self.tracker.press_mut(btn).remapped = Some((press_id, output));
                host.send_down(output, point, self.tags.encode(ResendKind::Down, btn, press_id));
                false
            }
        }
    }

    /// The press of the button held as another button (remapped), if any, is released: the up of
    /// that button is sent for it, its release queued (its down, if still to come, passes before
    /// it). false if there is none.
    fn release_remapped(&mut self, btn: MouseButton, point: Point, host: &mut impl TriggerHost) -> bool {
        let Some((press_id, output)) = self.tracker.press_mut(btn).remapped.take() else {
            return false;
        };
        self.tracker.mark_release_queued(btn, press_id, true);
        host.send_up(output, point, self.tags.encode(ResendKind::Release, btn, press_id));
        true
    }

    /// The presses held as other buttons are released, not continued: the mapping changed, the
    /// state initialized (init_state), their ups may have been missed, or the exit. `drop_up` (the
    /// mapping changed, or the state initialized): their physical ups, when they come, are
    /// dropped, as no down of their buttons reached the application (as .NET,
    /// Windows.resetRemapState). Not when the presses are forgotten (Windows.forgetPresses): the
    /// up of a press made meanwhile, whose down reached the application, passes.
    fn release_all_remapped(&mut self, drop_up: bool, host: &mut impl TriggerHost) {
        // The buttons are released in any case
        let point = host.cursor_pos().unwrap_or_default();
        for btn in MouseButton::ALL {
            if self.release_remapped(btn, point, host) {
                self.tracker.press_mut(btn).drop_up = drop_up;
            }
        }
    }

    /// The mappings applied (Apply in the dialog, or at startup), with the settings of the devices:
    /// the presses held as other buttons are released, whatever changed (as .NET,
    /// Remap.applyInternal). `remap` off unless W10Wheel runs as administrator (the caller's
    /// choice).
    pub fn set_mappings(&mut self, remap: RemapConfig, devices: DeviceEntries, host: &mut impl TriggerHost) {
        self.release_all_remapped(true, host);
        self.remap = remap;
        self.device_settings = devices;
        self.update_maps(host);
    }

    /// The mappings made again, after a change of the settings they are made from. Those that a
    /// trigger pauses, or a change back: reset as for Apply (as .NET, Remap.recompute).
    fn update_maps(&mut self, host: &mut impl TriggerHost) {
        let maps = RemapMaps::of(self.remap, &self.device_settings, self.config.trigger.first_trigger);
        let changed = !maps.same_active(&self.maps);
        self.maps = maps;
        if changed {
            self.release_all_remapped(true, host);
        }
        self.devices.set_settings(&self.device_settings, self.maps.needs_devices());
        self.update_devices(host);
    }

    fn on_physical_down(
        &mut self,
        btn: MouseButton,
        point: Point,
        time: u32,
        host: &mut impl TriggerHost,
    ) -> bool {
        if let Some(wait) = self.pair_wait {
            if btn == wait.button {
                self.end_pair_wait(host);
            } else if self.is_pair_button(btn) {
                self.end_pair_wait(host);
                self.up_owners.set(wait.button, UpOwner::Trigger);
                self.up_owners.set(btn, UpOwner::Trigger);
                // The pair ends the keyboard trigger's scroll instead of starting one. Nor does it
                // start one if that scroll was on when the wait started and has ended since (the
                // key released in between): pressed to end it, as .NET (EventWaiter.fromDown).
                if wait.keyboard_scroll || self.scroll.is_some() {
                    if self.scroll.is_some() {
                        self.exit_scroll(host);
                    }
                } else if !self.start_scroll(
                    ActiveScroll::new_immediate(ScrollKind::Double { first_up_seen: false }, time, &self.config.scroll)
                        .started_by([wait.device, self.tracker.press(btn).device]),
                    Some(point),
                    host,
                ) {
                    // Scroll mode could not start (Raw Input refused): both downs are resent in
                    // order, as presses of their own, so that no click is lost and no move is
                    // suppressed without a scroll. Their ups are handled as those of resent downs.
                    let press_id = self.tracker.current_press_id(btn);
                    for (button, at, id) in
                        [(wait.button, wait.point, wait.press_id), (btn, point, press_id)]
                    {
                        self.resend_down(button, at, id, host);
                    }
                }
                return false;
            } else {
                self.end_pair_wait(host);
                self.resend_waiting_down(wait, host);
            }
        }

        // A new press: what the triggers kept of the earlier one goes (its up was missed, if any
        // is left)
        let up_of_trigger = self.up_owners.take(btn) == UpOwner::Trigger;
        // A down again whose earlier press held scroll mode (its up was missed): the press of the
        // single or drag trigger, or one of the pair of the double trigger whose down
        // is still suppressed. Not a button of the pair pressed again after its up was seen (the
        // other button still holds the scroll): that press passes below.
        let held = self.is_single_scroll_owner(btn)
            || (self.is_pair_button(btn) && up_of_trigger);
        if held
            && self.is_pressed_mouse_scroll()
            && let Some(scroll) = &mut self.scroll
        {
            scroll.released = true;
        }

        if self.is_released_scroll() {
            self.exit_scroll(host);
            self.up_owners.set(btn, UpOwner::Trigger);
            return false;
        }

        let trigger = self.config.trigger.first_trigger;
        if trigger.is_none() {
            return true;
        }

        if trigger.is_double() {
            if self.starts_pair_wait(btn) {
                if self.is_mouse_scroll() {
                    // The pressed scroll mode of the pair (a released one has ended above): a
                    // button of it pressed again after its up passes, and so does its up, as in
                    // .NET (passPressedScrollMode). The scroll goes on with the other button held.
                    return true;
                }
                if !self.is_keyboard_scroll() && host.is_excluded(point, &self.config.exclusions) {
                    return true;
                }
                let press_id = self.tracker.current_press_id(btn);
                let timeout_ms = self.config.trigger.poll_timeout_ms;
                self.pair_wait = Some(PairWait {
                    button: btn,
                    device: self.tracker.press(btn).device,
                    move_held: false,
                    point,
                    press_id,
                    time,
                    timeout_ms,
                    keyboard_scroll: self.is_keyboard_scroll(),
                });
                host.set_poll_timer(timeout_ms);
                return false;
            }
            return true;
        }

        if let Some(trigger_btn) = MouseButton::single_from_trigger(trigger) {
            if btn != trigger_btn {
                return true;
            }
            if self.is_keyboard_scroll() {
                self.exit_scroll(host);
                self.up_owners.set(btn, UpOwner::Trigger);
                return false;
            }
            if host.is_excluded(point, &self.config.exclusions) {
                return true;
            }
            // Any single trigger (Middle, X1, X2): the click is the middle button's, as .NET
            // (EventHandler.checkKeySendMiddle)
            if self.config.trigger.send_middle_click && host.is_modifier_down() {
                host.send_click(MouseButton::Middle, point, self.tags.click_tag());
                self.up_owners.set(btn, UpOwner::Trigger);
                return false;
            }
            let scroll = ActiveScroll::new_immediate(
                ScrollKind::Single(btn),
                time,
                &self.config.scroll,
            )
            .started_by([self.tracker.press(btn).device; 2]);
            if !self.start_scroll(scroll, Some(point), host) {
                // Scroll mode could not start: the button works as if it were not the trigger
                return true;
            }
            self.up_owners.set(btn, UpOwner::Trigger);
            return false;
        }

        if let Some(trigger_btn) = MouseButton::drag_from_trigger(trigger) {
            if btn != trigger_btn {
                return true;
            }
            if self.is_keyboard_scroll() {
                self.exit_scroll(host);
                self.up_owners.set(btn, UpOwner::Trigger);
                return false;
            }
            // Before the excluded window, which it passes as: no window looked up with a
            // modifier key
            if self.is_ignore_drag_key_down(host) {
                return true;
            }
            if host.is_excluded(point, &self.config.exclusions) {
                return true;
            }
            let scroll = ActiveScroll::new_drag(btn, point, time, &self.config.scroll)
                .started_by([self.tracker.press(btn).device; 2]);
            if !self.start_scroll(scroll, Some(point), host) {
                return true;
            }
            self.up_owners.set(btn, UpOwner::Trigger);
            return false;
        }

        true
    }

    /// One of the modifier keys chosen (ignoreDragWith*) is down at the down of a drag trigger: as
    /// over an excluded window, its down passes, and its up as the up of a down that started no
    /// scroll, so that the press works as it does without W10Wheel (e.g. Alt + right drag of a
    /// window tool). Only the keys down at the down: one pressed or released after it does not
    /// change the press. As .NET (EventHandler.passModifierKeys).
    fn is_ignore_drag_key_down(&self, host: &impl TriggerHost) -> bool {
        let t = &self.config.trigger;
        let down = |vk: u16| host.is_key_down(vk.into());
        (t.ignore_drag_with_shift && down(VK_SHIFT))
            || (t.ignore_drag_with_ctrl && down(VK_CONTROL))
            || (t.ignore_drag_with_alt && down(VK_MENU))
            || (t.ignore_drag_with_win && (down(VK_LWIN) || down(VK_RWIN)))
    }

    fn on_physical_up(
        &mut self,
        btn: MouseButton,
        point: Point,
        time: u32,
        host: &mut impl TriggerHost,
    ) -> bool {
        if let Some(wait) = self.pair_wait {
            if btn == wait.button {
                self.end_pair_wait(host);
                if let Some(output) = self.remap_target(btn).output_of(btn) {
                    if point == wait.point {
                        host.send_click(output, point, self.tags.click_tag());
                    } else {
                        host.send_diff_point_click(
                            output,
                            wait.point,
                            point,
                            self.tags.encode(ResendKind::Plain, btn, 0),
                        );
                    }
                }
                return false;
            }
            // The up of a down resent alone (its wait timed out), or a lone up (of a down that
            // reached no application), while the other button waits: on to finish_physical_mouse
            // (released, or dropped), and the wait goes on, as .NET does (doubleUp: checkResentDown
            // before offerEventWaiter)
            if self.up_owners.get(btn) == UpOwner::Resent || self.tracker.would_drop_lone_up(btn) {
                return true;
            }
            // The up of another button whose down reached the application (another button than
            // the pair's, the other of the pair passed over an excluded window, the other button
            // of the Left or Right trigger): the wait ends, its down resent at once, and the up
            // passes as it is, a little before that down (another button: no harm). Not resent
            // after it: the button pressed again before the sender sent it would have its down
            // (passed at once) before that up (down, down, up). As .NET (24dfb4e, 11a7b45).
            self.end_pair_wait(host);
            self.resend_waiting_down(wait, host);
            return true;
        }

        if self.up_owners.get(btn) == UpOwner::Trigger {
            self.handle_suppressed_up_in_scroll(btn, point, time, host);
            return false;
        }

        true
    }

    fn handle_suppressed_up_in_scroll(
        &mut self,
        btn: MouseButton,
        point: Point,
        time: u32,
        host: &mut impl TriggerHost,
    ) {
        let of_pair = self.is_pair_button(btn);
        let Some(scroll) = &mut self.scroll else {
            return;
        };
        if scroll.released {
            return;
        }
        let within_locktime = scroll.is_within_locktime(time, self.config.trigger.scroll_locktime_ms);
        match &mut scroll.kind {
            ScrollKind::Double { first_up_seen } if of_pair => {
                if !*first_up_seen {
                    *first_up_seen = true;
                } else if within_locktime {
                    scroll.released = true;
                } else {
                    self.exit_scroll(host);
                }
            }
            ScrollKind::Drag { button, moved, .. } if *button == btn => {
                let moved = *moved;
                if moved && self.config.trigger.dragged_lock {
                    scroll.released = true;
                } else {
                    self.exit_scroll(host);
                    if !moved && let Some(output) = self.remap_target(btn).output_of(btn) {
                        host.send_click(output, point, self.tags.click_tag());
                    }
                }
            }
            ScrollKind::Single(button) if *button == btn => {
                if within_locktime {
                    scroll.released = true;
                } else {
                    self.exit_scroll(host);
                }
            }
            _ => {}
        }
    }

    pub fn handle_key(&mut self, event: HookKeyEvent, host: &mut impl TriggerHost) -> HookDecision {
        let pass = self.handle_key_inner(event, host);
        if pass {
            HookDecision::Pass
        } else {
            HookDecision::Suppress
        }
    }

    fn handle_key_inner(&mut self, event: HookKeyEvent, host: &mut impl TriggerHost) -> bool {
        let Ok(vk) = usize::try_from(event.vk_code) else {
            return true;
        };
        if vk >= KEY_COUNT {
            return true;
        }

        // The keyboard hook is removed while paused (keyboard_hook_enabled)
        if self.paused {
            return true;
        }

        let is_trigger_key = self.config.trigger.keyboard_enabled()
            && event.vk_code == self.config.trigger.target_vk_code.vk_code();

        match event.action {
            KeyAction::Down => {
                // Pause is a key as the others: held, it repeats too (a USB keyboard), and its up
                // comes (with its down at once, a PS/2 one)
                match self.keys.get(vk) {
                    KeyState::Suppressed => return false,
                    KeyState::Passed => return true,
                    KeyState::Idle | KeyState::LoneUp => {}
                }

                // A new press: the lone up left by a reset is not to come any more
                self.keys.set(vk, KeyState::Idle);
                // Already down in the system: in the hook, GetAsyncKeyState still tells the state
                // from before this event, so this is a repeat of a press whose down reached the
                // application with no record of it here. E.g. passed just before an InputLost
                // sent earlier (at an unlock or a resume) was handled: the hook's events are
                // handled before the posted messages, and the reset forgot it. It passes as that
                // press did, its up too: taken as a new press, it would start a scroll (or end
                // one) and be suppressed, its up too, the key left pressed in the application.
                if host.is_key_down(event.vk_code) {
                    self.keys.set(vk, KeyState::Passed);
                    return true;
                }

                if is_trigger_key {
                    if self.is_released_scroll() || self.is_mouse_scroll() {
                        self.exit_scroll(host);
                        self.keys.set(vk, KeyState::Suppressed);
                        return false;
                    }
                    let cursor = host.cursor_pos();
                    // Not known: no window to look at, not excluded
                    if cursor.is_some_and(|point| host.is_excluded(point, &self.config.exclusions)) {
                        self.keys.set(vk, KeyState::Passed);
                        return true;
                    }
                    let scroll = ActiveScroll::new_immediate(
                        ScrollKind::Keyboard,
                        event.time,
                        &self.config.scroll,
                    );
                    if !self.start_scroll(scroll, cursor, host) {
                        // Scroll mode could not start: the key passes as if it were not the
                        // trigger (its repeats and its up too)
                        self.keys.set(vk, KeyState::Passed);
                        return true;
                    }
                    self.keys.set(vk, KeyState::Suppressed);
                    return false;
                }

                if self.is_released_scroll() {
                    self.exit_scroll(host);
                    self.keys.set(vk, KeyState::Suppressed);
                    return false;
                }

                self.keys.set(vk, KeyState::Passed);
                true
            }
            KeyAction::Up => match self.keys.get(vk) {
                KeyState::Suppressed => {
                    self.keys.set(vk, KeyState::Idle);
                    if is_trigger_key
                        && let Some(scroll) = &mut self.scroll
                        && !scroll.released
                        && scroll.is_keyboard()
                    {
                        if scroll.is_within_locktime(event.time, self.config.trigger.scroll_locktime_ms) {
                            scroll.released = true;
                        } else {
                            self.exit_scroll(host);
                        }
                    }
                    false
                }
                KeyState::LoneUp => {
                    self.keys.set(vk, KeyState::Idle);
                    false
                }
                KeyState::Passed => {
                    self.keys.set(vk, KeyState::Idle);
                    true
                }
                KeyState::Idle => true,
            },
        }
    }

    /// The pair wait has timed out by the time of this button event (later than pollTimeout
    /// after the waiting down): handled as its timeout, before the event. Not for a move (see
    /// handle_mouse_move). WM_TIMER is only made when the queue of the thread has nothing else (the
    /// hook events come first), so it can come late: a second down 80 ms after the first would
    /// still start scroll mode with a pollTimeout of 50 ms. The .NET version does the same
    /// (EventWaiter.expireIfDue).
    fn expire_pair_wait_if_due(&mut self, time: u32, host: &mut impl TriggerHost) {
        if let Some(wait) = self.pair_wait {
            let elapsed = time.wrapping_sub(wait.time) as i32;
            if elapsed > wait.timeout_ms as i32 {
                self.on_poll_timeout(host);
            }
        }
    }

    pub fn on_poll_timeout(&mut self, host: &mut impl TriggerHost) {
        host.kill_poll_timer();
        let Some(wait) = self.pair_wait.take() else {
            return;
        };
        if self.paused {
            return;
        }
        self.resend_waiting_down(wait, host);
    }

    /// Ends the pair wait, if any, and its timer: its down is not resent
    fn end_pair_wait(&mut self, host: &mut impl TriggerHost) {
        if self.pair_wait.take().is_some() {
            host.kill_poll_timer();
        }
    }

    /// The down of the pair wait, ended with no pair, resent alone: its up passes (or its release is
    /// resent, if the up is dropped as a lone up)
    fn resend_waiting_down(&mut self, wait: PairWait, host: &mut impl TriggerHost) {
        self.resend_down(wait.button, wait.point, wait.press_id, host);
    }

    /// The suppressed down of a press resent alone, as the mapping makes it. Disabled, nothing is
    /// sent: its up is then dropped as a lone up (no down reached the application).
    fn resend_down(&mut self, btn: MouseButton, point: Point, press_id: u32, host: &mut impl TriggerHost) {
        let Some(output) = self.remap_target(btn).output_of(btn) else {
            return;
        };
        self.up_owners.set(btn, UpOwner::Resent);
        let press = self.tracker.press_mut(btn);
        if output == btn {
            press.resent_id = press_id;
        } else {
            press.remapped = Some((press_id, output));
        }
        host.send_down(output, point, self.tags.encode(ResendKind::Down, btn, press_id));
    }

    fn on_raw_motion(&mut self, dx: i32, dy: i32, time: u32, host: &mut impl TriggerHost) {
        if self.paused || (dx == 0 && dy == 0) {
            return;
        }
        let Some(scroll) = &mut self.scroll else {
            return;
        };
        if (time.wrapping_sub(scroll.started_at) as i32) < 0 {
            return;
        }
        // Held while the move of a drag trigger is within dragThreshold (handle_mouse_move)
        if matches!(scroll.kind, ScrollKind::Drag { moved: false, .. })
            && self.config.trigger.drag_threshold > 0
        {
            return;
        }
        if let Some(inertia) = &mut scroll.inertia {
            let (x, y) = scroll.config.swap_if(dx, dy);
            inertia.moved(host.clock(), time, x, y);
        }
        let vh_axis = scroll.session.vh_axis();
        let events = scroll.session.process_raw_motion(dx, dy, &scroll.config);
        if let Some(inertia) = &mut scroll.inertia {
            if let Some(axis) = scroll.session.vh_axis()
                && Some(axis) != vh_axis
            {
                inertia.switch_to(axis);
            }
            for event in &events {
                match *event {
                    WheelEvent::Vertical(delta) => inertia.record(ScrollAxis::Vertical, delta),
                    WheelEvent::Horizontal(delta) => inertia.record(ScrollAxis::Horizontal, delta),
                }
            }
            inertia.after_move();
        }
        let real_wheel_mode = scroll.config.real_wheel_mode;
        if !events.is_empty() {
            if let ScrollKind::Drag { moved, .. } = &mut scroll.kind {
                *moved = true;
            }
            scroll.session.on_drag_cursor_move(&scroll.config);
        }
        self.sync_glide_timer(host);
        self.sync_cursor(host);
        // The same deltas of a move together (to the scroll bar of H-Scroll Compatibility as one)
        for run in events.chunk_by(|a, b| a == b) {
            let wheel_event = run[0];
            let count = run.len() as u32;
            host.send_wheels(wheel_event, count, self.generation);
            // The notch sound: the notches of the vertical wheel only (fewer clicks on a fast
            // scroll: see notch_sound)
            let notch = self.config.notch_sound;
            if notch.enabled
                && real_wheel_mode
                && matches!(wheel_event, WheelEvent::Vertical(_))
            {
                host.play_notches(count, notch.kind, notch.volume);
            }
            for _ in 0..count {
                host.notify_scroll_activity();
            }
        }
    }

    /// The timer of the inertial scroll: what goes on is sent as the wheel events of the moves
    pub fn on_glide_tick(&mut self, host: &mut impl TriggerHost) {
        let sent = self
            .scroll
            .as_mut()
            .and_then(|scroll| scroll.inertia.as_mut())
            .and_then(|inertia| inertia.tick(host.clock()));
        self.sync_glide_timer(host);
        if let Some((axis, delta)) = sent {
            let event = match axis {
                ScrollAxis::Vertical => WheelEvent::Vertical(delta),
                ScrollAxis::Horizontal => WheelEvent::Horizontal(delta),
            };
            host.send_wheels(event, 1, self.generation);
        }
    }

    /// The timer of the inertial scroll runs while it needs it
    fn sync_glide_timer(&mut self, host: &mut impl TriggerHost) {
        let needed = self
            .scroll
            .as_ref()
            .and_then(|scroll| scroll.inertia.as_ref())
            .is_some_and(Inertia::is_ticking);
        if needed != self.glide_timer {
            self.glide_timer = needed;
            if needed {
                host.set_glide_timer();
            } else {
                host.kill_glide_timer();
            }
        }
    }

    /// Paused, the hooks are removed (see HookApp::set_paused): nothing of the input is seen. So
    /// all is reset when the pause starts, as at the exit: the pair wait is ended (it would resend a
    /// down after the up has passed), the scroll is ended, the buttons held as others are
    /// released, and the presses are forgotten (Reset::PAUSE). The sender sends no down alone
    /// while paused (SenderWorker::is_sendable_while_paused). The hooks installed again when it
    /// ends see no button held from before: their ups pass.
    pub fn set_paused(&mut self, paused: bool, host: &mut impl TriggerHost) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        host.set_sender_paused(paused);
        if paused {
            self.reset(Reset::PAUSE, host);
        }
        self.devices.set_paused(paused);
        self.update_devices(host);
    }

    /// Only another trigger (or trigger key) ends what the old one started: the other settings keep
    /// the presses and the scroll, as .NET, each read when it is used (e.g. draggedLock at the up).
    /// The scroll goes on with the scroll settings it started with, but for a few (ActiveScroll).
    /// The keyboard hook turned on or off is told by its own calls (on_keyboard_hook_installed,
    /// on_keyboard_hook_removed).
    pub fn set_config(&mut self, config: EngineConfig, host: &mut impl TriggerHost) {
        let old = self.config.trigger;
        let new = config.trigger;
        self.config = config;
        // It may pause a mapping, or let it work again
        if new.first_trigger != old.first_trigger {
            self.update_maps(host);
            self.reset(Reset::TRIGGER_CHANGED, host);
        }
        if new.target_vk_code != old.target_vk_code {
            self.reset(Reset::TRIGGER_KEY_CHANGED, host);
        }
        if let Some(scroll) = &mut self.scroll {
            scroll.config.update_in_scroll(&self.config.scroll);
            if let Some(inertia) = &mut scroll.inertia {
                inertia.set_strength(scroll.config.inertial_scroll_strength);
            }
            if !scroll.config.cursor_change {
                self.update_cursor_axis(None, host);
            }
        }
    }

    /// --sendInitState, Escape down at a button's up, the exit: see Reset::INIT_STATE
    pub fn init_state(&mut self, host: &mut impl TriggerHost) {
        self.reset(Reset::INIT_STATE, host);
    }

    /// The mouse hook has been replaced, and Windows had removed the old one (e.g. for a
    /// timeout): buttons may have been released with no hook to see it, and a scroll mode they
    /// started would not end (the moves suppressed). The mouse triggers' records are reset (see
    /// ButtonTracker::forget_presses) and that scroll mode is ended (a keyboard one goes on). A
    /// hook replaced while the old one was still installed missed nothing: nothing is changed
    /// then.
    pub fn on_mouse_hook_lost(&mut self, host: &mut impl TriggerHost) {
        self.reset(Reset::MOUSE_HOOK_LOST, host);
    }

    /// The keyboard hook has been replaced, and Windows had removed the old one (e.g. for a
    /// timeout): keys may have been released, and pressed again, with no hook to see it (the new
    /// down reached the application). So nothing of before is kept: the scroll mode of the
    /// trigger key is ended and all the keys' records are forgotten (a key passed over an
    /// excluded window and released meanwhile would pass its next press). A trigger key held now
    /// passes (see pass_held_trigger_key). The other keys pass anyway.
    /// A hook replaced while the old one was still installed missed nothing: nothing is changed
    /// then.
    pub fn on_keyboard_hook_lost(&mut self, host: &mut impl TriggerHost) {
        self.reset(Reset::KEYBOARD_HOOK_GONE, host);
        self.pass_held_trigger_key(host);
    }

    /// The keyboard hook has been installed where there was none (at the end of a pause, at
    /// startup, or turned on): the keys' records were reset when it was removed or could not be
    /// installed, and the keys pressed meanwhile reached the application. A trigger key held now
    /// passes (see pass_held_trigger_key): its repeats would start a scroll, and its up be
    /// suppressed, the key left pressed in the application.
    pub fn on_keyboard_hook_installed(&mut self, host: &mut impl TriggerHost) {
        self.pass_held_trigger_key(host);
    }

    /// The trigger key, if it is down now, is taken as passed: its down reached the application
    /// with no hook to see it, so its repeats and its up pass, and its next press is the trigger.
    /// GetAsyncKeyState tells only what it can (0 also when it cannot): a key taken as up is a
    /// new press.
    fn pass_held_trigger_key(&mut self, host: &mut impl TriggerHost) {
        let trigger = self.config.trigger.target_vk_code.vk_code();
        if self.config.trigger.keyboard_enabled()
            && let Ok(vk) = usize::try_from(trigger)
            && vk < KEY_COUNT
            && host.is_key_down(trigger)
        {
            self.keys.set(vk, KeyState::Passed);
        }
    }

    /// The session was locked or unlocked, or the system suspended or resumed: the hooks saw none
    /// of the input meanwhile (it went to the secure desktop, or was lost). As init_state, and the
    /// records of all keys and buttons are forgotten as when the hooks were lost: none is still
    /// held from before. Handled after the hook's events that came after it was sent: a key
    /// passed then and forgotten passes on (see handle_key_inner, a repeat of a key down already).
    pub fn on_input_lost(&mut self, host: &mut impl TriggerHost) {
        self.reset(Reset::INPUT_LOST, host);
    }

    /// The keyboard hook has been removed (keyboard trigger off, or it could not be installed):
    /// its records are reset and the scroll mode of the trigger key is ended.
    pub fn on_keyboard_hook_removed(&mut self, host: &mut impl TriggerHost) {
        self.reset(Reset::KEYBOARD_HOOK_GONE, host);
    }

    /// The properties have been loaded (Reload, switching, adding, deleting or resetting them):
    /// the scroll settings apply from the next scroll, so a scroll in progress is ended, as .NET
    /// does (Ctx.applyProperties). The trigger's up is still suppressed (its flags are kept).
    /// A pair wait for a down at a point excluded now ends as a move ends it (its down resent), as
    /// the trigger pressed there would have passed: the other button pressed there would start a
    /// scroll over the program excluded (as .NET, EventWaiter.endIfExcluded). Another wait goes on.
    pub fn end_scroll_after_load(&mut self, host: &mut impl TriggerHost) {
        if let Some(wait) = self.pair_wait
            && host.is_excluded(wait.point, &self.config.exclusions)
        {
            self.end_pair_wait(host);
            self.resend_waiting_down(wait, host);
        }
        self.reset(Reset::LOAD, host);
    }

    /// At the exit, before the sender closes (the buttons held as others are released too)
    pub fn shutdown(&mut self, host: &mut impl TriggerHost) {
        self.init_state(host);
    }

    /// Ends the pair wait and the scroll, and forgets the records, as `reset` tells (see Reset)
    fn reset(&mut self, reset: Reset, host: &mut impl TriggerHost) {
        // The state initialized, or the input not seen (the pause included): the wheel events still
        // queued are dropped, as .NET (Ctx.resetState). Not for a change of the trigger, which only
        // ends the scroll there (EventHandler.changeTrigger).
        if matches!(reset.mouse, MouseRecords::Release | MouseRecords::Forget) {
            self.bump_generation(host);
        }
        if reset.mouse != MouseRecords::Keep {
            self.end_pair_wait(host);
        }
        let ends_scroll = match reset.scroll {
            EndScroll::Mouse => self.is_mouse_scroll(),
            EndScroll::Keyboard => self.is_keyboard_scroll(),
            EndScroll::Any => self.scroll.is_some(),
        };
        if ends_scroll {
            self.exit_scroll(host);
        }
        match reset.mouse {
            MouseRecords::Keep => {}
            MouseRecords::Reset => self.up_owners.reset_of_triggers(),
            MouseRecords::Release => {
                self.up_owners.reset();
                self.release_all_remapped(true, host);
            }
            MouseRecords::Forget => {
                self.up_owners.reset();
                // Their ups may have been missed: the buttons they are held as are released
                // first, as .NET (Windows.forgetPresses)
                self.release_all_remapped(false, host);
                self.tracker.forget_presses();
                self.device_presses = device_filter::DevicePresses::default();
            }
        }
        match reset.keys {
            KeyRecords::Keep => {}
            KeyRecords::LoneUp => self.keys.suppressed_to_lone_up(),
            KeyRecords::Clear => self.keys.reset(),
        }
    }

    /// false if Raw Input could not be registered: scroll mode is not started then (the moves
    /// would be suppressed with no scroll, and the mouse would seem to stop).
    fn start_scroll(
        &mut self,
        mut scroll: ActiveScroll,
        point: Option<Point>,
        host: &mut impl TriggerHost,
    ) -> bool {
        if !self.start_scroll_input(host) {
            return false;
        }
        // The window is found once for both lists, and only if one is used: none registered (the
        // default), nothing is looked up. The point not known: the settings of all the programs.
        let EngineConfig { programs, hscroll, .. } = &self.config;
        let by_program = point.filter(|_| !programs.is_empty()).map(|point| host.window_at(point));
        if let Some(overrides) = by_program.and_then(|window| host.program_settings(window, programs)) {
            scroll.config.apply_overrides(&overrides);
        }
        let listed = if scroll.config.horizontal_scroll && !hscroll.is_empty() {
            by_program.or_else(|| point.map(|point| host.window_at(point)))
        } else {
            None
        };
        host.begin_hscroll(listed.map(|window| (window, hscroll)));
        scroll.inertia = scroll
            .config
            .is_inertia_active()
            .then(|| Inertia::new(host.clock(), scroll.config.inertial_scroll_strength));
        self.scroll = Some(scroll);
        self.sync_glide_timer(host);
        self.sync_cursor(host);
        true
    }

    /// The wheel events still queued are sent (the moves were made in the scroll), as .NET and Java
    fn exit_scroll(&mut self, host: &mut impl TriggerHost) {
        if self.scroll.take().is_some() {
            self.devices.set_scrolling(false);
            self.update_devices(host);
        }
        self.sync_glide_timer(host);
        self.update_cursor_axis(None, host);
    }

    /// The wheel events still queued are not sent (SendGate)
    fn bump_generation(&mut self, host: &mut impl TriggerHost) {
        self.generation = self.generation.wrapping_add(1);
        host.set_sender_generation(self.generation);
    }

    fn sync_cursor(&mut self, host: &mut impl TriggerHost) {
        let desired = self
            .scroll
            .as_ref()
            .and_then(|scroll| scroll.session.cursor_axis(&scroll.config));
        self.update_cursor_axis(desired, host);
    }

    fn update_cursor_axis(&mut self, desired: Option<ScrollAxis>, host: &mut impl TriggerHost) {
        if self.active_cursor_axis != desired {
            self.active_cursor_axis = desired;
            host.update_cursor(desired);
        }
    }

    fn is_released_scroll(&self) -> bool {
        self.scroll.as_ref().is_some_and(|s| s.released)
    }

    fn is_keyboard_scroll(&self) -> bool {
        self.scroll.as_ref().is_some_and(ActiveScroll::is_keyboard)
    }

    fn is_mouse_scroll(&self) -> bool {
        self.scroll.as_ref().is_some_and(|s| !s.is_keyboard())
    }

    /// The scroll mode was started by this button as the single or drag trigger
    fn is_single_scroll_owner(&self, btn: MouseButton) -> bool {
        self.scroll.as_ref().is_some_and(|s| s.kind.button() == Some(btn))
    }

    fn is_pressed_mouse_scroll(&self) -> bool {
        self.scroll.as_ref().is_some_and(|s| !s.released && !s.is_keyboard())
    }

    /// One of the two buttons of the double trigger
    fn is_pair_button(&self, btn: MouseButton) -> bool {
        MouseButton::pair_from_trigger(self.config.trigger.first_trigger)
            .is_some_and(|pair| pair.contains(&btn))
    }

    /// A press of the button alone starts the wait for the other one: either of the pair, but only
    /// the trigger's own button for Left and Right
    fn starts_pair_wait(&self, btn: MouseButton) -> bool {
        match self.config.trigger.first_trigger {
            Trigger::Left => btn == MouseButton::Left,
            Trigger::Right => btn == MouseButton::Right,
            _ => self.is_pair_button(btn),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remap::RemapState;

    mod devices;
    mod inertia;
    mod pairs;

    const VK_PAUSE: u32 = 0x13;

    #[derive(Debug, PartialEq)]
    enum HostCall {
        StartRaw,
        StopRaw,
        StartDevices,
        SetTimer(u32),
        KillTimer,
        Cursor(Option<ScrollAxis>),
        NotifyActivity,
        Wheel(WheelEvent),
        Click(MouseButton, Point, usize),
        DiffClick(MouseButton, Point, Point, usize),
        Down(MouseButton, Point, usize),
        Up(MouseButton, Point, usize),
        SenderPaused(bool),
    }

    struct MockHost {
        calls: Vec<HostCall>,
        cursor: Point,
        escape_down: bool,
        modifier_down: bool,
        keys_down: Vec<u32>,
        exclude_all: bool,
        excluded_points: Vec<Point>,
        cursor_fails: bool,
        raw_input_fails: bool,
        /// The devices told apart (see tests/devices.rs)
        input: devices::DeviceInput,
        /// The starts of scroll mode told for H-Scroll Compatibility: the point, and whether its
        /// list was given
        /// Where the window looked up in the list of H-Scroll Compatibility was found, a scroll
        /// each (None: not looked up)
        hscroll_starts: Vec<Option<Point>>,
        windows_found: Vec<Point>,
        /// The programs of the windows, by their points
        window_programs: Vec<(Point, &'static str)>,
        /// The count of each send_wheels
        wheel_counts: Vec<u32>,
        /// The count of each play_notches
        notches_played: Vec<u32>,
        /// The generation told to the sender last, and that of each send_wheels
        sender_generation: u64,
        wheel_generations: Vec<u64>,
        /// The clock of the inertial scroll, and whether its timer runs
        clock: Clock,
        glide_timer: bool,
    }

    impl MockHost {
        fn new() -> Self {
            Self {
                calls: Vec::new(),
                cursor: Point { x: 500, y: 400 },
                escape_down: false,
                modifier_down: false,
                keys_down: Vec::new(),
                exclude_all: false,
                excluded_points: Vec::new(),
                cursor_fails: false,
                raw_input_fails: false,
                input: devices::DeviceInput::default(),
                hscroll_starts: Vec::new(),
                windows_found: Vec::new(),
                window_programs: Vec::new(),
                wheel_counts: Vec::new(),
                notches_played: Vec::new(),
                sender_generation: 0,
                wheel_generations: Vec::new(),
                clock: Clock::default(),
                glide_timer: false,
            }
        }

        fn take_calls(&mut self) -> Vec<HostCall> {
            std::mem::take(&mut self.calls)
        }
    }

    impl TriggerHost for MockHost {
        fn start_raw_input(&mut self) -> bool {
            if self.raw_input_fails {
                return false;
            }
            self.calls.push(HostCall::StartRaw);
            true
        }
        fn stop_raw_input(&mut self) {
            self.calls.push(HostCall::StopRaw);
        }
        fn start_device_input(&mut self) -> bool {
            if self.raw_input_fails {
                return false;
            }
            self.calls.push(HostCall::StartDevices);
            true
        }
        fn raw_mice(&self) -> Option<Vec<usize>> {
            Some(self.input.mice.iter().map(|&(device, _)| device).collect())
        }
        fn device_path(&self, device: usize) -> Option<String> {
            self.input.mice.iter().find(|(d, _)| *d == device).map(|(_, path)| path.clone())
        }
        fn look_up_device(&mut self, device: usize, path: String) {
            self.input.look_ups.push((device, path));
        }
        fn are_buttons_swapped(&self) -> bool {
            self.input.buttons_swapped
        }
        fn show_devices(&mut self, devices: Vec<ConnectedDevice>) {
            self.input.shown = devices;
        }
        fn set_poll_timer(&mut self, timeout_ms: u32) {
            self.calls.push(HostCall::SetTimer(timeout_ms));
        }
        fn kill_poll_timer(&mut self) {
            self.calls.push(HostCall::KillTimer);
        }
        fn set_glide_timer(&mut self) {
            self.glide_timer = true;
        }
        fn kill_glide_timer(&mut self) {
            self.glide_timer = false;
        }
        fn clock(&self) -> Clock {
            self.clock
        }
        fn update_cursor(&mut self, axis: Option<ScrollAxis>) {
            self.calls.push(HostCall::Cursor(axis));
        }
        fn notify_scroll_activity(&mut self) {
            self.calls.push(HostCall::NotifyActivity);
        }
        fn window_at(&mut self, point: Point) -> usize {
            self.windows_found.push(point);
            self.windows_found.len()
        }
        fn program_settings(
            &self,
            window: usize,
            programs: &ProgramMap<Overrides>,
        ) -> Option<Overrides> {
            let at = self.windows_found[window - 1];
            let (_, path) = self.window_programs.iter().find(|(point, _)| *point == at)?;
            programs.get_path(path).copied()
        }
        fn begin_hscroll(&mut self, listed: Option<(usize, &ProgramMatcher)>) {
            self.hscroll_starts
                .push(listed.map(|(window, _)| self.windows_found[window - 1]));
        }
        fn play_notches(&mut self, count: u32, _kind: NotchSoundKind, _volume: i32) {
            self.notches_played.push(count);
        }
        fn send_wheels(&mut self, event: WheelEvent, count: u32, generation: u64) {
            self.wheel_counts.push(count);
            self.wheel_generations.push(generation);
            for _ in 0..count {
                self.calls.push(HostCall::Wheel(event));
            }
        }
        fn send_click(&mut self, button: MouseButton, point: Point, extra_info: usize) {
            self.calls.push(HostCall::Click(button, point, extra_info));
        }
        fn send_diff_point_click(
            &mut self,
            button: MouseButton,
            down_point: Point,
            up_point: Point,
            extra_info: usize,
        ) {
            self.calls
                .push(HostCall::DiffClick(button, down_point, up_point, extra_info));
        }
        fn send_down(&mut self, button: MouseButton, point: Point, extra_info: usize) {
            self.calls.push(HostCall::Down(button, point, extra_info));
        }
        fn send_up(&mut self, button: MouseButton, point: Point, extra_info: usize) {
            self.calls.push(HostCall::Up(button, point, extra_info));
        }
        fn set_sender_paused(&mut self, paused: bool) {
            self.calls.push(HostCall::SenderPaused(paused));
        }
        fn set_sender_generation(&mut self, generation: u64) {
            self.sender_generation = generation;
        }
        fn cursor_pos(&self) -> Option<Point> {
            (!self.cursor_fails).then_some(self.cursor)
        }
        fn is_escape_down(&self) -> bool {
            self.escape_down
        }
        fn is_modifier_down(&self) -> bool {
            self.modifier_down
        }
        fn is_key_down(&self, vk_code: u32) -> bool {
            self.keys_down.contains(&vk_code)
        }
        fn is_excluded(&self, point: Point, exclusions: &ProgramMatcher) -> bool {
            if exclusions.is_empty() {
                return false;
            }
            self.exclude_all || self.excluded_points.contains(&point)
        }
    }

    impl TriggerEngine {
        /// Only the common mapping
        fn set_remap(&mut self, remap: RemapConfig, host: &mut impl TriggerHost) {
            self.set_mappings(remap, self.device_settings.clone(), host);
        }

        fn remap_state(&self) -> RemapState {
            self.maps.common_state()
        }
    }

    fn base_engine(trigger: Trigger) -> (TriggerEngine, ResendTags, MockHost) {
        let cfg = Config {
            first_trigger: trigger,
            accel_table: false,
            vertical_threshold: 5,
            horizontal_threshold: 5,
            cursor_change: true,
            vh_adjuster_mode: false,
            drag_threshold: 0,
            ..Config::default()
        };
        let engine_cfg = EngineConfig::from_config(&cfg, &CustomTableState::default());
        let tags = ResendTags::next_unique();
        (TriggerEngine::new(engine_cfg, tags), tags, MockHost::new())
    }

    fn phys_mouse(kind: HookMouseKind, x: i32, y: i32, time: u32) -> HookMouseEvent {
        HookMouseEvent {
            kind,
            point: Point { x, y },
            time,
            injected: false,
            extra_info: 0,
        }
    }

    fn inj_mouse(kind: HookMouseKind, x: i32, y: i32, time: u32, extra_info: usize) -> HookMouseEvent {
        HookMouseEvent {
            kind,
            point: Point { x, y },
            time,
            injected: true,
            extra_info,
        }
    }

    #[test]
    fn lr_double_trigger_and_scroll_locktime_released_mode() {
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);

        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 120), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
        assert!(host.take_calls().contains(&HostCall::StartRaw));

        // First button up keeps scroll active; second up within scrollLocktime(200ms) switches to Released mode.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 150), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 10, 10, 220), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());

        // Scrolling continues while Released.
        engine.on_raw_motion(0, 20, 230, &mut host);
        assert!(host.take_calls().iter().any(|c| matches!(c, HostCall::Wheel(_))));

        // Clicking Left exits Released mode and suppresses both Down and Up.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 300), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 340), &mut host),
            HookDecision::Suppress
        );
        assert!(host.take_calls().contains(&HostCall::StopRaw));
    }

    #[test]
    fn lr_wait_timeout_resends_down_and_handles_fast_physical_up_race() {
        let (mut engine, tags, mut host) = base_engine(Trigger::Lr);

        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 50, 60, 100), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(host.take_calls(), vec![HostCall::SetTimer(200)]);

        engine.on_poll_timeout(&mut host);
        let calls = host.take_calls();
        let down_extra = match calls.as_slice() {
            [HostCall::KillTimer, HostCall::Down(MouseButton::Left, Point { x: 50, y: 60 }, extra)] => *extra,
            other => panic!("unexpected timeout calls: {other:?}"),
        };

        // Simulate physical Up arriving BEFORE resent ResendKind::Down reaches the hook.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 50, 60, 310), &mut host),
            HookDecision::Suppress
        );
        let rel_calls = host.take_calls();
        let rel_extra = match rel_calls.as_slice() {
            [HostCall::Up(MouseButton::Left, Point { x: 50, y: 60 }, extra)] => *extra,
            other => panic!("unexpected release calls: {other:?}"),
        };
        assert_eq!(
            tags.decode(rel_extra),
            Some(ResentInfo::Button {
                kind: ResendKind::Release,
                source: MouseButton::Left,
                press_id: 1
            })
        );

        // Both ResendKind::Down(1) and ResendKind::Release(1) must now be allowed to pass.
        assert_eq!(
            engine.handle_mouse(
                inj_mouse(HookMouseKind::Down(MouseButton::Left), 50, 60, 311, down_extra),
                &mut host
            ),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(
                inj_mouse(HookMouseKind::Up(MouseButton::Left), 50, 60, 321, rel_extra),
                &mut host
            ),
            HookDecision::Pass
        );
    }

    #[test]
    fn left_only_double_trigger_ignores_right_first() {
        let (mut engine, _tags, mut host) = base_engine(Trigger::Left);

        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 100), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 10, 10, 110), &mut host),
            HookDecision::Pass
        );
        assert!(!engine.is_scrolling());

        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 200), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 220), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
    }

    #[test]
    fn drag_trigger_dragged_lock_vs_click_resend() {
        let cfg = Config {
            first_trigger: Trigger::RightDrag,
            dragged_lock: true,
            accel_table: false,
            vertical_threshold: 5,
            horizontal_threshold: 5,
            cursor_change: true,
            vh_adjuster_mode: false,
            drag_threshold: 0,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            tags,
        );
        let mut host = MockHost::new();

        // Click without moving -> exits and resends Right click.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 100), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 10, 10, 150), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        assert!(host.take_calls().contains(&HostCall::Click(
            MouseButton::Right,
            Point { x: 10, y: 10 },
            tags.click_tag()
        )));

        // Any physical cursor move prevents click replay even without wheel output.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 200), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Move, 11, 10, 210), &mut host),
            HookDecision::Suppress
        );
        engine.on_raw_motion(0, 15, 220, &mut host);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 11, 25, 250), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
    }

    #[test]
    fn middle_trigger_modifier_click_and_escape_reset() {
        let cfg = Config {
            first_trigger: Trigger::Middle,
            send_middle_click: true,
            accel_table: false,
            vertical_threshold: 5,
            cursor_change: true,
            vh_adjuster_mode: false,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            tags,
        );
        let mut host = MockHost::new();
        host.modifier_down = true;

        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 30, 40, 100), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Middle), 30, 40, 130), &mut host),
            HookDecision::Suppress
        );
        assert!(host.take_calls().contains(&HostCall::Click(
            MouseButton::Middle,
            Point { x: 30, y: 40 },
            tags.click_tag()
        )));

        // Escape + Up recovers cleanly from active scroll without popping stray Up.
        host.modifier_down = false;
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 30, 40, 200), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
        host.escape_down = true;
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Middle), 30, 40, 500), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        assert!(host.take_calls().contains(&HostCall::StopRaw));
    }

    #[test]
    fn send_middle_click_sends_the_middle_button_for_each_single_trigger() {
        for (trigger, button) in [
            (Trigger::Middle, MouseButton::Middle),
            (Trigger::X1, MouseButton::X1),
            (Trigger::X2, MouseButton::X2),
        ] {
            let (mut engine, tags, mut host) = engine_with(trigger, |c| c.send_middle_click = true);
            host.modifier_down = true;
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(button), 100), HookDecision::Suppress);
            assert!(!engine.is_scrolling());
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(button), 130), HookDecision::Suppress);
            assert_eq!(host.take_calls(), vec![HostCall::Click(MouseButton::Middle, PT, tags.click_tag())]);

            // Without a modifier key: the trigger
            host.modifier_down = false;
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(button), 200), HookDecision::Suppress);
            assert!(engine.is_scrolling());
        }

        // Not of a drag trigger
        let (mut engine, _tags, mut host) = engine_with(Trigger::X1Drag, |c| c.send_middle_click = true);
        host.modifier_down = true;
        phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::X1), 100);
        assert!(engine.is_scrolling());
        assert!(!has_click(&mut host));
    }

    #[test]
    fn keyboard_trigger_pause_key_and_mouse_mutual_exit() {
        let cfg = Config {
            first_trigger: Trigger::Middle,
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkPause,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            tags,
        );
        let mut host = MockHost::new();

        // A press of VK_PAUSE (its down and up at once, as a PS/2 keyboard sends them) starts a
        // released keyboard scroll; the next press ends it.
        assert_eq!(engine.handle_key(key(VK_PAUSE, KeyAction::Down, 100), &mut host), HookDecision::Suppress);
        assert_eq!(engine.handle_key(key(VK_PAUSE, KeyAction::Up, 100), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        assert_eq!(engine.handle_key(key(VK_PAUSE, KeyAction::Down, 400), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert_eq!(engine.handle_key(key(VK_PAUSE, KeyAction::Up, 400), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());

        // Start mouse Middle scroll, then press trigger key to cancel mouse scroll cleanly.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 0, 0, 500), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_key(
                HookKeyEvent {
                    vk_code: VK_PAUSE,
                    action: KeyAction::Down,
                    time: 600
                },
                &mut host
            ),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
    }

    #[test]
    fn excluded_windows_pass_all_triggers_but_released_scroll_still_exits() {
        use crate::program_list::ProgramList;

        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let excluded_pt = Point { x: 100, y: 100 };
        let normal_pt = Point { x: 20, y: 20 };

        // 1. RightDrag passes on excluded point without starting scroll or resending click.
        let mut cfg = Config {
            first_trigger: Trigger::RightDrag,
            dragged_lock: true,
            accel_table: false,
            vertical_threshold: 5,
            drag_threshold: 0,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default())
                .with_exclusions(matcher.clone()),
            tags,
        );
        let mut host = MockHost::new();
        host.excluded_points.push(excluded_pt);

        assert_eq!(
            engine.handle_mouse(
                phys_mouse(HookMouseKind::Down(MouseButton::Right), 100, 100, 10),
                &mut host
            ),
            HookDecision::Pass
        );
        assert!(!engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(
                phys_mouse(HookMouseKind::Up(MouseButton::Right), 100, 100, 20),
                &mut host
            ),
            HookDecision::Pass
        );
        assert!(host.take_calls().is_empty());

        // Start Drag scroll on normal point -> enter Released mode -> clicking excluded point STILL exits Released mode.
        assert_eq!(
            engine.handle_mouse(
                phys_mouse(HookMouseKind::Down(MouseButton::Right), 20, 20, 30),
                &mut host
            ),
            HookDecision::Suppress
        );
        engine.on_raw_motion(0, 15, 40, &mut host);
        assert_eq!(
            engine.handle_mouse(
                phys_mouse(HookMouseKind::Up(MouseButton::Right), 20, 20, 50),
                &mut host
            ),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(
                phys_mouse(HookMouseKind::Down(MouseButton::Left), 100, 100, 60),
                &mut host
            ),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(
                phys_mouse(HookMouseKind::Up(MouseButton::Left), 100, 100, 70),
                &mut host
            ),
            HookDecision::Suppress
        );

        // 2. Middle trigger with sendMiddleClick passes directly on excluded window.
        cfg.first_trigger = Trigger::Middle;
        cfg.send_middle_click = true;
        let mut mid_engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default())
                .with_exclusions(matcher.clone()),
            tags,
        );
        host.modifier_down = true;
        host.take_calls();
        assert_eq!(
            mid_engine.handle_mouse(
                phys_mouse(HookMouseKind::Down(MouseButton::Middle), 100, 100, 100),
                &mut host
            ),
            HookDecision::Pass
        );
        assert!(host.take_calls().is_empty());

        // 3. LR trigger does not start wait timer on excluded window.
        cfg.first_trigger = Trigger::Lr;
        let mut lr_engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default())
                .with_exclusions(matcher.clone()),
            tags,
        );
        assert_eq!(
            lr_engine.handle_mouse(
                phys_mouse(HookMouseKind::Down(MouseButton::Left), 100, 100, 100),
                &mut host
            ),
            HookDecision::Pass
        );
        assert!(host.take_calls().is_empty());

        // 4. Keyboard trigger (VK_PAUSE) passes when cursor is over excluded window, its up too,
        //    then works normally when cursor moves back to a non-excluded window.
        cfg.first_trigger = Trigger::None;
        cfg.keyboard_hook = true;
        cfg.target_vk_code = TriggerKey::VkPause;
        let mut kb_engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            tags,
        );
        host.cursor = excluded_pt;
        assert_eq!(
            kb_engine.handle_key(
                HookKeyEvent {
                    vk_code: VK_PAUSE,
                    action: KeyAction::Down,
                    time: 200
                },
                &mut host
            ),
            HookDecision::Pass
        );
        assert!(!kb_engine.is_scrolling());
        assert_eq!(kb_engine.handle_key(key(VK_PAUSE, KeyAction::Up, 250), &mut host), HookDecision::Pass);

        host.cursor = normal_pt;
        assert_eq!(
            kb_engine.handle_key(
                HookKeyEvent {
                    vk_code: VK_PAUSE,
                    action: KeyAction::Down,
                    time: 300
                },
                &mut host
            ),
            HookDecision::Suppress
        );
        assert!(kb_engine.is_scrolling());
    }

    #[test]
    fn hscroll_is_looked_up_at_the_start_point_only_with_the_horizontal_scroll_and_a_list() {
        use crate::program_list::ProgramList;

        let list = ProgramList::from_lines(["C:\\Windows\\explorer.exe"]).to_matcher();
        let start = |cfg: &Config, hscroll: ProgramMatcher, host: &mut MockHost| {
            let mut engine = TriggerEngine::new(
                EngineConfig::from_config(cfg, &CustomTableState::default()).with_hscroll(hscroll),
                ResendTags::next_unique(),
            );
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 30, 40, 10), host);
            assert!(engine.is_scrolling());
            host.hscroll_starts.pop()
        };
        let mut cfg = Config {
            first_trigger: Trigger::Middle,
            ..Config::default()
        };
        let mut host = MockHost::new();
        let at = Some(Point { x: 30, y: 40 });
        assert_eq!(start(&cfg, list.clone(), &mut host), Some(at));
        assert_eq!(host.windows_found.len(), 1);
        assert_eq!(start(&cfg, ProgramMatcher::default(), &mut host), Some(None));
        cfg.horizontal_scroll = false;
        assert_eq!(start(&cfg, list.clone(), &mut host), Some(None));
        assert_eq!(host.windows_found.len(), 1);

        // The keyboard trigger: at the cursor
        cfg.horizontal_scroll = true;
        cfg.first_trigger = Trigger::None;
        cfg.keyboard_hook = true;
        cfg.target_vk_code = TriggerKey::VkPause;
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_hscroll(list),
            ResendTags::next_unique(),
        );
        host.cursor = Point { x: 7, y: 8 };
        kb.handle_key(key(VK_PAUSE, KeyAction::Down, 20), &mut host);
        assert_eq!(host.hscroll_starts.pop(), Some(Some(Point { x: 7, y: 8 })));
    }

    const GAME: &str = "C:\\Games\\game.exe";
    const EDITOR: &str = "C:\\Apps\\editor.exe";
    const AT_GAME: Point = Point { x: 30, y: 40 };
    const AT_EDITOR: Point = Point { x: 300, y: 400 };

    fn settings_of(programs: &[(&str, Overrides)]) -> ProgramMap<Overrides> {
        let mut list = crate::program_list::ProgramList::new();
        for (entry, overrides) in programs {
            list.add(entry);
            list.update(entry, |o| *o = *overrides);
        }
        list.to_settings()
    }

    fn engine_by_program(cfg: &Config, programs: &[(&str, Overrides)]) -> (TriggerEngine, MockHost) {
        let config = EngineConfig::from_config(cfg, &CustomTableState::default())
            .with_programs(settings_of(programs));
        let mut host = MockHost::new();
        host.window_programs = vec![(AT_GAME, GAME), (AT_EDITOR, EDITOR)];
        (TriggerEngine::new(config, ResendTags::next_unique()), host)
    }

    fn middle_scroll() -> Config {
        Config {
            first_trigger: Trigger::Middle,
            accel_table: false,
            vertical_threshold: 0,
            horizontal_threshold: 0,
            inertial_scroll: false,
            real_wheel_mode: false,
            ..Config::default()
        }
    }

    fn press(engine: &mut TriggerEngine, host: &mut MockHost, at: Point, time: u32) {
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), at.x, at.y, time), host);
        assert!(engine.is_scrolling());
        host.take_calls();
    }

    fn release(engine: &mut TriggerEngine, host: &mut MockHost, at: Point, time: u32) {
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Middle), at.x, at.y, time), host);
        assert!(!engine.is_scrolling());
    }

    /// The deltas a move sends: (vertical, horizontal)
    fn wheels_of(engine: &mut TriggerEngine, host: &mut MockHost, time: u32, dx: i32, dy: i32) -> (i32, i32) {
        host.take_calls();
        engine.on_raw_motion(dx, dy, time, host);
        host.take_calls().iter().fold((0, 0), |(v, h), call| match call {
            HostCall::Wheel(WheelEvent::Vertical(d)) => (v + d, h),
            HostCall::Wheel(WheelEvent::Horizontal(d)) => (v, h + d),
            _ => (v, h),
        })
    }

    #[test]
    fn a_scroll_has_the_settings_of_the_program_where_it_starts_until_it_ends() {
        let half = Overrides { vertical_scroll_speed: Some(50), ..Default::default() };
        let cfg = Config { vertical_scroll_speed: 200, ..middle_scroll() };
        let (mut engine, mut host) = engine_by_program(&cfg, &[(GAME, half)]);

        press(&mut engine, &mut host, AT_GAME, 1000);
        let of_game = wheels_of(&mut engine, &mut host, 1010, 0, 20).0;
        // The settings of all the programs changed, and the program removed, while it scrolls
        let changed = Config { vertical_scroll_speed: 100, ..cfg.clone() };
        engine.set_config(EngineConfig::from_config(&changed, &CustomTableState::default()), &mut host);
        assert_eq!(wheels_of(&mut engine, &mut host, 1020, 0, 20).0, of_game);
        release(&mut engine, &mut host, AT_GAME, 5000);

        // The value replaces that of all the programs (200): a quarter of it
        engine.set_config(
            EngineConfig::from_config(&cfg, &CustomTableState::default())
                .with_programs(settings_of(&[(GAME, half)])),
            &mut host,
        );
        press(&mut engine, &mut host, AT_EDITOR, 10000);
        let of_editor = wheels_of(&mut engine, &mut host, 10010, 0, 20).0;
        assert!(of_game != 0);
        assert_eq!(of_editor, of_game * 4);
        release(&mut engine, &mut host, AT_EDITOR, 15000);
        assert_eq!(host.windows_found, [AT_GAME, AT_EDITOR]);
    }

    #[test]
    fn each_setting_of_a_program_applies_to_its_scroll() {
        // The horizontal scroll, off for all the programs
        let cfg = Config { horizontal_scroll: false, ..middle_scroll() };
        let on = Overrides { horizontal_scroll: Some(true), ..Default::default() };
        let fast = Overrides { horizontal_scroll_speed: Some(200), ..on };
        let moved = |programs: &[(&str, Overrides)], at: Point| {
            let (mut engine, mut host) = engine_by_program(&cfg, programs);
            press(&mut engine, &mut host, at, 1000);
            wheels_of(&mut engine, &mut host, 1010, 20, 0).1
        };
        assert_eq!(moved(&[(GAME, on)], AT_EDITOR), 0);
        assert_ne!(moved(&[(GAME, on)], AT_GAME), 0);
        assert_eq!(moved(&[(GAME, fast)], AT_GAME), 2 * moved(&[(GAME, on)], AT_GAME));

        // The inertial scroll and Real Wheel Mode, with its notch sound
        let real = |on| Overrides { real_wheel_mode: Some(on), ..Default::default() };
        let inertial = |on| Overrides { inertial_scroll: Some(on), ..Default::default() };
        // Those of all the programs (inertial, real), those of the program, then what the scroll has
        for (common, overrides, inertia, is_real) in [
            ((true, false), Overrides::default(), true, false),
            ((true, false), inertial(false), false, false),
            ((false, false), inertial(true), true, false),
            ((true, false), real(true), false, true),
            ((true, true), real(false), true, false),
        ] {
            let cfg = Config {
                inertial_scroll: common.0,
                real_wheel_mode: common.1,
                notch_sound: true,
                ..middle_scroll()
            };
            let (mut engine, mut host) = engine_by_program(&cfg, &[(GAME, overrides)]);
            press(&mut engine, &mut host, AT_GAME, 1000);
            let scroll = engine.scroll.as_ref().unwrap();
            assert_eq!(scroll.inertia.is_some(), inertia);
            assert_eq!(scroll.config.real_wheel_mode, is_real);
            wheels_of(&mut engine, &mut host, 1010, 0, 500);
            assert_eq!(!host.notches_played.is_empty(), is_real);
        }
    }

    #[test]
    fn the_vh_adjuster_of_a_program_is_with_its_horizontal_scroll() {
        let cfg = Config { horizontal_scroll: true, vh_adjuster_mode: true, ..middle_scroll() };
        let off = Overrides { horizontal_scroll: Some(false), ..Default::default() };
        let (mut engine, mut host) = engine_by_program(&cfg, &[(GAME, off)]);
        press(&mut engine, &mut host, AT_GAME, 1000);
        assert!(!engine.scroll.as_ref().unwrap().config.is_vh_adjuster_active());
        assert_eq!(wheels_of(&mut engine, &mut host, 1010, 30, 0), (0, 0));
        release(&mut engine, &mut host, AT_GAME, 5000);
        press(&mut engine, &mut host, AT_EDITOR, 10000);
        assert!(engine.scroll.as_ref().unwrap().config.is_vh_adjuster_active());
    }

    #[test]
    fn the_cursor_and_the_wheel_of_a_drag_follow_the_horizontal_scroll_of_the_program() {
        use ScrollAxis::{Horizontal, Vertical};
        // The horizontal scroll of the program (that of all is the other), Swap Scroll, a move, then
        // the axis scrolled and of the cursor
        for (horizontal, swap_scroll, (dx, dy), axis) in [
            (false, false, (0, 20), Some(Vertical)),
            (false, false, (20, 0), None),
            (false, true, (20, 0), Some(Vertical)),
            (false, true, (0, 20), None),
            (true, false, (0, 20), Some(Vertical)),
            (true, false, (20, 0), Some(Horizontal)),
            (true, true, (20, 0), Some(Vertical)),
            (true, true, (0, 20), Some(Horizontal)),
        ] {
            let cfg = Config {
                first_trigger: Trigger::MiddleDrag,
                drag_threshold: 0,
                cursor_change: true,
                vh_adjuster_mode: true,
                horizontal_scroll: !horizontal,
                swap_scroll,
                ..middle_scroll()
            };
            let own = Overrides { horizontal_scroll: Some(horizontal), ..Default::default() };
            let (mut engine, mut host) = engine_by_program(&cfg, &[(GAME, own)]);
            press(&mut engine, &mut host, AT_GAME, 1000);
            let case = format!("{horizontal} {swap_scroll} {dx} {dy}");
            assert_eq!(engine.active_cursor_axis, None, "{case}");
            let (v, h) = wheels_of(&mut engine, &mut host, 1010, dx, dy);
            assert_eq!((v != 0, h != 0), (axis == Some(Vertical), axis == Some(Horizontal)), "{case}");
            assert_eq!(engine.active_cursor_axis, axis, "{case}");
        }
    }

    #[test]
    fn a_program_excluded_too_is_not_scrolled() {
        let list = crate::program_list::ProgramList::from_lines([GAME]);
        let real = Overrides { real_wheel_mode: Some(true), ..Default::default() };
        let (mut engine, mut host) = engine_by_program(&middle_scroll(), &[(GAME, real), (EDITOR, real)]);
        let config = engine.config.clone().with_exclusions(list.to_matcher());
        engine.set_config(config, &mut host);
        host.excluded_points = vec![AT_GAME];
        let down = phys_mouse(HookMouseKind::Down(MouseButton::Middle), AT_GAME.x, AT_GAME.y, 1000);
        assert_eq!(engine.handle_mouse(down, &mut host), HookDecision::Pass);
        assert!(!engine.is_scrolling() && host.windows_found.is_empty());
        let up = phys_mouse(HookMouseKind::Up(MouseButton::Middle), AT_GAME.x, AT_GAME.y, 1050);
        assert_eq!(engine.handle_mouse(up, &mut host), HookDecision::Pass);

        press(&mut engine, &mut host, AT_EDITOR, 5000);
        assert!(engine.scroll.as_ref().unwrap().config.real_wheel_mode);
    }

    #[test]
    fn the_keyboard_trigger_has_the_settings_of_the_program_under_the_cursor() {
        let cfg = Config {
            first_trigger: Trigger::None,
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkPause,
            ..middle_scroll()
        };
        let real = Overrides { real_wheel_mode: Some(true), ..Default::default() };
        for (cursor, is_real) in [(AT_GAME, true), (AT_EDITOR, false)] {
            let (mut engine, mut host) = engine_by_program(&cfg, &[(GAME, real)]);
            host.cursor = cursor;
            engine.handle_key(key(VK_PAUSE, KeyAction::Down, 10), &mut host);
            assert_eq!(engine.scroll.as_ref().unwrap().config.real_wheel_mode, is_real);
            assert_eq!(host.windows_found, [cursor]);
        }
    }

    #[test]
    fn the_window_is_found_once_for_both_lists_and_not_at_all_without_a_program() {
        let hscroll = crate::program_list::ProgramList::from_lines([EDITOR]).to_matcher();
        let set = |horizontal_scroll| Overrides { horizontal_scroll, ..Default::default() };
        let started = |horizontal: bool, programs: &[(&str, Overrides)]| {
            let cfg = Config { horizontal_scroll: horizontal, ..middle_scroll() };
            let (mut engine, mut host) = engine_by_program(&cfg, programs);
            let config = engine.config.clone().with_hscroll(hscroll.clone());
            engine.set_config(config, &mut host);
            press(&mut engine, &mut host, AT_GAME, 1000);
            (host.windows_found.len(), host.hscroll_starts.pop().unwrap())
        };
        assert_eq!(started(true, &[(GAME, set(None))]), (1, Some(AT_GAME)));
        // H-Scroll Compatibility by the horizontal scroll of the program
        assert_eq!(started(true, &[(GAME, set(Some(false)))]), (1, None));
        assert_eq!(started(false, &[(GAME, set(Some(true)))]), (1, Some(AT_GAME)));
        assert_eq!(started(false, &[(EDITOR, set(Some(true)))]), (1, None));
        assert_eq!(started(true, &[]), (1, Some(AT_GAME)));
        assert_eq!(started(false, &[]), (0, None));
    }

    #[test]
    fn the_settings_of_a_two_button_trigger_are_those_where_its_second_button_is_pressed() {
        let cfg = Config { first_trigger: Trigger::Lr, ..middle_scroll() };
        let real = Overrides { real_wheel_mode: Some(true), ..Default::default() };
        let (mut engine, mut host) = engine_by_program(&cfg, &[(GAME, real)]);
        let down = |button, at: Point, time| phys_mouse(HookMouseKind::Down(button), at.x, at.y, time);
        engine.handle_mouse(down(MouseButton::Left, AT_EDITOR, 100), &mut host);
        engine.handle_mouse(down(MouseButton::Right, AT_GAME, 120), &mut host);
        assert!(engine.scroll.as_ref().unwrap().config.real_wheel_mode);
        assert_eq!(host.windows_found, [AT_GAME]);
    }

    #[test]
    fn the_keyboard_trigger_scrolls_without_the_point_of_the_cursor() {
        use crate::program_list::ProgramList;

        let cfg = Config {
            first_trigger: Trigger::None,
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkPause,
            ..Config::default()
        };
        let list = ProgramList::from_lines(["C:\\Windows\\explorer.exe"]);
        let config = EngineConfig::from_config(&cfg, &CustomTableState::default())
            .with_exclusions(list.to_matcher())
            .with_hscroll(list.to_matcher())
            .with_programs(list.to_settings());
        for cursor_fails in [false, true] {
            let mut engine = TriggerEngine::new(config.clone(), ResendTags::next_unique());
            let mut host = MockHost::new();
            host.exclude_all = true;
            host.cursor_fails = cursor_fails;
            engine.handle_key(key(VK_PAUSE, KeyAction::Down, 10), &mut host);
            // Excluded at any point, but there is none to look at
            assert_eq!(engine.is_scrolling(), cursor_fails);
            assert_eq!(host.hscroll_starts.pop(), cursor_fails.then_some(None));
        }
    }

    #[test]
    fn the_notches_of_a_move_in_real_wheel_mode_are_sent_together() {
        let cfg = Config {
            first_trigger: Trigger::Middle,
            real_wheel_mode: true,
            ..Config::default()
        };
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 30, 40, 10), &mut host);
        host.take_calls();
        // 30 counted at the start (half of hWheelMove 60), 600 more: 10 notches
        engine.on_raw_motion(600, 0, 20, &mut host);
        assert_eq!(host.wheel_counts, [10]);
        let wheels: Vec<WheelEvent> = host
            .take_calls()
            .into_iter()
            .filter_map(|c| match c {
                HostCall::Wheel(event) => Some(event),
                _ => None,
            })
            .collect();
        assert_eq!(wheels.len(), 10);
        assert!(wheels.iter().all(|&e| matches!(e, WheelEvent::Horizontal(d) if d.abs() == 120)));
    }

    /// A scroll of the middle trigger with the moves (as Raw Input gives them): the vertical and
    /// the horizontal wheels sent, and the notches played
    fn scroll_moves(cfg: &Config, moves: &[(i32, i32)]) -> (usize, usize, Vec<u32>) {
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 30, 40, 10), &mut host);
        assert!(engine.is_scrolling());
        for (i, &(dx, dy)) in moves.iter().enumerate() {
            engine.on_raw_motion(dx, dy, 20 + i as u32, &mut host);
        }
        let calls = host.take_calls();
        let count = |vertical: bool| {
            calls
                .iter()
                .filter(|c| match c {
                    HostCall::Wheel(WheelEvent::Vertical(_)) => vertical,
                    HostCall::Wheel(WheelEvent::Horizontal(_)) => !vertical,
                    _ => false,
                })
                .count()
        };
        (count(true), count(false), host.notches_played)
    }

    #[test]
    fn in_real_wheel_mode_the_notch_sound_plays_the_notches_of_each_move_of_the_vertical_wheel() {
        let cfg = Config {
            first_trigger: Trigger::Middle,
            real_wheel_mode: true,
            v_wheel_move: 10,
            notch_sound: true,
            ..Config::default()
        };
        // Half of a notch counted at the start: 5 + 40 makes 4 notches, 5 + 5 one, 3 none
        let (v, _, played) = scroll_moves(&cfg, &[(0, 40), (0, 5), (0, 3)]);
        assert_eq!(v, 5);
        assert_eq!(played, [4, 1]);
    }

    #[test]
    fn scroll_settings_changed_in_a_scroll_apply_from_the_next_one() {
        let middle = MouseButton::Middle;
        let wheels = |engine: &mut TriggerEngine, host: &mut MockHost, dx, dy, time| -> Vec<WheelEvent> {
            host.take_calls();
            engine.on_raw_motion(dx, dy, time, host);
            let calls = host.take_calls();
            calls.iter().filter_map(|c| if let HostCall::Wheel(e) = c { Some(*e) } else { None }).collect()
        };
        let (mut engine, _tags, mut host) = engine_with(Trigger::Middle, |c| c.notch_sound = true);
        phys(&mut engine, &mut host, HookMouseKind::Down(middle), 100);
        assert_eq!(wheels(&mut engine, &mut host, 0, 20, 110), [WheelEvent::Vertical(-20)]);

        let mut config = engine.config.clone();
        config.scroll.real_wheel_mode = true;
        config.scroll.v_wheel_move = 10;
        config.scroll.reverse_scroll = true;
        config.scroll.reverse_horizontal_scroll = true;
        config.scroll.vertical_scroll_speed = 50;
        config.scroll.horizontal_scroll_speed = 50;
        config.scroll.swap_scroll = true;
        config.scroll.vertical_threshold = 100;
        config.scroll.accel_table = true;
        config.scroll.horizontal_scroll = false;
        config.scroll.vh_adjuster_mode = true;
        engine.set_config(config.clone(), &mut host);
        assert!(engine.is_scrolling());
        assert_eq!(wheels(&mut engine, &mut host, 0, 20, 120), [WheelEvent::Vertical(-20)]);
        assert_eq!(wheels(&mut engine, &mut host, 20, 0, 130), [WheelEvent::Horizontal(20)]);
        assert!(host.notches_played.is_empty());

        // The next scroll: Real Wheel Mode, reversed, the axes swapped
        phys(&mut engine, &mut host, HookMouseKind::Up(middle), 1000);
        assert!(!engine.is_scrolling());
        config.scroll.vertical_threshold = 0;
        engine.set_config(config, &mut host);
        phys(&mut engine, &mut host, HookMouseKind::Down(middle), 1100);
        assert_eq!(wheels(&mut engine, &mut host, 5, 0, 1110), [WheelEvent::Vertical(120)]);
        assert_eq!(host.notches_played, [1]);
    }

    #[test]
    fn the_settings_read_each_time_apply_to_the_scroll_going_on() {
        let (mut engine, _tags, mut host) = engine_with(Trigger::Middle, |c| {
            c.vh_adjuster_mode = true;
            c.first_min_threshold = 10;
            c.first_prefer_vertical = true;
        });
        phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::Middle), 100);
        assert!(host.take_calls().contains(&HostCall::Cursor(Some(ScrollAxis::Vertical))));
        let mut config = engine.config.clone();
        config.scroll.cursor_change = false;
        config.scroll.first_min_threshold = 1;
        config.scroll.first_prefer_vertical = false;
        engine.set_config(config, &mut host);
        // cursorChange off: the cursor is restored at once
        assert_eq!(host.take_calls(), vec![HostCall::Cursor(None)]);
        // Past the new firstMinThreshold, the vertical not preferred: horizontal, no cursor
        engine.on_raw_motion(8, 6, 110, &mut host);
        let calls = host.take_calls();
        assert!(calls.contains(&HostCall::Wheel(WheelEvent::Horizontal(8))), "{calls:?}");
        assert!(!calls.iter().any(|c| matches!(c, HostCall::Cursor(_))));
    }

    #[test]
    fn the_notch_sound_plays_nothing_disabled_out_of_real_wheel_mode_or_for_the_horizontal_wheel() {
        let mut cfg = Config {
            first_trigger: Trigger::Middle,
            real_wheel_mode: true,
            v_wheel_move: 10,
            ..Config::default()
        };
        assert_eq!(scroll_moves(&cfg, &[(0, 40)]), (4, 0, vec![]));

        cfg.notch_sound = true;
        cfg.real_wheel_mode = false;
        assert_eq!(scroll_moves(&cfg, &[(0, 40)]), (1, 0, vec![]));

        cfg.real_wheel_mode = true;
        cfg.horizontal_threshold = 0;
        cfg.h_wheel_move = 10;
        assert_eq!(scroll_moves(&cfg, &[(40, 0)]), (0, 4, vec![]));
    }

    fn key(vk: u32, action: KeyAction, time: u32) -> HookKeyEvent {
        HookKeyEvent {
            vk_code: vk,
            action,
            time,
        }
    }

    #[test]
    fn raw_input_refused_lets_every_trigger_work_as_a_plain_button() {
        // Drag and single triggers: down and up pass, no scroll mode.
        for trigger in [Trigger::RightDrag, Trigger::Middle] {
            let (mut engine, _tags, mut host) = base_engine(trigger);
            host.raw_input_fails = true;
            let btn = if trigger == Trigger::Middle {
                MouseButton::Middle
            } else {
                MouseButton::Right
            };
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Down(btn), 10, 10, 100), &mut host),
                HookDecision::Pass
            );
            assert!(!engine.is_scrolling());
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Move, 30, 30, 110), &mut host),
                HookDecision::Pass
            );
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Up(btn), 30, 30, 120), &mut host),
                HookDecision::Pass
            );
            assert!(host.take_calls().is_empty());
        }

        // LR trigger: both downs are resent in order as presses of their own.
        let (mut engine, tags, mut host) = base_engine(Trigger::Lr);
        host.raw_input_fails = true;
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 1, 2, 100), &mut host);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 1, 2, 120), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        let calls = host.take_calls();
        let downs: Vec<_> = calls
            .iter()
            .filter_map(|c| match c {
                HostCall::Down(b, _, extra) => Some((*b, tags.decode(*extra))),
                _ => None,
            })
            .collect();
        assert_eq!(
            downs,
            vec![
                (MouseButton::Left, Some(ResentInfo::Button { kind: ResendKind::Down, source: MouseButton::Left, press_id: 1 })),
                (MouseButton::Right, Some(ResentInfo::Button { kind: ResendKind::Down, source: MouseButton::Right, press_id: 2 })),
            ]
        );
        // The resent downs reach the hook, then the physical ups pass (releasing them).
        for (btn, id) in [(MouseButton::Left, 1), (MouseButton::Right, 2)] {
            assert_eq!(
                engine.handle_mouse(
                    inj_mouse(HookMouseKind::Down(btn), 1, 2, 121, tags.encode(ResendKind::Down, btn, id)),
                    &mut host
                ),
                HookDecision::Pass
            );
        }
        for btn in [MouseButton::Left, MouseButton::Right] {
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Up(btn), 1, 2, 150), &mut host),
                HookDecision::Pass
            );
        }
        // Raw Input registered again: the pair starts the scroll
        host.raw_input_fails = false;
        for (btn, time) in [(MouseButton::Left, 300), (MouseButton::Right, 320)] {
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Down(btn), 1, 2, time), &mut host),
                HookDecision::Suppress
            );
        }
        assert!(engine.is_scrolling());
        host.raw_input_fails = true;

        // Keyboard trigger: the key passes, and so do its repeats and its up.
        let cfg = Config {
            first_trigger: Trigger::None,
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        let vk = TriggerKey::VkLmenu.vk_code();
        for (action, time) in [(KeyAction::Down, 10), (KeyAction::Down, 40), (KeyAction::Up, 60)] {
            assert_eq!(kb.handle_key(key(vk, action, time), &mut host), HookDecision::Pass);
        }
        assert!(!kb.is_scrolling());
    }

    #[test]
    fn lr_second_down_after_poll_timeout_is_not_a_pair_even_if_the_timer_is_late() {
        let cfg = Config {
            first_trigger: Trigger::Lr,
            poll_timeout: 50,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            tags,
        );
        let mut host = MockHost::new();

        // 80 ms apart, WM_TIMER not handled yet: the wait timed out first (its down resent),
        // no scroll mode; the right down starts a wait of its own
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 5, 5, 1000), &mut host);
        host.take_calls();
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 5, 5, 1080), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        assert_eq!(
            host.take_calls(),
            vec![
                HostCall::KillTimer,
                HostCall::Down(MouseButton::Left, Point { x: 5, y: 5 }, tags.encode(ResendKind::Down, MouseButton::Left, 1)),
                HostCall::SetTimer(50),
            ]
        );
        // The left up is released as that of a resent down
        engine.handle_mouse(
            inj_mouse(HookMouseKind::Down(MouseButton::Left), 5, 5, 1081, tags.encode(ResendKind::Down, MouseButton::Left, 1)),
            &mut host,
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 5, 5, 1090), &mut host),
            HookDecision::Pass
        );
        // ... and the wait of the right down goes on: the left pressed again within its
        // pollTimeout is its pair
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 5, 5, 1100), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());

        // A move after the timeout ends the wait as a move in it does: the down resent at its
        // point, the move suppressed (passed, it would reach the application before the down,
        // and a drag would start from the point moved to)
        engine.init_state(&mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 5, 5, 2000), &mut host);
        host.take_calls();
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Move, 9, 9, 2060), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(
            host.take_calls(),
            vec![
                HostCall::KillTimer,
                HostCall::Down(MouseButton::Left, Point { x: 5, y: 5 }, tags.encode(ResendKind::Down, MouseButton::Left, 4)),
            ]
        );
        engine.handle_mouse(
            inj_mouse(HookMouseKind::Down(MouseButton::Left), 5, 5, 2061, tags.encode(ResendKind::Down, MouseButton::Left, 4)),
            &mut host,
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Move, 11, 9, 2070), &mut host),
            HookDecision::Pass
        );

        // Within pollTimeout it is still a pair
        engine.init_state(&mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 5, 5, 3000), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 5, 5, 3050), &mut host);
        assert!(engine.is_scrolling());
    }

    #[test]
    fn lr_pair_button_pressed_again_after_its_up_passes_and_scroll_goes_on() {
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 120), &mut host);
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 400), &mut host),
            HookDecision::Suppress
        );

        // Left clicked again while Right holds the scroll: the click passes, scrolling goes on.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 500), &mut host),
            HookDecision::Pass
        );
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 520), &mut host),
            HookDecision::Pass
        );
        assert!(engine.is_scrolling());

        // Right up (after scrollLocktime) ends it, suppressed as its down was.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 10, 10, 900), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());

        // A missed up is still detected: Right down again while its earlier down is suppressed.
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 1000), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 1020), &mut host);
        assert!(engine.is_scrolling());
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 1300), &mut host);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 1400), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
    }

    #[test]
    fn keyboard_hook_is_off_while_paused() {
        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        let vk = TriggerKey::VkLmenu.vk_code();
        assert!(engine.keyboard_hook_enabled());

        assert_eq!(engine.handle_key(key(vk, KeyAction::Down, 10), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        engine.set_paused(true, &mut host);
        assert!(!engine.is_scrolling());
        // Removed while paused (the hook thread syncs it), so its records are reset
        assert!(!engine.keyboard_hook_enabled());
        engine.on_keyboard_hook_removed(&mut host);
        assert_eq!(engine.handle_key(key(vk, KeyAction::Up, 500), &mut host), HookDecision::Pass);

        // Installed again when the pause ends: the trigger key works again
        engine.set_paused(false, &mut host);
        assert!(engine.keyboard_hook_enabled());
        assert_eq!(engine.handle_key(key(vk, KeyAction::Down, 800), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());

        // Turned off: not installed again when the pause ends
        let mut off = cfg.clone();
        off.keyboard_hook = false;
        engine.set_config(EngineConfig::from_config(&off, &CustomTableState::default()), &mut host);
        engine.set_paused(true, &mut host);
        engine.set_paused(false, &mut host);
        assert!(!engine.keyboard_hook_enabled());
    }

    #[test]
    fn lost_mouse_hook_ends_mouse_scroll_only() {
        // A drag scroll whose up was missed (the old hook removed by Windows): ended, and the
        // trigger works again.
        let (mut engine, _tags, mut host) = base_engine(Trigger::RightDrag);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 100), &mut host);
        assert!(engine.is_scrolling());
        engine.on_mouse_hook_lost(&mut host);
        assert!(!engine.is_scrolling());
        assert!(host.take_calls().contains(&HostCall::StopRaw));
        // Released and pressed again with no hook (that down reached the application): its up
        // passes, not suppressed as the up of the first press (the button would stay down).
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 10, 10, 800), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 900), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());

        // A keyboard scroll goes on.
        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        kb.handle_key(key(TriggerKey::VkLmenu.vk_code(), KeyAction::Down, 10), &mut host);
        assert!(kb.is_scrolling());
        kb.on_mouse_hook_lost(&mut host);
        assert!(kb.is_scrolling());
    }

    #[test]
    fn lost_mouse_hook_drops_queued_resent_down_without_its_release() {
        // LR: the wait timed out and the down was queued to be resent; then the hook was lost and
        // its physical up missed (it reached the application). The resent down, sent after the
        // recovery, must not reach the application alone (the button would stay down).
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 50, 60, 100), &mut host);
        host.take_calls();
        engine.on_poll_timeout(&mut host);
        let down_extra = match host.take_calls().as_slice() {
            [HostCall::KillTimer, HostCall::Down(MouseButton::Left, _, extra)] => *extra,
            other => panic!("unexpected timeout calls: {other:?}"),
        };
        engine.on_mouse_hook_lost(&mut host);
        assert_eq!(
            engine.handle_mouse(
                inj_mouse(HookMouseKind::Down(MouseButton::Left), 50, 60, 400, down_extra),
                &mut host
            ),
            HookDecision::Suppress
        );
        // The next press works as before.
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 50, 60, 900), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(host.take_calls(), vec![HostCall::SetTimer(200)]);

        // Its physical up came before the loss (the release queued too): the click is whole, both
        // pass after the recovery.
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 50, 60, 100), &mut host);
        host.take_calls();
        engine.on_poll_timeout(&mut host);
        let down_extra = match host.take_calls().as_slice() {
            [HostCall::KillTimer, HostCall::Down(MouseButton::Left, _, extra)] => *extra,
            other => panic!("unexpected timeout calls: {other:?}"),
        };
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 50, 60, 310), &mut host);
        let rel_extra = match host.take_calls().as_slice() {
            [HostCall::Up(MouseButton::Left, _, extra)] => *extra,
            other => panic!("unexpected release calls: {other:?}"),
        };
        engine.on_mouse_hook_lost(&mut host);
        assert_eq!(
            engine.handle_mouse(
                inj_mouse(HookMouseKind::Down(MouseButton::Left), 50, 60, 400, down_extra),
                &mut host
            ),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(
                inj_mouse(HookMouseKind::Up(MouseButton::Left), 50, 60, 410, rel_extra),
                &mut host
            ),
            HookDecision::Pass
        );
    }

    #[test]
    fn lost_keyboard_hook_forgets_passed_keys() {
        use crate::program_list::ProgramList;

        // The trigger key passed over an excluded window, released with no hook: after the
        // recovery, its first press starts the scroll.
        let excluded_pt = Point { x: 100, y: 100 };
        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        host.excluded_points.push(excluded_pt);
        let vk = TriggerKey::VkLmenu.vk_code();
        host.cursor = excluded_pt;
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 10), &mut host), HookDecision::Pass);
        kb.on_keyboard_hook_lost(&mut host);
        host.cursor = Point { x: 20, y: 20 };
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 500), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());

        // Passed over an excluded window and still held at the recovery (moved out meanwhile):
        // its repeats and its up pass, no scroll starts.
        kb.init_state(&mut host);
        kb.handle_key(key(vk, KeyAction::Up, 600), &mut host);
        host.cursor = excluded_pt;
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 700), &mut host), HookDecision::Pass);
        host.cursor = Point { x: 20, y: 20 };
        host.keys_down.push(vk);
        kb.on_keyboard_hook_lost(&mut host);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 730), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 800), &mut host), HookDecision::Pass);
        host.keys_down.clear();

        // The trigger key in its scroll, released and pressed again with no hook (the new down
        // reached the application), down at the recovery: the scroll is ended, and the repeats
        // and the up of that new press pass (not suppressed as the old one's). The next press is
        // the trigger.
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 900), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
        host.keys_down.push(vk);
        kb.on_keyboard_hook_lost(&mut host);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 930), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 2000), &mut host), HookDecision::Pass);
        host.keys_down.clear();
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 2100), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
        kb.handle_key(key(vk, KeyAction::Up, 2200), &mut host);

        // First pressed with no hook (no record of it), down at the recovery: its repeats and its
        // up pass, no scroll starts.
        kb.init_state(&mut host);
        host.keys_down.push(vk);
        kb.on_keyboard_hook_lost(&mut host);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 3000), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 3100), &mut host), HookDecision::Pass);
    }

    #[test]
    fn input_lost_forgets_all_keys_and_buttons() {
        use crate::program_list::ProgramList;

        // The trigger key passed over an excluded window, released while the session was locked:
        // after the unlock, its first press starts the scroll.
        let excluded_pt = Point { x: 100, y: 100 };
        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        host.excluded_points.push(excluded_pt);
        let vk = TriggerKey::VkLmenu.vk_code();
        host.cursor = excluded_pt;
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 10), &mut host), HookDecision::Pass);
        kb.on_input_lost(&mut host);
        host.cursor = Point { x: 20, y: 20 };
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 500), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());

        // A drag scroll whose trigger was released and pressed again while locked: ended, and the
        // up after the unlock passes.
        let (mut engine, _tags, mut host) = base_engine(Trigger::RightDrag);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 100), &mut host);
        assert!(engine.is_scrolling());
        engine.on_input_lost(&mut host);
        assert!(!engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 10, 10, 800), &mut host),
            HookDecision::Pass
        );
    }

    #[test]
    fn input_lost_after_a_passed_press_keeps_passing_it() {
        use crate::program_list::ProgramList;

        // After the unlock, the trigger key passed over an excluded window before the reset sent
        // at the unlock was handled (the hook's events come first): its repeats and its up pass,
        // no scroll starts. The next press is the trigger.
        let excluded_pt = Point { x: 100, y: 100 };
        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        host.excluded_points.push(excluded_pt);
        let vk = TriggerKey::VkLmenu.vk_code();
        host.cursor = excluded_pt;
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 10), &mut host), HookDecision::Pass);
        host.keys_down.push(vk);
        kb.on_input_lost(&mut host);
        host.cursor = Point { x: 20, y: 20 };
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 500), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 530), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 600), &mut host), HookDecision::Pass);
        host.keys_down.clear();
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 700), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
        kb.handle_key(key(vk, KeyAction::Up, 800), &mut host);

        // Another key passed before the reset was handled, then a released scroll: the key's
        // repeat does not end the scroll, and is not suppressed (its up would be too).
        kb.init_state(&mut host);
        let k = 0x41;
        assert_eq!(kb.handle_key(key(k, KeyAction::Down, 900), &mut host), HookDecision::Pass);
        host.keys_down.push(k);
        kb.on_input_lost(&mut host);
        kb.handle_key(key(vk, KeyAction::Down, 1000), &mut host);
        kb.handle_key(key(vk, KeyAction::Up, 1050), &mut host);
        assert!(kb.is_scrolling());
        assert_eq!(kb.handle_key(key(k, KeyAction::Down, 1100), &mut host), HookDecision::Pass);
        assert!(kb.is_scrolling());
        assert_eq!(kb.handle_key(key(k, KeyAction::Up, 1200), &mut host), HookDecision::Pass);
    }

    #[test]
    fn a_repeat_passed_with_no_record_passes_its_up_too() {
        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let vk = TriggerKey::VkLmenu.vk_code();
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();

        // Suppressed in its scroll, reset (its up left to be suppressed alone), then down in the
        // system (its up missed, pressed again with the down reaching the application): its
        // repeat and its up pass.
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 100), &mut host), HookDecision::Suppress);
        kb.init_state(&mut host);
        host.keys_down.push(vk);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 500), &mut host), HookDecision::Pass);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 600), &mut host), HookDecision::Pass);
    }

    #[test]
    fn load_ends_scroll_and_hook_reinstall_recovers_keys() {
        // A load during a drag scroll ends it; the trigger's up stays suppressed, no click.
        let (mut engine, _tags, mut host) = base_engine(Trigger::RightDrag);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 100), &mut host);
        assert!(engine.is_scrolling());
        engine.end_scroll_after_load(&mut host);
        assert!(!engine.is_scrolling());
        assert!(host.take_calls().contains(&HostCall::StopRaw));
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 10, 10, 200), &mut host),
            HookDecision::Suppress
        );
        assert!(!host.take_calls().iter().any(|c| matches!(c, HostCall::Click(..))));

        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let vk = TriggerKey::VkLmenu.vk_code();

        // A load with the trigger key held (the hook replaced seamlessly: no engine call) ends its
        // scroll; its repeats and its up stay suppressed, and no new scroll starts.
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        kb.handle_key(key(vk, KeyAction::Down, 10), &mut host);
        assert!(kb.is_scrolling());
        kb.end_scroll_after_load(&mut host);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 40), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 50), &mut host), HookDecision::Suppress);

        // Windows had removed the old hook: the key may have been released and pressed again
        // meanwhile, so its records are forgotten and its up passes.
        let mut lost = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        lost.handle_key(key(vk, KeyAction::Down, 10), &mut host);
        lost.on_keyboard_hook_lost(&mut host);
        assert!(!lost.is_scrolling());
        assert_eq!(lost.handle_key(key(vk, KeyAction::Up, 50), &mut host), HookDecision::Pass);
        assert_eq!(lost.handle_key(key(vk, KeyAction::Down, 90), &mut host), HookDecision::Suppress);
        assert!(lost.is_scrolling());
    }

    #[test]
    fn installed_keyboard_hook_passes_held_trigger_key() {
        let cfg = Config {
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let vk = TriggerKey::VkLmenu.vk_code();
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();

        // Pressed while paused (no hook: its down reached the application), held at the end of
        // the pause: its repeats and its up pass, no scroll starts. The next press is the trigger.
        kb.on_keyboard_hook_removed(&mut host);
        host.keys_down.push(vk);
        kb.on_keyboard_hook_installed(&mut host);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 30), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 100), &mut host), HookDecision::Pass);
        host.keys_down.clear();
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 200), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
        kb.handle_key(key(vk, KeyAction::Up, 300), &mut host);

        // Not held at the end of the pause: its first press is the trigger.
        kb.init_state(&mut host);
        kb.on_keyboard_hook_removed(&mut host);
        kb.on_keyboard_hook_installed(&mut host);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 400), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
    }

    /// The keyboard trigger on `target`, the mouse trigger on Middle (scroll_locktime 200 ms)
    fn kb_engine(target: TriggerKey) -> (TriggerEngine, MockHost, u32) {
        let cfg = Config {
            first_trigger: Trigger::Middle,
            keyboard_hook: true,
            target_vk_code: target,
            ..Config::default()
        };
        let engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        (engine, MockHost::new(), target.vk_code())
    }

    #[test]
    fn other_keys_pass_their_down_repeats_and_up() {
        let (mut kb, mut host, _) = kb_engine(TriggerKey::VkLmenu);
        let k = 0x41;
        for (action, time) in [(KeyAction::Down, 10), (KeyAction::Down, 40), (KeyAction::Up, 60)] {
            assert_eq!(kb.handle_key(key(k, action, time), &mut host), HookDecision::Pass);
        }
        // An up with no down seen passes too
        assert_eq!(kb.handle_key(key(k, KeyAction::Up, 70), &mut host), HookDecision::Pass);
        // A code out of the table passes, untouched
        for action in [KeyAction::Down, KeyAction::Up] {
            assert_eq!(kb.handle_key(key(0x1FF, action, 80), &mut host), HookDecision::Pass);
        }
        assert!(!kb.is_scrolling());
    }

    #[test]
    fn trigger_key_up_ends_or_releases_the_scroll_by_the_locktime() {
        let (mut kb, mut host, vk) = kb_engine(TriggerKey::VkLmenu);

        // Held longer than the locktime: its repeats are suppressed, and its up ends the scroll
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 100), &mut host), HookDecision::Suppress);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 130), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 500), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());

        // Released within the locktime: the scroll goes on, released
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 600), &mut host), HookDecision::Suppress);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 700), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());

        // Another key ends the released scroll: its down, its repeats and its up are suppressed
        let k = 0x41;
        assert_eq!(kb.handle_key(key(k, KeyAction::Down, 800), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(k, KeyAction::Down, 830), &mut host), HookDecision::Suppress);
        assert_eq!(kb.handle_key(key(k, KeyAction::Up, 850), &mut host), HookDecision::Suppress);
        // Its next press passes
        assert_eq!(kb.handle_key(key(k, KeyAction::Down, 900), &mut host), HookDecision::Pass);
        assert_eq!(kb.handle_key(key(k, KeyAction::Up, 950), &mut host), HookDecision::Pass);

        // The trigger key ends a released scroll of its own: suppressed until its up
        kb.handle_key(key(vk, KeyAction::Down, 1000), &mut host);
        kb.handle_key(key(vk, KeyAction::Up, 1050), &mut host);
        assert!(kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 1100), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 1130), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 1500), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
    }

    #[test]
    fn an_up_a_little_before_the_start_of_the_scroll_is_a_short_press() {
        // (the up's time, whether the scroll goes on): the start at 1000, also across the wrap of
        // the time
        for start in [1000, 5, u32::MAX] {
            for (after, goes_on) in [(-16, true), (200, true), (201, false)] {
                let time = start.wrapping_add_signed(after);

                let (mut kb, mut host, vk) = kb_engine(TriggerKey::VkLmenu);
                kb.handle_key(key(vk, KeyAction::Down, start), &mut host);
                assert_eq!(kb.handle_key(key(vk, KeyAction::Up, time), &mut host), HookDecision::Suppress);
                assert_eq!(kb.is_scrolling(), goes_on, "key, {start}, {after}");

                let (mut single, _tags, mut host) = base_engine(Trigger::Middle);
                phys(&mut single, &mut host, HookMouseKind::Down(MouseButton::Middle), start);
                phys(&mut single, &mut host, HookMouseKind::Up(MouseButton::Middle), time);
                assert_eq!(single.is_scrolling(), goes_on, "single, {start}, {after}");

                let (mut pair, _tags, mut host) = base_engine(Trigger::Lr);
                for button in [MouseButton::Left, MouseButton::Right] {
                    phys(&mut pair, &mut host, HookMouseKind::Down(button), start);
                }
                for button in [MouseButton::Left, MouseButton::Right] {
                    phys(&mut pair, &mut host, HookMouseKind::Up(button), time);
                }
                assert_eq!(pair.is_scrolling(), goes_on, "pair, {start}, {after}");
            }
        }
    }

    #[test]
    fn trigger_key_ends_a_mouse_scroll_and_is_suppressed_until_its_up() {
        let (mut kb, mut host, vk) = kb_engine(TriggerKey::VkLmenu);
        kb.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 0, 0, 100), &mut host);
        assert!(kb.is_scrolling());

        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 200), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        // Its repeats do not start a scroll of their own
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 230), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 300), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());

        // Its next press is the trigger
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 400), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
    }

    #[test]
    fn reset_leaves_the_up_of_a_suppressed_key_to_be_suppressed_alone() {
        let (mut kb, mut host, vk) = kb_engine(TriggerKey::VkLmenu);

        // The trigger key in its scroll, reset (--sendInitState): its up is suppressed alone, as
        // its down was, and only that one up
        kb.handle_key(key(vk, KeyAction::Down, 100), &mut host);
        kb.init_state(&mut host);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 200), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 250), &mut host), HookDecision::Pass);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 300), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
        kb.handle_key(key(vk, KeyAction::Up, 350), &mut host);

        // Pressed again before that up (its up missed): the new down is a press of its own, the
        // trigger, and the lone up is forgotten
        kb.init_state(&mut host);
        kb.handle_key(key(vk, KeyAction::Down, 400), &mut host);
        kb.init_state(&mut host);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Down, 500), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 1000), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 1050), &mut host), HookDecision::Pass);

        // Another key suppressed as it ended a released scroll: its up too
        let k = 0x41;
        kb.handle_key(key(vk, KeyAction::Down, 1100), &mut host);
        kb.handle_key(key(vk, KeyAction::Up, 1150), &mut host);
        assert_eq!(kb.handle_key(key(k, KeyAction::Down, 1200), &mut host), HookDecision::Suppress);
        kb.init_state(&mut host);
        assert_eq!(kb.handle_key(key(k, KeyAction::Up, 1300), &mut host), HookDecision::Suppress);

        // A key passed keeps passing: its up passes after the reset
        assert_eq!(kb.handle_key(key(k, KeyAction::Down, 1400), &mut host), HookDecision::Pass);
        kb.init_state(&mut host);
        assert_eq!(kb.handle_key(key(k, KeyAction::Up, 1500), &mut host), HookDecision::Pass);

        // The input lost (a lock, a suspend...): nothing is kept, the up passes
        kb.handle_key(key(vk, KeyAction::Down, 1600), &mut host);
        kb.on_input_lost(&mut host);
        assert_eq!(kb.handle_key(key(vk, KeyAction::Up, 1700), &mut host), HookDecision::Pass);
    }

    #[test]
    fn pause_key_repeats_as_the_other_keys() {
        use crate::program_list::ProgramList;

        let excluded_pt = Point { x: 100, y: 100 };
        let cfg = Config {
            first_trigger: Trigger::Middle,
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkPause,
            ..Config::default()
        };
        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let mut kb = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        host.excluded_points.push(excluded_pt);

        // Held (a USB keyboard repeats it): its repeats are suppressed and the scroll goes on
        // (not ended and started again at each repeat, the cursor flickering); its up ends it
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Down, 100), &mut host), HookDecision::Suppress);
        for time in [600, 633, 666, 700] {
            assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Down, time), &mut host), HookDecision::Suppress);
            assert!(kb.is_scrolling());
        }
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Up, 1000), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());

        // Its down and up at once (a PS/2 keyboard): a released scroll, the next press ends it
        kb.handle_key(key(VK_PAUSE, KeyAction::Down, 1100), &mut host);
        kb.handle_key(key(VK_PAUSE, KeyAction::Up, 1100), &mut host);
        assert!(kb.is_scrolling());
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Down, 1500), &mut host), HookDecision::Suppress);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Up, 1500), &mut host), HookDecision::Suppress);

        // Passed over an excluded window: its repeats pass after moving out, no scroll starts
        host.cursor = excluded_pt;
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Down, 2000), &mut host), HookDecision::Pass);
        host.cursor = Point { x: 20, y: 20 };
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Down, 2500), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Up, 2600), &mut host), HookDecision::Pass);

        // Held when the keyboard hook is installed: its repeats and its up pass
        host.keys_down.push(VK_PAUSE);
        kb.on_keyboard_hook_removed(&mut host);
        kb.on_keyboard_hook_installed(&mut host);
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Down, 3000), &mut host), HookDecision::Pass);
        assert!(!kb.is_scrolling());
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Up, 3100), &mut host), HookDecision::Pass);
        host.keys_down.clear();
        assert_eq!(kb.handle_key(key(VK_PAUSE, KeyAction::Down, 3200), &mut host), HookDecision::Suppress);
        assert!(kb.is_scrolling());
    }

    /// The mouse trigger on LR, the keyboard trigger on Left Alt
    fn lr_kb_engine() -> (TriggerEngine, MockHost, u32) {
        let cfg = Config {
            first_trigger: Trigger::Lr,
            keyboard_hook: true,
            target_vk_code: TriggerKey::VkLmenu,
            ..Config::default()
        };
        let engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        (engine, MockHost::new(), TriggerKey::VkLmenu.vk_code())
    }

    #[test]
    fn keyboard_hook_changes_keep_the_mouse_triggers() {
        let (mut engine, mut host, _) = lr_kb_engine();

        // The wait of the LR trigger goes on: the other button makes the pair
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        host.take_calls();
        engine.on_keyboard_hook_lost(&mut host);
        engine.on_keyboard_hook_removed(&mut host);
        assert!(host.take_calls().is_empty());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 10, 10, 150), &mut host),
            HookDecision::Suppress
        );
        assert!(engine.is_scrolling());

        // The mouse scroll goes on
        engine.on_keyboard_hook_lost(&mut host);
        engine.on_keyboard_hook_removed(&mut host);
        assert!(engine.is_scrolling());
    }

    #[test]
    fn mouse_hook_lost_keeps_the_keys() {
        let (mut engine, mut host, vk) = lr_kb_engine();
        assert_eq!(engine.handle_key(key(vk, KeyAction::Down, 100), &mut host), HookDecision::Suppress);
        engine.on_mouse_hook_lost(&mut host);
        assert!(engine.is_scrolling());
        // Its up is still the trigger's: suppressed, it ends the scroll (past the locktime)
        assert_eq!(engine.handle_key(key(vk, KeyAction::Up, 500), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
    }

    #[test]
    fn a_pair_pressed_in_a_keyboard_scroll_ends_it_and_starts_none() {
        let (left, right) = (MouseButton::Left, MouseButton::Right);
        // The key released while the pair waits: past the locktime (its scroll ended), within it
        // (released), or not yet
        for key_up in [Some(500), Some(250), None] {
            let (mut engine, mut host, vk) = lr_kb_engine();
            engine.handle_key(key(vk, KeyAction::Down, 100), &mut host);
            let down = if key_up == Some(500) { 450 } else { 200 };
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(left), down), HookDecision::Suppress);
            if let Some(time) = key_up {
                engine.handle_key(key(vk, KeyAction::Up, time), &mut host);
                assert_eq!(engine.is_scrolling(), time == 250);
            }
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(right), down + 100), HookDecision::Suppress);
            assert!(!engine.is_scrolling(), "{key_up:?}");
            // Both buttons are the trigger's until their ups
            for button in [left, right] {
                assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(button), down + 150), HookDecision::Suppress);
            }
            assert!(!host.take_calls().iter().any(|c| matches!(c, HostCall::Down(..) | HostCall::Up(..) | HostCall::Click(..))));

            // The next pair starts a scroll
            phys(&mut engine, &mut host, HookMouseKind::Down(left), 1000);
            phys(&mut engine, &mut host, HookMouseKind::Down(right), 1050);
            assert!(engine.is_scrolling());
        }
    }

    #[test]
    fn a_move_in_a_keyboard_scroll_does_not_end_the_pair_wait() {
        let (left, right) = (MouseButton::Left, MouseButton::Right);
        let sent = |host: &mut MockHost| {
            let calls = host.take_calls();
            calls.iter().any(|c| matches!(c, HostCall::Down(..) | HostCall::Up(..) | HostCall::Click(..)))
        };
        // The wait started in the scroll, or before it
        for key_first in [true, false] {
            let (mut engine, mut host, vk) = lr_kb_engine();
            if key_first {
                engine.handle_key(key(vk, KeyAction::Down, 100), &mut host);
            }
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(left), 110), HookDecision::Suppress);
            if !key_first {
                engine.handle_key(key(vk, KeyAction::Down, 120), &mut host);
            }
            assert!(engine.is_scrolling());

            // The cursor does not move: no drag, the down is not resent
            for event in [
                phys_mouse(HookMouseKind::Move, 30, 40, 130),
                inj_mouse(HookMouseKind::Move, 30, 40, 135, 0),
            ] {
                assert_eq!(engine.handle_mouse(event, &mut host), HookDecision::Suppress);
            }
            assert!(!sent(&mut host), "{key_first}");

            // The other button is still its pair: it ends the scroll
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(right), 150), HookDecision::Suppress);
            assert!(!engine.is_scrolling());
            for button in [left, right] {
                assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(button), 200), HookDecision::Suppress);
            }
            assert!(!sent(&mut host), "{key_first}");
        }

        // The scroll ended while the button waits: a move ends the wait again
        let (mut engine, mut host, vk) = lr_kb_engine();
        engine.handle_key(key(vk, KeyAction::Down, 100), &mut host);
        phys(&mut engine, &mut host, HookMouseKind::Down(left), 450);
        engine.handle_key(key(vk, KeyAction::Up, 500), &mut host);
        assert!(!engine.is_scrolling());
        let moved = phys_mouse(HookMouseKind::Move, 30, 40, 510);
        assert_eq!(engine.handle_mouse(moved, &mut host), HookDecision::Suppress);
        assert!(sent(&mut host));
    }

    #[test]
    fn a_load_ends_the_scroll_and_keeps_the_lr_wait() {
        let (mut engine, mut host, _) = lr_kb_engine();
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        host.take_calls();
        engine.end_scroll_after_load(&mut host);
        assert!(host.take_calls().is_empty());
        // Timed out, the waiting down is resent
        engine.on_poll_timeout(&mut host);
        assert!(matches!(
            host.take_calls().as_slice(),
            [HostCall::KillTimer, HostCall::Down(MouseButton::Left, _, _)]
        ));
    }

    #[test]
    fn a_load_that_excludes_the_program_under_the_lr_wait_ends_it() {
        use crate::program_list::ProgramList;

        let (left, right) = (MouseButton::Left, MouseButton::Right);
        for excluded in [true, false] {
            let (mut engine, mut host, _) = lr_kb_engine();
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(left), 100), HookDecision::Suppress);
            host.take_calls();
            host.excluded_points.push(if excluded { PT } else { Point { x: 900, y: 900 } });
            let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
            let config = engine.config.clone().with_exclusions(matcher);
            engine.set_config(config, &mut host);
            engine.end_scroll_after_load(&mut host);
            let calls = host.take_calls();
            if !excluded {
                // Over another program: the wait goes on
                assert_eq!(calls, vec![]);
                phys(&mut engine, &mut host, HookMouseKind::Down(right), 150);
                assert!(engine.is_scrolling());
                continue;
            }
            assert!(matches!(calls.as_slice(), [HostCall::KillTimer, HostCall::Down(MouseButton::Left, PT, _)]), "{calls:?}");
            assert_eq!(feed_back(&mut engine, &mut host, &calls), vec![HookDecision::Pass]);
            // The other button and both ups pass: no scroll
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(right), 150), HookDecision::Pass);
            assert!(!engine.is_scrolling());
            for button in [left, right] {
                assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(button), 200), HookDecision::Pass);
            }
            assert_eq!(host.take_calls(), vec![]);
        }
    }

    #[test]
    fn the_wheel_events_queued_are_dropped_by_a_reset_but_not_by_the_end_of_the_scroll() {
        type End = fn(&mut TriggerEngine, &mut MockHost);
        let ends: [(&str, End, bool); 9] = [
            ("the trigger's up", |e, h| {
                phys(e, h, HookMouseKind::Up(MouseButton::Middle), 900);
            }, false),
            ("a load", |e, h| e.end_scroll_after_load(h), false),
            ("another trigger", |e, h| {
                let mut config = e.config.clone();
                config.trigger.first_trigger = Trigger::RightDrag;
                e.set_config(config, h);
            }, false),
            ("init_state", |e, h| e.init_state(h), true),
            ("Esc", |e, h| {
                h.escape_down = true;
                phys(e, h, HookMouseKind::Up(MouseButton::Middle), 900);
            }, true),
            ("the pause", |e, h| e.set_paused(true, h), true),
            ("the input lost", |e, h| e.on_input_lost(h), true),
            ("the mouse hook lost", |e, h| e.on_mouse_hook_lost(h), true),
            ("the exit", |e, h| e.shutdown(h), true),
        ];
        for (name, end, dropped) in ends {
            let (mut engine, _tags, mut host) = engine_with(Trigger::Middle, |_| {});
            phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::Middle), 100);
            engine.on_raw_motion(0, 20, 110, &mut host);
            assert_eq!(host.wheel_generations, [host.sender_generation]);
            end(&mut engine, &mut host);
            assert!(!engine.is_scrolling(), "{name}");
            assert_eq!(host.wheel_generations != [host.sender_generation], dropped, "{name}");
        }

        // The keyboard hook gone ends the scroll of its key only: not dropped either
        let (mut engine, mut host, vk) = kb_engine(TriggerKey::VkLmenu);
        engine.handle_key(key(vk, KeyAction::Down, 100), &mut host);
        engine.on_raw_motion(0, 50, 110, &mut host);
        assert_eq!(host.wheel_generations.len(), 1);
        engine.on_keyboard_hook_removed(&mut host);
        assert!(!engine.is_scrolling());
        assert_eq!(host.wheel_generations, [host.sender_generation]);

        // A keyboard scroll going on after the mouse hook was lost: its next events are sent
        let (mut engine, mut host, vk) = kb_engine(TriggerKey::VkLmenu);
        engine.handle_key(key(vk, KeyAction::Down, 100), &mut host);
        engine.on_mouse_hook_lost(&mut host);
        engine.on_raw_motion(0, 50, 110, &mut host);
        assert_eq!(host.wheel_generations, [host.sender_generation]);
    }

    #[test]
    fn init_state_ends_the_lr_wait_and_input_lost_forgets_its_press() {
        // init_state: the wait is ended (its down not resent), and the up of that press, whose
        // down reached no application, is suppressed alone
        let (mut engine, mut host, _) = lr_kb_engine();
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        host.take_calls();
        engine.init_state(&mut host);
        assert!(host.take_calls().contains(&HostCall::KillTimer));
        engine.on_poll_timeout(&mut host);
        assert_eq!(host.take_calls(), vec![HostCall::KillTimer]);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 200), &mut host),
            HookDecision::Suppress
        );

        // on_input_lost: the press is forgotten too (its up may have been missed, and the up of a
        // press made meanwhile reached the application with its down): the up passes
        let (mut engine, mut host, _) = lr_kb_engine();
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        host.take_calls();
        engine.on_input_lost(&mut host);
        assert!(host.take_calls().contains(&HostCall::KillTimer));
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 200), &mut host),
            HookDecision::Pass
        );
    }

    #[test]
    fn a_trigger_pressed_again_with_its_up_missed_ends_the_scroll() {
        // The single and the drag triggers: the second down ends the scroll, suppressed with its
        // up; the next press is the trigger again
        for (trigger, btn) in [(Trigger::Middle, MouseButton::Middle), (Trigger::RightDrag, MouseButton::Right)] {
            let (mut engine, _tags, mut host) = base_engine(trigger);
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(btn), 0, 0, 100), &mut host);
            assert!(engine.is_scrolling());
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Down(btn), 0, 0, 300), &mut host),
                HookDecision::Suppress
            );
            assert!(!engine.is_scrolling());
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Up(btn), 0, 0, 400), &mut host),
                HookDecision::Suppress
            );
            assert!(!host.take_calls().iter().any(|c| matches!(c, HostCall::Click(..))));
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Down(btn), 0, 0, 500), &mut host),
                HookDecision::Suppress
            );
            assert!(engine.is_scrolling());
        }

        // A button of the LR pair: the same, and the other button's up is still suppressed
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 0, 0, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 0, 0, 150), &mut host);
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 0, 0, 300), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        for (btn, time) in [(MouseButton::Left, 350), (MouseButton::Right, 400)] {
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Up(btn), 0, 0, time), &mut host),
                HookDecision::Suppress
            );
        }
        host.take_calls();
        // The next press waits for its pair again
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 0, 0, 500), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(host.take_calls(), vec![HostCall::SetTimer(200)]);
    }

    #[test]
    fn a_waiting_down_resent_by_a_move_or_another_button_passes_its_up() {
        // Moved while waiting: the down is resent, and its up passes
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        host.take_calls();
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Move, 12, 10, 120), &mut host), HookDecision::Suppress);
        let down_extra = match host.take_calls().as_slice() {
            [HostCall::KillTimer, HostCall::Down(MouseButton::Left, _, extra)] => *extra,
            other => panic!("unexpected move calls: {other:?}"),
        };
        assert_eq!(
            engine.handle_mouse(inj_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 121, down_extra), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 12, 10, 200), &mut host),
            HookDecision::Pass
        );
        assert!(!engine.is_scrolling());

        // Another button (not of the pair) pressed while waiting: the waiting down is resent
        // before it, both pass with their ups
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        host.take_calls();
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 10, 10, 120), &mut host),
            HookDecision::Pass
        );
        let down_extra = match host.take_calls().as_slice() {
            [HostCall::KillTimer, HostCall::Down(MouseButton::Left, _, extra)] => *extra,
            other => panic!("unexpected calls: {other:?}"),
        };
        assert_eq!(
            engine.handle_mouse(inj_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 121, down_extra), &mut host),
            HookDecision::Pass
        );
        for (btn, time) in [(MouseButton::Middle, 150), (MouseButton::Left, 200)] {
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Up(btn), 10, 10, time), &mut host),
                HookDecision::Pass
            );
        }
        assert!(host.take_calls().is_empty());
    }

    #[test]
    fn a_new_press_forgets_a_resent_down_whose_up_was_missed() {
        use crate::program_list::ProgramList;

        // LR: the wait of Left timed out (resent), its up missed, another button between; Left
        // pressed again over an excluded window (passed), then Right waits: Left's up ends the
        // wait (Right's down resent at once) and passes, as for any passed press; not passed as
        // the up of the old resent down with Right still waiting (no down resent)
        let excluded_pt = Point { x: 100, y: 100 };
        let cfg = Config {
            first_trigger: Trigger::Lr,
            ..Config::default()
        };
        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        host.excluded_points.push(excluded_pt);

        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 100), &mut host);
        engine.on_poll_timeout(&mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 10, 10, 400), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Middle), 10, 10, 450), &mut host);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 100, 100, 500), &mut host),
            HookDecision::Pass
        );
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 20, 20, 600), &mut host);
        host.take_calls();
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 20, 20, 650), &mut host),
            HookDecision::Pass
        );
        assert!(matches!(
            host.take_calls().as_slice(),
            [HostCall::KillTimer, HostCall::Down(MouseButton::Right, _, _)]
        ));
    }

    #[test]
    fn a_physical_up_ends_what_the_triggers_kept_of_its_press() {
        // LR: a released scroll ended by Right's down (its up the trigger's), Left waits, then
        // Right's up comes: dropped as a lone up, the wait goes on, and nothing of Right's press
        // is kept after its up
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 0, 0, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 0, 0, 150), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 0, 0, 200), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 0, 0, 250), &mut host);
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 0, 0, 1000), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 0, 0, 1050), &mut host);
        host.take_calls();
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Right), 0, 0, 1100), &mut host),
            HookDecision::Suppress
        );
        assert!(host.take_calls().is_empty());
        assert_eq!(engine.up_owners.get(MouseButton::Right), UpOwner::None);
    }

    /// The virtual keys of the modifiers as GetAsyncKeyState is asked (Shift, Ctrl, Alt; Win by side)
    const VK_SHIFT: u32 = 0x10;
    const VK_CONTROL: u32 = 0x11;
    const VK_MENU: u32 = 0x12;
    const VK_LWIN: u32 = 0x5B;
    const VK_RWIN: u32 = 0x5C;

    /// The trigger, with the settings changed by `set` (thresholds 5)
    fn engine_with(trigger: Trigger, set: impl FnOnce(&mut Config)) -> (TriggerEngine, ResendTags, MockHost) {
        let mut cfg = Config {
            first_trigger: trigger,
            accel_table: false,
            vertical_threshold: 5,
            horizontal_threshold: 5,
            vh_adjuster_mode: false,
            drag_threshold: 0,
            ..Config::default()
        };
        set(&mut cfg);
        let tags = ResendTags::next_unique();
        let engine = TriggerEngine::new(EngineConfig::from_config(&cfg, &CustomTableState::default()), tags);
        (engine, tags, MockHost::new())
    }

    fn is_click_of(calls: &[HostCall], button: MouseButton) -> bool {
        matches!(calls, [HostCall::Click(b, ..)] if *b == button)
    }

    #[test]
    fn a_drag_trigger_pressed_with_a_modifier_key_chosen_passes_its_down_and_up() {
        let right = MouseButton::Right;
        type Choose = fn(&mut Config);
        let choices: [(Choose, u32); 5] = [
            (|c| c.ignore_drag_with_shift = true, VK_SHIFT),
            (|c| c.ignore_drag_with_ctrl = true, VK_CONTROL),
            (|c| c.ignore_drag_with_alt = true, VK_MENU),
            (|c| c.ignore_drag_with_win = true, VK_LWIN),
            (|c| c.ignore_drag_with_win = true, VK_RWIN),
        ];
        for (choose, vk) in choices {
            let (mut engine, _tags, mut host) = engine_with(Trigger::RightDrag, choose);
            host.keys_down.push(vk);
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 100), &mut host), HookDecision::Pass);
            assert!(!engine.is_scrolling());
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Move, 40, 40, 120), &mut host), HookDecision::Pass);
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 40, 40, 150), &mut host), HookDecision::Pass);
            assert!(host.take_calls().is_empty());

            // Without the key: the trigger
            host.keys_down.clear();
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 200), &mut host), HookDecision::Suppress);
            assert!(engine.is_scrolling());
            host.take_calls();
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 10, 10, 250), &mut host), HookDecision::Suppress);
            assert!(!engine.is_scrolling());
            let calls: Vec<_> = host.take_calls().into_iter().filter(|c| matches!(c, HostCall::Click(..))).collect();
            assert!(is_click_of(&calls, right));
        }
    }

    #[test]
    fn a_modifier_key_not_chosen_keeps_the_drag_trigger() {
        // Alt chosen: Ctrl + drag still scrolls (e.g. to zoom); none chosen (the default): Alt too
        for chosen in [true, false] {
            let (mut engine, _tags, mut host) = engine_with(Trigger::RightDrag, |c| c.ignore_drag_with_alt = chosen);
            host.keys_down.push(if chosen { VK_CONTROL } else { VK_MENU });
            let right = MouseButton::Right;
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 100), &mut host), HookDecision::Suppress);
            assert!(engine.is_scrolling());
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Move, 12, 10, 120), &mut host), HookDecision::Suppress);
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 12, 10, 200), &mut host), HookDecision::Suppress);
            assert!(!engine.is_scrolling());
            assert!(!has_click(&mut host));
        }
    }

    #[test]
    fn the_modifier_keys_are_taken_at_the_down_of_the_drag_trigger_only() {
        let left = MouseButton::Left;
        // Released before the up: the press passed, its up passes too
        let (mut engine, _tags, mut host) = engine_with(Trigger::LeftDrag, |c| c.ignore_drag_with_shift = true);
        host.keys_down.push(VK_SHIFT);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(left), 10, 10, 100), &mut host), HookDecision::Pass);
        host.keys_down.clear();
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(left), 10, 10, 150), &mut host), HookDecision::Pass);
        assert!(host.take_calls().is_empty());

        // Pressed after the down: the scroll goes on, and the click is resent at the up
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(left), 10, 10, 200), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        host.take_calls();
        host.keys_down.push(VK_SHIFT);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(left), 10, 10, 250), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        let calls: Vec<_> = host.take_calls().into_iter().filter(|c| matches!(c, HostCall::Click(..))).collect();
        assert!(is_click_of(&calls, left));
    }

    #[test]
    fn a_drag_trigger_pressed_with_a_modifier_key_chosen_still_ends_a_locked_scroll() {
        // As any down: the released scroll (draggedLock) ends, the down and its up suppressed
        let middle = MouseButton::Middle;
        let (mut engine, _tags, mut host) = engine_with(Trigger::MiddleDrag, |c| {
            c.dragged_lock = true;
            c.ignore_drag_with_alt = true;
        });
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(middle), 10, 10, 100), &mut host), HookDecision::Suppress);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Move, 12, 10, 110), &mut host), HookDecision::Suppress);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(middle), 12, 10, 200), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        host.keys_down.push(VK_MENU);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(middle), 12, 10, 300), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(middle), 12, 10, 350), &mut host), HookDecision::Suppress);
        assert!(!has_click(&mut host));

        // The next press with Alt passes
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(middle), 12, 10, 400), &mut host), HookDecision::Pass);
        assert!(!engine.is_scrolling());
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(middle), 12, 10, 450), &mut host), HookDecision::Pass);
    }

    #[test]
    fn the_modifier_keys_changed_while_a_drag_trigger_is_pressed_keep_the_press() {
        // Its up resends the click, as without the change; a scroll goes on
        let right = MouseButton::Right;
        let changes: [fn(&mut TriggerConfig); 4] = [
            |t| t.ignore_drag_with_shift = true,
            |t| t.ignore_drag_with_ctrl = true,
            |t| t.ignore_drag_with_alt = true,
            |t| t.ignore_drag_with_win = true,
        ];
        for change in changes {
            let (mut engine, _tags, mut host) = engine_with(Trigger::RightDrag, |_| {});
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 100), &mut host);
            assert!(engine.is_scrolling());
            let mut config = engine.config.clone();
            change(&mut config.trigger);
            engine.set_config(config, &mut host);
            assert!(engine.is_scrolling());
            host.take_calls();
            assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 10, 10, 150), &mut host), HookDecision::Suppress);
            assert!(!engine.is_scrolling());
            let calls: Vec<_> = host.take_calls().into_iter().filter(|c| matches!(c, HostCall::Click(..))).collect();
            assert!(is_click_of(&calls, right));
        }
    }

    #[test]
    fn a_setting_other_than_the_trigger_keeps_the_press_and_the_scroll() {
        let (left, right) = (MouseButton::Left, MouseButton::Right);
        let changes: [fn(&mut TriggerConfig); 6] = [
            |t| t.poll_timeout_ms = 300,
            |t| t.scroll_locktime_ms = 300,
            |t| t.dragged_lock = true,
            |t| t.send_middle_click = true,
            |t| t.keyboard_hook = true,
            |t| t.target_vk_code = TriggerKey::VkLmenu,
        ];
        for (i, change) in changes.into_iter().enumerate() {
            let set = |engine: &mut TriggerEngine, host: &mut MockHost| {
                let mut config = engine.config.clone();
                change(&mut config.trigger);
                assert_ne!(config.trigger, engine.config.trigger, "{i}");
                engine.set_config(config, host);
            };

            // A drag trigger pressed: its up resends the click
            let (mut engine, _tags, mut host) = engine_with(Trigger::RightDrag, |_| {});
            phys(&mut engine, &mut host, HookMouseKind::Down(right), 100);
            set(&mut engine, &mut host);
            assert!(engine.is_scrolling(), "{i}");
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(right), 150), HookDecision::Suppress);
            assert!(!engine.is_scrolling());
            assert!(has_click(&mut host), "{i}");

            // A double trigger waiting: its up resends the click
            let (mut engine, _tags, mut host) = engine_with(Trigger::Lr, |_| {});
            phys(&mut engine, &mut host, HookMouseKind::Down(left), 100);
            set(&mut engine, &mut host);
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(left), 150), HookDecision::Suppress);
            assert!(has_click(&mut host), "{i}");

            // A released scroll goes on
            let (mut engine, _tags, mut host) = engine_with(Trigger::Middle, |_| {});
            phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::Middle), 100);
            phys(&mut engine, &mut host, HookMouseKind::Up(MouseButton::Middle), 150);
            set(&mut engine, &mut host);
            assert!(engine.is_scrolling(), "{i}");
        }
    }

    #[test]
    fn poll_timeout_changed_while_waiting_applies_from_the_next_wait() {
        let (left, right) = (MouseButton::Left, MouseButton::Right);
        let (mut engine, _tags, mut host) = engine_with(Trigger::Lr, |c| c.poll_timeout = 200);
        phys(&mut engine, &mut host, HookMouseKind::Down(left), 100);
        let mut config = engine.config.clone();
        config.trigger.poll_timeout_ms = 50;
        engine.set_config(config, &mut host);
        // Within the 200 ms of the wait: the pair
        assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(right), 250), HookDecision::Suppress);
        assert!(engine.is_scrolling());

        engine.init_state(&mut host);
        host.take_calls();
        phys(&mut engine, &mut host, HookMouseKind::Down(left), 1000);
        assert!(host.take_calls().contains(&HostCall::SetTimer(50)));
        phys(&mut engine, &mut host, HookMouseKind::Down(right), 1080);
        assert!(!engine.is_scrolling());
    }

    #[test]
    fn another_mouse_trigger_keeps_the_keyboard_scroll_and_its_key() {
        let (mut engine, mut host, vk) = kb_engine(TriggerKey::VkLmenu);
        let change = |engine: &mut TriggerEngine, host: &mut MockHost, trigger| {
            let mut config = engine.config.clone();
            config.trigger.first_trigger = trigger;
            engine.set_config(config, host);
        };
        engine.handle_key(key(vk, KeyAction::Down, 100), &mut host);
        change(&mut engine, &mut host, Trigger::Lr);
        assert!(engine.is_scrolling());
        // Still the trigger's: its repeats are suppressed, its up (past the locktime) ends it
        assert_eq!(engine.handle_key(key(vk, KeyAction::Down, 500), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        assert_eq!(engine.handle_key(key(vk, KeyAction::Up, 600), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());

        // The scroll of the old mouse trigger is ended, its up suppressed
        phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::Left), 1000);
        phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::Right), 1050);
        assert!(engine.is_scrolling());
        change(&mut engine, &mut host, Trigger::Middle);
        assert!(!engine.is_scrolling());
        for button in [MouseButton::Left, MouseButton::Right] {
            assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(button), 1100), HookDecision::Suppress);
        }
    }

    #[test]
    fn another_trigger_key_ends_the_keyboard_scroll_only() {
        let change = |engine: &mut TriggerEngine, host: &mut MockHost| {
            let mut config = engine.config.clone();
            config.trigger.target_vk_code = TriggerKey::VkPause;
            engine.set_config(config, host);
        };

        // The scroll of the old key is ended; held, its repeats and its up are suppressed
        let (mut engine, mut host, vk) = kb_engine(TriggerKey::VkLmenu);
        engine.handle_key(key(vk, KeyAction::Down, 100), &mut host);
        change(&mut engine, &mut host);
        assert!(!engine.is_scrolling());
        assert_eq!(engine.handle_key(key(vk, KeyAction::Down, 130), &mut host), HookDecision::Suppress);
        assert_eq!(engine.handle_key(key(vk, KeyAction::Up, 160), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        // Its next press passes, and the new key is the trigger
        assert_eq!(engine.handle_key(key(vk, KeyAction::Down, 200), &mut host), HookDecision::Pass);
        assert_eq!(engine.handle_key(key(vk, KeyAction::Up, 250), &mut host), HookDecision::Pass);
        assert_eq!(engine.handle_key(key(VK_PAUSE, KeyAction::Down, 300), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());

        // A mouse scroll goes on, its up is the trigger's
        let (mut engine, mut host, _) = kb_engine(TriggerKey::VkLmenu);
        phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::Middle), 100);
        change(&mut engine, &mut host);
        assert!(engine.is_scrolling());
        assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(MouseButton::Middle), 900), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
    }

    #[test]
    fn the_modifier_keys_chosen_do_not_change_the_single_triggers() {
        let middle = MouseButton::Middle;
        let (mut engine, _tags, mut host) = engine_with(Trigger::Middle, |c| c.ignore_drag_with_alt = true);
        host.keys_down.push(VK_MENU);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(middle), 10, 10, 100), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(middle), 10, 10, 1000), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
    }

    /// RightDrag, with draggedLock as given (thresholds 5)
    fn drag_engine(dragged_lock: bool) -> (TriggerEngine, ResendTags, MockHost) {
        let cfg = Config {
            first_trigger: Trigger::RightDrag,
            dragged_lock,
            accel_table: false,
            vertical_threshold: 5,
            horizontal_threshold: 5,
            vh_adjuster_mode: false,
            drag_threshold: 0,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let engine = TriggerEngine::new(EngineConfig::from_config(&cfg, &CustomTableState::default()), tags);
        (engine, tags, MockHost::new())
    }

    fn has_click(host: &mut MockHost) -> bool {
        host.take_calls().iter().any(|c| matches!(c, HostCall::Click(..)))
    }

    #[test]
    fn drag_takes_a_scroll_or_a_real_move_as_dragged() {
        let right = MouseButton::Right;

        // Scrolled with no move seen by the hook: dragged, released (draggedLock)
        let (mut engine, _tags, mut host) = drag_engine(true);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 100), &mut host);
        engine.on_raw_motion(0, 15, 120, &mut host);
        assert!(host.take_calls().iter().any(|c| matches!(c, HostCall::Wheel(..))));
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 10, 10, 200), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        assert!(!has_click(&mut host));

        // Dragged with draggedLock off: its up ends the scroll, with no click
        let (mut engine, _tags, mut host) = drag_engine(false);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 100), &mut host);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Move, 12, 10, 120), &mut host), HookDecision::Suppress);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 12, 10, 200), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert!(!has_click(&mut host));

        // A move to the same point, an injected move, and a move older than the start are not a
        // drag: the up ends the scroll and the click is resent
        let (mut engine, _tags, mut host) = drag_engine(true);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 1000), &mut host);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Move, 10, 10, 1010), &mut host), HookDecision::Suppress);
        assert_eq!(
            engine.handle_mouse(inj_mouse(HookMouseKind::Move, 30, 30, 1020, 0), &mut host),
            HookDecision::Suppress
        );
        engine.on_raw_motion(0, 15, 900, &mut host);
        assert!(!host.take_calls().iter().any(|c| matches!(c, HostCall::Wheel(..))));
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 10, 10, 1100), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert!(has_click(&mut host));

        // Released, the drag's moves are suppressed and the next down ends it
        let (mut engine, _tags, mut host) = drag_engine(true);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 10, 10, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Move, 12, 10, 120), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 12, 10, 200), &mut host);
        assert!(engine.is_scrolling());
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Move, 40, 40, 300), &mut host), HookDecision::Suppress);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 40, 40, 400), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 40, 40, 450), &mut host), HookDecision::Suppress);
        assert!(!has_click(&mut host));
    }

    fn has_wheel(host: &mut MockHost) -> bool {
        host.take_calls().iter().any(|c| matches!(c, HostCall::Wheel(..)))
    }

    #[test]
    fn drag_within_drag_threshold_is_a_click_with_nothing_scrolled() {
        let right = MouseButton::Right;
        let mouse = |engine: &mut TriggerEngine, host: &mut MockHost, kind, x, time| {
            engine.handle_mouse(phys_mouse(kind, x, 10, time), host)
        };

        // The moves added up by axis (x: 2 + 3) are within it: the scroll is held (Raw Input
        // dropped), the up ends the scroll and the click is resent
        let (mut engine, _tags, mut host) = drag_engine(true);
        engine.config.trigger.drag_threshold = 5;
        mouse(&mut engine, &mut host, HookMouseKind::Down(right), 10, 100);
        assert_eq!(mouse(&mut engine, &mut host, HookMouseKind::Move, 12, 110), HookDecision::Suppress);
        engine.on_raw_motion(0, 30, 115, &mut host);
        mouse(&mut engine, &mut host, HookMouseKind::Move, 13, 120);
        engine.on_raw_motion(0, 30, 125, &mut host);
        assert!(!has_wheel(&mut host));
        assert_eq!(mouse(&mut engine, &mut host, HookMouseKind::Up(right), 10, 200), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert!(has_click(&mut host));

        // A move back and forth adds up too (x: 3 + 3): past it, a drag, it scrolls from then,
        // released (draggedLock) with no click
        mouse(&mut engine, &mut host, HookMouseKind::Down(right), 10, 300);
        mouse(&mut engine, &mut host, HookMouseKind::Move, 13, 310);
        mouse(&mut engine, &mut host, HookMouseKind::Move, 7, 320);
        engine.on_raw_motion(0, 30, 325, &mut host);
        assert!(has_wheel(&mut host));
        mouse(&mut engine, &mut host, HookMouseKind::Up(right), 10, 400);
        assert!(engine.is_scrolling());
        mouse(&mut engine, &mut host, HookMouseKind::Down(right), 10, 500);
        assert!(!engine.is_scrolling());
        mouse(&mut engine, &mut host, HookMouseKind::Up(right), 10, 550);
        assert!(!has_click(&mut host));

        // Changed while pressed: the press is kept, its up resends the click
        mouse(&mut engine, &mut host, HookMouseKind::Down(right), 10, 600);
        let mut config = engine.config.clone();
        config.trigger.drag_threshold = 7;
        engine.set_config(config, &mut host);
        assert!(engine.is_scrolling());
        mouse(&mut engine, &mut host, HookMouseKind::Up(right), 10, 700);
        assert!(!engine.is_scrolling());
        assert!(has_click(&mut host));

        // The single trigger scrolls at once
        let (mut engine, _tags, mut host) = base_engine(Trigger::Middle);
        engine.config.trigger.drag_threshold = 5;
        mouse(&mut engine, &mut host, HookMouseKind::Down(MouseButton::Middle), 10, 100);
        engine.on_raw_motion(0, 30, 110, &mut host);
        assert!(has_wheel(&mut host));
    }

    #[test]
    fn lr_pair_ends_or_releases_at_its_second_up_by_the_locktime() {
        let (left, right) = (MouseButton::Left, MouseButton::Right);

        // The first up keeps the scroll; the second, later than the locktime after the start,
        // ends it
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(left), 0, 0, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 0, 0, 150), &mut host);
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(left), 0, 0, 200), &mut host), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        assert_eq!(engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 0, 0, 500), &mut host), HookDecision::Suppress);
        assert!(!engine.is_scrolling());

        // Within the locktime: released, the next down ends it
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(left), 0, 0, 1000), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 0, 0, 1050), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 0, 0, 1100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(left), 0, 0, 1200), &mut host);
        assert!(engine.is_scrolling());
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Middle), 0, 0, 1500), &mut host),
            HookDecision::Suppress
        );
        assert!(!engine.is_scrolling());

        // A button other than the pair's up does not count as the pair's: the ups of the pair,
        // later than the locktime, are the first (the scroll goes on) and the second (it ends)
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Middle), 0, 0, 1550), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(left), 0, 0, 2000), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(right), 0, 0, 2050), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::X1), 0, 0, 2060), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::X1), 0, 0, 2070), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(left), 0, 0, 2400), &mut host);
        assert!(engine.is_scrolling());
        engine.handle_mouse(phys_mouse(HookMouseKind::Up(right), 0, 0, 2450), &mut host);
        assert!(!engine.is_scrolling());
    }

    #[test]
    fn an_up_whose_down_passed_ends_the_lr_wait_and_passes_as_it_is() {
        use crate::program_list::ProgramList;

        // The waiting down is resent at once; the up passes as it is (not resent after that
        // down: the button pressed again before the sender sent it would have its down first)
        fn ends_and_passes(engine: &mut TriggerEngine, host: &mut MockHost, btn: MouseButton, waiting: MouseButton) {
            host.take_calls();
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Up(btn), 20, 20, 300), host),
                HookDecision::Pass
            );
            let calls = host.take_calls();
            assert!(
                matches!(calls.as_slice(), [HostCall::KillTimer, HostCall::Down(b, _, _)] if *b == waiting),
                "{calls:?}"
            );
            // Pressed again at once: its down passes, after its up
            assert_eq!(
                engine.handle_mouse(phys_mouse(HookMouseKind::Down(btn), 20, 20, 310), host),
                HookDecision::Pass
            );
        }

        // Another button than the pair's (X1), pressed before the wait
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::X1), 20, 20, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 200), &mut host);
        ends_and_passes(&mut engine, &mut host, MouseButton::X1, MouseButton::Left);

        // The other button of the pair, its down passed over an excluded window
        let excluded_pt = Point { x: 20, y: 20 };
        let cfg = Config {
            first_trigger: Trigger::Lr,
            ..Config::default()
        };
        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            ResendTags::next_unique(),
        );
        let mut host = MockHost::new();
        host.excluded_points.push(excluded_pt);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 20, 20, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 200), &mut host);
        ends_and_passes(&mut engine, &mut host, MouseButton::Right, MouseButton::Left);

        // The Left trigger's other button (Right), pressed before the wait (not the trigger's)
        let (mut engine, _tags, mut host) = base_engine(Trigger::Left);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Right), 20, 20, 100), &mut host);
        engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 200), &mut host);
        ends_and_passes(&mut engine, &mut host, MouseButton::Right, MouseButton::Left);
    }

    /// Drives `Left↓ -> X1↓ -> Left↑ -> X1↑` at `t`..`t+60`, asserting `[Suppress, Pass, Suppress, Pass]`
    /// so Left's wait is ended by X1 and its down and release are queued without being delivered yet.
    fn queue_lr_wait_ended_by_x1(engine: &mut TriggerEngine, host: &mut MockHost, x: i32, y: i32, t: u32) {
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), x, y, t), host),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::X1), x, y, t + 20), host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), x, y, t + 40), host),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::X1), x, y, t + 60), host),
            HookDecision::Pass
        );
    }

    fn take_resent_button_calls(host: &mut MockHost) -> Vec<(HookMouseKind, Point, usize)> {
        host.take_calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::Down(btn, pt, extra) => Some((HookMouseKind::Down(btn), pt, extra)),
                HostCall::Up(btn, pt, extra) => Some((HookMouseKind::Up(btn), pt, extra)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn lr_waits_ended_by_another_button_while_sender_is_slow_keep_each_click() {
        let cfg = Config {
            first_trigger: Trigger::Lr,
            poll_timeout: 500,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            tags,
        );
        let mut host = MockHost::new();

        for t in [100, 300] {
            queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, t);
        }

        let resent = take_resent_button_calls(&mut host);
        assert_eq!(resent.len(), 4);
        assert_eq!(
            resent
                .iter()
                .map(|(kind, _, extra)| (*kind, tags.decode(*extra)))
                .collect::<Vec<_>>(),
            vec![
                (
                    HookMouseKind::Down(MouseButton::Left),
                    Some(ResentInfo::Button { kind: ResendKind::Down, source: MouseButton::Left, press_id: 1 })
                ),
                (
                    HookMouseKind::Up(MouseButton::Left),
                    Some(ResentInfo::Button { kind: ResendKind::Release, source: MouseButton::Left, press_id: 1 })
                ),
                (
                    HookMouseKind::Down(MouseButton::Left),
                    Some(ResentInfo::Button { kind: ResendKind::Down, source: MouseButton::Left, press_id: 3 })
                ),
                (
                    HookMouseKind::Up(MouseButton::Left),
                    Some(ResentInfo::Button { kind: ResendKind::Release, source: MouseButton::Left, press_id: 3 })
                ),
            ]
        );

        for (idx, (kind, pt, extra)) in resent.into_iter().enumerate() {
            assert_eq!(
                engine.handle_mouse(inj_mouse(kind, pt.x, pt.y, 400 + idx as u32, extra), &mut host),
                HookDecision::Pass
            );
        }
    }

    #[test]
    fn queued_release_arriving_during_later_suppressed_press_keeps_both_intact() {
        // A: a queued Release arriving while a later Left press is waiting does not mark that
        // later press as up_passed (its timed-out Down still passes, and its Up passes).
        let (mut engine, tags, mut host) = base_engine(Trigger::Lr);
        queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100);
        let resent1 = take_resent_button_calls(&mut host);
        assert_eq!(resent1.len(), 2);

        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 200), &mut host),
            HookDecision::Suppress
        );
        for (idx, (kind, pt, extra)) in resent1.into_iter().enumerate() {
            assert_eq!(
                engine.handle_mouse(inj_mouse(kind, pt.x, pt.y, 210 + idx as u32, extra), &mut host),
                HookDecision::Pass
            );
        }
        host.take_calls();
        engine.on_poll_timeout(&mut host);
        let resent2 = take_resent_button_calls(&mut host);
        assert_eq!(resent2.len(), 1);
        let (kind2, pt2, extra2) = resent2[0];
        assert_eq!(
            tags.decode(extra2),
            Some(ResentInfo::Button {
                kind: ResendKind::Down,
                source: MouseButton::Left,
                press_id: 3,
            })
        );
        assert_eq!(
            engine.handle_mouse(inj_mouse(kind2, pt2.x, pt2.y, 410, extra2), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 420), &mut host),
            HookDecision::Pass
        );

        // B: a queued Release arriving during a later press preserves down_suppressed, so
        // init_state still suppresses that later press's lone physical Up.
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100);
        let resent1 = take_resent_button_calls(&mut host);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 200), &mut host),
            HookDecision::Suppress
        );
        for (idx, (kind, pt, extra)) in resent1.into_iter().enumerate() {
            assert_eq!(
                engine.handle_mouse(inj_mouse(kind, pt.x, pt.y, 210 + idx as u32, extra), &mut host),
                HookDecision::Pass
            );
        }
        engine.init_state(&mut host);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 10, 10, 250), &mut host),
            HookDecision::Suppress
        );
    }

    #[test]
    fn passed_physical_down_drops_earlier_queued_release_so_hold_is_not_broken() {
        use crate::program_list::ProgramList;

        let excluded_pt = Point { x: 100, y: 100 };
        let setup = || {
            let cfg = Config {
                first_trigger: Trigger::Lr,
                ..Config::default()
            };
            let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
            let engine = TriggerEngine::new(
                EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
                ResendTags::next_unique(),
            );
            let mut host = MockHost::new();
            host.excluded_points.push(excluded_pt);
            (engine, host)
        };

        // 1. Resent Down and Release arrive while a later physical press on an excluded window is
        // still held: both are dropped so the hold/drag is not released early.
        let (mut engine, mut host) = setup();
        queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100);
        let resent = take_resent_button_calls(&mut host);
        assert_eq!(resent.len(), 2);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 100, 100, 200), &mut host),
            HookDecision::Pass
        );
        for (idx, (kind, pt, extra)) in resent.into_iter().enumerate() {
            assert_eq!(
                engine.handle_mouse(inj_mouse(kind, pt.x, pt.y, 210 + idx as u32, extra), &mut host),
                HookDecision::Suppress
            );
        }
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 100, 100, 300), &mut host),
            HookDecision::Pass
        );

        // 2. Resent Down passed before the later physical press, then Release arrives while that
        // press is still held: Release is dropped so the hold stays intact until the physical Up.
        let (mut engine, mut host) = setup();
        queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100);
        let resent = take_resent_button_calls(&mut host);
        assert_eq!(resent.len(), 2);
        assert_eq!(
            engine.handle_mouse(
                inj_mouse(resent[0].0, resent[0].1.x, resent[0].1.y, 170, resent[0].2),
                &mut host
            ),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 100, 100, 200), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(
                inj_mouse(resent[1].0, resent[1].1.x, resent[1].1.y, 210, resent[1].2),
                &mut host
            ),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 100, 100, 300), &mut host),
            HookDecision::Pass
        );

        // 3. The later physical press already completed before the earlier resent Down and Release
        // arrive: both are dropped rather than replayed out of order.
        let (mut engine, mut host) = setup();
        queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100);
        let resent = take_resent_button_calls(&mut host);
        assert_eq!(resent.len(), 2);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 100, 100, 200), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::Left), 100, 100, 220), &mut host),
            HookDecision::Pass
        );
        for (idx, (kind, pt, extra)) in resent.into_iter().enumerate() {
            assert_eq!(
                engine.handle_mouse(inj_mouse(kind, pt.x, pt.y, 230 + idx as u32, extra), &mut host),
                HookDecision::Suppress
            );
        }
    }

    #[test]
    fn queued_releases_evict_oldest_past_limit_and_clean_up_on_dropped_release_and_hook_loss() {
        // 1. Beyond MAX_RELEASES_QUEUED, the oldest queued press is evicted while the newest 16
        // keep their clicks intact.
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        for i in 0..=MAX_RELEASES_QUEUED {
            queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100 + (i as u32) * 100);
        }
        let resent = take_resent_button_calls(&mut host);
        assert_eq!(resent.len(), (MAX_RELEASES_QUEUED + 1) * 2);
        for (idx, (kind, pt, extra)) in resent.into_iter().enumerate() {
            let expected = if idx < 2 {
                HookDecision::Suppress
            } else {
                HookDecision::Pass
            };
            assert_eq!(
                engine.handle_mouse(inj_mouse(kind, pt.x, pt.y, 5000 + idx as u32, extra), &mut host),
                expected
            );
        }

        // 2. When a Release is dropped (e.g. arrived without its Down passing), it is removed from
        // releases_queued so its Down arriving later is also dropped rather than left stuck down.
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100);
        let resent = take_resent_button_calls(&mut host);
        assert_eq!(resent.len(), 2);
        let (down_kind, down_pt, down_extra) = resent[0];
        let (rel_kind, rel_pt, rel_extra) = resent[1];
        assert_eq!(
            engine.handle_mouse(inj_mouse(rel_kind, rel_pt.x, rel_pt.y, 200, rel_extra), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(inj_mouse(down_kind, down_pt.x, down_pt.y, 210, down_extra), &mut host),
            HookDecision::Suppress
        );

        // 3. on_mouse_hook_lost keeps queued full clicks across multiple presses while dropping a
        // subsequent Down whose Release was never queued.
        let (mut engine, _tags, mut host) = base_engine(Trigger::Lr);
        queue_lr_wait_ended_by_x1(&mut engine, &mut host, 10, 10, 100);
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::Left), 10, 10, 200), &mut host),
            HookDecision::Suppress
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Down(MouseButton::X1), 10, 10, 220), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(phys_mouse(HookMouseKind::Up(MouseButton::X1), 10, 10, 240), &mut host),
            HookDecision::Pass
        );
        let resent = take_resent_button_calls(&mut host);
        assert_eq!(resent.len(), 3);

        engine.on_mouse_hook_lost(&mut host);
        assert_eq!(
            engine.handle_mouse(inj_mouse(resent[0].0, resent[0].1.x, resent[0].1.y, 300, resent[0].2), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(inj_mouse(resent[1].0, resent[1].1.x, resent[1].1.y, 310, resent[1].2), &mut host),
            HookDecision::Pass
        );
        assert_eq!(
            engine.handle_mouse(inj_mouse(resent[2].0, resent[2].1.x, resent[2].1.y, 320, resent[2].2), &mut host),
            HookDecision::Suppress
        );
    }

    // Remapping (as .NET RemapTests): the triggers are judged on the physical buttons, and what
    // passes is sent as the mapping makes it

    const NC: RemapTarget = RemapTarget::NoChange;
    const OFF: RemapTarget = RemapTarget::Disabled;

    const fn to(button: MouseButton) -> RemapTarget {
        RemapTarget::Button(button)
    }

    fn remap_engine_with(cfg: Config, targets: [RemapTarget; MouseButton::COUNT]) -> (TriggerEngine, ResendTags, MockHost) {
        let tags = ResendTags::next_unique();
        let mut engine = TriggerEngine::new(EngineConfig::from_config(&cfg, &CustomTableState::default()), tags);
        let mut host = MockHost::new();
        engine.set_remap(RemapConfig::new(true, targets), &mut host);
        assert_eq!(host.take_calls(), vec![]);
        (engine, tags, host)
    }

    fn remap_engine(trigger: Trigger, targets: [RemapTarget; MouseButton::COUNT]) -> (TriggerEngine, ResendTags, MockHost) {
        remap_engine_with(
            Config {
                first_trigger: trigger,
                accel_table: false,
                vertical_threshold: 5,
                horizontal_threshold: 5,
                vh_adjuster_mode: false,
                drag_threshold: 0,
                ..Config::default()
            },
            targets,
        )
    }

    const PT: Point = Point { x: 10, y: 20 };

    fn phys(engine: &mut TriggerEngine, host: &mut MockHost, kind: HookMouseKind, time: u32) -> HookDecision {
        engine.handle_mouse(phys_mouse(kind, PT.x, PT.y, time), host)
    }

    /// What the host was asked to send, passed to the hook as SendInput would (a click as its down
    /// and up): the hook's decisions
    fn feed_back(engine: &mut TriggerEngine, host: &mut MockHost, calls: &[HostCall]) -> Vec<HookDecision> {
        let mut decisions = Vec::new();
        for call in calls {
            let events: Vec<(HookMouseKind, Point, usize)> = match *call {
                HostCall::Down(b, p, extra) => vec![(HookMouseKind::Down(b), p, extra)],
                HostCall::Up(b, p, extra) => vec![(HookMouseKind::Up(b), p, extra)],
                HostCall::Click(b, p, extra) => vec![(HookMouseKind::Down(b), p, extra), (HookMouseKind::Up(b), p, extra)],
                _ => continue,
            };
            for (kind, p, extra) in events {
                decisions.push(engine.handle_mouse(inj_mouse(kind, p.x, p.y, 0, extra), host));
            }
        }
        decisions
    }

    #[test]
    fn remap_sends_a_button_as_its_target() {
        let (mut engine, tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X1), 100), HookDecision::Suppress);
        let down = host.take_calls();
        assert_eq!(down, vec![HostCall::Down(MouseButton::Middle, PT, tags.encode(ResendKind::Down, MouseButton::X1, 1))]);
        assert_eq!(feed_back(&mut engine, &mut host, &down), vec![HookDecision::Pass]);

        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 150), HookDecision::Suppress);
        let up = host.take_calls();
        assert_eq!(up, vec![HostCall::Up(MouseButton::Middle, PT, tags.encode(ResendKind::Release, MouseButton::X1, 1))]);
        assert_eq!(feed_back(&mut engine, &mut host, &up), vec![HookDecision::Pass]);

        // A button not remapped passes as it is
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Left), 200), HookDecision::Pass);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Left), 250), HookDecision::Pass);
        assert_eq!(host.take_calls(), vec![]);
    }

    #[test]
    fn remap_physical_up_before_the_sent_down_reaches_the_hook() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        phys(&mut engine, &mut host, Up(MouseButton::X1), 110);
        let calls = host.take_calls();
        assert!(matches!(calls.as_slice(), [HostCall::Down(MouseButton::Middle, ..), HostCall::Up(MouseButton::Middle, ..)]), "{calls:?}");
        // The click is whole
        assert_eq!(feed_back(&mut engine, &mut host, &calls), vec![HookDecision::Pass, HookDecision::Pass]);
    }

    #[test]
    fn remap_disabled_button_does_nothing() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, NC, OFF]);
        use HookMouseKind::{Down, Up};

        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X2), 100), HookDecision::Suppress);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X2), 150), HookDecision::Suppress);
        assert_eq!(host.take_calls(), vec![]);
    }

    #[test]
    fn remap_drag_trigger_is_judged_on_the_physical_button() {
        // Right and Middle swapped, RightDrag: Right still scrolls, its click is Middle's
        let (mut engine, tags, mut host) = remap_engine(Trigger::RightDrag, [NC, to(MouseButton::Middle), to(MouseButton::Right), NC, NC]);
        use HookMouseKind::{Down, Up};

        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Right), 100), HookDecision::Suppress);
        assert!(engine.is_scrolling());
        host.take_calls();
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Right), 150), HookDecision::Suppress);
        let calls = host.take_calls();
        assert!(calls.contains(&HostCall::Click(MouseButton::Middle, PT, tags.click_tag())), "{calls:?}");
        assert!(!calls.iter().any(|c| matches!(c, HostCall::Click(MouseButton::Right, ..))));

        // Dragged: it scrolls, no click
        phys(&mut engine, &mut host, Down(MouseButton::Right), 200);
        engine.on_raw_motion(0, 30, 210, &mut host);
        phys(&mut engine, &mut host, Up(MouseButton::Right), 250);
        let calls = host.take_calls();
        assert!(calls.iter().any(|c| matches!(c, HostCall::Wheel(_))));
        assert!(!calls.iter().any(|c| matches!(c, HostCall::Click(..))));

        // The middle button is Right
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Middle), 300), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert!(matches!(host.take_calls().as_slice(), [HostCall::Down(MouseButton::Right, ..)]));
    }

    #[test]
    fn remap_lr_trigger_resends_its_waiting_down_as_the_target() {
        // Left and Right swapped
        let (mut engine, tags, mut host) = remap_engine(Trigger::Lr, [to(MouseButton::Right), to(MouseButton::Left), NC, NC, NC]);
        use HookMouseKind::{Down, Up};

        // Timed out: the down resent as Right, the up too
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Left), 100), HookDecision::Suppress);
        host.take_calls();
        engine.on_poll_timeout(&mut host);
        let down = host.take_calls();
        assert_eq!(
            down,
            vec![HostCall::KillTimer, HostCall::Down(MouseButton::Right, PT, tags.encode(ResendKind::Down, MouseButton::Left, 1))]
        );
        assert_eq!(feed_back(&mut engine, &mut host, &down), vec![HookDecision::Pass]);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Left), 400), HookDecision::Suppress);
        let up = host.take_calls();
        assert_eq!(up, vec![HostCall::Up(MouseButton::Right, PT, tags.encode(ResendKind::Release, MouseButton::Left, 1))]);
        assert_eq!(feed_back(&mut engine, &mut host, &up), vec![HookDecision::Pass]);

        // The up before the resent down reaches the hook: the same, and the click is whole
        phys(&mut engine, &mut host, Down(MouseButton::Right), 500);
        engine.on_poll_timeout(&mut host);
        phys(&mut engine, &mut host, Up(MouseButton::Right), 800);
        let calls = host.take_calls();
        assert!(
            matches!(calls.as_slice(), [HostCall::SetTimer(_), HostCall::KillTimer, HostCall::Down(MouseButton::Left, ..), HostCall::Up(MouseButton::Left, ..)]),
            "{calls:?}"
        );
        assert_eq!(feed_back(&mut engine, &mut host, &calls), vec![HookDecision::Pass, HookDecision::Pass]);

        // Released within the wait: clicked as Right
        phys(&mut engine, &mut host, Down(MouseButton::Left), 900);
        phys(&mut engine, &mut host, Up(MouseButton::Left), 950);
        let calls = host.take_calls();
        assert!(calls.contains(&HostCall::Click(MouseButton::Right, PT, tags.click_tag())), "{calls:?}");

        // Both: scroll
        phys(&mut engine, &mut host, Down(MouseButton::Left), 1000);
        phys(&mut engine, &mut host, Down(MouseButton::Right), 1010);
        assert!(engine.is_scrolling());
    }

    #[test]
    fn remap_lr_trigger_disabled_waiting_button_sends_nothing() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::Lr, [OFF, NC, NC, to(MouseButton::Left), NC]);
        use HookMouseKind::{Down, Up};

        phys(&mut engine, &mut host, Down(MouseButton::Left), 100);
        engine.on_poll_timeout(&mut host);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Left), 400), HookDecision::Suppress);
        assert_eq!(host.take_calls(), vec![HostCall::SetTimer(200), HostCall::KillTimer]);

        // Released within the wait: no click
        phys(&mut engine, &mut host, Down(MouseButton::Left), 500);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Left), 550), HookDecision::Suppress);
        assert!(!host.take_calls().iter().any(|c| matches!(c, HostCall::Click(..))));
    }

    #[test]
    fn remap_does_not_change_send_middle_click() {
        let (mut engine, tags, mut host) = remap_engine_with(
            Config {
                first_trigger: Trigger::Middle,
                send_middle_click: true,
                ..Config::default()
            },
            [NC, NC, to(MouseButton::X1), NC, NC],
        );
        use HookMouseKind::Down;

        host.modifier_down = true;
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Middle), 100), HookDecision::Suppress);
        assert_eq!(host.take_calls(), vec![HostCall::Click(MouseButton::Middle, PT, tags.click_tag())]);
    }

    #[test]
    fn remap_held_button_is_released_when_the_pause_starts() {
        // The mouse hook is removed while paused: the button held as another is released at
        // once, as at the exit, not at its physical up (not seen)
        let (mut engine, tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        let down = host.take_calls();
        feed_back(&mut engine, &mut host, &down);
        engine.set_paused(true, &mut host);
        let release = HostCall::Up(MouseButton::Middle, host.cursor, tags.encode(ResendKind::Release, MouseButton::X1, 1));
        let calls = host.take_calls();
        assert!(calls.contains(&release), "{calls:?}");

        // Its X1 up passed while paused (no hook). Resumed, a new hook: no button held from before,
        // and the mapping applies again
        engine.set_paused(false, &mut host);
        host.take_calls();
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X1), 200), HookDecision::Suppress);
        assert!(matches!(host.take_calls().as_slice(), [HostCall::Down(MouseButton::Middle, ..)]));
        engine.shutdown(&mut host);
        assert!(matches!(host.take_calls().as_slice(), [HostCall::Up(MouseButton::Middle, ..)]));
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 250), HookDecision::Suppress);
    }

    #[test]
    fn remap_applied_releases_the_held_buttons_and_drops_their_ups() {
        let (mut engine, tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        let down = host.take_calls();
        feed_back(&mut engine, &mut host, &down);

        engine.set_remap(RemapConfig::default(), &mut host);
        let release = host.take_calls();
        assert_eq!(
            release,
            vec![HostCall::Up(MouseButton::Middle, host.cursor, tags.encode(ResendKind::Release, MouseButton::X1, 1))]
        );
        assert_eq!(feed_back(&mut engine, &mut host, &release), vec![HookDecision::Pass]);
        // Its X1 down never reached the application
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 150), HookDecision::Suppress);

        // Off now: as before remapping existed
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X1), 200), HookDecision::Pass);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 250), HookDecision::Pass);
        assert_eq!(host.take_calls(), vec![]);
    }

    #[test]
    fn remap_escape_and_a_click_release_a_held_button_its_up_missed_or_still_to_come() {
        use HookMouseKind::{Down, Up};

        for up_missed in [true, false] {
            let (mut engine, tags, mut host) = remap_engine(Trigger::Middle, [NC, NC, NC, to(MouseButton::Right), NC]);
            phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
            let down = host.take_calls();
            feed_back(&mut engine, &mut host, &down);

            host.escape_down = true;
            assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Left), 500), HookDecision::Pass);
            assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Left), 550), HookDecision::Pass);
            host.escape_down = false;
            let release = host.take_calls();
            assert_eq!(
                release,
                vec![HostCall::Up(MouseButton::Right, host.cursor, tags.encode(ResendKind::Release, MouseButton::X1, 1))]
            );
            assert_eq!(feed_back(&mut engine, &mut host, &release), vec![HookDecision::Pass]);

            if up_missed {
                // The next press is remapped as usual, nothing more released for the old one
                assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X1), 700), HookDecision::Suppress);
                let again = host.take_calls();
                assert!(matches!(again.as_slice(), [HostCall::Down(MouseButton::Right, ..)]), "{again:?}");
                feed_back(&mut engine, &mut host, &again);
                assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 750), HookDecision::Suppress);
                assert!(matches!(host.take_calls().as_slice(), [HostCall::Up(MouseButton::Right, ..)]));
            } else {
                // Its X1 down never reached the application
                assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 700), HookDecision::Suppress);
                assert_eq!(host.take_calls(), vec![]);
            }
        }
    }

    #[test]
    fn remap_lr_down_resent_as_another_button_is_released_by_init_state_but_not_by_a_trigger_change() {
        use HookMouseKind::{Down, Up};

        for by_init_state in [true, false] {
            let (mut engine, tags, mut host) =
                remap_engine(Trigger::Lr, [to(MouseButton::Middle), NC, to(MouseButton::Left), NC, NC]);
            assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Left), 100), HookDecision::Suppress);
            engine.on_poll_timeout(&mut host);
            let down = host.take_calls();
            assert_eq!(feed_back(&mut engine, &mut host, &down), vec![HookDecision::Pass]);
            let release = |at| HostCall::Up(MouseButton::Middle, at, tags.encode(ResendKind::Release, MouseButton::Left, 1));
            let sent = |host: &mut MockHost| -> Vec<HostCall> {
                host.take_calls().into_iter().filter(|c| matches!(c, HostCall::Up(..) | HostCall::Down(..))).collect()
            };

            if by_init_state {
                // Released at once, its physical up dropped
                engine.init_state(&mut host);
                assert_eq!(sent(&mut host), vec![release(host.cursor)]);
                assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Left), 400), HookDecision::Suppress);
                assert_eq!(sent(&mut host), vec![]);
            } else {
                // The mapping still applies with the new trigger: released at its physical up
                let cfg = Config {
                    first_trigger: Trigger::RightDrag,
                    ..Config::default()
                };
                engine.set_config(EngineConfig::from_config(&cfg, &CustomTableState::default()), &mut host);
                assert_eq!(engine.remap_state(), RemapState::Active);
                assert_eq!(sent(&mut host), vec![]);
                assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Left), 400), HookDecision::Suppress);
                assert_eq!(sent(&mut host), vec![release(PT)]);
            }
        }
    }

    #[test]
    fn remap_applied_while_a_button_is_held_as_it_is_passes_its_up() {
        let (mut engine, _tags, mut host) = base_engine(Trigger::RightDrag);
        use HookMouseKind::{Down, Up};

        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X1), 100), HookDecision::Pass);
        engine.set_remap(RemapConfig::new(true, [NC, NC, NC, to(MouseButton::Middle), NC]), &mut host);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 150), HookDecision::Pass);
        assert_eq!(host.take_calls(), vec![]);
    }

    #[test]
    fn remap_paused_by_a_trigger_that_takes_the_only_right_button() {
        // Right on the middle button only
        let (mut engine, tags, mut host) = remap_engine(Trigger::RightDrag, [NC, to(MouseButton::Middle), to(MouseButton::Right), NC, NC]);
        use HookMouseKind::{Down, Up};
        assert_eq!(engine.remap_state(), RemapState::Active);

        phys(&mut engine, &mut host, Down(MouseButton::Middle), 100);
        let down = host.take_calls();
        feed_back(&mut engine, &mut host, &down);

        let middle = Config {
            first_trigger: Trigger::Middle,
            ..Config::default()
        };
        engine.set_config(EngineConfig::from_config(&middle, &CustomTableState::default()), &mut host);
        assert_eq!(engine.remap_state(), RemapState::Paused(MouseButton::Middle));
        let calls = host.take_calls();
        assert!(
            calls.contains(&HostCall::Up(MouseButton::Right, host.cursor, tags.encode(ResendKind::Release, MouseButton::Middle, 1))),
            "{calls:?}"
        );
        // Its up, not passed as a lone middle up
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Middle), 150), HookDecision::Suppress);

        // Paused: the buttons are as they are (the middle button scrolls)
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Right), 200), HookDecision::Pass);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::Right), 250), HookDecision::Pass);
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Middle), 300), HookDecision::Suppress);
        assert!(engine.is_scrolling());
    }

    #[test]
    fn remap_releases_the_held_buttons_when_input_is_lost() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        host.take_calls();
        engine.on_input_lost(&mut host);
        assert!(matches!(host.take_calls().as_slice(), [HostCall::Up(MouseButton::Middle, ..)]));
        // Its up may have been missed: an up seen now is of a press made meanwhile, whose down
        // reached the application (as .NET, Windows.forgetPresses)
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 150), HookDecision::Pass);
        assert_eq!(host.take_calls(), vec![]);
    }

    #[test]
    fn remap_up_sent_late_after_a_physical_down_passed_still_releases_its_button() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Right), NC]);
        use HookMouseKind::{Down, Up};

        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        let down = host.take_calls();
        assert_eq!(feed_back(&mut engine, &mut host, &down), vec![HookDecision::Pass]);
        phys(&mut engine, &mut host, Up(MouseButton::X1), 150);
        // Its Right up still in the sender's queue when X1 is pressed again, the mapping turned
        // off (it passes)
        let up = host.take_calls();
        engine.set_remap(RemapConfig::default(), &mut host);
        assert_eq!(host.take_calls(), vec![]);
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X1), 160), HookDecision::Pass);
        // The Right up is not dropped: Right would stay pressed
        assert_eq!(feed_back(&mut engine, &mut host, &up), vec![HookDecision::Pass]);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 200), HookDecision::Pass);
    }

    #[test]
    fn remap_click_still_queued_when_a_physical_down_passes_is_not_lost() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        // Its Middle down and up both still in the sender's queue when X1 is pressed again, the
        // mapping turned off
        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        phys(&mut engine, &mut host, Up(MouseButton::X1), 110);
        let click = host.take_calls();
        engine.set_remap(RemapConfig::default(), &mut host);
        assert_eq!(host.take_calls(), vec![]);
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::X1), 120), HookDecision::Pass);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 130), HookDecision::Pass);
        // The Middle click is whole
        assert_eq!(feed_back(&mut engine, &mut host, &click), vec![HookDecision::Pass, HookDecision::Pass]);
    }

    #[test]
    fn remap_press_made_while_the_hook_was_lost_passes_its_up() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        let down = host.take_calls();
        feed_back(&mut engine, &mut host, &down);
        // Applied while held: its X1 up is to be dropped
        engine.set_remap(RemapConfig::default(), &mut host);
        let release = host.take_calls();
        feed_back(&mut engine, &mut host, &release);
        // The hook lost: X1 released and pressed again unseen (that down reached the application)
        engine.on_mouse_hook_lost(&mut host);
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 300), HookDecision::Pass);
    }

    #[test]
    fn remap_up_of_a_press_held_as_another_button_ends_the_lr_wait() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::Lr, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::{Down, Up};

        // Its Middle down not yet at the hook when Right starts the wait and X1 is released
        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        phys(&mut engine, &mut host, Down(MouseButton::Right), 110);
        host.take_calls();
        assert_eq!(phys(&mut engine, &mut host, Up(MouseButton::X1), 120), HookDecision::Suppress);
        let calls = host.take_calls();
        assert!(
            matches!(
                calls.as_slice(),
                [HostCall::KillTimer, HostCall::Down(MouseButton::Right, ..), HostCall::Up(MouseButton::Middle, ..)]
            ),
            "{calls:?}"
        );
    }

    #[test]
    fn remap_down_again_after_a_missed_up_releases_the_earlier_press_first() {
        let (mut engine, tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);
        use HookMouseKind::Down;

        phys(&mut engine, &mut host, Down(MouseButton::X1), 100);
        host.take_calls();
        phys(&mut engine, &mut host, Down(MouseButton::X1), 200);
        assert_eq!(
            host.take_calls(),
            vec![
                HostCall::Up(MouseButton::Middle, PT, tags.encode(ResendKind::Release, MouseButton::X1, 1)),
                HostCall::Down(MouseButton::Middle, PT, tags.encode(ResendKind::Down, MouseButton::X1, 2)),
            ]
        );
    }

    #[test]
    fn remap_lr_down_resent_as_another_button_is_released_by_the_next_down_after_a_missed_up() {
        // Left sent as Middle at the timeout, its Middle down passed, the Left up missed: the next
        // Left down releases that Middle first (as for a direct remap), nothing is left for the exit
        let (mut engine, tags, mut host) = remap_engine(Trigger::Lr, [to(MouseButton::Middle), NC, to(MouseButton::Left), NC, NC]);
        use HookMouseKind::Down;

        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Left), 100), HookDecision::Suppress);
        engine.on_poll_timeout(&mut host);
        let down = host.take_calls();
        assert_eq!(feed_back(&mut engine, &mut host, &down), vec![HookDecision::Pass]);

        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Left), 1000), HookDecision::Suppress);
        let calls = host.take_calls();
        assert_eq!(
            calls.first(),
            Some(&HostCall::Up(MouseButton::Middle, PT, tags.encode(ResendKind::Release, MouseButton::Left, 1)))
        );
        assert_eq!(feed_back(&mut engine, &mut host, &calls), vec![HookDecision::Pass]);

        engine.shutdown(&mut host);
        assert!(!host.take_calls().iter().any(|c| matches!(c, HostCall::Up(..) | HostCall::Down(..))));
    }

    #[test]
    fn remap_lr_down_resent_still_queued_when_the_pause_starts_is_released_at_once() {
        // Left sent as Right at the timeout, the pause turned on before the Right down is sent:
        // its Right up is queued at once (the sender sends neither while paused if the down was
        // not sent yet, see SenderWorker::is_sendable_while_paused), and nothing is sent at the
        // exit (an up alone would open a context menu)
        let (mut engine, tags, mut host) = remap_engine(Trigger::Lr, [to(MouseButton::Right), to(MouseButton::Left), NC, NC, NC]);
        use HookMouseKind::Down;

        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Left), 100), HookDecision::Suppress);
        engine.on_poll_timeout(&mut host);
        let down = host.take_calls();
        assert!(
            down.contains(&HostCall::Down(MouseButton::Right, PT, tags.encode(ResendKind::Down, MouseButton::Left, 1))),
            "{down:?}"
        );
        engine.set_paused(true, &mut host);
        let release = HostCall::Up(MouseButton::Right, host.cursor, tags.encode(ResendKind::Release, MouseButton::Left, 1));
        let calls = host.take_calls();
        assert!(calls.contains(&release), "{calls:?}");
        engine.set_paused(false, &mut host);
        host.take_calls();

        engine.shutdown(&mut host);
        assert!(!host.take_calls().iter().any(|c| matches!(c, HostCall::Up(..) | HostCall::Down(..))));
    }

    #[test]
    fn remap_applies_over_excluded_windows() {
        use crate::program_list::ProgramList;
        use HookMouseKind::Down;

        let cfg = Config {
            first_trigger: Trigger::RightDrag,
            ..Config::default()
        };
        let tags = ResendTags::next_unique();
        let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
        let mut engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher),
            tags,
        );
        let mut host = MockHost::new();
        host.exclude_all = true;
        engine.set_remap(RemapConfig::new(true, [NC, to(MouseButton::Middle), to(MouseButton::Right), NC, NC]), &mut host);

        // The drag trigger passes over it, as the middle button
        assert_eq!(phys(&mut engine, &mut host, Down(MouseButton::Right), 100), HookDecision::Suppress);
        assert!(!engine.is_scrolling());
        assert!(matches!(host.take_calls().as_slice(), [HostCall::Down(MouseButton::Middle, ..)]));
    }

    #[test]
    fn remap_releases_the_held_buttons_at_shutdown() {
        let (mut engine, _tags, mut host) = remap_engine(Trigger::RightDrag, [NC, NC, NC, to(MouseButton::Middle), NC]);

        phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::X1), 100);
        host.take_calls();
        engine.shutdown(&mut host);
        assert!(host.take_calls().iter().any(|c| matches!(c, HostCall::Up(MouseButton::Middle, ..))));
    }

    #[test]
    fn remap_does_nothing_while_off() {
        let (mut engine, _tags, mut host) = base_engine(Trigger::RightDrag);
        // Not enabled
        engine.set_remap(RemapConfig::new(false, [NC, NC, NC, to(MouseButton::Middle), NC]), &mut host);
        assert_eq!(engine.remap_state(), RemapState::Off);
        assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Down(MouseButton::X1), 100), HookDecision::Pass);
        assert_eq!(phys(&mut engine, &mut host, HookMouseKind::Up(MouseButton::X1), 150), HookDecision::Pass);
        assert_eq!(host.take_calls(), vec![]);
    }
}
