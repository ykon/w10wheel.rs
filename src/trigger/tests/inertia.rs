//! The inertial scroll (crate::inertia) through the triggers, as InertiaTests.fs of the .NET
//! version: the clock and the timer are those of the bench, so a flick is moves made a given time
//! apart

use super::*;
use HookDecision::{Pass, Suppress};
use HookMouseKind::{Down, Up};
use MouseButton::{Left, Middle};
use ScrollAxis::{Horizontal, Vertical};

const REPORT_MS: f64 = 8.0;
const TICK_MS: f64 = 16.0;
/// The steps of the times of the messages (ms)
const STEP_MS: f64 = 15.625;

struct Bench {
    engine: TriggerEngine,
    host: MockHost,
    now: f64,
    /// The step of the time of the messages, and how fast it goes to the fine clock
    step: f64,
    rate: f64,
}

impl Bench {
    /// Not scrolling yet, at 100 ms
    fn new(set: impl FnOnce(&mut Config)) -> Self {
        let mut cfg = Config {
            first_trigger: Trigger::Middle,
            inertial_scroll: true,
            ..Config::default()
        };
        set(&mut cfg);
        let engine = TriggerEngine::new(
            EngineConfig::from_config(&cfg, &CustomTableState::default()),
            ResendTags::next_unique(),
        );
        let mut bench = Self { engine, host: MockHost::new(), now: 100.0, step: 1.0, rate: 1.0 };
        bench.set_clock();
        bench
    }

    /// A scroll of the middle trigger, its button held
    fn start_with(set: impl FnOnce(&mut Config)) -> Self {
        Self::new(set).pressed()
    }

    fn start() -> Self {
        Self::start_with(|_| {})
    }

    fn start_strength(strength: i32) -> Self {
        Self::start_with(|c| c.inertial_scroll_strength = strength)
    }

    /// The times of the messages in steps from before the scroll
    fn start_in_steps(step: f64) -> Self {
        let mut bench = Self::new(|_| {});
        bench.set_step(step);
        bench.pressed()
    }

    fn start_vha() -> Self {
        Self::start_with(|c| c.vh_adjuster_mode = true)
    }

    fn pressed(mut self) -> Self {
        let time = self.time();
        assert_eq!(self.mouse(Down(Middle), time), Suppress);
        assert!(self.engine.is_scrolling());
        self
    }

    fn mouse(&mut self, kind: HookMouseKind, time: u32) -> HookDecision {
        self.engine.handle_mouse(phys_mouse(kind, 100, 100, time), &mut self.host)
    }

    /// The time of the messages now (wrapping around, as theirs)
    fn time(&self) -> u32 {
        ((self.now * self.rate / self.step).floor() * self.step).floor() as i64 as u32
    }

    fn set_clock(&mut self) {
        self.host.clock = Clock { ms: self.now, ticks: self.time() };
    }

    fn set_step(&mut self, step: f64) {
        self.step = step;
        self.set_clock();
    }

    fn advance(&mut self, ms: f64) {
        self.now += ms;
        self.set_clock();
    }

    /// A move made at `time` (of its message), handled now
    fn move_at(&mut self, time: u32, dx: i32, dy: i32) {
        self.engine.on_raw_motion(dx, dy, time, &mut self.host);
    }

    /// Moves a report apart, as Raw Input gives them
    fn roll(&mut self, count: usize, dx: i32, dy: i32) {
        for _ in 0..count {
            self.advance(REPORT_MS);
            self.move_at(self.time(), dx, dy);
        }
    }

    fn flick(&mut self) {
        self.roll(15, 0, 30);
    }

