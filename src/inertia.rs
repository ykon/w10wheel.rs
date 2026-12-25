//! Inertial scroll (an option): in scroll mode, not in Real Wheel Mode, the scroll goes on after a
//! flick of the ball, slower and slower. It only fills the time after the ball has stopped: the
//! wheel events of the moves are sent as without it. It ends with the scroll mode (it is part of
//! it: trigger::ActiveScroll), at a button (stop) or at a move of the ball back.
//!
//! What the ball does is told by all its moves (moved), before the thresholds and the accel table
//! decide what they scroll: a move too small to scroll is the ball moving too. The speed it goes
//! on at is that of what was sent (record).
//!
//! The speeds and the stops of the ball are told by the times the moves were made, not when they
//! are handled, which may be later and together (made_at).
//!
//! As the .NET version (Inertia.fs), with the same numbers: a change must be made in all versions.

use std::collections::VecDeque;

use crate::scroll::ScrollAxis;

/// The speed of the ball (counts of Raw Input a second) of a flick: a slower scroll ends with the
/// ball, as without inertia
const FLICK_SPEED: f64 = 1000.0;
/// The time over which a speed is measured (ms), and the moves in it for a flick: not one move alone
const WINDOW_MS: f64 = 60.0;
const FLICK_MOVES: usize = 3;
/// No move for this long (ms): the ball has stopped
const GAP_MS: f64 = 40.0;
/// The ball stops within this (ms) after a flick: after a longer slow move it was slowed down to
/// stop where wanted
const FAST_AGE_MS: f64 = 100.0;
/// The speed of the flick is the highest of this long (ms) before the ball stopped
const PEAK_MS: f64 = 200.0;
/// The wheel delta a second at which it ends
const MIN_SPEED: f64 = 60.0;
/// The tick count and the message times go up by this at most at a time (ms)
const TICK_STEP_MS: f64 = 16.0;
/// How long the place of the steps is kept (ms): their clock and that of the speeds go slowly apart
const STEP_AGE_MS: f64 = 10000.0;
/// Moves handled within this (ms) of each other came together: they had waited
const TOGETHER_MS: f64 = 2.0;
/// A tick longer after the last one (ms, e.g. the thread was busy) ends it: no jump
const MAX_TICK_MS: f64 = 100.0;
/// The most a wheel message holds (16 bits): a larger delta could turn the other way
const MAX_DELTA: f64 = 32767.0;

/// The time in which the speed falls to 1/e (seconds): the scroll that goes on is the speed times
/// it. Of the strength (1 to 10): 0.15 for 5, twice as long each 3 more, so each step is the same
/// proportion (about 1.26 times).
fn decay_time(strength: i32) -> f64 {
    0.15 * 2f64.powf(f64::from(strength - 5) / 3.0)
}

/// The time now, by both clocks
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clock {
    /// In ms from any point: the fine clock, of the speeds
    pub ms: f64,
    /// The clock of the times of the messages and of the hooks (GetTickCount)
    pub ticks: u32,
}

/// The recent moves of an axis, all of one direction, and what they tell
#[derive(Debug, Default)]
struct Track {
    /// (time, counts) of the moves of the last WINDOW_MS, and their counts added up
    moves: VecDeque<(f64, i64)>,
    counts: i64,
    /// (time, wheel delta) of what was sent in the last WINDOW_MS, and the deltas added up
    sent: VecDeque<(f64, i64)>,
    deltas: i64,
    /// (time, wheel delta a second) of the last PEAK_MS
    speeds: VecDeque<(f64, f64)>,
    /// The sign of the counts of the moves (0: no move yet)
    direction: i32,
    /// Whether the move at last was as fast as a flick, and the time of the last one that was
    fast: bool,
    fast_at: Option<f64>,
}

impl Track {
    fn clear(&mut self) {
        *self = Self::default();
    }

    /// A move of the ball (`count` of Raw Input, not 0)
    fn add_move(&mut self, now: f64, count: i32) {
        if self.direction != count.signum() {
            self.clear();
            self.direction = count.signum();
        }
        let count = i64::from(count).abs();
        self.moves.push_back((now, count));
        self.counts += count;
        while let Some((_, old)) = self.moves.pop_front_if(|(t, _)| now - *t > WINDOW_MS) {
            self.counts -= old;
        }
        let speed = self.counts as f64 * 1000.0 / WINDOW_MS;
        self.fast = speed >= FLICK_SPEED && self.moves.len() >= FLICK_MOVES;
        if self.fast {
            self.fast_at = Some(now);
        }
    }

    /// The wheel delta sent for the move
    fn add_sent(&mut self, now: f64, delta: i32) {
        let delta = i64::from(delta);
        self.sent.push_back((now, delta));
        self.deltas += delta;
        while let Some((_, old)) = self.sent.pop_front_if(|(t, _)| now - *t > WINDOW_MS) {
            self.deltas -= old;
        }
        self.speeds.push_back((now, self.deltas as f64 * 1000.0 / WINDOW_MS));
        while self.speeds.pop_front_if(|(t, _)| now - *t > PEAK_MS).is_some() {}
    }

