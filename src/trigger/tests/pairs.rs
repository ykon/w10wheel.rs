//! Which buttons each mouse trigger takes and how, for all the triggers and buttons, and the
//! double triggers (two buttons pressed together)

use super::*;
use HookDecision::{Pass, Suppress};
use HookMouseKind::{Down, Up};
use MouseButton::{Left, Middle, Right, X1, X2};

struct Bench {
    engine: TriggerEngine,
    host: MockHost,
}

impl Bench {
    fn new(trigger: Trigger) -> Self {
        let (engine, _tags, host) = base_engine(trigger);
        Self { engine, host }
    }

    fn remapped(trigger: Trigger, targets: &[(MouseButton, RemapTarget)]) -> Self {
        let mut all = [NC; MouseButton::COUNT];
        for &(button, target) in targets {
            all[button.index()] = target;
        }
        let (engine, _tags, host) = remap_engine(trigger, all);
        Self { engine, host }
    }

    fn set_trigger(&mut self, trigger: Trigger) {
        let cfg = Config {
            first_trigger: trigger,
            ..Config::default()
        };
        self.engine
            .set_config(EngineConfig::from_config(&cfg, &CustomTableState::default()), &mut self.host);
    }

    fn time_out(&mut self) {
        self.engine.on_poll_timeout(&mut self.host);
    }

    /// The pair pressed, the second button at `time`: scroll mode
    fn start(&mut self, first: MouseButton, second: MouseButton, time: u32) {
        assert_eq!(self.down(first, time - 50), Suppress);
        assert_eq!(self.down(second, time), Suppress);
        assert!(self.scrolling());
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
        (Trigger::Lx1, [Waits, Passes, Passes, Waits, Passes]),
        (Trigger::Lx2, [Waits, Passes, Passes, Passes, Waits]),
        (Trigger::Rx1, [Passes, Waits, Passes, Waits, Passes]),
        (Trigger::Rx2, [Passes, Waits, Passes, Passes, Waits]),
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
        assert_eq!(trigger.is_double(), MouseButton::pair_from_trigger(trigger).is_some(), "{trigger:?}");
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
        (Trigger::Lx1, Left, X1, pair),
        (Trigger::Lx1, X1, Left, pair),
        (Trigger::Lx2, Left, X2, pair),
        (Trigger::Lx2, X2, Left, pair),
        (Trigger::Rx1, Right, X1, pair),
        (Trigger::Rx1, X1, Right, pair),
        (Trigger::Rx2, Right, X2, pair),
        (Trigger::Rx2, X2, Right, pair),
    ] {
        let mut b = Bench::new(trigger);
        let downs = (b.down(first, 100), b.down(second, 150), b.scrolling());
        assert_eq!(downs, expected, "{trigger:?}, {first:?} then {second:?}");
    }
}

// LX1, LX2, RX1 and RX2 (as the tests of .NET, XPairTriggerTests)

struct Case {
    trigger: Trigger,
    lr: MouseButton,
    x: MouseButton,
    /// The other of the left and right buttons, and the other X button
    other: MouseButton,
    other_x: MouseButton,
}

impl Case {
    fn pair(&self) -> [MouseButton; 2] {
        [self.lr, self.x]
    }

    /// The pair in both orders
    fn orders(&self) -> [(MouseButton, MouseButton); 2] {
        [(self.lr, self.x), (self.x, self.lr)]
    }

    fn others(&self) -> [MouseButton; 3] {
        [self.other, Middle, self.other_x]
    }
}

const CASES: [Case; 4] = [
    Case { trigger: Trigger::Lx1, lr: Left, x: X1, other: Right, other_x: X2 },
    Case { trigger: Trigger::Lx2, lr: Left, x: X2, other: Right, other_x: X1 },
    Case { trigger: Trigger::Rx1, lr: Right, x: X1, other: Left, other_x: X2 },
    Case { trigger: Trigger::Rx2, lr: Right, x: X2, other: Left, other_x: X1 },
];

