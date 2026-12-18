//! Which buttons each mouse trigger takes and how, for all the triggers and buttons, and the
//! double triggers (two buttons pressed together)

use super::*;
use HookDecision::{Pass, Suppress};
use HookMouseKind::{Down, Up};
use MouseButton::{Left, Right};

struct Bench {
    engine: TriggerEngine,
    host: MockHost,
}

impl Bench {
    fn new(trigger: Trigger) -> Self {
        let (engine, _tags, host) = base_engine(trigger);
        Self { engine, host }
    }

    fn event(&mut self, kind: HookMouseKind, x: i32, time: u32) -> HookDecision {
        self.engine.handle_mouse(phys_mouse(kind, x, 10, time), &mut self.host)
    }

    fn down(&mut self, button: MouseButton, time: u32) -> HookDecision {
        self.event(Down(button), 10, time)
    }

    fn up(&mut self, button: MouseButton, time: u32) -> HookDecision {
        self.event(Up(button), 10, time)
    }

    fn scrolling(&self) -> bool {
        self.engine.is_scrolling()
    }

    /// The buttons sent since the last call (true: a down), each passing the hook as it comes back
    fn sent(&mut self) -> Vec<(MouseButton, bool)> {
        let mut sent = Vec::new();
        for call in self.host.take_calls() {
            let events = match call {
                HostCall::Down(b, p, extra) => vec![(b, true, p, extra)],
                HostCall::Up(b, p, extra) => vec![(b, false, p, extra)],
                HostCall::Click(b, p, extra) => vec![(b, true, p, extra), (b, false, p, extra)],
                HostCall::DiffClick(b, down, up, extra) => vec![(b, true, down, extra), (b, false, up, extra)],
                _ => continue,
            };
            for (button, is_down, p, extra) in events {
                let kind = if is_down { Down(button) } else { Up(button) };
                let event = inj_mouse(kind, p.x, p.y, 0, extra);
                assert_eq!(self.engine.handle_mouse(event, &mut self.host), Pass, "{button:?} {is_down}");
                sent.push((button, is_down));
            }
        }
        sent
    }
}

/// What a short click of a button (down and up at one point, no move) does under a trigger
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// The wait of a double trigger: nothing at the down, the click resent at the up
    Waits,
    /// Not taken: the down and the up pass
    Passes,
    /// A single trigger: scroll mode from the down, locked by the quick up
    Scrolls,
    /// A drag trigger: scroll mode from the down, ended by the up with no drag, the click resent
    Drags,
}

#[test]
fn a_click_of_each_button_under_each_trigger() {
    use Kind::{Drags, Passes, Scrolls, Waits};

    // By button: left, right, middle, X1, X2
    let table = [
        (Trigger::Lr, [Waits, Waits, Passes, Passes, Passes]),
        (Trigger::Left, [Waits, Passes, Passes, Passes, Passes]),
        (Trigger::Right, [Passes, Waits, Passes, Passes, Passes]),
        (Trigger::Middle, [Passes, Passes, Scrolls, Passes, Passes]),
        (Trigger::X1, [Passes, Passes, Passes, Scrolls, Passes]),
        (Trigger::X2, [Passes, Passes, Passes, Passes, Scrolls]),
        (Trigger::LeftDrag, [Drags, Passes, Passes, Passes, Passes]),
        (Trigger::RightDrag, [Passes, Drags, Passes, Passes, Passes]),
        (Trigger::MiddleDrag, [Passes, Passes, Drags, Passes, Passes]),
        (Trigger::X1Drag, [Passes, Passes, Passes, Drags, Passes]),
        (Trigger::X2Drag, [Passes, Passes, Passes, Passes, Drags]),
        (Trigger::None, [Passes, Passes, Passes, Passes, Passes]),
    ];
    for (trigger, kinds) in table {
        for (button, kind) in MouseButton::ALL.into_iter().zip(kinds) {
            let click = vec![(button, true), (button, false)];
            // The down, scrolling after it, the up, scrolling after it, what was sent
            let expected = match kind {
                Waits => (Suppress, false, Suppress, false, click),
                Passes => (Pass, false, Pass, false, vec![]),
                Scrolls => (Suppress, true, Suppress, true, vec![]),
                Drags => (Suppress, true, Suppress, false, click),
            };
            let mut b = Bench::new(trigger);
            let down = b.down(button, 100);
            let after_down = b.scrolling();
            let up = b.up(button, 150);
            let after_up = b.scrolling();
            assert_eq!((down, after_down, up, after_up, b.sent()), expected, "{trigger:?}, {button:?}");
        }
    }
}

#[test]
fn the_double_triggers_by_the_order_of_their_buttons() {
    let pair = (Suppress, Suppress, true);
    // Not the trigger's own button first: it passes, and the other one waits
    let first_passes = (Pass, Suppress, false);
    for (trigger, first, second, expected) in [
        (Trigger::Lr, Left, Right, pair),
        (Trigger::Lr, Right, Left, pair),
        (Trigger::Left, Left, Right, pair),
        (Trigger::Left, Right, Left, first_passes),
        (Trigger::Right, Right, Left, pair),
        (Trigger::Right, Left, Right, first_passes),
    ] {
        let mut b = Bench::new(trigger);
        let downs = (b.down(first, 100), b.down(second, 150), b.scrolling());
        assert_eq!(downs, expected, "{trigger:?}, {first:?} then {second:?}");
    }
}