    /// A tick of the timer, if it runs
    fn tick(&mut self) {
        if self.host.glide_timer {
            self.engine.on_glide_tick(&mut self.host);
        }
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.advance(TICK_MS);
            self.tick();
        }
    }

    /// The wheel deltas sent since the last call: of the vertical and of the horizontal wheel
    fn take_both(&mut self) -> (Vec<i32>, Vec<i32>) {
        let (mut v, mut h) = (Vec::new(), Vec::new());
        for call in self.host.take_calls() {
            match call {
                HostCall::Wheel(WheelEvent::Vertical(d)) => v.push(d),
                HostCall::Wheel(WheelEvent::Horizontal(d)) => h.push(d),
                _ => {}
            }
        }
        (v, h)
    }

    fn take(&mut self, axis: ScrollAxis) -> Vec<i32> {
        let (v, h) = self.take_both();
        if axis == Vertical { v } else { h }
    }

    /// The timer ticks until it is stopped (at most `count` times): the deltas of a wheel sent then
    fn coast_of(&mut self, axis: ScrollAxis, count: usize) -> Vec<i32> {
        self.take_both();
        for _ in 0..count {
            if !self.host.glide_timer {
                break;
            }
            self.ticks(1);
        }
        self.take(axis)
    }

    fn coast(&mut self, count: usize) -> Vec<i32> {
        self.coast_of(Vertical, count)
    }

    fn coast_h(&mut self, count: usize) -> Vec<i32> {
        self.coast_of(Horizontal, count)
    }

    /// How far it goes until it ends
    fn total(&mut self) -> i32 {
        way(&self.coast(1000))
    }

    /// Flicked, and going on
    fn flicked(mut self) -> Self {
        self.flick();
        assert!(!self.coast(6).is_empty());
        self
    }

    fn assert_ended(&mut self) {
        assert!(self.coast(100).is_empty());
        assert!(!self.host.glide_timer);
    }
}

fn way(deltas: &[i32]) -> i32 {
    deltas.iter().map(|d| d.abs()).sum()
}

#[test]
fn after_a_flick_the_scroll_goes_on_slower_and_slower_then_ends() {
    let mut b = Bench::start();
    b.flick();
    let sent = b.take(Vertical);
    assert_eq!(sent.len(), 15);

    let glided = b.coast(1000);
    assert!(!b.host.glide_timer);
    // The same way as the moves, the last smaller than the first
    assert!(glided.iter().all(|d| d.signum() == sent[0].signum()), "{glided:?}");
    assert!(glided.last().unwrap().abs() < glided[0].abs());
    // Scroll mode goes on: the button is held
    assert!(b.engine.is_scrolling());
}

#[test]
fn a_slow_scroll_or_a_ball_slowed_down_before_it_stops_does_not_go_on() {
    let mut slow = Bench::start();
    slow.roll(30, 0, 3);
    slow.assert_ended();

    let mut slowed = Bench::start();
    slowed.flick();
    slowed.roll(30, 0, 2);
    slowed.assert_ended();
}

#[test]
fn nothing_goes_on_if_it_is_off_or_in_real_wheel_mode() {
    let sets: [fn(&mut Config); 2] = [|c| c.inertial_scroll = false, |c| c.real_wheel_mode = true];
    for set in sets {
        let mut b = Bench::start_with(set);
        b.flick();
        assert!(!b.host.glide_timer);
    }
}

#[test]
fn a_stronger_setting_goes_on_longer() {
    let totals: Vec<i32> = (1..=10)
        .map(|strength| {
            let mut b = Bench::start_strength(strength);
            b.flick();
            b.total()
        })
        .collect();
    // Each step goes at least a tenth farther than the one before
    for pair in totals.windows(2) {
        assert!(f64::from(pair[1]) > f64::from(pair[0]) * 1.1, "{totals:?}");
    }
}

