//! The input of the devices not used for scrolling (device_settings), told apart by Devices, as
//! .NET (DeviceFilter.fs): it does not reach the triggers. Their buttons and their moves pass, but
//! in scroll mode and during the double trigger's wait, where they are dropped: the cursor would
//! move away from the start of the scroll. The wheel always passes.
//!
//! The moves of scroll mode and of the wait are held back in the hook, suppressed: whose they are
//! is known only at the WM_INPUT of the next move, which comes after the hook. Decided then, all at
//! once (judge_held_moves): those of a device used for scrolling do what a move does, the others
//! nothing. Not one by one: several moves can come as one WM_INPUT.

use super::*;

/// What the hook does with a button
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// As without the devices
    Handle,
    /// Passed (remapped, not seen by the triggers)
    Pass,
    Drop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OtherPress {
    device: usize,
    /// Its down was dropped, else it passed
    dropped: bool,
}

/// Which device has each button pressed, on either side: one used for scrolling, or one that is
/// not. An up is that of its down, whatever has changed since: a dropped down with its up passed
/// would release a button not pressed in the application. Kept when the state is initialized
/// (Esc), forgotten with the presses of the hook.
#[derive(Debug, Default)]
pub(super) struct DevicePresses {
    of_scrolling: [Option<usize>; MouseButton::COUNT],
    of_others: [Option<OtherPress>; MouseButton::COUNT],
}

impl TriggerEngine {
    /// Whether the input of a button is still to be taken from the queue before the button is
    /// handled (on_raw_input, then handle_mouse): it tells its device
    pub fn wants_raw_input(&self, event: &HookMouseEvent) -> bool {
        let (btn, is_down) = match event.kind {
            HookMouseKind::Move => return false,
            HookMouseKind::Down(btn) => (btn, true),
            HookMouseKind::Up(btn) => (btn, false),
        };
        self.devices.is_matching() && !self.devices.has_record(btn, is_down, event.time, event.injected)
    }

    /// An input of Raw Input (WM_INPUT). The moves held back are decided by the device of a move,
    /// before it scrolls.
    pub fn on_raw_input(&mut self, mouse: RawMouse, time: u32, host: &mut impl TriggerHost) {
        if self.devices.is_always() {
            self.devices.received(&mouse, time, host);
            if self.devices.is_filtering() && mouse.is_move() {
                let scrolls = !self.devices.is_excluded(mouse.device);
                self.judge_held_moves(scrolls, host);
                if !scrolls {
                    return;
                }
            }
        }
        // Any relative move, as Java and .NET take it: also one with no device (injected by mouse
        // software or drivers). W10Wheel's own wheel events carry no move (0, 0: ignored).
        if !mouse.absolute {
            self.on_raw_motion(mouse.x, mouse.y, time, host);
        }
    }

    // The devices connected

    /// A device connected, or read again (refresh_devices). Its path is read here (fast).
    pub fn on_device_arrived(&mut self, device: usize, host: &mut impl TriggerHost) {
        if !self.devices.is_always() {
            return;
        }
        if let Some(path) = host.device_path(device) {
            // Another device, of the same hDevice
            if self.devices.path_of(device).is_some_and(|known| known != path) {
                self.on_device_removed(device, host);
            }
            self.devices.arrived(device, path, host);
        }
    }

    /// The hardware ID of a device was looked up (TriggerHost::look_up_device)
    pub fn on_device_id(&mut self, device: usize, path: String, id: Option<String>, host: &mut impl TriggerHost) {
        self.devices.id_found(device, path, id, host);
    }

    /// A device removed while its buttons are pressed: their ups do not come. What they hold would
    /// stay (the moves suppressed, a button sent for them pressed), and the other devices could not
    /// end it.
    pub fn on_device_removed(&mut self, device: usize, host: &mut impl TriggerHost) {
        if let Some(wait) = &mut self.pair_wait {
            wait.move_held = false;
            if wait.device == device {
                self.end_pair_wait(host);
            }
        }
        if let Some(scroll) = &mut self.scroll {
            scroll.held_moves = None;
            if scroll.devices.is_some_and(|devices| devices.contains(&device)) {
                self.exit_scroll(host);
            }
        }
        for btn in MouseButton::ALL {
            let i = btn.index();
            let of_scrolling = self.device_presses.of_scrolling[i].take_if(|by| *by == device);
            let of_others = self.device_presses.of_others[i].take_if(|press| press.device == device);
            if of_scrolling.is_some() || of_others.is_some_and(|press| !press.dropped) {
                self.release_button(btn, host);
            }
        }
        self.devices.removed(device, host);
    }