#[test]
fn x_pair_scroll_ends_at_the_second_up_or_is_locked_until_a_down() {
    for c in CASES {
        for (first, second) in c.orders() {
            let mut b = Bench::new(c.trigger);
            b.start(first, second, 150);
            assert_eq!(b.up(first, 200), Suppress);
            assert!(b.scrolling());
            assert_eq!(b.up(second, 500), Suppress);
            assert!(!b.scrolling());

            // Within the locktime: locked, another button's down ends it
            b.start(first, second, 1050);
            b.up(second, 1100);
            b.up(first, 1150);
            assert!(b.scrolling());
            assert_eq!(b.down(c.other, 1500), Suppress);
            assert!(!b.scrolling());
            assert_eq!(b.up(c.other, 1550), Suppress);
            assert_eq!(b.sent(), []);

            // Locked, the pair pressed again: the first down ends the scroll, and the second waits:
            // the first's up does not end its wait, its click is resent (as the LR trigger)
            b.start(first, second, 2050);
            b.up(second, 2100);
            b.up(first, 2150);
            assert!(b.scrolling());
            assert_eq!(b.down(first, 2500), Suppress);
            assert!(!b.scrolling());
            assert_eq!(b.down(second, 2550), Suppress);
            assert_eq!(b.up(first, 2600), Suppress);
            assert_eq!(b.sent(), []);
            assert_eq!(b.up(second, 2650), Suppress);
            assert_eq!(b.sent(), [(second, true), (second, false)]);
        }
    }
}

#[test]
fn x_pair_button_alone_is_resent() {
    for c in CASES {
        for button in c.pair() {
            // Timed out
            let mut b = Bench::new(c.trigger);
            assert_eq!(b.down(button, 100), Suppress);
            b.time_out();
            assert_eq!(b.sent(), [(button, true)]);
            assert_eq!(b.up(button, 400), Pass);

            // Moved
            let mut b = Bench::new(c.trigger);
            assert_eq!(b.down(button, 100), Suppress);
            assert_eq!(b.event(HookMouseKind::Move, 12, 120), Suppress);
            assert_eq!(b.sent(), [(button, true)]);
            assert_eq!(b.event(HookMouseKind::Move, 14, 130), Pass);
            assert_eq!(b.event(Up(button), 14, 200), Pass);

            // Released at another point with no move seen
            let mut b = Bench::new(c.trigger);
            assert_eq!(b.down(button, 100), Suppress);
            assert_eq!(b.event(Up(button), 20, 150), Suppress);
            assert_eq!(b.sent(), [(button, true), (button, false)]);

            // Another button pressed: it passes
            for n in c.others() {
                let mut b = Bench::new(c.trigger);
                assert_eq!(b.down(button, 100), Suppress);
                assert_eq!(b.down(n, 120), Pass);
                assert_eq!(b.sent(), [(button, true)]);
                assert_eq!(b.up(n, 150), Pass);
                assert_eq!(b.up(button, 200), Pass);
                assert_eq!(b.sent(), []);
                assert!(!b.scrolling());
            }
        }
    }
}

/// `button`'s down resent alone (timed out), still pressed
fn resent_alone(trigger: Trigger, button: MouseButton) -> Bench {
    let mut b = Bench::new(trigger);
    assert_eq!(b.down(button, 100), Suppress);
    b.time_out();
    assert_eq!(b.sent(), [(button, true)]);
    b
}