    /// Whether the ball was flicked, if it has stopped after the move at `last`
    fn is_flicked(&self, last: f64) -> bool {
        self.fast_at.is_some_and(|at| last - at <= FAST_AGE_MS)
    }

    /// The highest wheel delta a second of PEAK_MS before the move at `last`, each less what it
    /// would have lost by `now` (0: nothing was sent then): of the same speeds the latest, not an
    /// older one. Those before are still kept: they are dropped at the next one sent.
    fn peak(&self, last: f64, now: f64, decay: f64) -> f64 {
        self.speeds
            .iter()
            .filter(|(t, _)| last - t <= PEAK_MS)
            .map(|(t, speed)| speed * (-(now - t) / 1000.0 / decay).exp())
            .fold(0.0, |best: f64, left| if left.abs() > best.abs() { left } else { best })
    }
}

/// The scroll going on
#[derive(Debug)]
struct Glide {
    axis: ScrollAxis,
    /// The sign of the counts of the flick
    direction: i32,
    /// Wheel delta a second
    velocity: f64,
    /// The delta not sent yet (less than 1)
    rest: f64,
    tick_at: f64,
}

/// The inertial scroll of a scroll mode, made when it starts. Its timer runs while is_ticking
/// (tick).
#[derive(Debug)]
pub struct Inertia {
    decay: f64,
    vertical: Track,
    horizontal: Track,
    /// The time the move at last was made
    moved_at: f64,
    /// The time the move at last was handled
    handled_at: f64,
    /// The start of a step of the tick count: the nearest to it of the times seen (made_at)
    step_at: Clock,
    glide: Option<Glide>,
    ticking: bool,
    /// The time of the button that stopped it
    stopped_at: Option<u32>,
}

impl Inertia {
    pub fn new(now: Clock, strength: i32) -> Self {
        Self {
            decay: decay_time(strength),
            vertical: Track::default(),
            horizontal: Track::default(),
            moved_at: 0.0,
            handled_at: 0.0,
            step_at: now,
            glide: None,
            ticking: false,
            stopped_at: None,
        }
    }

    /// Also of the scroll going on
    pub fn set_strength(&mut self, strength: i32) {
        self.decay = decay_time(strength);
    }

    pub fn is_ticking(&self) -> bool {
        self.ticking
    }

    fn track(&self, axis: ScrollAxis) -> &Track {
        match axis {
            ScrollAxis::Vertical => &self.vertical,
            ScrollAxis::Horizontal => &self.horizontal,
        }
    }

    fn track_mut(&mut self, axis: ScrollAxis) -> &mut Track {
        match axis {
            ScrollAxis::Vertical => &mut self.vertical,
            ScrollAxis::Horizontal => &mut self.horizontal,
        }
    }

    fn clear_moves(&mut self) {
        self.vertical.clear();
        self.horizontal.clear();
    }

    fn clear(&mut self) {
        self.glide = None;
        self.clear_moves();
        self.ticking = false;
    }