    /// The devices connected read again, in case an arrival or a removal was missed (e.g. asleep)
    pub fn refresh_devices(&mut self, host: &mut impl TriggerHost) {
        if !self.devices.is_always() {
            return;
        }
        if let Some(mice) = host.raw_mice() {
            for device in self.devices.handles() {
                if !mice.contains(&device) {
                    self.on_device_removed(device, host);
                }
            }
            for device in mice {
                self.on_device_arrived(device, host);
            }
        }
    }

    /// The devices are shown (the dialog), or not any more: they are told (TriggerHost::show_devices),
    /// also while paused. They are read again then, also if Raw Input was received always before.
    pub fn show_devices(&mut self, shown: bool, host: &mut impl TriggerHost) {
        self.devices.set_shown(shown);
        if !self.update_devices(host) && shown {
            self.refresh_devices(host);
        }
        self.devices.tell(host);
    }

    /// The settings of the devices changed by their dialog (whether one is used for scrolling, or
    /// deleted). Scroll mode and the double trigger's wait end: they were started with the devices
    /// as they were.
    pub fn set_device_settings(&mut self, devices: DeviceEntries, host: &mut impl TriggerHost) {
        self.end_wait_and_scroll(host);
        self.device_settings = devices;
        // The trigger takes the button of a device or not any more: its mapping may stop or work again
        self.update_maps(host);
    }

    /// The mappings and the settings of the devices read again (Reload): as both a change by their dialog
    /// and Apply (set_mappings), whatever changed (as .NET, Ctx.applyDevices)
    pub fn load_mappings(&mut self, remap: RemapConfig, devices: DeviceEntries, host: &mut impl TriggerHost) {
        self.end_wait_and_scroll(host);
        self.set_mappings(remap, devices, host);
    }

    fn end_wait_and_scroll(&mut self, host: &mut impl TriggerHost) {
        if let Some(wait) = self.pair_wait {
            self.end_pair_wait(host);
            self.resend_waiting_down(wait, host);
        }
        self.exit_scroll(host);
    }

    /// After a change of what needs Raw Input: true if the devices were read
    pub(super) fn update_devices(&mut self, host: &mut impl TriggerHost) -> bool {
        let is_always_now = self.devices.update(host);
        if is_always_now {
            self.refresh_devices(host);
        }
        is_always_now
    }

    /// Scroll mode starts: false if the input cannot be received, it does not then
    pub(super) fn start_scroll_input(&mut self, host: &mut impl TriggerHost) -> bool {
        self.devices.set_scrolling(true);
        self.update_devices(host);
        let received = self.devices.is_scrolling_received();
        self.devices.set_scrolling(received);
        received
    }

    // The moves

    /// Whether a move is held back: where it matters whose it is. Those that pass there pass (of
    /// other software, or at the point of the waiting down), and those of other software in scroll
    /// mode are handled as without the devices.
    pub(super) fn holds_move(&self, event: HookMouseEvent) -> bool {
        self.devices.is_filtering()
            && !event.injected
            && (self.scroll.is_some() || self.pair_wait.is_some_and(|wait| wait.point != event.point))
    }

    pub(super) fn hold_move(&mut self, point: Point) {
        if let Some(scroll) = &mut self.scroll {
            let (x, y) = scroll.drag_distance(point);
            let held = scroll.held_moves.get_or_insert_default();
            held.0 = held.0.saturating_add(x);
            held.1 = held.1.saturating_add(y);
        } else if let Some(wait) = &mut self.pair_wait {
            wait.move_held = true;
        }
    }