/// The up of a down that passed as it was ends the wait instead:
/// an_up_whose_down_passed_ends_the_lr_wait_and_passes_as_it_is
#[test]
fn the_up_of_a_resent_down_passes_and_the_wait_of_the_other_button_goes_on() {
    let lr = [(Trigger::Lr, Left, Right), (Trigger::Lr, Right, Left)];
    let x_pairs = CASES.iter().flat_map(|c| c.orders().map(|(first, second)| (c.trigger, first, second)));
    for (trigger, resent, waiting) in lr.into_iter().chain(x_pairs) {
        // The wait times out in its turn
        let mut b = resent_alone(trigger, resent);
        assert_eq!(b.down(waiting, 1000), Suppress);
        assert_eq!(b.up(resent, 1050), Pass);
        assert_eq!(b.sent(), [], "{trigger:?} {resent:?}");
        b.time_out();
        assert_eq!(b.sent(), [(waiting, true)]);
        assert!(!b.scrolling());

        // Pressed again within it: the pair
        let mut b = resent_alone(trigger, resent);
        assert_eq!(b.down(waiting, 1000), Suppress);
        assert_eq!(b.up(resent, 1050), Pass);
        assert_eq!(b.down(resent, 1100), Suppress);
        assert!(b.scrolling());
        assert_eq!(b.sent(), []);
    }

    // The trigger changed after the resend: the button is not of the new pair
    for (trigger, resent, new_trigger, waiting) in [
        (Trigger::Lr, Left, Trigger::Rx1, X1),
        (Trigger::Lr, Right, Trigger::Lx2, Left),
        (Trigger::Lx1, X1, Trigger::Lr, Right),
    ] {
        let mut b = resent_alone(trigger, resent);
        b.set_trigger(new_trigger);
        assert_eq!(b.down(waiting, 1000), Suppress);
        assert_eq!(b.up(resent, 1050), Pass);
        assert_eq!(b.sent(), [], "{trigger:?} {resent:?} {new_trigger:?}");
        b.time_out();
        assert_eq!(b.sent(), [(waiting, true)]);
        assert!(!b.scrolling());
    }
}

#[test]
fn x_pair_other_buttons_pass_during_its_pressed_scroll() {
    for c in CASES {
        for n in c.others() {
            let mut b = Bench::new(c.trigger);
            b.start(c.lr, c.x, 150);
            assert_eq!(b.down(n, 200), Pass);
            assert_eq!(b.up(n, 250), Pass);
            assert!(b.scrolling());

            // Its down ended an earlier locked scroll, so its up is the trigger's: it is not
            // counted as an up of the pair, nor its next down (the up missed) as one of it
            for up_missed in [false, true] {
                let mut b = Bench::new(c.trigger);
                b.start(c.lr, c.x, 150);
                b.up(c.lr, 200);
                b.up(c.x, 250);
                assert_eq!(b.down(n, 500), Suppress);
                assert!(!b.scrolling());
                b.start(c.lr, c.x, 650);
                if up_missed {
                    assert_eq!(b.down(n, 900), Pass);
                } else {
                    assert_eq!(b.up(n, 900), Suppress);
                }
                assert!(b.scrolling());
                assert_eq!(b.up(c.lr, 950), Suppress);
                assert!(b.scrolling());
                assert_eq!(b.up(c.x, 1000), Suppress);
                assert!(!b.scrolling());
                assert_eq!(b.sent(), []);
            }
        }
    }
}

#[test]
fn x_pair_trigger_changed() {
    for c in CASES {
        // Waiting: its down is not resent, its up is suppressed
        let mut b = Bench::new(c.trigger);
        assert_eq!(b.down(c.x, 100), Suppress);
        b.set_trigger(Trigger::Lr);
        b.time_out();
        assert_eq!(b.up(c.x, 500), Suppress);
        assert_eq!(b.sent(), []);

        // Its down resent: its up passes
        let mut b = Bench::new(c.trigger);
        assert_eq!(b.down(c.x, 100), Suppress);
        b.time_out();
        assert_eq!(b.sent(), [(c.x, true)]);
        b.set_trigger(Trigger::Lr);
        assert_eq!(b.up(c.x, 400), Pass);

        // Its down resent but still queued at its up: its up is resent after it, the click whole
        for button in c.pair() {
            for trigger in [Trigger::Lr, Trigger::Middle, Trigger::RightDrag, Trigger::None] {
                let mut b = Bench::new(c.trigger);
                assert_eq!(b.down(button, 100), Suppress);
                b.time_out();
                b.set_trigger(trigger);
                assert_eq!(b.up(button, 400), Suppress);
                assert_eq!(b.sent(), [(button, true), (button, false)], "{button:?} {trigger:?}");
            }
        }

        // Scrolling: ended, both ups suppressed
        let mut b = Bench::new(c.trigger);
        b.start(c.lr, c.x, 150);
        b.set_trigger(Trigger::Middle);
        assert!(!b.scrolling());
        assert_eq!(b.up(c.lr, 200), Suppress);
        assert_eq!(b.up(c.x, 250), Suppress);
        assert_eq!(b.sent(), []);
    }
}