#[test]
fn it_goes_on_at_the_speed_of_its_direction_not_taken_twice() {
    let total = |axis, strength, vertical, horizontal| {
        let mut b = Bench::start_with(|c| {
            c.horizontal_threshold = 0;
            c.vertical_scroll_speed = vertical;
            c.horizontal_scroll_speed = horizontal;
            c.accel_table = false;
            c.inertial_scroll_strength = strength;
        });
        let (dx, dy) = if axis == Vertical { (0, 20) } else { (20, 0) };
        b.roll(3, dx, dy);
        let total = way(&b.coast_of(axis, 1000));
        assert!(!b.host.glide_timer);
        total
    };
    // A little less than the proportion at a low speed: it ends at the same speed. None at all if it
    // starts below that.
    for (strength, ways) in [(1, [0, 11, 27, 88]), (5, [2, 48, 106, 335])] {
        for (speed, way) in [10, 50, 100, 300].into_iter().zip(ways) {
            let vertical = total(Vertical, strength, speed, 100);
            let horizontal = total(Horizontal, strength, 100, speed);
            assert!((way - 1..=way + 1).contains(&vertical), "{strength}, {speed}: {vertical}");
            assert!((way - 1..=way + 1).contains(&horizontal), "{strength}, {speed}: {horizontal}");
        }
    }
}

#[test]
fn it_goes_on_the_way_of_the_moves_reversed_and_a_move_back_stops_it_still() {
    for (axis, dx, dy, sign) in [(Vertical, 0, 30, 1), (Horizontal, 30, 0, -1)] {
        let mut b = Bench::start_with(|c| {
            c.horizontal_threshold = 0;
            c.reverse_scroll = axis == Vertical;
            c.reverse_horizontal_scroll = axis == Horizontal;
        });
        b.roll(15, dx, dy);
        let glided = b.coast_of(axis, 6);
        assert!(!glided.is_empty());
        assert!(glided.iter().all(|d| d.signum() == sign), "{glided:?}");
        b.roll(1, -dx / 10, -dy / 10);
        assert!(b.coast_of(axis, 100).is_empty());
    }
}

#[test]
fn the_strength_changed_applies_to_the_scroll_going_on() {
    let total = |changed: bool| {
        let mut b = Bench::start_strength(1);
        if changed {
            let mut config = b.engine.config.clone();
            config.scroll.inertial_scroll_strength = 10;
            b.engine.set_config(config, &mut b.host);
        }
        b.flick();
        b.total()
    };
    assert!(total(true) > total(false) * 2);
}

#[test]
fn the_release_of_the_trigger_ends_it() {
    let mut b = Bench::start().flicked();
    assert_eq!(b.mouse(Up(Middle), 1000), Suppress);
    assert!(!b.engine.is_scrolling());
    b.assert_ended();
    // Its last message was still queued
    b.engine.on_glide_tick(&mut b.host);
    assert_eq!(b.take_both(), (vec![], vec![]));
}

#[test]
fn a_click_stops_it_and_passes_as_always() {
    let mut b = Bench::start().flicked();
    // Not the trigger's button, the trigger held: the click is the application's
    assert_eq!(b.mouse(Down(Left), 500), Pass);
    assert_eq!(b.mouse(Up(Left), 550), Pass);
    assert!(!b.host.glide_timer);
    assert!(b.engine.is_scrolling());
    b.assert_ended();
}

#[test]
fn a_click_in_the_released_scroll_mode_ends_it_and_is_suppressed() {
    let mut b = Bench::start();
    // Released at once: scroll mode locked
    assert_eq!(b.mouse(Up(Middle), 150), Suppress);
    let mut b = b.flicked();
    assert_eq!(b.mouse(Down(Left), 500), Suppress);
    assert_eq!(b.mouse(Up(Left), 550), Suppress);
    assert!(!b.engine.is_scrolling());
    assert!(!b.host.glide_timer);
}

#[test]
fn a_move_back_stops_it_and_a_slow_move_the_same_way_does_not() {
    let mut b = Bench::start().flicked();
    b.roll(1, 0, -3);
    b.assert_ended();

    let mut b = Bench::start().flicked();
    b.roll(1, 0, 1);
    assert!(!b.coast(5).is_empty());
}