    /// `scrolls`: they are of a device used for scrolling
    fn judge_held_moves(&mut self, scrolls: bool, host: &mut impl TriggerHost) {
        if let Some(scroll) = &mut self.scroll {
            if let Some(distance) = scroll.held_moves.take()
                && scrolls
            {
                self.add_drag_move(distance, host);
            }
        } else if let Some(wait) = &mut self.pair_wait
            && std::mem::take(&mut wait.move_held)
            && scrolls
        {
            let wait = *wait;
            self.end_pair_wait(host);
            self.resend_waiting_down(wait, host);
        }
    }

    // The buttons

    /// Before anything else is done for a button: its device (0 if not known, or not told apart).
    /// The moves held back came before it: they are decided first (e.g. a drag, before the up of its
    /// trigger).
    pub(super) fn device_of_button(
        &mut self,
        btn: MouseButton,
        is_down: bool,
        time: u32,
        host: &mut impl TriggerHost,
    ) -> usize {
        if !self.devices.is_matching() {
            return 0;
        }
        let device = self.devices.take_device(btn, is_down, time);
        // Those whose WM_INPUT has not come
        let scrolls = !self.devices.is_excluded(self.devices.last_moved());
        self.judge_held_moves(scrolls, host);
        device
    }

    /// Also with no device told apart any more, while a button of one that was not used is pressed
    pub(super) fn action_of_button(
        &mut self,
        btn: MouseButton,
        is_down: bool,
        device: usize,
        host: &mut impl TriggerHost,
    ) -> Action {
        let is_pressed_by_others = self.device_presses.of_others.iter().any(Option::is_some);
        if self.paused || !(self.devices.is_matching() || is_pressed_by_others) {
            // The press before is over, whichever device it is of: the button would be released with
            // that device removed later, also pressed on another one then
            self.device_presses.of_scrolling[btn.index()] = None;
            Action::Handle
        } else if is_down {
            self.action_of_down(btn, device, host)
        } else {
            self.action_of_up(btn, device, host)
        }
    }

    fn action_of_down(&mut self, btn: MouseButton, device: usize, host: &mut impl TriggerHost) -> Action {
        let i = btn.index();
        if !self.devices.is_excluded(device) {
            self.device_presses.of_others[i] = None;
            self.device_presses.of_scrolling[i] = Some(device);
            return Action::Handle;
        }
        let dropped = self.scroll.is_some() || self.pair_wait.is_some();
        self.device_presses.of_others[i] = Some(OtherPress { device, dropped });
        if dropped {
            // The locked scroll mode ends by any button: else this device could not be used
            if self.is_released_scroll() {
                self.exit_scroll(host);
            }
            Action::Drop
        } else {
            self.device_presses.of_scrolling[i] = None;
            Action::Pass
        }
    }

    /// Of the side of its device, or of the other if the button is not pressed on it (the device was
    /// mistaken, or its setting changed)
    fn action_of_up(&mut self, btn: MouseButton, device: usize, host: &mut impl TriggerHost) -> Action {
        let i = btn.index();
        let presses = &mut self.device_presses;
        let is_of_others = match (presses.of_scrolling[i], presses.of_others[i]) {
            (Some(_), None) => false,
            (None, Some(_)) => true,
            _ => self.devices.is_excluded(device),
        };
        if !is_of_others {
            presses.of_scrolling[i] = None;
            return Action::Handle;
        }
        let dropped = presses.of_others[i].take().is_some_and(|press| press.dropped);
        // As the triggers do for their buttons
        if host.is_escape_down() {
            self.init_state(host);
        }
        if dropped { Action::Drop } else { Action::Pass }
    }

    /// The device that pressed a button has been removed: what W10Wheel sent for it is released
    /// (also a down resent as the button itself, released by the physical up otherwise, even if the
    /// state was initialized since), and what the triggers kept of it is forgotten
    fn release_button(&mut self, btn: MouseButton, host: &mut impl TriggerHost) {
        let point = host.cursor_pos().unwrap_or_default();
        self.up_owners.take(btn);
        if !self.release_remapped(btn, point, host) && self.tracker.press(btn).is_resent_down() {
            let press_id = self.tracker.current_press_id(btn);
            self.tracker.mark_release_queued(btn, press_id, false);
            host.send_up(btn, point, self.tags.encode(ResendKind::Release, btn, press_id));
        }
    }
}