#[test]
fn x_pair_button_pressed_again_with_its_up_missed() {
    for c in CASES {
        for (button, partner) in c.orders() {
            // In the scroll: it ends it, both ups suppressed
            let mut b = Bench::new(c.trigger);
            b.start(c.lr, c.x, 150);
            assert_eq!(b.down(button, 300), Suppress);
            assert!(!b.scrolling());
            assert_eq!(b.up(button, 350), Suppress);
            assert_eq!(b.up(partner, 400), Suppress);
            assert_eq!(b.sent(), []);
            b.start(button, partner, 550);

            // In the wait: it starts again from it
            let mut b = Bench::new(c.trigger);
            assert_eq!(b.down(button, 100), Suppress);
            b.start(button, partner, 200);
            assert_eq!(b.sent(), []);
        }
    }
}

#[test]
fn x_pair_button_passes_over_an_excluded_window() {
    use crate::program_list::ProgramList;

    for c in CASES {
        for button in c.pair() {
            let cfg = Config {
                first_trigger: c.trigger,
                ..Config::default()
            };
            let matcher = ProgramList::from_lines(["C:\\Games\\game.exe"]).to_matcher();
            let config = EngineConfig::from_config(&cfg, &CustomTableState::default()).with_exclusions(matcher);
            let mut b = Bench {
                engine: TriggerEngine::new(config, ResendTags::next_unique()),
                host: MockHost::new(),
            };
            b.host.excluded_points.push(Point { x: 100, y: 10 });
            assert_eq!(b.event(Down(button), 100, 100), Pass);
            assert_eq!(b.event(Up(button), 100, 150), Pass);
            assert_eq!(b.sent(), []);
            b.start(c.lr, c.x, 250);
        }
    }
}

#[test]
fn x_pair_wait_is_canceled_by_the_resets() {
    for c in CASES {
        for button in c.pair() {
            // The up whose down reached no application is suppressed
            let mut b = Bench::new(c.trigger);
            assert_eq!(b.down(button, 100), Suppress);
            b.engine.init_state(&mut b.host);
            b.time_out();
            assert_eq!(b.up(button, 200), Suppress);
            assert_eq!(b.sent(), []);

            // The press is forgotten: its up passes
            for paused in [true, false] {
                let mut b = Bench::new(c.trigger);
                assert_eq!(b.down(button, 100), Suppress);
                if paused {
                    b.engine.set_paused(true, &mut b.host);
                } else {
                    b.engine.on_input_lost(&mut b.host);
                }
                b.time_out();
                assert_eq!(b.up(button, 200), Pass);
                assert_eq!(b.sent(), []);
            }
        }
    }
}

#[test]
fn x_pair_ends_the_keyboard_scroll() {
    for c in CASES {
        for (first, second) in c.orders() {
            let cfg = Config {
                first_trigger: c.trigger,
                keyboard_hook: true,
                target_vk_code: TriggerKey::VkLmenu,
                ..Config::default()
            };
            let mut b = Bench {
                engine: TriggerEngine::new(
                    EngineConfig::from_config(&cfg, &CustomTableState::default()),
                    ResendTags::next_unique(),
                ),
                host: MockHost::new(),
            };
            let vk = TriggerKey::VkLmenu.vk_code();
            assert_eq!(b.engine.handle_key(key(vk, KeyAction::Down, 100), &mut b.host), Suppress);
            assert!(b.scrolling());
            assert_eq!(b.down(first, 150), Suppress);
            assert_eq!(b.down(second, 200), Suppress);
            assert!(!b.scrolling());
            assert_eq!(b.up(first, 250), Suppress);
            assert_eq!(b.up(second, 300), Suppress);
            assert_eq!(b.engine.handle_key(key(vk, KeyAction::Up, 350), &mut b.host), Suppress);
            assert_eq!(b.sent(), []);
        }
    }
}

#[test]
fn x_pair_by_the_poll_timeout_though_the_timer_is_late() {
    for c in CASES {
        for (first, second) in c.orders() {
            let mut b = Bench::new(c.trigger);
            assert_eq!(b.down(first, 100), Suppress);
            assert_eq!(b.down(second, 300), Suppress);
            assert!(b.scrolling());
            assert_eq!(b.sent(), []);

            // 1 ms later: the second waits itself
            let mut b = Bench::new(c.trigger);
            assert_eq!(b.down(first, 100), Suppress);
            assert_eq!(b.down(second, 301), Suppress);
            assert!(!b.scrolling());
            assert_eq!(b.sent(), [(first, true)]);
            b.time_out();
            assert_eq!(b.sent(), [(second, true)]);
            assert_eq!(b.up(first, 700), Pass);
            assert_eq!(b.up(second, 720), Pass);
        }
    }
}