#[test]
fn pause_and_the_reset_of_the_state_end_it() {
    let stops: [fn(&mut Bench); 2] = [
        |b| b.engine.set_paused(true, &mut b.host),
        |b| b.engine.init_state(&mut b.host),
    ];
    for stop in stops {
        let mut b = Bench::start().flicked();
        stop(&mut b);
        assert!(!b.host.glide_timer);
        b.assert_ended();
    }
}

#[test]
fn a_horizontal_flick_goes_on_horizontally() {
    let mut b = Bench::start();
    b.roll(15, 100, 0);
    b.take_both();
    b.ticks(5);
    let (v, h) = b.take_both();
    assert!(v.is_empty() && !h.is_empty());
}

#[test]
fn the_axes_swapped_and_the_scroll_reversed_go_on_as_scrolled() {
    let mut b = Bench::start_with(|c| {
        c.swap_scroll = true;
        c.reverse_scroll = true;
    });
    b.roll(15, 30, 0);
    let sent = b.take(Vertical);
    let glided = b.coast(6);
    assert!(!glided.is_empty());
    assert!(glided.iter().all(|d| d.signum() == sent[0].signum()));
    // A move back of the ball by the axis it scrolls
    b.roll(1, -3, 0);
    b.assert_ended();
}

// The thresholds decide what is scrolled, not what the ball does (here the horizontal one, 75)

#[test]
fn a_move_back_below_the_threshold_stops_it() {
    let mut b = Bench::start();
    b.roll(15, 100, 0);
    assert!(!b.coast_h(6).is_empty());
    b.roll(5, -20, 0);
    assert!(b.coast_h(100).is_empty());
    assert!(!b.host.glide_timer);
}

#[test]
fn a_ball_moved_back_or_slowed_down_below_the_threshold_does_not_go_on() {
    for (count, dx) in [(1, -20), (30, 2)] {
        let mut b = Bench::start();
        b.roll(15, 100, 0);
        b.roll(count, dx, 0);
        assert!(b.coast_h(100).is_empty());
    }
}

#[test]
fn a_flick_whose_last_move_is_too_small_to_scroll_goes_on() {
    let mut b = Bench::start();
    // The third move makes it a flick
    b.roll(2, 100, 0);
    b.roll(1, 20, 0);
    assert!(!b.coast_h(6).is_empty());
}

#[test]
fn the_speed_of_long_before_is_not_what_goes_on() {
    let mut b = Bench::start();
    b.roll(1, 100, 0);
    b.advance(300.0);
    // Flicked, the horizontal moves too small to scroll: only the vertical ones were sent of late
    b.roll(10, 40, 20);
    assert!(b.coast_h(100).is_empty());
}

// VH Adjuster scrolls one way at a time: what was flicked the other way ends with the switch

#[test]
fn the_switch_of_vh_adjuster_ends_the_flick_and_the_scroll_going_on() {
    // One horizontal move switches, three are a flick of their own
    let mut b = Bench::start_vha();
    b.flick();
    b.roll(1, 60, 0);
    assert!(b.coast(100).is_empty());

    let mut b = Bench::start_vha().flicked();
    b.roll(1, 60, 0);
    assert!(b.coast(100).is_empty());

    let mut b = Bench::start_vha();
    b.flick();
    b.roll(3, 60, 0);
    b.take_both();
    b.ticks(6);
    let (v, h) = b.take_both();
    assert!(v.is_empty() && !h.is_empty());
}

#[test]
fn the_first_moves_of_a_direction_of_vh_adjuster_count_for_the_flick() {
    let mut b = Bench::start_vha();
    b.roll(3, 0, 30);
    assert!(!b.coast(6).is_empty());
}

// Flicked again while it goes on, the last move of the flick too small to scroll

