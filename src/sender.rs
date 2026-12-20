use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::ScrollAxis;
use crate::WheelEvent;
use crate::config::Trigger;

const DEFAULT_CLICK_DELAY: Duration = Duration::from_millis(10);
// Ups that could not be sent are tried again at this interval for as long as it takes (e.g. while
// the secure desktop of UAC is shown, SendInput fails): given up, the button would stay pressed.
const DEFAULT_RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// What a resent button event is, told in its dwExtraInfo (ResendTags)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResendKind {
    /// Nothing to tell of it: the click of the waiting button released at another point than its
    /// down (send_diff_point_click)
    Plain = 0,
    /// A down sent alone: resent (the pair wait ended with no pair), or sent as another button
    /// (remapped)
    Down = 1,
    /// The up of such a down: resent as its physical up was dropped as a lone up, or sent as
    /// another button
    Release = 2,
}

impl ResendKind {
    const fn from_bits(extra_info: usize) -> Option<Self> {
        match extra_info & KIND_MASK {
            0 => Some(Self::Plain),
            1 => Some(Self::Down),
            2 => Some(Self::Release),
            _ => None,
        }
    }
}

// The payload of a resent button event, below CLICK_TAG_BIT: its kind, the physical button it is
// for (its source: another button's events are sent for it when it is remapped), and its press
const KIND_MASK: usize = 0x03;
const SOURCE_SHIFT: u32 = 2;
const SOURCE_MASK: usize = 0x07 << SOURCE_SHIFT;
const PRESS_ID_SHIFT: u32 = 5;
pub const PRESS_ID_BITS: u32 = 11;
pub const PRESS_ID_MASK: u32 = (1 << PRESS_ID_BITS) - 1;
const PAYLOAD_MASK: usize = ((PRESS_ID_MASK as usize) << PRESS_ID_SHIFT) | SOURCE_MASK | KIND_MASK;
const CLICK_TAG_BIT: usize = 1 << 16;
const TAG_MASK: usize = !(PAYLOAD_MASK | CLICK_TAG_BIT);
const BASE_TAG_MARKER: usize = 0x4000_0000;

static NEXT_TAG_SEED: AtomicU32 = AtomicU32::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MouseButton {
    Left = 0,
    Right = 1,
    Middle = 2,
    X1 = 3,
    X2 = 4,
}

impl MouseButton {
    pub const COUNT: usize = 5;
    /// In the order of their index
    pub const ALL: [Self; Self::COUNT] = [Self::Left, Self::Right, Self::Middle, Self::X1, Self::X2];

    pub const fn index(self) -> usize {
        self as usize
    }

    /// The two buttons of a double trigger, pressed together
    pub const fn pair_from_trigger(trigger: Trigger) -> Option<[Self; 2]> {
        match trigger {
            Trigger::Lr | Trigger::Left | Trigger::Right => Some([Self::Left, Self::Right]),
            Trigger::Lx1 => Some([Self::Left, Self::X1]),
            Trigger::Lx2 => Some([Self::Left, Self::X2]),
            Trigger::Rx1 => Some([Self::Right, Self::X1]),
            Trigger::Rx2 => Some([Self::Right, Self::X2]),
            _ => None,
        }
    }

    pub const fn single_from_trigger(trigger: Trigger) -> Option<Self> {
        match trigger {
            Trigger::Middle => Some(Self::Middle),
            Trigger::X1 => Some(Self::X1),
            Trigger::X2 => Some(Self::X2),
            _ => None,
        }
    }