#[test]
fn x_pair_whose_scroll_cannot_start_is_resent() {
    for c in CASES {
        for (first, second) in c.orders() {
            let mut b = Bench::new(c.trigger);
            b.host.raw_input_fails = true;
            assert_eq!(b.down(first, 100), Suppress);
            assert_eq!(b.down(second, 120), Suppress);
            assert!(!b.scrolling());
            assert_eq!(b.sent(), [(first, true), (second, true)]);
            assert_eq!(b.up(second, 200), Pass);
            assert_eq!(b.up(first, 220), Pass);
            assert_eq!(b.sent(), []);
            b.host.raw_input_fails = false;
            b.start(first, second, 350);
        }
    }
}

/// The X button, sent as `target` at the timeout, still pressed
fn held_as(c: &Case, target: MouseButton, others: &[(MouseButton, RemapTarget)]) -> Bench {
    let mut targets = vec![(c.x, to(target))];
    targets.extend_from_slice(others);
    let mut b = Bench::remapped(c.trigger, &targets);
    assert_eq!(b.down(c.x, 100), Suppress);
    b.time_out();
    assert_eq!(b.sent(), [(target, true)]);
    b
}

#[test]
fn x_pair_remapped_x_button_is_resent_as_its_target() {
    for c in CASES {
        let mut b = held_as(&c, Middle, &[]);
        assert_eq!(b.up(c.x, 400), Suppress);
        assert_eq!(b.sent(), [(Middle, false)]);

        // Disabled: nothing sent, but the pair is of the physical buttons
        let mut b = Bench::remapped(c.trigger, &[(c.x, OFF)]);
        assert_eq!(b.down(c.x, 100), Suppress);
        b.time_out();
        assert_eq!(b.up(c.x, 400), Suppress);
        assert_eq!(b.sent(), []);
        b.start(c.lr, c.x, 550);
    }
}

#[test]
fn x_pair_remapped_x_button_held_is_released_once() {
    for c in CASES {
        // At once, its physical up suppressed: the mapping turned off, Esc, and a trigger that
        // pauses the mapping (the only button of Left or Right is its own)
        let mut off = held_as(&c, Middle, &[]);
        off.engine.set_remap(RemapConfig::default(), &mut off.host);
        let mut esc = held_as(&c, Middle, &[]);
        esc.engine.init_state(&mut esc.host);
        let mut conflict = held_as(&c, Right, &[(Right, OFF)]);
        conflict.set_trigger(if c.x == X1 { Trigger::X1 } else { Trigger::X2 });
        assert_eq!(conflict.engine.remap_state(), RemapState::Paused(c.x));
        for (mut b, target) in [(off, Middle), (esc, Middle), (conflict, Right)] {
            assert_eq!(b.sent(), [(target, false)]);
            assert_eq!(b.up(c.x, 400), Suppress);
            assert_eq!(b.sent(), []);
        }

        // Another trigger with no conflict: at its physical up
        let mut b = held_as(&c, Middle, &[]);
        b.set_trigger(Trigger::Lr);
        assert_eq!(b.sent(), []);
        assert_eq!(b.up(c.x, 400), Suppress);
        assert_eq!(b.sent(), [(Middle, false)]);

        // Paused: at once
        let mut b = held_as(&c, Middle, &[]);
        b.engine.set_paused(true, &mut b.host);
        assert_eq!(b.sent(), [(Middle, false)]);

        // The input lost with its down still queued: both pass the hook, in their order
        let mut b = Bench::remapped(c.trigger, &[(c.x, to(Middle))]);
        assert_eq!(b.down(c.x, 100), Suppress);
        b.time_out();
        b.engine.on_input_lost(&mut b.host);
        assert_eq!(b.sent(), [(Middle, true), (Middle, false)]);
    }
}