#[test]
fn a_flick_the_other_axis_takes_over_also_if_it_ends_in_small_moves() {
    let mut b = Bench::start().flicked();
    b.roll(2, 100, 0);
    b.roll(1, 20, 0);
    b.take_both();
    b.ticks(5);
    let (v, h) = b.take_both();
    assert!(v.is_empty() && !h.is_empty());
}

#[test]
fn a_flick_the_same_way_takes_over_also_if_it_ends_in_small_moves() {
    let mut b = Bench::start();
    b.roll(15, 100, 0);
    let slowed = *b.coast_h(30).last().unwrap();
    b.roll(2, 100, 0);
    b.roll(1, 20, 0);
    // The one going on only gets slower: the last faster than before the flick is a new one
    let again = *b.coast_h(6).last().unwrap();
    assert!(again.abs() > slowed.abs(), "{again} after {slowed}");
}

#[test]
fn a_ball_moved_back_right_after_a_flick_again_stops_it_before_a_tick_too() {
    let mut b = Bench::start().flicked();
    // No tick of the timer between the flick of the other axis and the move back
    b.roll(3, 100, 0);
    b.roll(1, -1, 0);
    b.take_both();
    b.ticks(10);
    assert_eq!(b.take_both(), (vec![], vec![]));
}

#[test]
fn a_diagonal_flick_goes_on_the_way_that_was_scrolled() {
    // The ball about as fast both ways, the horizontal moves too small to scroll but one
    let mut b = Bench::start();
    b.roll(14, 70, 55);
    b.roll(1, 78, 55);
    b.take_both();
    b.ticks(6);
    let (v, h) = b.take_both();
    assert!(!v.is_empty() && h.is_empty());
}

#[test]
fn what_goes_on_is_the_speed_just_before_the_ball_stopped_not_an_older_one_as_high() {
    let total = |moves: &[(usize, i32)]| {
        let mut b = Bench::start();
        for &(count, dy) in moves {
            b.roll(count, 0, dy);
        }
        b.total()
    };
    let short = total(&[(10, 30)]);
    assert_ne!(short, 0);
    // Longer at one speed: the same speeds kept
    assert_eq!(total(&[(40, 30)]), short);
    // A little faster long before
    assert_eq!(total(&[(10, 33), (20, 30)]), short);
}

#[test]
fn the_moves_of_the_next_flick_are_kept_when_the_one_going_on_ends() {
    // Around the tick that ends it (a small strength, so that there are few)
    for ticks in 15..=35 {
        let mut b = Bench::start_strength(2);
        b.flick();
        b.coast(ticks);
        // The next flick: two moves, a tick, the third move
        b.roll(2, 0, 30);
        b.ticks(1);
        b.roll(1, 0, 30);
        assert!(!b.coast(6).is_empty(), "after {ticks} ticks");
    }
}

// The moves before a stop are not of the next flick

#[test]
fn moves_long_apart_are_not_one_flick() {
    let mut b = Bench::start();
    b.roll(1, 100, 0);
    b.advance(100.0);
    b.roll(3, 20, 0);
    assert!(b.coast_h(100).is_empty());

    let mut b = Bench::start();
    b.roll(2, 0, 30);
    b.advance(40.0);
    b.roll(1, 0, 1);
    assert!(b.coast(100).is_empty());
}

#[test]
fn moves_made_before_the_click_that_stops_it_do_not_go_on() {
    let mut b = Bench::start();
    b.advance(400.0);
    b.mouse(Down(Left), 500);
    b.mouse(Up(Left), 550);
    // Handled after the click, made before it
    for i in 1..=15 {
        b.move_at(100 + 8 * i, 0, 30);
    }
    b.assert_ended();

    // Those made after it do
    b.advance(100.0);
    b.flicked();
}

#[test]
fn a_tick_of_the_timer_long_late_ends_it_or_does_not_start_it() {
    let mut started = Bench::start().flicked();
    started.advance(2000.0);
    started.assert_ended();

    let mut stopped = Bench::start();
    stopped.flick();
    stopped.advance(2000.0);
    stopped.assert_ended();
}