    pub const fn drag_from_trigger(trigger: Trigger) -> Option<Self> {
        match trigger {
            Trigger::LeftDrag => Some(Self::Left),
            Trigger::RightDrag => Some(Self::Right),
            Trigger::MiddleDrag => Some(Self::Middle),
            Trigger::X1Drag => Some(Self::X1),
            Trigger::X2Drag => Some(Self::X2),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResentInfo {
    Click,
    Button { kind: ResendKind, source: MouseButton, press_id: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResendTags {
    resend_tag: usize,
    resend_click_tag: usize,
}

impl ResendTags {
    pub fn next_unique() -> Self {
        let seed = NEXT_TAG_SEED.fetch_add(1, Ordering::Relaxed) as usize;
        let high = BASE_TAG_MARKER | ((seed & 0x0fff) << 17);
        Self {
            resend_tag: high,
            resend_click_tag: high | CLICK_TAG_BIT,
        }
    }

    pub const fn click_tag(self) -> usize {
        self.resend_click_tag
    }

    /// `source`: the physical button of the press it is for, whatever button it is sent as
    pub const fn encode(self, kind: ResendKind, source: MouseButton, press_id: u32) -> usize {
        self.resend_tag
            | (((press_id as usize) & (PRESS_ID_MASK as usize)) << PRESS_ID_SHIFT)
            | ((source as usize) << SOURCE_SHIFT)
            | kind as usize
    }

    pub const fn decode(self, extra_info: usize) -> Option<ResentInfo> {
        if extra_info == self.resend_click_tag {
            Some(ResentInfo::Click)
        } else if (extra_info & TAG_MASK) == self.resend_tag && (extra_info & CLICK_TAG_BIT) == 0 {
            match (ResendKind::from_bits(extra_info), source_of(extra_info)) {
                (Some(kind), Some(source)) => Some(ResentInfo::Button {
                    kind,
                    source,
                    press_id: press_id_of(extra_info),
                }),
                // Not of a kind or a button sent: not ours
                _ => None,
            }
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendPacket {
    Wheel {
        axis: ScrollAxis,
        delta: i32,
    },
    ButtonDown {
        button: MouseButton,
        point: Point,
        extra_info: usize,
    },
    ButtonUp {
        button: MouseButton,
        point: Point,
        extra_info: usize,
    },
}

pub trait SendSink: Send + 'static {
    fn send(&mut self, packet: SendPacket) -> bool;
}

#[derive(Clone, Copy, Debug)]
enum ButtonAction {
    Click {
        button: MouseButton,
        point: Point,
        extra_info: usize,
    },
    DiffPointClick {
        button: MouseButton,
        down_point: Point,
        up_point: Point,
        extra_info: usize,
    },
    Down {
        button: MouseButton,
        point: Point,
        extra_info: usize,
    },
    Up {
        button: MouseButton,
        point: Point,
        extra_info: usize,
    },
}

enum SenderMsg {
    Wheel { event: WheelEvent, generation: u64 },
    Button(ButtonAction),
    BeginClose,
    Close,
}

/// Pause and the generation of the wheel events that may be sent, set by the hook thread and read
/// by the sender when it sends a wheel event, as .NET (Windows.sendUnlessPaused): not queued
/// behind the wheel events, which would be sent before them (e.g. after Pause was turned on, or the
/// state was initialized). The end of a scroll does not change the generation: its wheel events
/// still queued are sent (TriggerEngine::reset).
#[derive(Default)]
struct SendGate {
    paused: AtomicBool,
    valid_generation: AtomicU64,
}

impl SendGate {
    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn allows_wheel(&self, generation: u64) -> bool {
        !self.is_paused() && self.valid_generation.load(Ordering::Acquire) == generation
    }
}

struct PendingUp {
    button: MouseButton,
    point: Point,
    extra_info: usize,
    due: Instant,
}

struct UnsentUp {
    button: MouseButton,
    point: Point,
    extra_info: usize,
    next_retry: Instant,
}

#[derive(Clone)]
pub struct InputSenderHandle {
    tx: mpsc::Sender<SenderMsg>,
    gate: Arc<SendGate>,
}

impl InputSenderHandle {
    pub fn send_wheel(&self, event: WheelEvent, generation: u64) {
        let _ = self.tx.send(SenderMsg::Wheel { event, generation });
    }

    pub fn send_click(&self, button: MouseButton, point: Point, extra_info: usize) {
        let _ = self.tx.send(SenderMsg::Button(ButtonAction::Click {
            button,
            point,
            extra_info,
        }));
    }

    pub fn send_diff_point_click(
        &self,
        button: MouseButton,
        down_point: Point,
        up_point: Point,
        extra_info: usize,
    ) {
        let _ = self.tx.send(SenderMsg::Button(ButtonAction::DiffPointClick {
            button,
            down_point,
            up_point,
            extra_info,
        }));
    }

    pub fn send_down(&self, button: MouseButton, point: Point, extra_info: usize) {
        let _ = self.tx.send(SenderMsg::Button(ButtonAction::Down {
            button,
            point,
            extra_info,
        }));
    }

    pub fn send_up(&self, button: MouseButton, point: Point, extra_info: usize) {
        let _ = self.tx.send(SenderMsg::Button(ButtonAction::Up {
            button,
            point,
            extra_info,
        }));
    }

    /// At once: the wheel events and the downs sent alone still queued are not sent any more (see
    /// SenderWorker::is_sendable_while_paused)
    pub fn set_paused(&self, paused: bool) {
        self.gate.paused.store(paused, Ordering::Release);
    }

    /// At once: the wheel events still queued for an earlier generation are not sent any more
    pub fn set_generation(&self, generation: u64) {
        self.gate.valid_generation.store(generation, Ordering::Release);
    }

    pub fn begin_close(&self) {
        let _ = self.tx.send(SenderMsg::BeginClose);
    }
}

pub struct InputSender {
    handle: InputSenderHandle,
    join: Option<JoinHandle<()>>,
}

impl InputSender {
    pub fn start(sink: impl SendSink) -> Self {
        Self::start_with_intervals(sink, DEFAULT_CLICK_DELAY, DEFAULT_RETRY_INTERVAL)
    }

    pub fn start_with_intervals(
        sink: impl SendSink,
        click_delay: Duration,
        retry_interval: Duration,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let gate = Arc::new(SendGate::default());
        let worker_gate = Arc::clone(&gate);
        let join = thread::Builder::new()
            .name("w10wheel-sender".to_owned())
            .spawn(move || run_sender_loop(rx, sink, worker_gate, click_delay, retry_interval))
            .expect("failed to spawn input sender thread");
        Self {
            handle: InputSenderHandle { tx, gate },
            join: Some(join),
        }
    }

    pub fn handle(&self) -> InputSenderHandle {
        self.handle.clone()
    }

    pub fn begin_close(&self) {
        self.handle.begin_close();
    }

    pub fn close(&mut self) {
        self.handle.begin_close();
        if let Some(join) = self.join.take() {
            let _ = self.handle.tx.send(SenderMsg::Close);
            let _ = join.join();
        }
    }
}

impl Drop for InputSender {
    fn drop(&mut self) {
        self.close();
    }
}

struct SenderWorker<S: SendSink> {
    sink: S,
    click_delay: Duration,
    retry_interval: Duration,
    gate: Arc<SendGate>,
    closing: bool,
    pending_up: Option<PendingUp>,
    button_queue: VecDeque<ButtonAction>,
    unsent_ups: VecDeque<UnsentUp>,
    last_down_sent: [Option<Instant>; MouseButton::COUNT],
    // The press of the last down sent alone (ResendKind::Down) that was sent, by its source button
    // (0: none), whatever button it was sent as (remapped): at exit the up sent for such a down
    // (ResendKind::Release) is sent only if that down was. One by source is enough: the actions
    // are done in their order, so an earlier press's up comes before a later press's down.
    sent_down_id: [u32; MouseButton::COUNT],
}

fn kind_of(extra_info: usize) -> Option<ResendKind> {
    ResendKind::from_bits(extra_info)
}

const fn press_id_of(extra_info: usize) -> u32 {
    ((extra_info >> PRESS_ID_SHIFT) & (PRESS_ID_MASK as usize)) as u32
}

/// The source of a resent button event sent as `button`
fn source_index(button: MouseButton, extra_info: usize) -> usize {
    source_of(extra_info).map_or(button.index(), MouseButton::index)
}

const fn source_of(extra_info: usize) -> Option<MouseButton> {
    match (extra_info & SOURCE_MASK) >> SOURCE_SHIFT {
        0 => Some(MouseButton::Left),
        1 => Some(MouseButton::Right),
        2 => Some(MouseButton::Middle),
        3 => Some(MouseButton::X1),
        4 => Some(MouseButton::X2),
        _ => None,
    }
}

impl<S: SendSink> SenderWorker<S> {
    fn new(sink: S, gate: Arc<SendGate>, click_delay: Duration, retry_interval: Duration) -> Self {
        Self {
            sink,
            click_delay,
            retry_interval,
            gate,
            closing: false,
            pending_up: None,
            button_queue: VecDeque::new(),
            unsent_ups: VecDeque::new(),
            last_down_sent: [None; MouseButton::COUNT],
            sent_down_id: [0; MouseButton::COUNT],
        }
    }

    /// At exit (closing: the hooks are being removed) only ups are sent, so that no button is
    /// left pressed: a down sent now would not be released by W10Wheel (its physical up may have
    /// come already). The up resent for a down resent alone is sent only if that down was, or it
    /// would be an up without a down (e.g. a right up opens a context menu). As .NET
    /// (Windows.isSendableAtExit).
    fn is_sendable_at_exit(&self, action: &ButtonAction) -> bool {
        match *action {
            ButtonAction::Up { .. } => self.is_sendable_up(action),
            _ => false,
        }
    }

    /// While paused the mouse hook is removed (see TriggerEngine::set_paused), as at the exit: a
    /// down sent alone (resent or remapped) still queued is not sent, as the hook that would drop
    /// it (its physical up passed already) is gone and nothing would release it. Its up is not
    /// sent either (see is_sendable_up). The clicks are whole: sent.
    fn is_sendable_while_paused(&self, action: &ButtonAction) -> bool {
        match *action {
            ButtonAction::Down { .. } => false,
            ButtonAction::Up { .. } => self.is_sendable_up(action),
            ButtonAction::Click { .. } | ButtonAction::DiffPointClick { .. } => true,
        }
    }

    /// The up resent for a down resent alone is sent only if that down was, or it would be an up
    /// without a down (e.g. a right up opens a context menu)
    fn is_sendable_up(&self, action: &ButtonAction) -> bool {
        match *action {
            ButtonAction::Up {
                button, extra_info, ..
            } => {
                kind_of(extra_info) != Some(ResendKind::Release)
                    || press_id_of(extra_info) == self.sent_down_id[source_index(button, extra_info)]
            }
            _ => false,
        }
    }

    /// true for Close
    fn handle_message(&mut self, msg: SenderMsg) -> bool {
        match msg {
            SenderMsg::Wheel { event, generation } => {
                // Pause and the generation as they are now, not when the event was queued
                if !self.closing && self.gate.allows_wheel(generation) {
                    let (axis, delta) = match event {
                        WheelEvent::Vertical(delta) => (ScrollAxis::Vertical, delta),
                        WheelEvent::Horizontal(delta) => (ScrollAxis::Horizontal, delta),
                    };
                    let _ = self.sink.send(SendPacket::Wheel { axis, delta });
                }
            }
            SenderMsg::Button(action) => {
                self.button_queue.push_back(action);
                self.drain_buttons();
            }
            SenderMsg::BeginClose => {
                // An up waiting for the click delay is still sent when it is due (process_deadlines)
                self.closing = true;
                self.drain_buttons();
            }
            SenderMsg::Close => return true,
        }
        false
    }

    /// At exit, the ups left are sent (see is_sendable_at_exit), each still at least the click
    /// delay after its down: tools that remap injected input may miss one sent sooner. No down is
    /// sent any more, so this waits for the click delay at most in all.
    fn finish(&mut self) {
        self.closing = true;
        self.drain_buttons();
        while let Some(pending) = &self.pending_up {
            thread::sleep(pending.due.saturating_duration_since(Instant::now()));
            self.process_deadlines(Instant::now());
        }
        self.process_deadlines(Instant::now());
    }

    fn drain_buttons(&mut self) {
        while self.pending_up.is_none() {
            let Some(action) = self.button_queue.pop_front() else {
                break;
            };
            self.execute_button_action(action);
        }
    }

    fn execute_button_action(&mut self, action: ButtonAction) {
        if self.closing && !self.is_sendable_at_exit(&action) {
            return;
        }
        if self.gate.is_paused() && !self.is_sendable_while_paused(&action) {
            return;
        }
        // Ups still unsent are sent first, in order. While some remain (SendInput keeps failing),
        // no other button is pressed, as in .NET: it could not be released either, and the old ups
        // would come after the new press. A down resent alone that is dropped here does not reach
        // the hook, which then drops its resent up too (an up for a down not passed).
        if !self.unsent_ups.is_empty() {
            self.retry_unsent_now();
        }
        if !self.unsent_ups.is_empty() && !matches!(action, ButtonAction::Up { .. }) {
            return;
        }

        match action {
            ButtonAction::Click {
                button,
                point,
                extra_info,
            } => {
                // Not sent: its up is not sent either, as .NET (Windows.sendBatch). Tried again
                // until it is sent, it would reach the application alone later (e.g. a right up
                // opens a context menu).
                if !self.send_down_now(button, point, extra_info) {
                    return;
                }
                if self.click_delay.is_zero() {
                    self.send_up_or_queue(button, point, extra_info);
                } else {
                    self.pending_up = Some(PendingUp {
                        button,
                        point,
                        extra_info,
                        due: Instant::now() + self.click_delay,
                    });
                }
            }
            ButtonAction::DiffPointClick {
                button,
                down_point,
                up_point,
                extra_info,
            } => {
                // As Click
                if !self.send_down_now(button, down_point, extra_info) {
                    return;
                }
                if self.click_delay.is_zero() {
                    self.send_up_or_queue(button, up_point, extra_info);
                } else {
                    self.pending_up = Some(PendingUp {
                        button,
                        point: up_point,
                        extra_info,
                        due: Instant::now() + self.click_delay,
                    });
                }
            }
            ButtonAction::Down {
                button,
                point,
                extra_info,
            } => {
                self.send_down_now(button, point, extra_info);
            }
            ButtonAction::Up {
                button,
                point,
                extra_info,
            } => {
                if !self.click_delay.is_zero()
                    && let Some(sent_at) = self.last_down_sent[button.index()]
                {
                    let due = sent_at + self.click_delay;
                    if due > Instant::now() {
                        self.pending_up = Some(PendingUp {
                            button,
                            point,
                            extra_info,
                            due,
                        });
                        return;
                    }
                }
                self.send_up_or_queue(button, point, extra_info);
            }
        }
    }

    /// false if it could not be sent (not tried again)
    fn send_down_now(&mut self, button: MouseButton, point: Point, extra_info: usize) -> bool {
        let sent = self.sink.send(SendPacket::ButtonDown {
            button,
            point,
            extra_info,
        });
        if sent {
            self.last_down_sent[button.index()] = Some(Instant::now());
            if kind_of(extra_info) == Some(ResendKind::Down) {
                self.sent_down_id[source_index(button, extra_info)] = press_id_of(extra_info);
            }
        }
        sent
    }

    fn send_up_or_queue(&mut self, button: MouseButton, point: Point, extra_info: usize) {
        self.last_down_sent[button.index()] = None;
        // After the ups unsent before it (of earlier presses): queued behind them
        if self.unsent_ups.is_empty() {
            if self.sink.send(SendPacket::ButtonUp {
                button,
                point,
                extra_info,
            }) {
                return;
            }
            if self.closing {
                // At exit an up is tried once
                return;
            }
        }
        {
            self.unsent_ups.push_back(UnsentUp {
                button,
                point,
                extra_info,
                next_retry: Instant::now() + self.retry_interval,
            });
        }
    }

    /// Sends the unsent ups in order, stopping at the first that fails again
    fn retry_unsent_now(&mut self) {
        let now = Instant::now();
        while let Some(entry) = self.unsent_ups.front() {
            let ok = self.sink.send(SendPacket::ButtonUp {
                button: entry.button,
                point: entry.point,
                extra_info: entry.extra_info,
            });
            if !ok {
                if !self.closing {
                    for entry in &mut self.unsent_ups {
                        entry.next_retry = now + self.retry_interval;
                    }
                } else {
                    // At exit they are tried once
                    self.unsent_ups.clear();
                }
                return;
            }
            self.unsent_ups.pop_front();
        }
    }

    fn process_deadlines(&mut self, now: Instant) {
        if let Some(pending) = &self.pending_up
            && now >= pending.due
        {
            let pending = self.pending_up.take().unwrap();
            self.send_up_or_queue(pending.button, pending.point, pending.extra_info);
            self.drain_buttons();
        }

        if let Some(first) = self.unsent_ups.front()
            && (self.closing || now >= first.next_retry)
        {
            self.retry_unsent_now();
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let pending = self.pending_up.as_ref().map(|p| p.due);
        pending.into_iter().chain(self.unsent_ups.iter().map(|e| e.next_retry)).min()
    }
}

fn run_sender_loop(
    rx: mpsc::Receiver<SenderMsg>,
    sink: impl SendSink,
    gate: Arc<SendGate>,
    click_delay: Duration,
    retry_interval: Duration,
) {
    let mut worker = SenderWorker::new(sink, gate, click_delay, retry_interval);

    loop {
        worker.process_deadlines(Instant::now());
        let deadline = worker.next_deadline();
        let recv_result = match deadline {
            Some(due) => {
                let wait = due.saturating_duration_since(Instant::now());
                rx.recv_timeout(wait)
            }
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };

        let close = match recv_result {
            Ok(msg) => worker.handle_message(msg),
            Err(RecvTimeoutError::Timeout) => {
                worker.process_deadlines(Instant::now());
                false
            }
            Err(RecvTimeoutError::Disconnected) => true,
        };
        if close {
            worker.finish();
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Keeps the packets sent; the first ups or downs cannot be sent (e.g. the secure desktop shown)
    #[derive(Default)]
    struct TestSink {
        packets: Vec<SendPacket>,
        fail_ups: usize,
        fail_downs: usize,
    }

    impl SendSink for TestSink {
        fn send(&mut self, packet: SendPacket) -> bool {
            let fail = match packet {
                SendPacket::ButtonUp { .. } => &mut self.fail_ups,
                SendPacket::ButtonDown { .. } => &mut self.fail_downs,
                SendPacket::Wheel { .. } => &mut 0,
            };
            if *fail > 0 {
                *fail -= 1;
                return false;
            }
            self.packets.push(packet);
            true
        }
    }

    /// The sender without its thread, and without the real time: what is sent to the handle stays
    /// queued (as while SendInput is slow) until the test has it handled, and the test tells when
    /// a deadline has come. The results do not depend on how fast the tests run.
    struct Bench {
        handle: InputSenderHandle,
        rx: mpsc::Receiver<SenderMsg>,
        worker: SenderWorker<TestSink>,
    }

    impl Bench {
        fn new(sink: TestSink) -> Self {
            // So long that no deadline comes by itself while a test runs
            let interval = Duration::from_secs(3600);
            let (tx, rx) = mpsc::channel();
            let gate = Arc::new(SendGate::default());
            Self {
                handle: InputSenderHandle { tx, gate: Arc::clone(&gate) },
                rx,
                worker: SenderWorker::new(sink, gate, interval, interval),
            }
        }

        /// The first message queued handled
        fn handle_one(&mut self) {
            let msg = self.rx.try_recv().expect("no message queued");
            assert!(!self.worker.handle_message(msg));
        }

        fn handle_queued(&mut self) {
            while let Ok(msg) = self.rx.try_recv() {
                assert!(!self.worker.handle_message(msg));
            }
        }

        /// The next deadline (the click delay of an up, or a retry) has come: false if none
        fn pass_deadline(&mut self) -> bool {
            let due = self.worker.next_deadline();
            if let Some(due) = due {
                self.worker.process_deadlines(due);
            }
            due.is_some()
        }

        /// As InputSender::close, with the click delays passed
        fn close(&mut self) {
            self.handle.begin_close();
            self.handle_queued();
            while self.pass_deadline() {}
            self.worker.finish();
        }

        fn sent(&self) -> &[SendPacket] {
            &self.worker.sink.packets
        }
    }

    #[test]
    fn resend_tags_encode_decode_without_collision() {
        let tags_a = ResendTags::next_unique();
        let tags_b = ResendTags::next_unique();
        assert_ne!(tags_a.click_tag(), tags_b.click_tag());

        assert_eq!(tags_a.decode(tags_a.click_tag()), Some(ResentInfo::Click));
        assert_eq!(tags_a.decode(tags_b.click_tag()), None);
        assert_eq!(tags_a.decode(0), None);
        assert_eq!(tags_a.decode(0x1234_5678), None);

        let down = tags_a.encode(ResendKind::Down, MouseButton::X2, 42);
        assert_eq!(
            tags_a.decode(down),
            Some(ResentInfo::Button {
                kind: ResendKind::Down,
                source: MouseButton::X2,
                press_id: 42
            })
        );
        let rel = tags_a.encode(ResendKind::Release, MouseButton::Right, PRESS_ID_MASK);
        assert_eq!(
            tags_a.decode(rel),
            Some(ResentInfo::Button {
                kind: ResendKind::Release,
                source: MouseButton::Right,
                press_id: PRESS_ID_MASK
            })
        );
        // The kind bits of no ResendKind (3): not ours
        assert_eq!(tags_a.decode(tags_a.encode(ResendKind::Plain, MouseButton::Left, 7) | 0x03), None);
        // The source bits of no button (5 to 7): not ours
        assert_eq!(tags_a.decode(tags_a.encode(ResendKind::Down, MouseButton::Left, 7) | (5 << 2)), None);
        assert_eq!(tags_a.decode(tags_a.encode(ResendKind::Down, MouseButton::Left, 7) | (7 << 2)), None);
    }

    #[test]
    fn queued_wheel_events_are_not_sent_after_pause_or_a_reset() {
        // Pause turned on while wheel events are still queued: none of them is sent
        let mut b = Bench::new(TestSink::default());
        b.handle.send_wheel(WheelEvent::Vertical(1), 0);
        b.handle.send_wheel(WheelEvent::Vertical(2), 0);
        b.handle.send_wheel(WheelEvent::Horizontal(3), 0);
        b.handle_one();
        b.handle.set_paused(true);
        b.handle_queued();
        b.handle.set_paused(false);
        b.close();
        assert_eq!(
            b.sent(),
            [SendPacket::Wheel {
                axis: ScrollAxis::Vertical,
                delta: 1,
            }]
        );

        // The state reset (a new generation) while its wheel events are queued: neither
        let mut b = Bench::new(TestSink::default());
        b.handle.send_wheel(WheelEvent::Vertical(1), 0);
        b.handle.send_wheel(WheelEvent::Vertical(2), 0);
        b.handle_one();
        b.handle.set_generation(1);
        b.handle.send_wheel(WheelEvent::Vertical(3), 1);
        b.close();
        assert_eq!(
            b.sent(),
            [
                SendPacket::Wheel {
                    axis: ScrollAxis::Vertical,
                    delta: 1,
                },
                SendPacket::Wheel {
                    axis: ScrollAxis::Vertical,
                    delta: 3,
                },
            ]
        );
    }

    #[test]
    fn queued_downs_sent_alone_and_their_ups_are_not_sent_while_paused() {
        let mut b = Bench::new(TestSink::default());
        let handle = b.handle.clone();
        let tags = ResendTags::next_unique();
        let point = Point { x: 1, y: 2 };
        let left_down = tags.encode(ResendKind::Down, MouseButton::Left, 1);
        let left_up = tags.encode(ResendKind::Release, MouseButton::Left, 1);
        // Remapped: X1 sent as Right
        let right_down = tags.encode(ResendKind::Down, MouseButton::X1, 2);
        let right_up = tags.encode(ResendKind::Release, MouseButton::X1, 2);
        handle.send_down(MouseButton::Left, point, left_down);
        handle.send_down(MouseButton::Right, point, right_down);
        handle.send_up(MouseButton::Left, point, left_up);
        handle.send_up(MouseButton::Right, point, right_up);
        handle.send_click(MouseButton::Middle, point, tags.click_tag());
        b.handle_one();
        handle.set_paused(true);
        b.handle_queued();
        // All sent before the close (which sends no click)
        while b.pass_deadline() {}

        let sent: Vec<(bool, MouseButton, usize)> = b
            .sent()
            .iter()
            .filter_map(|packet| match *packet {
                SendPacket::ButtonDown { button, extra_info, .. } => Some((true, button, extra_info)),
                SendPacket::ButtonUp { button, extra_info, .. } => Some((false, button, extra_info)),
                SendPacket::Wheel { .. } => None,
            })
            .collect();
        // The down sent before the pause has its up; the one still queued neither; the click is
        // whole
        assert_eq!(
            sent,
            vec![
                (true, MouseButton::Left, left_down),
                (false, MouseButton::Left, left_up),
                (true, MouseButton::Middle, tags.click_tag()),
                (false, MouseButton::Middle, tags.click_tag()),
            ]
        );
    }

    #[test]
    fn sender_drops_stale_or_paused_wheel_and_flushes_click_on_close() {
        let mut b = Bench::new(TestSink::default());
        let handle = b.handle.clone();
        let tags = ResendTags::next_unique();

        handle.set_generation(1);
        handle.send_wheel(WheelEvent::Vertical(-120), 0);
        handle.send_wheel(WheelEvent::Horizontal(60), 1);
        b.handle_queued();
        handle.set_paused(true);
        handle.send_wheel(WheelEvent::Vertical(240), 1);
        b.handle_queued();
        handle.set_paused(false);
        handle.send_click(
            MouseButton::Right,
            Point { x: 100, y: 200 },
            tags.click_tag(),
        );

        b.close();

        assert_eq!(
            b.sent(),
            [
                SendPacket::Wheel {
                    axis: ScrollAxis::Horizontal,
                    delta: 60,
                },
                SendPacket::ButtonDown {
                    button: MouseButton::Right,
                    point: Point { x: 100, y: 200 },
                    extra_info: tags.click_tag(),
                },
                SendPacket::ButtonUp {
                    button: MouseButton::Right,
                    point: Point { x: 100, y: 200 },
                    extra_info: tags.click_tag(),
                },
            ]
        );
    }

    #[test]
    fn a_click_whose_down_could_not_be_sent_sends_no_up() {
        let mut b = Bench::new(TestSink { fail_downs: 2, ..TestSink::default() });
        let tags = ResendTags::next_unique();
        let (at, to) = (Point { x: 1, y: 2 }, Point { x: 3, y: 4 });
        b.handle.send_click(MouseButton::Right, at, tags.click_tag());
        let plain = tags.encode(ResendKind::Plain, MouseButton::Left, 0);
        b.handle.send_diff_point_click(MouseButton::Left, at, to, plain);
        b.handle_queued();
        // Nothing sent, and nothing left to be sent later
        assert!(b.sent().is_empty());
        assert!(!b.pass_deadline());

        // The next click is whole
        let button = MouseButton::Middle;
        let extra_info = tags.click_tag();
        b.handle.send_click(button, at, extra_info);
        b.handle_queued();
        assert!(b.pass_deadline());
        assert_eq!(
            b.sent(),
            [
                SendPacket::ButtonDown { button, point: at, extra_info },
                SendPacket::ButtonUp { button, point: at, extra_info },
            ]
        );
    }

    /// Tells each packet sent; the first ups cannot be sent
    struct TellingSink {
        sent: mpsc::Sender<SendPacket>,
        fail_ups: usize,
    }

    impl SendSink for TellingSink {
        fn send(&mut self, packet: SendPacket) -> bool {
            if matches!(packet, SendPacket::ButtonUp { .. }) && self.fail_ups > 0 {
                self.fail_ups -= 1;
                return false;
            }
            self.sent.send(packet).is_ok()
        }
    }

    /// On the thread of the sender, in real time
    #[test]
    fn sender_retries_failed_button_up() {
        let (tx, sent) = mpsc::channel();
        let sink = TellingSink { sent: tx, fail_ups: 2 };
        let mut sender = InputSender::start_with_intervals(
            sink,
            Duration::from_millis(1),
            Duration::from_millis(5),
        );
        let handle = sender.handle();
        let tags = ResendTags::next_unique();

        handle.send_down(
            MouseButton::Left,
            Point { x: 10, y: 20 },
            tags.encode(ResendKind::Down, MouseButton::Left, 7),
        );
        handle.send_up(
            MouseButton::Left,
            Point { x: 12, y: 22 },
            tags.encode(ResendKind::Release, MouseButton::Left, 7),
        );

        // Before closing (an up is tried once at exit): waited for as long as it takes, the limit is
        // for a sender that does not send it at all
        let mut packets: Vec<SendPacket> =
            (0..2).map(|_| sent.recv_timeout(Duration::from_secs(60)).expect("not sent")).collect();
        sender.close();
        packets.extend(sent.try_iter());
        assert_eq!(
            packets,
            [
                SendPacket::ButtonDown {
                    button: MouseButton::Left,
                    point: Point { x: 10, y: 20 },
                    extra_info: tags.encode(ResendKind::Down, MouseButton::Left, 7),
                },
                SendPacket::ButtonUp {
                    button: MouseButton::Left,
                    point: Point { x: 12, y: 22 },
                    extra_info: tags.encode(ResendKind::Release, MouseButton::Left, 7),
                },
            ]
        );
    }

    #[test]
    fn sender_keeps_retrying_unsent_up_and_presses_nothing_else_meanwhile() {
        // Far more failures than the old limit (5 retries): the up must still be sent in the end.
        let mut b = Bench::new(TestSink { fail_ups: 20, ..TestSink::default() });
        let handle = b.handle.clone();
        let tags = ResendTags::next_unique();
        let left_down = tags.encode(ResendKind::Down, MouseButton::Left, 3);
        let left_up = tags.encode(ResendKind::Release, MouseButton::Left, 3);

        handle.send_down(MouseButton::Left, Point { x: 1, y: 1 }, left_down);
        handle.send_up(MouseButton::Left, Point { x: 1, y: 1 }, left_up);
        // While the up cannot be sent, no other button is pressed (it could not be released).
        handle.send_click(MouseButton::Right, Point { x: 2, y: 2 }, tags.click_tag());

        b.handle_queued();
        while b.worker.sink.fail_ups > 0 {
            let left = b.worker.sink.fail_ups;
            assert!(b.pass_deadline());
            assert!(b.worker.sink.fail_ups < left, "not tried again");
            assert_eq!(b.sent().len(), 1);
        }
        assert!(b.pass_deadline());
        assert_eq!(b.sent().len(), 2);
        handle.send_click(MouseButton::Right, Point { x: 3, y: 3 }, tags.click_tag());
        b.close();

        assert_eq!(
            b.sent(),
            [
                SendPacket::ButtonDown {
                    button: MouseButton::Left,
                    point: Point { x: 1, y: 1 },
                    extra_info: left_down,
                },
                SendPacket::ButtonUp {
                    button: MouseButton::Left,
                    point: Point { x: 1, y: 1 },
                    extra_info: left_up,
                },
                SendPacket::ButtonDown {
                    button: MouseButton::Right,
                    point: Point { x: 3, y: 3 },
                    extra_info: tags.click_tag(),
                },
                SendPacket::ButtonUp {
                    button: MouseButton::Right,
                    point: Point { x: 3, y: 3 },
                    extra_info: tags.click_tag(),
                },
            ]
        );
    }

    #[test]
    fn sender_sends_only_releasable_ups_at_exit() {
        let mut b = Bench::new(TestSink::default());
        let handle = b.handle.clone();
        let tags = ResendTags::next_unique();

        // Sent before exit: the left down resent alone (press 5)
        handle.send_down(MouseButton::Left, Point { x: 1, y: 1 }, tags.encode(ResendKind::Down, MouseButton::Left, 5));
        // A click in progress (its up waits for the click delay), then queued behind it
        handle.send_click(MouseButton::Middle, Point { x: 2, y: 2 }, tags.click_tag());
        handle.send_down(MouseButton::Right, Point { x: 3, y: 3 }, tags.encode(ResendKind::Down, MouseButton::Right, 6));
        handle.send_up(MouseButton::Right, Point { x: 3, y: 3 }, tags.encode(ResendKind::Release, MouseButton::Right, 6));
        handle.send_up(MouseButton::Left, Point { x: 1, y: 1 }, tags.encode(ResendKind::Release, MouseButton::Left, 5));
        b.close();

        assert_eq!(
            b.sent(),
            [
                SendPacket::ButtonDown {
                    button: MouseButton::Left,
                    point: Point { x: 1, y: 1 },
                    extra_info: tags.encode(ResendKind::Down, MouseButton::Left, 5),
                },
                SendPacket::ButtonDown {
                    button: MouseButton::Middle,
                    point: Point { x: 2, y: 2 },
                    extra_info: tags.click_tag(),
                },
                // The click in progress is completed (its down was sent)
                SendPacket::ButtonUp {
                    button: MouseButton::Middle,
                    point: Point { x: 2, y: 2 },
                    extra_info: tags.click_tag(),
                },
                // Not the right down (no press at exit), nor its up (an up without a down);
                // the left up is sent (its down was)
                SendPacket::ButtonUp {
                    button: MouseButton::Left,
                    point: Point { x: 1, y: 1 },
                    extra_info: tags.encode(ResendKind::Release, MouseButton::Left, 5),
                },
            ]
        );
    }

    /// Records when each packet is sent
    struct TimedSink(Arc<Mutex<Vec<(SendPacket, Instant)>>>);

    impl SendSink for TimedSink {
        fn send(&mut self, packet: SendPacket) -> bool {
            self.0.lock().unwrap().push((packet, Instant::now()));
            true
        }
    }

    #[test]
    fn an_up_at_exit_still_waits_for_the_click_delay_after_its_down() {
        let delay = Duration::from_millis(50);
        let tags = ResendTags::next_unique();
        let (button, point) = (MouseButton::Left, Point { x: 1, y: 1 });
        let down_info = tags.encode(ResendKind::Down, button, 5);
        let up_info = tags.encode(ResendKind::Release, button, 5);
        let click = tags.click_tag();

        type Case<'a> = (&'a str, &'a dyn Fn(&InputSenderHandle), usize, usize);
        let cases: [Case; 3] = [
            // Its up already waiting when the exit begins
            ("up before the exit", &|h| {
                h.send_down(button, point, down_info);
                h.send_up(button, point, up_info);
            }, down_info, up_info),
            // Released by the exit itself (TriggerEngine::shutdown)
            ("up at the exit", &|h| {
                h.send_down(button, point, down_info);
                h.begin_close();
                h.send_up(button, point, up_info);
            }, down_info, up_info),
            ("click", &|h| h.send_click(button, point, click), click, click),
        ];
        for (name, send, down_info, up_info) in cases {
            let sent = Arc::new(Mutex::new(Vec::new()));
            let mut sender =
                InputSender::start_with_intervals(TimedSink(Arc::clone(&sent)), delay, Duration::from_millis(20));
            send(&sender.handle());
            sender.close();

            let sent = sent.lock().unwrap();
            let packets: Vec<SendPacket> = sent.iter().map(|(packet, _)| *packet).collect();
            assert_eq!(
                packets,
                vec![
                    SendPacket::ButtonDown { button, point, extra_info: down_info },
                    SendPacket::ButtonUp { button, point, extra_info: up_info },
                ],
                "{name}"
            );
            let interval = sent[1].1 - sent[0].1;
            assert!(interval >= delay, "{name}: {interval:?}");
        }
    }

    #[test]
    fn sender_tells_the_ups_releasable_at_exit_by_their_source_button() {
        let mut b = Bench::new(TestSink::default());
        let handle = b.handle.clone();
        let tags = ResendTags::next_unique();
        let at = Point { x: 1, y: 1 };

        // X1 and X2 both remapped to Middle, held: their downs sent before exit
        handle.send_down(MouseButton::Middle, at, tags.encode(ResendKind::Down, MouseButton::X1, 5));
        handle.send_down(MouseButton::Middle, at, tags.encode(ResendKind::Down, MouseButton::X2, 6));
        // Their ups queued behind a click in progress at exit: both are sent (their downs were)
        handle.send_click(MouseButton::Left, at, tags.click_tag());
        handle.send_up(MouseButton::Middle, at, tags.encode(ResendKind::Release, MouseButton::X1, 5));
        handle.send_up(MouseButton::Middle, at, tags.encode(ResendKind::Release, MouseButton::X2, 6));
        b.close();

        let ups: Vec<usize> = b
            .sent()
            .iter()
            .filter_map(|p| match *p {
                SendPacket::ButtonUp { button: MouseButton::Middle, extra_info, .. } => Some(extra_info),
                _ => None,
            })
            .collect();
        assert_eq!(
            ups,
            vec![
                tags.encode(ResendKind::Release, MouseButton::X1, 5),
                tags.encode(ResendKind::Release, MouseButton::X2, 6),
            ]
        );
    }

    #[test]
    fn sender_serializes_diff_point_click_before_next_down() {
        let mut b = Bench::new(TestSink::default());
        let handle = b.handle.clone();
        let tags = ResendTags::next_unique();

        handle.send_diff_point_click(
            MouseButton::Left,
            Point { x: 1, y: 2 },
            Point { x: 3, y: 4 },
            tags.encode(ResendKind::Plain, MouseButton::Left, 0),
        );
        handle.send_down(
            MouseButton::Right,
            Point { x: 5, y: 6 },
            tags.encode(ResendKind::Down, MouseButton::Right, 1),
        );

        // The down waits for the up of the click
        b.handle_queued();
        assert_eq!(b.sent().len(), 1);
        assert!(b.pass_deadline());
        assert_eq!(
            b.sent(),
            [
                SendPacket::ButtonDown {
                    button: MouseButton::Left,
                    point: Point { x: 1, y: 2 },
                    extra_info: tags.encode(ResendKind::Plain, MouseButton::Left, 0),
                },
                SendPacket::ButtonUp {
                    button: MouseButton::Left,
                    point: Point { x: 3, y: 4 },
                    extra_info: tags.encode(ResendKind::Plain, MouseButton::Left, 0),
                },
                SendPacket::ButtonDown {
                    button: MouseButton::Right,
                    point: Point { x: 5, y: 6 },
                    extra_info: tags.encode(ResendKind::Down, MouseButton::Right, 1),
                },
            ]
        );
    }
}