    /// The axes flicked, but those nothing was sent of
    fn flicked_axes(&self) -> impl Iterator<Item = ScrollAxis> + '_ {
        [ScrollAxis::Vertical, ScrollAxis::Horizontal].into_iter().filter(|axis| {
            let track = self.track(*axis);
            track.is_flicked(self.moved_at) && track.peak(self.moved_at, self.moved_at, self.decay) != 0.0
        })
    }

    /// The ball has stopped after a flick: the scroll goes on, at the speed it had then (less what
    /// it would have lost until it is taken for stopped, GAP_MS after the last move, whenever the
    /// timer sees it), of the axis flicked that was sent faster: not by the speed of the ball, one
    /// as fast may have been sent little of (below its threshold). The way since then is still to
    /// be sent, by the tick that sees the stop (tick) or the one after the move that does.
    fn start_glide(&mut self, now: f64) {
        // Seen long after (the timer or the next move handled late): going on would come out of
        // nowhere
        let late = now - self.moved_at > GAP_MS + MAX_TICK_MS;
        let stop_at = self.moved_at + GAP_MS;
        let fastest = self
            .flicked_axes()
            .map(|axis| (axis, self.track(axis).peak(self.moved_at, stop_at, self.decay)))
            .reduce(|a, b| if b.1.abs() > a.1.abs() { b } else { a });
        match fastest {
            Some((axis, velocity)) if !late => {
                let direction = self.track(axis).direction;
                self.clear_moves();
                self.glide = Some(Glide { axis, direction, velocity, rest: 0.0, tick_at: stop_at });
            }
            _ => self.clear(),
        }
    }

    /// The timer: the wheel delta to send now, if any
    pub fn tick(&mut self, now: Clock) -> Option<(ScrollAxis, i32)> {
        // Stopped, its last message still queued
        if !self.ticking {
            return None;
        }
        let now = now.ms;
        // The way since the stop sent at once: the pause of the scroll no longer than needed
        if self.glide.is_none() && now - self.moved_at >= GAP_MS {
            self.start_glide(now);
        }
        let glide = self.glide.as_mut()?;
        let elapsed = now - glide.tick_at;
        glide.tick_at = now;
        // The moves since it started are kept, those of the next flick: the timer stops at a
        // later tick if there is none (start_glide)
        if elapsed > MAX_TICK_MS {
            self.glide = None;
            return None;
        }
        // The way gone as the speed falls (its integral): the same however the ticks come
        let factor = (-elapsed / 1000.0 / self.decay).exp();
        let way = glide.rest + glide.velocity * self.decay * (1.0 - factor);
        glide.velocity *= factor;
        glide.rest = way.fract();
        let sent = (glide.axis, way.trunc().clamp(-MAX_DELTA, MAX_DELTA) as i32);
        if glide.velocity.abs() < MIN_SPEED {
            self.glide = None;
        }
        (sent.1 != 0).then_some(sent)
    }

    /// A button (at `time`): what goes on is stopped, and what has been flicked does not go on
    pub fn stop(&mut self, time: u32) {
        self.clear();
        self.stopped_at = Some(time);
    }

    /// VH Adjuster has switched to an axis, one at a time: what goes on is stopped, and what has
    /// been flicked the other way does not go on. The moves of the axis are kept, the one that
    /// switched too.
    pub fn switch_to(&mut self, axis: ScrollAxis) {
        self.glide = None;
        match axis {
            ScrollAxis::Vertical => self.horizontal.clear(),
            ScrollAxis::Horizontal => self.vertical.clear(),
        }
    }

    fn move_of(&mut self, axis: ScrollAxis, count: i32) {
        if count == 0 {
            return;
        }
        // A move back stops it
        self.glide
            .take_if(|glide| glide.axis == axis && glide.direction != count.signum());
        let at = self.moved_at;
        let track = self.track_mut(axis);
        track.add_move(at, count);
        // Also if this move scrolls nothing (the timer: whether anything was sent, start_glide)
        if track.fast {
            self.ticking = true;
        }
    }

    /// The time a move handled now was made (Clock::ms), by the time of its message. That is the
    /// tick count, which goes in steps of about 16 ms: a move of the step in progress is made now,
    /// so that the speeds are those of the fine clock; one of a step before in the middle of it. A
    /// step may end between a move and its handling on time: not late by more than a step, it is so
    /// taken only if it came together with the move before.
    fn made_at(&mut self, now: Clock, time: u32) -> f64 {
        // How long ago the fine clock was at `count`
        let since = |step: Clock, count: u32| {
            now.ms - step.ms - f64::from(count.wrapping_sub(step.ticks) as i32)
        };
        if now.ms - self.step_at.ms > STEP_AGE_MS || since(self.step_at, now.ticks) < 0.0 {
            self.step_at = now;
        }
        let together = now.ms - self.handled_at < TOGETHER_MS;
        self.handled_at = now.ms;
        // From the start of the step of the message (1 ms more than a step on time: the counts are
        // whole)
        let late = since(self.step_at, time);
        let in_step = now.ticks.wrapping_sub(time) as i32 <= 0;
        if in_step || (late <= TICK_STEP_MS + 1.0 && !together) {
            now.ms
        } else {
            now.ms.min(now.ms - late + TICK_STEP_MS / 2.0)
        }
    }

    /// A move of the ball (counts of Raw Input by the axis they scroll: `x` the horizontal one)
    /// made at `time` (of its message), before it scrolls
    pub fn moved(&mut self, now: Clock, time: u32, x: i32, y: i32) {
        // Not one made before the button that stopped it, handled after it (the hook comes first)
        if self
            .stopped_at
            .is_some_and(|button| time.wrapping_sub(button) as i32 <= 0)
        {
            return;
        }
        // Not before the move before it
        let at = self.made_at(now, time).max(self.moved_at);
        // The ball had stopped, seen by this move before the timer: a flick goes on, and the moves
        // before are not of the next one
        if at - self.moved_at >= GAP_MS {
            if self.glide.is_none() {
                self.start_glide(now.ms);
            } else {
                self.clear_moves();
            }
        }
        self.moved_at = at;
        self.move_of(ScrollAxis::Vertical, y);
        self.move_of(ScrollAxis::Horizontal, x);
    }

    /// The wheel delta (not 0) of an axis sent for the move
    pub fn record(&mut self, axis: ScrollAxis, delta: i32) {
        let at = self.moved_at;
        self.track_mut(axis).add_sent(at, delta);
    }

    /// The move has scrolled, or not. Flicked again while it goes on (the moves were cleared as it
    /// started): again from the new moves. A slower move leaves it going on (e.g. the ball coming
    /// to rest). Here and not at a tick: a move back before the tick would clear the flick.
    pub fn after_move(&mut self) {
        if self.glide.is_some() && self.flicked_axes().next().is_some() {
            self.glide = None;
        }
    }
}
