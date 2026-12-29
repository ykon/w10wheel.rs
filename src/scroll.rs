use crate::config::{
    AccelPreset, Config, CustomTableState, DEFAULT_ACCEL_THRESHOLD, VhAdjusterMethod,
};
use crate::program_settings::Overrides;

const MAX_NOTCHES_PER_PACKET: usize = 256;

/// The largest delta a wheel message holds (16 bits, signed): a larger one could turn the other way
const MAX_DELTA: i64 = i16::MAX as i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum ScrollAxis {
    Vertical = 1,
    Horizontal = 2,
}

impl ScrollAxis {
    pub fn from_wparam(value: usize) -> Option<Self> {
        match value {
            1 => Some(Self::Vertical),
            2 => Some(Self::Horizontal),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelEvent {
    Vertical(i32),
    Horizontal(i32),
}

/// Complete scroll engine configuration matching Java (`Windows.scala`) and .NET (`Windows.fs`).
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollConfig {
    pub real_wheel_mode: bool,
    pub cursor_change: bool,
    pub horizontal_scroll: bool,
    pub reverse_scroll: bool,
    pub reverse_horizontal_scroll: bool,
    pub swap_scroll: bool,
    pub vertical_threshold: i32,
    pub horizontal_threshold: i32,
    pub vertical_scroll_speed: i32,
    pub horizontal_scroll_speed: i32,
    pub accel_table: bool,
    pub accel_multiplier: AccelPreset,
    pub custom_accel_table: bool,
    pub custom_table: CustomTableState,
    pub wheel_delta: i32,
    pub v_wheel_move: i32,
    pub h_wheel_move: i32,
    pub quick_first: bool,
    pub quick_turn: bool,
    pub vh_adjuster_mode: bool,
    pub vh_adjuster_method: VhAdjusterMethod,
    pub first_prefer_vertical: bool,
    pub first_min_threshold: i32,
    pub switching_threshold: i32,
    pub inertial_scroll: bool,
    pub inertial_scroll_strength: i32,
}

impl Default for ScrollConfig {
    fn default() -> Self {
        Self::from_config(&Config::default(), &CustomTableState::NotWritten)
    }
}

impl ScrollConfig {
    pub fn from_config(config: &Config, custom_table: &CustomTableState) -> Self {
        Self {
            real_wheel_mode: config.real_wheel_mode,
            cursor_change: config.cursor_change,
            horizontal_scroll: config.horizontal_scroll,
            reverse_scroll: config.reverse_scroll,
            reverse_horizontal_scroll: config.reverse_horizontal_scroll,
            swap_scroll: config.swap_scroll,
            vertical_threshold: config.vertical_threshold,
            horizontal_threshold: config.horizontal_threshold,
            vertical_scroll_speed: config.vertical_scroll_speed,
            horizontal_scroll_speed: config.horizontal_scroll_speed,
            accel_table: config.accel_table,
            accel_multiplier: config.accel_multiplier,
            custom_accel_table: config.custom_accel_table,
            custom_table: custom_table.clone(),
            wheel_delta: config.wheel_delta,
            v_wheel_move: config.v_wheel_move,
            h_wheel_move: config.h_wheel_move,
            quick_first: config.quick_first,
            quick_turn: config.quick_turn,
            vh_adjuster_mode: config.vh_adjuster_mode,
            vh_adjuster_method: config.vh_adjuster_method,
            first_prefer_vertical: config.first_prefer_vertical,
            first_min_threshold: config.first_min_threshold,
            switching_threshold: config.switching_threshold,
            inertial_scroll: config.inertial_scroll,
            inertial_scroll_strength: config.inertial_scroll_strength,
        }
    }

    /// The settings changed to `new` while a scroll runs with these, taken when it started: only
    /// those read each time apply to it, as .NET (the others are taken by Windows.initScroll)
    pub fn update_in_scroll(&mut self, new: &Self) {
        self.cursor_change = new.cursor_change;
        self.first_prefer_vertical = new.first_prefer_vertical;
        self.first_min_threshold = new.first_min_threshold;
        self.inertial_scroll_strength = new.inertial_scroll_strength;
    }

    /// The settings of the program scrolled, used instead of those of all the programs: when a
    /// scroll starts (kept until it ends, see update_in_scroll)
    pub fn apply_overrides(&mut self, overrides: &Overrides) {
        let o = overrides;
        self.horizontal_scroll = o.horizontal_scroll.unwrap_or(self.horizontal_scroll);
        self.vertical_scroll_speed = o.vertical_scroll_speed.unwrap_or(self.vertical_scroll_speed);
        self.horizontal_scroll_speed = o.horizontal_scroll_speed.unwrap_or(self.horizontal_scroll_speed);
        self.inertial_scroll = o.inertial_scroll.unwrap_or(self.inertial_scroll);
        self.real_wheel_mode = o.real_wheel_mode.unwrap_or(self.real_wheel_mode);
    }

    /// Whether a scroll that starts now has inertia (inertia): not in Real Wheel Mode
    pub fn is_inertia_active(&self) -> bool {
        self.inertial_scroll && !self.real_wheel_mode
    }

    /// A move by the axis it scrolls: (horizontal, vertical)
    pub fn swap_if(&self, x: i32, y: i32) -> (i32, i32) {
        if self.swap_scroll { (y, x) } else { (x, y) }
    }

    pub fn is_vh_adjuster_active(&self) -> bool {
        self.horizontal_scroll && self.vh_adjuster_mode
    }

    pub fn active_accel_table(&self) -> (&[i32], &[f64]) {
        if self.custom_accel_table
            && let CustomTableState::Loaded {
                thresholds,
                multipliers,
            } = &self.custom_table
            && !thresholds.is_empty()
            && thresholds.len() == multipliers.len()
        {
            return (thresholds.as_slice(), multipliers.as_slice());
        }
        (&DEFAULT_ACCEL_THRESHOLD, self.accel_multiplier.multipliers())
    }

    fn is_using_custom_accel(&self) -> bool {
        self.custom_accel_table
            && matches!(
                &self.custom_table,
                CustomTableState::Loaded {
                    thresholds,
                    multipliers,
                } if !thresholds.is_empty() && thresholds.len() == multipliers.len()
            )
    }

    pub fn mode_summary(&self) -> String {
        let base = if self.real_wheel_mode {
            format!(
                "RealWheel (delta={}, V={}, H={})",
                self.wheel_delta, self.v_wheel_move, self.h_wheel_move
            )
        } else if self.accel_table {
            if self.is_using_custom_accel() {
                "Direct (加速: Custom)".to_owned()
            } else {
                format!("Direct (加速: {})", self.accel_multiplier.as_property_value())
            }
        } else {
            "Direct (加速なし)".to_owned()
        };

        if self.is_vh_adjuster_active() {
            format!(
                "{base} + VHAdjuster({})",
                self.vh_adjuster_method.as_property_value()
            )
        } else {
            base
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MoveDirection {
    Zero,
    Plus,
    Minus,
}

impl MoveDirection {
    fn is_turn(self, movement: i32) -> bool {
        match self {
            Self::Zero => false,
            Self::Plus => movement < 0,
            Self::Minus => movement > 0,
        }
    }
}

/// Stateful per-scroll session translating relative mouse motion into wheel events.
#[derive(Debug)]
pub struct ScrollSession {
    vw_count: i64,
    hw_count: i64,
    v_last_move: MoveDirection,
    h_last_move: MoveDirection,
    /// What is left of the deltas by the scroll speeds (by_speed)
    v_speed_rest: i64,
    h_speed_rest: i64,
    fixed_vhd: Option<ScrollAxis>,
    latest_vhd: Option<ScrollAxis>,
    cursor_axis: Option<ScrollAxis>,
}

impl ScrollSession {
    pub fn new(config: &ScrollConfig) -> Self {
        Self {
            vw_count: initial_wheel_count(config.v_wheel_move, config.quick_first),
            hw_count: initial_wheel_count(config.h_wheel_move, config.quick_first),
            v_last_move: MoveDirection::Zero,
            h_last_move: MoveDirection::Zero,
            v_speed_rest: 0,
            h_speed_rest: 0,
            fixed_vhd: None,
            latest_vhd: None,
            cursor_axis: None,
        }
    }

    /// Scroll mode started by a trigger other than drag (or the keyboard): the vertical cursor at
    /// once, also with the VH Adjuster (it changes the cursor once a direction is decided), as
    /// Java and .NET do (Scroll.Start).
    pub fn on_immediate_scroll_start(&mut self, config: &ScrollConfig) {
        if config.cursor_change {
            self.cursor_axis = Some(ScrollAxis::Vertical);
        }
    }

    pub fn on_drag_cursor_move(&mut self, config: &ScrollConfig) {
        if config.cursor_change && !config.is_vh_adjuster_active() && self.cursor_axis.is_none() {
            self.cursor_axis = Some(ScrollAxis::Vertical);
        }
    }

    pub fn cursor_axis(&self, config: &ScrollConfig) -> Option<ScrollAxis> {
        config.cursor_change.then_some(self.cursor_axis).flatten()
    }

    /// The axis the VH Adjuster scrolls (None: not decided yet, or not used)
    pub fn vh_axis(&self) -> Option<ScrollAxis> {
        self.latest_vhd
    }

    pub fn process_raw_motion(&mut self, x: i32, y: i32, config: &ScrollConfig) -> Vec<WheelEvent> {
        if x == 0 && y == 0 {
            return Vec::new();
        }
        let (dx, dy) = config.swap_if(x, y);
        let mut events = Vec::new();

        if config.is_vh_adjuster_active() {
            self.process_vh_adjuster(dx, dy, config, &mut events);
        } else {
            self.process_standard(dx, dy, config, &mut events);
        }
        events
    }

    fn process_vh_adjuster(
        &mut self,
        dx: i32,
        dy: i32,
        config: &ScrollConfig,
        events: &mut Vec<WheelEvent>,
    ) {
        let adx = i64::from(dx).abs();
        let ady = i64::from(dy).abs();

        let cur_vhd = match self.fixed_vhd {
            None => {
                let min_thr = i64::from(config.first_min_threshold);
                if adx > min_thr || ady > min_thr {
                    let y_weighted = if config.first_prefer_vertical {
                        ady * 2
                    } else {
                        ady
                    };
                    let chosen = if y_weighted >= adx {
                        ScrollAxis::Vertical
                    } else {
                        ScrollAxis::Horizontal
                    };
                    self.fixed_vhd = Some(chosen);
                    Some(chosen)
                } else {
                    None
                }
            }
            Some(fixed) => match config.vh_adjuster_method {
                VhAdjusterMethod::Fixed => Some(fixed),
                VhAdjusterMethod::Switching => {
                    let sthr = i64::from(config.switching_threshold);
                    if ady > sthr {
                        Some(ScrollAxis::Vertical)
                    } else if adx > sthr {
                        Some(ScrollAxis::Horizontal)
                    } else {
                        None
                    }
                }
            },
        };

        if let Some(dir) = cur_vhd
            && Some(dir) != self.latest_vhd
        {
            self.latest_vhd = Some(dir);
            if config.cursor_change {
                self.cursor_axis = Some(dir);
            }
        }

        match self.latest_vhd {
            Some(ScrollAxis::Vertical) if dy != 0 => self.emit_vertical(dy, config, events),
            Some(ScrollAxis::Horizontal) if dx != 0 => self.emit_horizontal(dx, config, events),
            _ => {}
        }
    }

    fn process_standard(
        &mut self,
        dx: i32,
        dy: i32,
        config: &ScrollConfig,
        events: &mut Vec<WheelEvent>,
    ) {
        if i64::from(dy).abs() > i64::from(config.vertical_threshold) {
            self.emit_vertical(dy, config, events);
        }
        // The cursor is not changed here: without the VH Adjuster it stays the vertical one,
        // also when scrolling horizontally, as in Java and .NET (set when scroll mode starts, or
        // at the first move of a drag trigger: on_immediate_scroll_start, on_drag_cursor_move).
        if config.horizontal_scroll && i64::from(dx).abs() > i64::from(config.horizontal_threshold) {
            self.emit_horizontal(dx, config, events);
        }
    }

    fn emit_vertical(&mut self, d: i32, config: &ScrollConfig, events: &mut Vec<WheelEvent>) {
        if d == 0 {
            return;
        }
        if config.real_wheel_mode {
            let base = if d > 0 {
                -config.wheel_delta
            } else {
                config.wheel_delta
            };
            let delta = if config.reverse_scroll { -base } else { base };
            emit_real_wheel(
                d,
                &mut self.vw_count,
                &mut self.v_last_move,
                config.v_wheel_move,
                config.quick_turn,
                delta,
                events,
                WheelEvent::Vertical,
            );
        } else {
            let sped = by_speed(
                accelerated(d, config),
                config.vertical_scroll_speed,
                &mut self.v_speed_rest,
            );
            let delta = if config.reverse_scroll { sped } else { -sped };
            if delta != 0 {
                events.push(WheelEvent::Vertical(delta));
            }
        }
    }

    fn emit_horizontal(&mut self, d: i32, config: &ScrollConfig, events: &mut Vec<WheelEvent>) {
        if d == 0 {
            return;
        }
        if config.real_wheel_mode {
            let base = if d > 0 {
                config.wheel_delta
            } else {
                -config.wheel_delta
            };
            let delta = if config.reverse_horizontal_scroll { -base } else { base };
            emit_real_wheel(
                d,
                &mut self.hw_count,
                &mut self.h_last_move,
                config.h_wheel_move,
                config.quick_turn,
                delta,
                events,
                WheelEvent::Horizontal,
            );
        } else {
            let sped = by_speed(
                accelerated(d, config),
                config.horizontal_scroll_speed,
                &mut self.h_speed_rest,
            );
            let delta = if config.reverse_horizontal_scroll { -sped } else { sped };
            if delta != 0 {
                events.push(WheelEvent::Horizontal(delta));
            }
        }
    }
}

fn initial_wheel_count(wheel_move: i32, quick_first: bool) -> i64 {
    if quick_first {
        i64::from(wheel_move)
    } else {
        i64::from(wheel_move / 2)
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_real_wheel(
    d: i32,
    count: &mut i64,
    last_move: &mut MoveDirection,
    wheel_move: i32,
    quick_turn: bool,
    delta: i32,
    events: &mut Vec<WheelEvent>,
    make_event: fn(i32) -> WheelEvent,
) {
    if delta == 0 {
        return;
    }
    if last_move.is_turn(d) {
        *count = if quick_turn {
            i64::from(wheel_move)
        } else {
            i64::from(wheel_move / 2)
        };
    }
    *count = count.saturating_add(i64::from(d).abs());

    let step = i64::from(wheel_move);
    let mut emitted = 0usize;
    while step > 0 && *count >= step && emitted < MAX_NOTCHES_PER_PACKET {
        events.push(make_event(delta));
        *count -= step;
        emitted += 1;
    }
    if step > 0 && *count >= step {
        *count %= step;
    }

    *last_move = if d > 0 {
        MoveDirection::Plus
    } else {
        MoveDirection::Minus
    };
}

pub(crate) fn get_nearest_index(d: i32, thresholds: &[i32]) -> usize {
    let ad = i64::from(d).abs();
    for (i, &thr) in thresholds.iter().enumerate() {
        let n = i64::from(thr);
        if n == ad {
            return i;
        }
        if n > ad {
            if i == 0 {
                return 0;
            }
            let prev = i64::from(thresholds[i - 1]);
            // Strict `<` breaks exact midpoint ties in favor of the lower threshold index.
            return if (n - ad) < (prev - ad).abs() {
                i
            } else {
                i - 1
            };
        }
    }
    thresholds.len().saturating_sub(1)
}

/// The delta to send for a delta at a speed (percent), `rest`: what is left of it (hundredths of a
/// delta, less than 1, with its sign), added to the next move, or a slow scroll at a low speed would
/// send nothing. Of the delta as accelerated, a whole number already: at 100 the same is sent as
/// without a speed, and a lower speed never sends more than a higher one (with the fraction the
/// acceleration drops, 90 would send more than 100). More than MAX_DELTA is dropped, not left.
fn by_speed(d: i32, speed: i32, rest: &mut i64) -> i32 {
    let total = i64::from(d) * i64::from(speed) + *rest;
    *rest = total % 100;
    (total / 100).clamp(-MAX_DELTA, MAX_DELTA) as i32
}

fn accelerated(d: i32, config: &ScrollConfig) -> i32 {
    if !config.accel_table {
        return d;
    }
    let (thresholds, multipliers) = config.active_accel_table();
    let idx = get_nearest_index(d, thresholds);
    ((d as f64) * multipliers[idx]) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_mode_handles_thresholds_reverse_swap_and_horizontal_toggle() {
        let mut cfg = ScrollConfig {
            accel_table: false,
            vertical_threshold: 0,
            horizontal_threshold: 75,
            ..ScrollConfig::default()
        };
        let mut session = ScrollSession::new(&cfg);

        // Strict `>` threshold check: 75 does not emit horizontal, 76 does.
        assert_eq!(
            session.process_raw_motion(75, 10, &cfg),
            vec![WheelEvent::Vertical(-10)]
        );
        assert_eq!(
            session.process_raw_motion(76, -10, &cfg),
            vec![WheelEvent::Vertical(10), WheelEvent::Horizontal(76)]
        );

        // Reversed, both axes.
        cfg.reverse_scroll = true;
        cfg.reverse_horizontal_scroll = true;
        assert_eq!(
            session.process_raw_motion(80, 10, &cfg),
            vec![WheelEvent::Vertical(10), WheelEvent::Horizontal(-80)]
        );

        // Swap exchanges x and y BEFORE thresholds and emitters.
        cfg.reverse_scroll = false;
        cfg.reverse_horizontal_scroll = false;
        cfg.swap_scroll = true;
        cfg.vertical_threshold = 2;
        cfg.horizontal_threshold = 5;
        // Raw (x=6, y=3) -> swapped (dx=3, dy=6). |dy|=6 > 2 -> V(-6), |dx|=3 <= 5 -> no H.
        assert_eq!(
            session.process_raw_motion(6, 3, &cfg),
            vec![WheelEvent::Vertical(-6)]
        );
        // Raw (x=10, y=6) -> swapped (dx=6, dy=10). Both emit.
        assert_eq!(
            session.process_raw_motion(10, 6, &cfg),
            vec![WheelEvent::Vertical(-10), WheelEvent::Horizontal(6)]
        );

        // Horizontal scroll disabled suppresses horizontal even above threshold.
        cfg.swap_scroll = false;
        cfg.horizontal_scroll = false;
        assert_eq!(
            session.process_raw_motion(200, 10, &cfg),
            vec![WheelEvent::Vertical(-10)]
        );

        // Without the VH Adjuster the cursor stays vertical, also for a horizontal scroll.
        cfg.horizontal_scroll = true;
        session.on_immediate_scroll_start(&cfg);
        assert_eq!(
            session.process_raw_motion(200, 0, &cfg),
            vec![WheelEvent::Horizontal(200)]
        );
        assert_eq!(session.cursor_axis(&cfg), Some(ScrollAxis::Vertical));
    }

    #[test]
    fn vh_adjuster_starts_with_vertical_cursor_then_follows_the_direction() {
        let cfg = ScrollConfig {
            accel_table: false,
            vh_adjuster_mode: true,
            vh_adjuster_method: VhAdjusterMethod::Switching,
            first_prefer_vertical: false,
            first_min_threshold: 5,
            switching_threshold: 50,
            cursor_change: true,
            ..ScrollConfig::default()
        };
        let mut s = ScrollSession::new(&cfg);
        s.on_immediate_scroll_start(&cfg);
        assert_eq!(s.cursor_axis(&cfg), Some(ScrollAxis::Vertical));
        assert_eq!(s.process_raw_motion(20, 1, &cfg), vec![WheelEvent::Horizontal(20)]);
        assert_eq!(s.cursor_axis(&cfg), Some(ScrollAxis::Horizontal));

        // Drag triggers: no cursor change before a direction is decided (as .NET dragStart).
        let mut drag = ScrollSession::new(&cfg);
        drag.on_drag_cursor_move(&cfg);
        assert_eq!(drag.cursor_axis(&cfg), None);
    }

    #[test]
    fn accel_table_nearest_index_presets_and_custom_tables() {
        // Default thresholds: [1, 2, 3, 5, 7, 10, 14, 20, 30, 43, 63, 91]
        assert_eq!(get_nearest_index(0, &DEFAULT_ACCEL_THRESHOLD), 0);
        assert_eq!(get_nearest_index(1, &DEFAULT_ACCEL_THRESHOLD), 0);
        // Midpoint between 3 (idx 2) and 5 (idx 3) is 4 -> strict `<` picks lower index (2).
        assert_eq!(get_nearest_index(4, &DEFAULT_ACCEL_THRESHOLD), 2);
        // 17 between 14 (idx 6, dist 3) and 20 (idx 7, dist 3) -> tie picks lower index (6).
        assert_eq!(get_nearest_index(17, &DEFAULT_ACCEL_THRESHOLD), 6);
        // 18 between 14 (dist 4) and 20 (dist 2) -> picks 7.
        assert_eq!(get_nearest_index(18, &DEFAULT_ACCEL_THRESHOLD), 7);
        assert_eq!(get_nearest_index(200, &DEFAULT_ACCEL_THRESHOLD), 11);

        // Custom table starting above 1: smaller values clamp to index 0.
        let custom_thr = [5, 10];
        assert_eq!(get_nearest_index(2, &custom_thr), 0);

        let mut cfg = ScrollConfig {
            accel_table: true,
            accel_multiplier: AccelPreset::M6,
            horizontal_threshold: 0,
            ..ScrollConfig::default()
        };
        let mut session = ScrollSession::new(&cfg);
        // d = 10 -> idx 5 (M6 = 3.3) -> 33.0 -> -33
        assert_eq!(
            session.process_raw_motion(0, 10, &cfg),
            vec![WheelEvent::Vertical(-33)]
        );

        // Custom table active + fractional < 1.0 truncating to 0 suppresses event.
        cfg.custom_accel_table = true;
        cfg.custom_table = CustomTableState::Loaded {
            thresholds: vec![1, 5],
            multipliers: vec![0.4, 2.5],
        };
        // d = 2 -> idx 0 (mul 0.4) -> 0.8 as i32 == 0 -> suppressed.
        assert_eq!(session.process_raw_motion(0, 2, &cfg), Vec::new());
        // d = 5 -> idx 1 (mul 2.5) -> 12.5 as i32 == 12 -> -12.
        assert_eq!(
            session.process_raw_motion(0, 5, &cfg),
            vec![WheelEvent::Vertical(-12)]
        );

        // Invalid custom table falls back to preset M6 even if custom_accel_table=true.
        cfg.custom_table =
            CustomTableState::Invalid(crate::config::CustomTableError::LengthMismatch);
        assert_eq!(
            session.process_raw_motion(0, 10, &cfg),
            vec![WheelEvent::Vertical(-33)]
        );
    }

    #[test]
    fn real_wheel_mode_accumulation_quick_flags_multi_notch_and_reverse() {
        let mut cfg = ScrollConfig {
            real_wheel_mode: true,
            accel_table: true, // Ignored in RealWheel mode.
            wheel_delta: 120,
            v_wheel_move: 60,
            h_wheel_move: 40,
            vertical_threshold: 0,
            horizontal_threshold: 0,
            quick_first: false,
            quick_turn: false,
            ..ScrollConfig::default()
        };
        let mut session = ScrollSession::new(&cfg);

        // Initial count is 30 (60 / 2). +29 -> 59 (no notch); +1 -> 60 -> 1 notch (-120), rem 0.
        assert_eq!(session.process_raw_motion(0, 29, &cfg), Vec::new());
        assert_eq!(
            session.process_raw_motion(0, 1, &cfg),
            vec![WheelEvent::Vertical(-120)]
        );

        // Large single packet emits multiple separate notches: rem 0 + 130 -> 2 notches, rem 10.
        assert_eq!(
            session.process_raw_motion(0, 130, &cfg),
            vec![WheelEvent::Vertical(-120), WheelEvent::Vertical(-120)]
        );

        // Direction reversal with quick_turn=false resets count to half (30).
        // -29 -> 59 (no notch), -1 -> 60 -> 1 upward notch (+120).
        assert_eq!(session.process_raw_motion(0, -29, &cfg), Vec::new());
        assert_eq!(
            session.process_raw_motion(0, -1, &cfg),
            vec![WheelEvent::Vertical(120)]
        );

        // Horizontal uses h_wheel_move=40 (half=20) and positive delta for +dx.
        assert_eq!(session.process_raw_motion(19, 0, &cfg), Vec::new());
        assert_eq!(
            session.process_raw_motion(1, 0, &cfg),
            vec![WheelEvent::Horizontal(120)]
        );

        // quick_first=true starts count at full wheel_move; quick_turn=true resets to full on turn.
        cfg.quick_first = true;
        cfg.quick_turn = true;
        cfg.reverse_scroll = true;
        cfg.reverse_horizontal_scroll = true;
        let mut quick = ScrollSession::new(&cfg);
        // Any 1px move triggers first notch immediately; reverse flips signs.
        assert_eq!(
            quick.process_raw_motion(1, 1, &cfg),
            vec![WheelEvent::Vertical(120), WheelEvent::Horizontal(-120)]
        );
        // Immediate turn on both axes triggers another notch at 1px.
        assert_eq!(
            quick.process_raw_motion(-1, -1, &cfg),
            vec![WheelEvent::Vertical(-120), WheelEvent::Horizontal(120)]
        );
    }

    #[test]
    fn vh_adjuster_locks_switches_ignores_std_thresholds_and_requires_horizontal() {
        let mut cfg = ScrollConfig {
            accel_table: false,
            vh_adjuster_mode: true,
            vh_adjuster_method: VhAdjusterMethod::Switching,
            first_prefer_vertical: true,
            first_min_threshold: 5,
            switching_threshold: 50,
            vertical_threshold: 100, // Ignored while VHAdjuster is active!
            horizontal_threshold: 100,
            cursor_change: true,
            ..ScrollConfig::default()
        };

        // 1. Small move <= first_min_threshold (5) stays undecided.
        let mut s = ScrollSession::new(&cfg);
        assert_eq!(s.process_raw_motion(5, 5, &cfg), Vec::new());
        assert_eq!(s.cursor_axis(&cfg), None);

        // 2. first_prefer_vertical=true: adx=8, ady=6 -> 6*2=12 >= 8 -> Vertical.
        //    Std vertical_threshold=100 is ignored, so dy=6 emits!
        assert_eq!(
            s.process_raw_motion(8, 6, &cfg),
            vec![WheelEvent::Vertical(-6)]
        );
        assert_eq!(s.cursor_axis(&cfg), Some(ScrollAxis::Vertical));

        // 3. Move below switching_threshold (50) stays Vertical even if dx=50.
        assert_eq!(
            s.process_raw_motion(50, 3, &cfg),
            vec![WheelEvent::Vertical(-3)]
        );
        assert_eq!(s.cursor_axis(&cfg), Some(ScrollAxis::Vertical));

        // 4. dx=51 (> 50) while dy=10 (<= 50) switches to Horizontal.
        assert_eq!(
            s.process_raw_motion(51, 10, &cfg),
            vec![WheelEvent::Horizontal(51)]
        );
        assert_eq!(s.cursor_axis(&cfg), Some(ScrollAxis::Horizontal));

        // 5. Dual-axis exceed (>50 on both): vertical wins because ady > sthr is checked first.
        assert_eq!(
            s.process_raw_motion(60, 55, &cfg),
            vec![WheelEvent::Vertical(-55)]
        );
        assert_eq!(s.cursor_axis(&cfg), Some(ScrollAxis::Vertical));

        // 6. Fixed method never switches after first direction, and first_prefer_vertical=false
        //    picks Horizontal when adx=8 > ady=6.
        cfg.vh_adjuster_method = VhAdjusterMethod::Fixed;
        cfg.first_prefer_vertical = false;
        let mut fixed = ScrollSession::new(&cfg);
        assert_eq!(
            fixed.process_raw_motion(8, 6, &cfg),
            vec![WheelEvent::Horizontal(8)]
        );
        assert_eq!(
            fixed.process_raw_motion(10, 200, &cfg),
            vec![WheelEvent::Horizontal(10)]
        );
        assert_eq!(fixed.cursor_axis(&cfg), Some(ScrollAxis::Horizontal));

        // 7. When horizontal_scroll=false, VHAdjuster is inactive and std thresholds apply.
        cfg.horizontal_scroll = false;
        let mut std_only = ScrollSession::new(&cfg);
        assert_eq!(std_only.process_raw_motion(200, 50, &cfg), Vec::new());
        assert_eq!(
            std_only.process_raw_motion(200, 101, &cfg),
            vec![WheelEvent::Vertical(-101)]
        );
    }

    #[test]
    fn vh_adjuster_combines_cleanly_with_real_wheel_mode() {
        let cfg = ScrollConfig {
            real_wheel_mode: true,
            wheel_delta: 120,
            v_wheel_move: 20,
            h_wheel_move: 20,
            quick_first: false,
            vh_adjuster_mode: true,
            vh_adjuster_method: VhAdjusterMethod::Switching,
            first_min_threshold: 5,
            switching_threshold: 15,
            ..ScrollConfig::default()
        };
        let mut s = ScrollSession::new(&cfg);
        // ady=10 (> 5) picks Vertical and accumulates 10 + 10 = 20 -> 1 vertical notch.
        assert_eq!(
            s.process_raw_motion(0, 10, &cfg),
            vec![WheelEvent::Vertical(-120)]
        );
        // adx=16 (> 15) switches to Horizontal and accumulates 10 + 16 = 26 -> 1 horizontal notch.
        assert_eq!(
            s.process_raw_motion(16, 0, &cfg),
            vec![WheelEvent::Horizontal(120)]
        );
    }

    /// A scroll with these moves: the deltas of the vertical and of the horizontal wheel
    fn scroll(cfg: &ScrollConfig, moves: &[(i32, i32)]) -> (Vec<i32>, Vec<i32>) {
        let mut session = ScrollSession::new(cfg);
        let (mut v, mut h) = (Vec::new(), Vec::new());
        for &(x, y) in moves {
            for event in session.process_raw_motion(x, y, cfg) {
                match event {
                    WheelEvent::Vertical(d) => v.push(d),
                    WheelEvent::Horizontal(d) => h.push(d),
                }
            }
        }
        (v, h)
    }

    /// Down is negative (as a wheel turned toward the user): the deltas of moves down, as the moves
    fn scroll_down(cfg: &ScrollConfig, moves: &[i32]) -> Vec<i32> {
        let moves: Vec<_> = moves.iter().map(|&d| (0, d)).collect();
        scroll(cfg, &moves).0.into_iter().map(|d| -d).collect()
    }

    fn scroll_right(cfg: &ScrollConfig, moves: &[i32]) -> Vec<i32> {
        let moves: Vec<_> = moves.iter().map(|&d| (d, 0)).collect();
        scroll(cfg, &moves).1
    }

    /// No threshold, the accel table M5
    fn at_speeds(vertical: i32, horizontal: i32) -> ScrollConfig {
        ScrollConfig {
            horizontal_threshold: 0,
            vertical_scroll_speed: vertical,
            horizontal_scroll_speed: horizontal,
            ..ScrollConfig::default()
        }
    }

    fn at_speeds_without_accel(vertical: i32, horizontal: i32) -> ScrollConfig {
        ScrollConfig { accel_table: false, ..at_speeds(vertical, horizontal) }
    }

    #[test]
    fn at_a_speed_of_100_the_deltas_are_those_of_the_accel_table_or_of_the_moves() {
        let moves = [1, 2, 2, 3, 5, 7, 10, 50, -2, -7];
        // Whole numbers, what is over is dropped
        let accelerated = [1, 2, 2, 5, 10, 16, 27, 204, -2, -16];
        let cfg = at_speeds(100, 100);
        assert_eq!(scroll_down(&cfg, &moves), accelerated);
        assert_eq!(scroll_right(&cfg, &moves), accelerated);
        let cfg = at_speeds_without_accel(100, 100);
        assert_eq!(scroll_down(&cfg, &moves), moves);
        assert_eq!(scroll_right(&cfg, &moves), moves);
    }

    #[test]
    fn at_any_speed_the_deltas_add_up_to_the_moves_by_it_also_turning_back() {
        let cfg = at_speeds(50, 10);
        assert_eq!(scroll_down(&cfg, &[1; 6]), [1, 1, 1]);
        assert_eq!(scroll_right(&cfg, &[1; 20]), [1, 1]);

        // From -6 to 8, in no order
        let moves: Vec<i32> = (0..200).map(|i| (i * i * 7 + i * 3) % 15 - 6).collect();
        for speed in (10..=200).step_by(10).chain([75]) {
            let cfg = at_speeds_without_accel(speed, speed);
            let expected = moves.iter().sum::<i32>() * speed;
            for sent in [scroll_down(&cfg, &moves), scroll_right(&cfg, &moves)] {
                let sent: i32 = sent.iter().sum();
                assert!((sent * 100 - expected).abs() < 100, "{speed}: {sent} for {expected}");
            }
        }
    }

    #[test]
    fn a_higher_speed_sends_more() {
        // 2.6 by the accel table, sent as 2: a speed of 90 must not send more than 100 does
        let totals: Vec<i32> = (10..=200)
            .step_by(10)
            .map(|speed| scroll_down(&at_speeds(speed, 100), &[2; 50]).iter().sum())
            .collect();
        assert_eq!(totals[8..10], [90, 100]);
        assert!(totals.is_sorted_by(|a, b| a < b), "{totals:?}");
    }

    #[test]
    fn each_speed_is_of_its_own_direction_that_of_the_scroll_when_they_are_swapped() {
        let mut cfg = at_speeds_without_accel(50, 200);
        // The half left of the vertical scroll is not kept for the next one
        for _ in 0..2 {
            assert_eq!(scroll(&cfg, &[(1, 1); 3]), (vec![-1], vec![2, 2, 2]));
        }
        cfg.swap_scroll = true;
        // Moves down: to the right
        assert_eq!(scroll(&cfg, &[(0, 10)]), (vec![], vec![20]));
        assert_eq!(scroll(&cfg, &[(10, 0)]), (vec![-5], vec![]));
    }

    #[test]
    fn the_speeds_are_not_used_in_real_wheel_mode() {
        let sent_at = |speed| {
            let cfg = ScrollConfig { real_wheel_mode: true, ..at_speeds(speed, speed) };
            scroll(&cfg, &[(13, 13); 20])
        };
        let usual = sent_at(100);
        assert!(!usual.0.is_empty() && !usual.1.is_empty());
        assert_eq!(sent_at(10), usual);
        assert_eq!(sent_at(200), usual);
    }

    #[test]
    fn the_thresholds_and_vh_adjuster_are_of_the_moves_whatever_the_speeds() {
        for speed in [10, 200] {
            let cfg = ScrollConfig {
                vertical_threshold: 20,
                horizontal_threshold: 30,
                ..at_speeds_without_accel(speed, speed)
            };
            assert_eq!(scroll(&cfg, &[(30, 20)]), (vec![], vec![]));
            assert_eq!(scroll(&cfg, &[(31, 21)]), (vec![-(21 * speed / 100)], vec![31 * speed / 100]));
        }
        let cfg = ScrollConfig { vh_adjuster_mode: true, ..at_speeds_without_accel(10, 200) };
        assert_eq!(scroll(&cfg, &[(10, 20)]), (vec![-2], vec![]));
    }

    #[test]
    fn no_delta_more_than_a_wheel_message_holds_and_the_rest_of_it_is_not_sent_later() {
        const LARGEST: i32 = 32767;
        for reversed in [false, true] {
            let at = |speed| ScrollConfig {
                reverse_scroll: reversed,
                reverse_horizontal_scroll: reversed,
                ..at_speeds(speed, speed)
            };
            let side = if reversed { -1 } else { 1 };
            for d in [side, -side] {
                let turn = d * side;
                // M5: 19200, 38400 at 200
                assert_eq!(scroll_down(&at(100), &[turn * 4000]), [d * 19200]);
                let moves = [turn * 4000, turn];
                assert_eq!(scroll_down(&at(200), &moves), [d * LARGEST, d * 2]);
                assert_eq!(scroll_right(&at(200), &moves), [d * LARGEST, d * 2]);
                // At 100 too, and the largest move of all
                let moves = [turn * 10000, turn * i32::MAX];
                assert_eq!(scroll_down(&at(100), &moves), [d * LARGEST; 2]);
                assert_eq!(scroll_right(&at(100), &moves), [d * LARGEST; 2]);
            }
        }

        // A custom table with large multipliers keeps the direction
        let cfg = ScrollConfig {
            custom_accel_table: true,
            custom_table: CustomTableState::Loaded {
                thresholds: vec![1, 5],
                multipliers: vec![100.0, 1e12],
            },
            ..at_speeds(200, 200)
        };
        for d in [1, -1] {
            assert_eq!(scroll_down(&cfg, &[d, d * 5]), [d * 200, d * LARGEST]);
            assert_eq!(scroll_right(&cfg, &[d, d * 5]), [d * 200, d * LARGEST]);
        }
    }

    #[test]
    fn each_reverse_scroll_is_of_its_own_direction_that_of_the_scroll_when_they_are_swapped() {
        // (Real Wheel Mode, VH Adjuster, swapped)
        let ways = [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (true, false, true),
        ];
        for way in ways {
            for (vertical, horizontal) in [(false, false), (false, true), (true, false), (true, true)] {
                for turned in [1, -1] {
                    let (real_wheel_mode, vh_adjuster_mode, swap_scroll) = way;
                    let cfg = ScrollConfig {
                        real_wheel_mode,
                        vh_adjuster_mode,
                        swap_scroll,
                        reverse_scroll: vertical,
                        reverse_horizontal_scroll: horizontal,
                        ..at_speeds(100, 100)
                    };
                    // The first scrolls to the right (turned: left), the second down (turned: up)
                    let (right, down) = ((60 * turned, 0), (0, 60 * turned));
                    let moves = if swap_scroll { [down, right] } else { [right, down] };
                    let (v, h) = scroll(&cfg, &moves);
                    let sign = |sent: &[i32]| {
                        assert!(!sent.is_empty());
                        assert!(sent.iter().all(|d| d.signum() == sent[0].signum()));
                        sent[0].signum()
                    };
                    let case = format!("{way:?}, reversed: {vertical} {horizontal}, turned: {turned}");
                    assert_eq!(sign(&v), if vertical { turned } else { -turned }, "{case}");
                    assert_eq!(sign(&h), if horizontal { -turned } else { turned }, "{case}");
                }
            }
        }
    }
}