#[test]
fn no_wheel_delta_is_more_than_a_wheel_message_holds() {
    let mut b = Bench::start();
    // As with a large multiplier of the accel table
    b.roll(15, 0, 20000);
    let sent = b.coast(1000);
    assert_eq!(sent.iter().map(|d| d.abs()).max(), Some(32767));
}

#[test]
fn it_goes_as_far_whenever_the_timer_ticks() {
    let total = |wait: f64, tick: f64| {
        let mut b = Bench::start_strength(2);
        b.flick();
        b.take_both();
        b.advance(wait);
        for _ in 0..200 {
            b.tick();
            b.advance(tick);
        }
        way(&b.take(Vertical))
    };
    let usual = total(40.0, 16.0);
    assert_ne!(usual, 0);
    for (wait, tick) in [(55.0, 16.0), (40.0, 10.0)] {
        let other = total(wait, tick);
        assert!((usual - other).abs() <= 3, "{usual}, {other} at {wait} by {tick}");
    }
}

#[test]
fn the_tick_that_sees_the_stop_sends_what_has_gone_since_then() {
    let mut b = Bench::start();
    b.flick();
    let sign = b.take(Vertical)[0].signum();
    // Not taken for stopped yet
    b.advance(32.0);
    b.tick();
    assert!(b.take(Vertical).is_empty());

    b.ticks(1);
    let sent = b.take(Vertical);
    assert!(!sent.is_empty() && sent.iter().all(|d| d.signum() == sign), "{sent:?}");
}

#[test]
fn a_move_that_sees_the_stop_before_the_timer_lets_it_go_on_only_the_same_way() {
    // 44 ms after the flick, the timer not come yet
    let mut same = Bench::start();
    same.flick();
    same.advance(36.0);
    same.roll(1, 0, 1);
    assert!(!same.coast(6).is_empty());

    let mut back = Bench::start();
    back.flick();
    let sign = back.take(Vertical)[0].signum();
    back.advance(44.0);
    back.roll(1, 0, -3);
    back.tick();
    // That of the move only
    let sent = back.take(Vertical);
    assert!(!sent.is_empty() && sent.iter().all(|d| d.signum() == -sign), "{sent:?}");
    assert!(back.coast(100).is_empty());
}

// How the moves were made tells their speed and what is one flick, not when they are handled

#[test]
fn moves_handled_late_together_are_not_a_flick() {
    // A slow roll (5 counts each 8 ms), all of it handled at 300 ms
    let mut b = Bench::start();
    b.advance(200.0);
    for i in 1..=25 {
        b.move_at(100 + 8 * i, 0, 5);
    }
    assert!(b.coast(100).is_empty());

    // The first five handled together as the fifth is made
    let mut b = Bench::start();
    b.advance(40.0);
    for i in 1..=5 {
        b.move_at(100 + 8 * i, 0, 5);
    }
    for i in 6..=12 {
        b.advance(REPORT_MS);
        b.move_at(100 + 8 * i, 0, 5);
    }
    assert!(b.coast(100).is_empty());

    // The last 48 ms after the others, handled with them
    let mut b = Bench::start();
    b.advance(64.0);
    b.move_at(108, 0, 30);
    b.move_at(116, 0, 30);
    b.move_at(164, 0, 1);
    assert!(b.coast(100).is_empty());
}

#[test]
fn the_time_of_the_messages_wrapping_around_changes_nothing() {
    let glided = |start_at: f64| {
        let mut b = Bench::new(|_| {});
        b.advance(start_at - 100.0);
        let mut b = b.pressed();
        b.flick();
        b.coast(1000)
    };
    let usual = glided(100.0);
    assert!(!usual.is_empty());
    // Back to 0 in the middle of the flick
    assert_eq!(glided(4294967296.0 - 60.0), usual);
}

#[test]
fn the_steps_of_the_time_of_the_messages_do_not_change_how_far_it_goes() {
    let total = |step: f64, phase: i32| {
        let mut b = Bench::start();
        b.set_step(step);
        // Past the step of the scroll start, then by 1 ms to each place in a step
        b.advance(f64::from(16 + phase));
        b.roll(15, 0, 20);
        b.total()
    };
    let exact = total(1.0, 0);
    assert_ne!(exact, 0);
    for phase in 0..=15 {
        assert_eq!(total(STEP_MS, phase), exact, "phase {phase}");
    }
}

/// `count` moves `interval` ms apart, the last `late` of them handled together at the last (the
/// thread busy), their times in steps: how far it goes
fn total_handled_late(mut b: Bench, count: usize, interval: f64, dy: i32, late: usize) -> i32 {
    let mut waiting = Vec::new();
    for i in 0..count {
        b.advance(interval);
        let time = b.time();
        if i < count - late {
            b.move_at(time, 0, dy);
        } else {
            waiting.push(time);
        }
    }
    for time in waiting {
        b.move_at(time, 0, dy);
    }
    b.total()
}

#[test]
fn a_flick_handled_late_goes_on_as_if_on_time() {
    // The times in steps from the start of the scroll, or from before it
    let after = |phase: i32| {
        let mut b = Bench::start();
        b.set_step(STEP_MS);
        b.advance(f64::from(16 + phase));
        b
    };
    let before = |phase: i32| {
        let mut b = Bench::start_in_steps(STEP_MS);
        b.advance(f64::from(16 + phase));
        b
    };
    let starts: [&dyn Fn(i32) -> Bench; 2] = [&after, &before];
    for (start, flicks) in [
        (starts[0], &[(3, 20.0, 40, 3), (15, 8.0, 20, 6), (12, 15.0, 40, 5)][..]),
        (starts[1], &[(3, 20.0, 40, 3)][..]),
    ] {
        for &(count, interval, dy, late) in flicks {
            let on_time = total_handled_late(start(0), count, interval, dy, 0);
            assert_ne!(on_time, 0);
            for phase in 0..=15 {
                let total = total_handled_late(start(phase), count, interval, dy, late);
                assert!(
                    (total - on_time).abs() <= on_time / 5,
                    "{count} moves {interval} ms apart, {late} late, phase {phase}: {total}, on time {on_time}"
                );
            }
        }
    }
}

#[test]
fn a_step_ending_before_a_move_is_handled_changes_nothing() {
    // Each move handled 1 ms after it was made, at times in the next step: not taken for late, as
    // it did not come together with the one before
    let total = |step: f64, phase: i32| {
        let mut b = Bench::start_in_steps(step);
        b.advance(f64::from(16 + phase));
        for _ in 0..15 {
            b.advance(REPORT_MS - 1.0);
            let time = b.time();
            b.advance(1.0);
            b.move_at(time, 0, 20);
        }
        b.total()
    };
    let exact = total(1.0, 0);
    assert_ne!(exact, 0);
    for phase in 0..=15 {
        assert_eq!(total(STEP_MS, phase), exact, "phase {phase}");
    }
}

#[test]
fn the_clocks_going_apart_change_nothing() {
    // A scroll mode a minute long, the time of the messages slower or faster than the clock of the
    // speeds: a move on time is not taken for late
    let total = |rate: f64, phase: i32| {
        let mut b = Bench::start();
        b.set_step(STEP_MS);
        b.rate = rate;
        b.roll(1, 0, 1);
        b.advance(60000.0 + f64::from(phase));
        b.roll(15, 0, 20);
        b.total()
    };
    let usual = total(1.0, 0);
    assert_ne!(usual, 0);
    for rate in [0.9997, 1.0003] {
        for phase in (0..=15).step_by(3) {
            assert_eq!(total(rate, phase), usual, "rate {rate}, phase {phase}");
        }
    }
}
