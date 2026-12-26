use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use strum::{EnumString, IntoStaticStr};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_APPS, VK_CAPITAL, VK_CONVERT, VK_DELETE, VK_END, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_NEXT, VK_NONCONVERT, VK_NUMLOCK, VK_PAUSE, VK_PRIOR, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SNAPSHOT, VK_TAB,
};

/// Property keys shared with Java (Scala) and .NET (F#) W10Wheel v2.10.0.
pub mod keys {
    // String settings
    pub const FIRST_TRIGGER: &str = "firstTrigger";
    pub const PROCESS_PRIORITY: &str = "processPriority";
    pub const ACCEL_MULTIPLIER: &str = "accelMultiplier";
    pub const TARGET_VK_CODE: &str = "targetVKCode";
    pub const VH_ADJUSTER_METHOD: &str = "vhAdjusterMethod";
    pub const UI_LANGUAGE: &str = "uiLanguage";
    pub const NOTCH_SOUND_TYPE: &str = "notchSoundType";

    // Boolean settings (persisted)
    pub const REAL_WHEEL_MODE: &str = "realWheelMode";
    pub const CURSOR_CHANGE: &str = "cursorChange";
    pub const HORIZONTAL_SCROLL: &str = "horizontalScroll";
    pub const REVERSE_SCROLL: &str = "reverseScroll";
    pub const REVERSE_HORIZONTAL_SCROLL: &str = "reverseHorizontalScroll";
    pub const QUICK_FIRST: &str = "quickFirst";
    pub const QUICK_TURN: &str = "quickTurn";
    pub const ACCEL_TABLE: &str = "accelTable";
    pub const CUSTOM_ACCEL_TABLE: &str = "customAccelTable";
    pub const DRAGGED_LOCK: &str = "draggedLock";
    pub const SWAP_SCROLL: &str = "swapScroll";
    pub const SEND_MIDDLE_CLICK: &str = "sendMiddleClick";
    pub const KEYBOARD_HOOK: &str = "keyboardHook";
    pub const VH_ADJUSTER_MODE: &str = "vhAdjusterMode";
    pub const FIRST_PREFER_VERTICAL: &str = "firstPreferVertical";
    pub const ADMIN_CHECK: &str = "adminCheck";
    pub const NOTCH_SOUND: &str = "notchSound";
    pub const INERTIAL_SCROLL: &str = "inertialScroll";
    pub const IGNORE_DRAG_WITH_SHIFT: &str = "ignoreDragWithShift";
    pub const IGNORE_DRAG_WITH_CTRL: &str = "ignoreDragWithCtrl";
    pub const IGNORE_DRAG_WITH_ALT: &str = "ignoreDragWithAlt";
    pub const IGNORE_DRAG_WITH_WIN: &str = "ignoreDragWithWin";
    pub const REINSTALL_HOOKS: &str = "reinstallHooks";

    // Integer settings
    pub const POLL_TIMEOUT: &str = "pollTimeout";
    pub const SCROLL_LOCKTIME: &str = "scrollLocktime";
    pub const VERTICAL_THRESHOLD: &str = "verticalThreshold";
    pub const HORIZONTAL_THRESHOLD: &str = "horizontalThreshold";
    pub const VERTICAL_SCROLL_SPEED: &str = "verticalScrollSpeed";
    pub const HORIZONTAL_SCROLL_SPEED: &str = "horizontalScrollSpeed";
    pub const WHEEL_DELTA: &str = "wheelDelta";
    pub const V_WHEEL_MOVE: &str = "vWheelMove";
    pub const H_WHEEL_MOVE: &str = "hWheelMove";
    pub const FIRST_MIN_THRESHOLD: &str = "firstMinThreshold";
    pub const SWITCHING_THRESHOLD: &str = "switchingThreshold";
    pub const NOTCH_SOUND_VOLUME: &str = "notchSoundVolume";
    pub const INERTIAL_SCROLL_STRENGTH: &str = "inertialScrollStrength";
    pub const DRAG_THRESHOLD: &str = "dragThreshold";

    // Read-only custom acceleration table arrays
    pub const CUSTOM_ACCEL_THRESHOLD: &str = "customAccelThreshold";
    pub const CUSTOM_ACCEL_MULTIPLIER: &str = "customAccelMultiplier";
}

pub const POLL_TIMEOUT_RANGE: RangeInclusive<i32> = 50..=500;
pub const SCROLL_LOCKTIME_RANGE: RangeInclusive<i32> = 150..=500;
pub const VERTICAL_THRESHOLD_RANGE: RangeInclusive<i32> = 0..=500;
pub const HORIZONTAL_THRESHOLD_RANGE: RangeInclusive<i32> = 0..=500;
/// Of the vertical and of the horizontal scroll (percent)
pub const SCROLL_SPEED_RANGE: RangeInclusive<i32> = 10..=200;
pub const WHEEL_DELTA_RANGE: RangeInclusive<i32> = 10..=500;
pub const V_WHEEL_MOVE_RANGE: RangeInclusive<i32> = 10..=500;
pub const H_WHEEL_MOVE_RANGE: RangeInclusive<i32> = 10..=500;
pub const FIRST_MIN_THRESHOLD_RANGE: RangeInclusive<i32> = 1..=10;
pub const SWITCHING_THRESHOLD_RANGE: RangeInclusive<i32> = 10..=500;
pub const NOTCH_SOUND_VOLUME_RANGE: RangeInclusive<i32> = 1..=100;
pub const INERTIAL_SCROLL_STRENGTH_RANGE: RangeInclusive<i32> = 1..=10;
pub const DRAG_THRESHOLD_RANGE: RangeInclusive<i32> = 0..=500;

/// Kensington MouseWorks default acceleration thresholds.
pub const DEFAULT_ACCEL_THRESHOLD: [i32; 12] = [1, 2, 3, 5, 7, 10, 14, 20, 30, 43, 63, 91];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnumString, IntoStaticStr)]
// Written with "Trigger" after it, read with or without it
pub enum Trigger {
    #[strum(to_string = "LRTrigger", serialize = "LR")]
    Lr,
    #[strum(to_string = "LeftTrigger", serialize = "Left")]
    Left,
    #[strum(to_string = "RightTrigger", serialize = "Right")]
    Right,
    #[strum(to_string = "LX1Trigger", serialize = "LX1")]
    Lx1,
    #[strum(to_string = "LX2Trigger", serialize = "LX2")]
    Lx2,
    #[strum(to_string = "RX1Trigger", serialize = "RX1")]
    Rx1,
    #[strum(to_string = "RX2Trigger", serialize = "RX2")]
    Rx2,
    #[strum(to_string = "MiddleTrigger", serialize = "Middle")]
    Middle,
    #[strum(to_string = "X1Trigger", serialize = "X1")]
    X1,
    #[strum(to_string = "X2Trigger", serialize = "X2")]
    X2,
    #[strum(to_string = "LeftDragTrigger", serialize = "LeftDrag")]
    LeftDrag,
    #[default]
    #[strum(to_string = "RightDragTrigger", serialize = "RightDrag")]
    RightDrag,
    #[strum(to_string = "MiddleDragTrigger", serialize = "MiddleDrag")]
    MiddleDrag,
    #[strum(to_string = "X1DragTrigger", serialize = "X1Drag")]
    X1Drag,
    #[strum(to_string = "X2DragTrigger", serialize = "X2Drag")]
    X2Drag,
    #[strum(to_string = "NoneTrigger", serialize = "None")]
    None,
}

impl Trigger {
    pub fn as_property_value(self) -> &'static str {
        self.into()
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok()
    }

    pub fn is_single(self) -> bool {
        matches!(self, Self::Middle | Self::X1 | Self::X2)
    }

    pub fn is_double(self) -> bool {
        matches!(
            self,
            Self::Lr | Self::Left | Self::Right | Self::Lx1 | Self::Lx2 | Self::Rx1 | Self::Rx2
        )
    }

    pub fn is_drag(self) -> bool {
        matches!(
            self,
            Self::LeftDrag | Self::RightDrag | Self::MiddleDrag | Self::X1Drag | Self::X2Drag
        )
    }

    pub fn is_none(self) -> bool {
        matches!(self, Self::None)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnumString, IntoStaticStr)]
pub enum ProcessPriority {
    High,
    #[default]
    #[strum(to_string = "AboveNormal", serialize = "Above Normal")]
    AboveNormal,
    Normal,
}

impl ProcessPriority {
    pub fn as_property_value(self) -> &'static str {
        self.into()
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnumString, IntoStaticStr)]
pub enum AccelPreset {
    #[default]
    M5,
    M6,
    M7,
    M8,
    M9,
}

impl AccelPreset {
    const M5_TABLE: [f64; 12] = [1.0, 1.3, 1.7, 2.0, 2.4, 2.7, 3.1, 3.4, 3.8, 4.1, 4.5, 4.8];
    const M6_TABLE: [f64; 12] = [1.2, 1.6, 2.0, 2.4, 2.8, 3.3, 3.7, 4.1, 4.5, 4.9, 5.4, 5.8];
    const M7_TABLE: [f64; 12] = [1.4, 1.8, 2.3, 2.8, 3.3, 3.8, 4.3, 4.8, 5.3, 5.8, 6.3, 6.7];
    const M8_TABLE: [f64; 12] = [1.6, 2.1, 2.7, 3.2, 3.8, 4.4, 4.9, 5.5, 6.0, 6.6, 7.2, 7.7];
    const M9_TABLE: [f64; 12] = [1.8, 2.4, 3.0, 3.6, 4.3, 4.9, 5.5, 6.2, 6.8, 7.4, 8.1, 8.7];

    pub fn as_property_value(self) -> &'static str {
        self.into()
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok()
    }

    pub fn multipliers(self) -> &'static [f64; 12] {
        match self {
            Self::M5 => &Self::M5_TABLE,
            Self::M6 => &Self::M6_TABLE,
            Self::M7 => &Self::M7_TABLE,
            Self::M8 => &Self::M8_TABLE,
            Self::M9 => &Self::M9_TABLE,
        }
    }
}

/// By its virtual-key code (vk_code)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnumString, IntoStaticStr)]
#[repr(u16)]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TriggerKey {
    #[strum(serialize = "None")]
    None = 0,
    VkTab = VK_TAB,
    VkPause = VK_PAUSE,
    VkCapital = VK_CAPITAL,
    VkConvert = VK_CONVERT,
    #[default]
    VkNonconvert = VK_NONCONVERT,
    VkPrior = VK_PRIOR,
    VkNext = VK_NEXT,
    VkEnd = VK_END,
    VkHome = VK_HOME,
    VkSnapshot = VK_SNAPSHOT,
    VkInsert = VK_INSERT,
    VkDelete = VK_DELETE,
    VkLwin = VK_LWIN,
    VkRwin = VK_RWIN,
    VkApps = VK_APPS,
    VkNumlock = VK_NUMLOCK,
    VkScroll = VK_SCROLL,
    VkLshift = VK_LSHIFT,
    VkRshift = VK_RSHIFT,
    VkLcontrol = VK_LCONTROL,
    VkRcontrol = VK_RCONTROL,
    VkLmenu = VK_LMENU,
    VkRmenu = VK_RMENU,
}

impl TriggerKey {
    pub fn as_property_value(self) -> &'static str {
        self.into()
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok()
    }

    pub fn vk_code(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnumString, IntoStaticStr)]
pub enum VhAdjusterMethod {
    Fixed,
    #[default]
    Switching,
}

impl VhAdjusterMethod {
    pub fn as_property_value(self) -> &'static str {
        self.into()
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok()
    }
}

/// The sound of the notch sound (notch_sound): its name in the properties as in Java and .NET
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnumString, IntoStaticStr)]
pub enum NotchSoundKind {
    /// Two ticks: the detent left, then entered
    #[default]
    Ratchet,
    /// One click
    Click,
    /// A click with the resonances of a plastic body
    Plastic,
}

impl NotchSoundKind {
    pub const ALL: [Self; 3] = [Self::Ratchet, Self::Click, Self::Plastic];

    pub fn as_property_value(self) -> &'static str {
        self.into()
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, EnumString, IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum UiLanguage {
    #[default]
    En,
    Ja,
}

impl UiLanguage {
    pub fn as_property_value(self) -> &'static str {
        self.into()
    }

    pub fn parse(value: &str) -> Option<Self> {
        value.parse().ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomTableError {
    MissingPair,
    ParseError,
    LengthMismatch,
    InvalidThresholds,
    InvalidMultipliers,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum CustomTableState {
    #[default]
    NotWritten,
    Invalid(CustomTableError),
    Loaded {
        thresholds: Vec<i32>,
        multipliers: Vec<f64>,
    },
}

/// Complete persisted configuration matching Java and .NET W10Wheel v2.10.0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub first_trigger: Trigger,
    pub process_priority: ProcessPriority,
    pub accel_multiplier: AccelPreset,
    pub target_vk_code: TriggerKey,
    pub vh_adjuster_method: VhAdjusterMethod,
    pub ui_language: UiLanguage,
    pub notch_sound_type: NotchSoundKind,

    pub real_wheel_mode: bool,
    pub cursor_change: bool,
    pub horizontal_scroll: bool,
    /// Of the vertical scroll
    pub reverse_scroll: bool,
    /// As reverse_scroll in a file without it: that was of both directions before
    pub reverse_horizontal_scroll: bool,
    pub quick_first: bool,
    pub quick_turn: bool,
    pub accel_table: bool,
    pub custom_accel_table: bool,
    pub dragged_lock: bool,
    pub swap_scroll: bool,
    pub send_middle_click: bool,
    pub keyboard_hook: bool,
    pub vh_adjuster_mode: bool,
    pub first_prefer_vertical: bool,
    pub admin_check: bool,
    pub notch_sound: bool,
    /// The scroll goes on after a flick of the ball (inertia)
    pub inertial_scroll: bool,
    /// The modifier keys that, pressed with a drag trigger, keep it from being one (e.g. Alt with
    /// RightDrag for a window tool's Alt + right drag): the button works as it is
    pub ignore_drag_with_shift: bool,
    pub ignore_drag_with_ctrl: bool,
    pub ignore_drag_with_alt: bool,
    pub ignore_drag_with_win: bool,
    /// Whether the hooks are installed again after a resume or an unlock, first in the chain
    /// again. Off, the software that installed its hook after W10Wheel keeps the input first
    /// (e.g. PowerToys Grab and Move, which needs its Alt + right drag).
    pub reinstall_hooks: bool,

    pub poll_timeout: i32,
    pub scroll_locktime: i32,
    pub vertical_threshold: i32,
    pub horizontal_threshold: i32,
    /// The speeds of the scroll in percent (not in Real Wheel Mode)
    pub vertical_scroll_speed: i32,
    pub horizontal_scroll_speed: i32,
    pub wheel_delta: i32,
    pub v_wheel_move: i32,
    pub h_wheel_move: i32,
    pub first_min_threshold: i32,
    pub switching_threshold: i32,
    pub notch_sound_volume: i32,
    /// How long the inertial scroll goes on
    pub inertial_scroll_strength: i32,
    /// 3 by default: a click with a slight move (e.g. a quick one) is a click, not a drag
    pub drag_threshold: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self::default_for_language(UiLanguage::En)
    }
}

impl Config {
    /// Defaults matching Java (`Context.scala`) and .NET (`Ctx.fs`) runtime defaults.
    pub fn default_for_language(system_lang: UiLanguage) -> Self {
        Self {
            first_trigger: Trigger::RightDrag,
            process_priority: ProcessPriority::AboveNormal,
            accel_multiplier: AccelPreset::M5,
            target_vk_code: TriggerKey::VkNonconvert,
            vh_adjuster_method: VhAdjusterMethod::Switching,
            ui_language: system_lang,
            notch_sound_type: NotchSoundKind::Ratchet,

            real_wheel_mode: false,
            cursor_change: true,
            horizontal_scroll: true,
            reverse_scroll: false,
            reverse_horizontal_scroll: false,
            quick_first: false,
            quick_turn: false,
            accel_table: true,
            custom_accel_table: false,
            dragged_lock: false,
            swap_scroll: false,
            send_middle_click: false,
            keyboard_hook: false,
            vh_adjuster_mode: false,
            first_prefer_vertical: true,
            admin_check: true,
            notch_sound: false,
            inertial_scroll: false,
            ignore_drag_with_shift: false,
            ignore_drag_with_ctrl: false,
            ignore_drag_with_alt: false,
            ignore_drag_with_win: false,
            reinstall_hooks: true,

            poll_timeout: 200,
            scroll_locktime: 200,
            vertical_threshold: 0,
            horizontal_threshold: 75,
            vertical_scroll_speed: 100,
            horizontal_scroll_speed: 100,
            wheel_delta: 120,
            v_wheel_move: 60,
            h_wheel_move: 60,
            first_min_threshold: 5,
            switching_threshold: 50,
            notch_sound_volume: 50,
            inertial_scroll_strength: 5,
            drag_threshold: 3,
        }
    }

    /// Parses properties into `Config` and `CustomTableState`, falling back to defaults per key.
    pub fn from_property_map(
        map: &BTreeMap<String, String>,
        system_lang: UiLanguage,
    ) -> (Self, CustomTableState) {
        let mut config = Self::default_for_language(system_lang);

        if let Some(v) = map.get(keys::FIRST_TRIGGER).and_then(|s| Trigger::parse(s)) {
            config.first_trigger = v;
        }
        if let Some(v) = map
            .get(keys::PROCESS_PRIORITY)
            .and_then(|s| ProcessPriority::parse(s))
        {
            config.process_priority = v;
        }
        if let Some(v) = map
            .get(keys::ACCEL_MULTIPLIER)
            .and_then(|s| AccelPreset::parse(s))
        {
            config.accel_multiplier = v;
        }
        if let Some(v) = map
            .get(keys::TARGET_VK_CODE)
            .and_then(|s| TriggerKey::parse(s))
        {
            config.target_vk_code = v;
        }
        if let Some(v) = map
            .get(keys::VH_ADJUSTER_METHOD)
            .and_then(|s| VhAdjusterMethod::parse(s))
        {
            config.vh_adjuster_method = v;
        }
        if let Some(v) = map
            .get(keys::UI_LANGUAGE)
            .and_then(|s| UiLanguage::parse(s))
        {
            config.ui_language = v;
        }
        if let Some(v) = map
            .get(keys::NOTCH_SOUND_TYPE)
            .and_then(|s| NotchSoundKind::parse(s))
        {
            config.notch_sound_type = v;
        }

        apply_bool(map, keys::REAL_WHEEL_MODE, &mut config.real_wheel_mode);
        apply_bool(map, keys::CURSOR_CHANGE, &mut config.cursor_change);
        apply_bool(map, keys::HORIZONTAL_SCROLL, &mut config.horizontal_scroll);
        apply_bool(map, keys::REVERSE_SCROLL, &mut config.reverse_scroll);
        // Missing or invalid: as reverseScroll
        config.reverse_horizontal_scroll = config.reverse_scroll;
        apply_bool(
            map,
            keys::REVERSE_HORIZONTAL_SCROLL,
            &mut config.reverse_horizontal_scroll,
        );
        apply_bool(map, keys::QUICK_FIRST, &mut config.quick_first);
        apply_bool(map, keys::QUICK_TURN, &mut config.quick_turn);
        apply_bool(map, keys::ACCEL_TABLE, &mut config.accel_table);
        apply_bool(map, keys::CUSTOM_ACCEL_TABLE, &mut config.custom_accel_table);
        apply_bool(map, keys::DRAGGED_LOCK, &mut config.dragged_lock);
        apply_bool(map, keys::SWAP_SCROLL, &mut config.swap_scroll);
        apply_bool(map, keys::SEND_MIDDLE_CLICK, &mut config.send_middle_click);
        apply_bool(map, keys::KEYBOARD_HOOK, &mut config.keyboard_hook);
        apply_bool(map, keys::VH_ADJUSTER_MODE, &mut config.vh_adjuster_mode);
        apply_bool(
            map,
            keys::FIRST_PREFER_VERTICAL,
            &mut config.first_prefer_vertical,
        );
        apply_bool(map, keys::ADMIN_CHECK, &mut config.admin_check);
        apply_bool(map, keys::NOTCH_SOUND, &mut config.notch_sound);
        apply_bool(map, keys::INERTIAL_SCROLL, &mut config.inertial_scroll);
        apply_bool(map, keys::IGNORE_DRAG_WITH_SHIFT, &mut config.ignore_drag_with_shift);
        apply_bool(map, keys::IGNORE_DRAG_WITH_CTRL, &mut config.ignore_drag_with_ctrl);
        apply_bool(map, keys::IGNORE_DRAG_WITH_ALT, &mut config.ignore_drag_with_alt);
        apply_bool(map, keys::IGNORE_DRAG_WITH_WIN, &mut config.ignore_drag_with_win);
        apply_bool(map, keys::REINSTALL_HOOKS, &mut config.reinstall_hooks);

        apply_int(
            map,
            keys::POLL_TIMEOUT,
            POLL_TIMEOUT_RANGE,
            &mut config.poll_timeout,
        );
        apply_int(
            map,
            keys::SCROLL_LOCKTIME,
            SCROLL_LOCKTIME_RANGE,
            &mut config.scroll_locktime,
        );
        apply_int(
            map,
            keys::VERTICAL_THRESHOLD,
            VERTICAL_THRESHOLD_RANGE,
            &mut config.vertical_threshold,
        );
        apply_int(
            map,
            keys::HORIZONTAL_THRESHOLD,
            HORIZONTAL_THRESHOLD_RANGE,
            &mut config.horizontal_threshold,
        );
        apply_int(
            map,
            keys::VERTICAL_SCROLL_SPEED,
            SCROLL_SPEED_RANGE,
            &mut config.vertical_scroll_speed,
        );
        apply_int(
            map,
            keys::HORIZONTAL_SCROLL_SPEED,
            SCROLL_SPEED_RANGE,
            &mut config.horizontal_scroll_speed,
        );
        apply_int(
            map,
            keys::WHEEL_DELTA,
            WHEEL_DELTA_RANGE,
            &mut config.wheel_delta,
        );
        apply_int(
            map,
            keys::V_WHEEL_MOVE,
            V_WHEEL_MOVE_RANGE,
            &mut config.v_wheel_move,
        );
        apply_int(
            map,
            keys::H_WHEEL_MOVE,
            H_WHEEL_MOVE_RANGE,
            &mut config.h_wheel_move,
        );
        apply_int(
            map,
            keys::FIRST_MIN_THRESHOLD,
            FIRST_MIN_THRESHOLD_RANGE,
            &mut config.first_min_threshold,
        );
        apply_int(
            map,
            keys::SWITCHING_THRESHOLD,
            SWITCHING_THRESHOLD_RANGE,
            &mut config.switching_threshold,
        );
        apply_int(
            map,
            keys::NOTCH_SOUND_VOLUME,
            NOTCH_SOUND_VOLUME_RANGE,
            &mut config.notch_sound_volume,
        );
        apply_int(
            map,
            keys::INERTIAL_SCROLL_STRENGTH,
            INERTIAL_SCROLL_STRENGTH_RANGE,
            &mut config.inertial_scroll_strength,
        );
        apply_int(
            map,
            keys::DRAG_THRESHOLD,
            DRAG_THRESHOLD_RANGE,
            &mut config.drag_threshold,
        );

        let custom_table = parse_custom_table(map);
        (config, custom_table)
    }

    /// Serializes all the persisted settings into sorted property pairs.
    pub fn to_property_map(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        map.insert(
            keys::FIRST_TRIGGER.into(),
            self.first_trigger.as_property_value().into(),
        );
        map.insert(
            keys::PROCESS_PRIORITY.into(),
            self.process_priority.as_property_value().into(),
        );
        map.insert(
            keys::ACCEL_MULTIPLIER.into(),
            self.accel_multiplier.as_property_value().into(),
        );
        map.insert(
            keys::TARGET_VK_CODE.into(),
            self.target_vk_code.as_property_value().into(),
        );
        map.insert(
            keys::VH_ADJUSTER_METHOD.into(),
            self.vh_adjuster_method.as_property_value().into(),
        );
        map.insert(
            keys::UI_LANGUAGE.into(),
            self.ui_language.as_property_value().into(),
        );
        map.insert(
            keys::NOTCH_SOUND_TYPE.into(),
            self.notch_sound_type.as_property_value().into(),
        );

        for (key, value) in [
            (keys::REAL_WHEEL_MODE, self.real_wheel_mode),
            (keys::CURSOR_CHANGE, self.cursor_change),
            (keys::HORIZONTAL_SCROLL, self.horizontal_scroll),
            (keys::REVERSE_SCROLL, self.reverse_scroll),
            (keys::REVERSE_HORIZONTAL_SCROLL, self.reverse_horizontal_scroll),
            (keys::QUICK_FIRST, self.quick_first),
            (keys::QUICK_TURN, self.quick_turn),
            (keys::ACCEL_TABLE, self.accel_table),
            (keys::CUSTOM_ACCEL_TABLE, self.custom_accel_table),
            (keys::DRAGGED_LOCK, self.dragged_lock),
            (keys::SWAP_SCROLL, self.swap_scroll),
            (keys::SEND_MIDDLE_CLICK, self.send_middle_click),
            (keys::KEYBOARD_HOOK, self.keyboard_hook),
            (keys::VH_ADJUSTER_MODE, self.vh_adjuster_mode),
            (keys::FIRST_PREFER_VERTICAL, self.first_prefer_vertical),
            (keys::ADMIN_CHECK, self.admin_check),
            (keys::NOTCH_SOUND, self.notch_sound),
            (keys::INERTIAL_SCROLL, self.inertial_scroll),
            (keys::IGNORE_DRAG_WITH_SHIFT, self.ignore_drag_with_shift),
            (keys::IGNORE_DRAG_WITH_CTRL, self.ignore_drag_with_ctrl),
            (keys::IGNORE_DRAG_WITH_ALT, self.ignore_drag_with_alt),
            (keys::IGNORE_DRAG_WITH_WIN, self.ignore_drag_with_win),
            (keys::REINSTALL_HOOKS, self.reinstall_hooks),
        ] {
            map.insert(key.into(), value.to_string());
        }

        for (key, value) in [
            (keys::POLL_TIMEOUT, self.poll_timeout),
            (keys::SCROLL_LOCKTIME, self.scroll_locktime),
            (keys::VERTICAL_THRESHOLD, self.vertical_threshold),
            (keys::HORIZONTAL_THRESHOLD, self.horizontal_threshold),
            (keys::VERTICAL_SCROLL_SPEED, self.vertical_scroll_speed),
            (keys::HORIZONTAL_SCROLL_SPEED, self.horizontal_scroll_speed),
            (keys::WHEEL_DELTA, self.wheel_delta),
            (keys::V_WHEEL_MOVE, self.v_wheel_move),
            (keys::H_WHEEL_MOVE, self.h_wheel_move),
            (keys::FIRST_MIN_THRESHOLD, self.first_min_threshold),
            (keys::SWITCHING_THRESHOLD, self.switching_threshold),
            (keys::NOTCH_SOUND_VOLUME, self.notch_sound_volume),
            (keys::INERTIAL_SCROLL_STRENGTH, self.inertial_scroll_strength),
            (keys::DRAG_THRESHOLD, self.drag_threshold),
        ] {
            map.insert(key.into(), value.to_string());
        }

        map
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        Option::None
    }
}

fn apply_bool(map: &BTreeMap<String, String>, key: &str, target: &mut bool) {
    if let Some(value) = map.get(key).and_then(|s| parse_bool(s)) {
        *target = value;
    }
}

fn apply_int(
    map: &BTreeMap<String, String>,
    key: &str,
    range: RangeInclusive<i32>,
    target: &mut i32,
) {
    if let Some(value) = map
        .get(key)
        .and_then(|s| s.parse::<i32>().ok())
        .filter(|n| range.contains(n))
    {
        *target = value;
    }
}

fn parse_custom_table(map: &BTreeMap<String, String>) -> CustomTableState {
    let threshold_raw = map.get(keys::CUSTOM_ACCEL_THRESHOLD);
    let multiplier_raw = map.get(keys::CUSTOM_ACCEL_MULTIPLIER);
    match (threshold_raw, multiplier_raw) {
        (Option::None, Option::None) => CustomTableState::NotWritten,
        (Some(_), Option::None) | (Option::None, Some(_)) => {
            CustomTableState::Invalid(CustomTableError::MissingPair)
        }
        (Some(t_str), Some(m_str)) => {
            let Ok(thresholds) = parse_csv(t_str, |s| s.parse::<i32>().ok()) else {
                return CustomTableState::Invalid(CustomTableError::ParseError);
            };
            let Ok(multipliers) = parse_csv(m_str, |s| s.parse::<f64>().ok()) else {
                return CustomTableState::Invalid(CustomTableError::ParseError);
            };
            if thresholds.is_empty() && multipliers.is_empty() {
                return CustomTableState::NotWritten;
            }
            match check_custom_table(&thresholds, &multipliers) {
                Some(err) => CustomTableState::Invalid(err),
                None => CustomTableState::Loaded {
                    thresholds,
                    multipliers,
                },
            }
        }
    }
}

/// Why a custom table cannot be used (LengthMismatch, InvalidThresholds or InvalidMultipliers),
/// as its lines are checked: the thresholds are looked up in ascending order, and a multiplier
/// that is not a number (NaN, inf) would make the delta invalid
pub fn check_custom_table(thresholds: &[i32], multipliers: &[f64]) -> Option<CustomTableError> {
    if thresholds.len() != multipliers.len() {
        Some(CustomTableError::LengthMismatch)
    } else if !(thresholds.iter().all(|&n| n >= 0) && thresholds.is_sorted_by(|a, b| a < b)) {
        Some(CustomTableError::InvalidThresholds)
    } else if !multipliers.iter().all(|&d| d.is_finite() && d >= 0.0) {
        Some(CustomTableError::InvalidMultipliers)
    } else {
        None
    }
}

/// A multiplier of an accel table as it is shown and written in the properties: with its decimal
/// point (1.0, as the tables in the Readme), read back as the same number
pub fn multiplier_text(d: f64) -> String {
    // -0 as 0 (a multiplier of 0 or more)
    let s = if d == 0.0 { 0.0 } else { d }.to_string();
    if s.contains(['.', 'e', 'E']) || !d.is_finite() { s } else { s + ".0" }
}

/// The custom table as written in the properties: the numbers separated by ", " (as in the Readme)
pub fn format_custom_table(thresholds: &[i32], multipliers: &[f64]) -> (String, String) {
    let join = |items: Vec<String>| items.join(", ");
    (
        join(thresholds.iter().map(i32::to_string).collect()),
        join(multipliers.iter().map(|&d| multiplier_text(d)).collect()),
    )
}

fn parse_csv<T>(raw: &str, parse_item: fn(&str) -> Option<T>) -> Result<Vec<T>, ()> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| parse_item(s).ok_or(()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_java_and_dotnet_runtime_values() {
        let cfg = Config::default_for_language(UiLanguage::Ja);
        assert_eq!(cfg.first_trigger, Trigger::RightDrag);
        assert_eq!(cfg.process_priority, ProcessPriority::AboveNormal);
        assert_eq!(cfg.accel_multiplier, AccelPreset::M5);
        assert_eq!(cfg.target_vk_code, TriggerKey::VkNonconvert);
        assert_eq!(cfg.vh_adjuster_method, VhAdjusterMethod::Switching);
        assert_eq!(cfg.ui_language, UiLanguage::Ja);

        assert!(!cfg.real_wheel_mode);
        assert!(cfg.cursor_change);
        assert!(cfg.horizontal_scroll);
        assert!(!cfg.reverse_scroll);
        assert!(!cfg.reverse_horizontal_scroll);
        assert!(!cfg.quick_first);
        assert!(!cfg.quick_turn);
        assert!(cfg.accel_table);
        assert!(!cfg.custom_accel_table);
        assert!(!cfg.dragged_lock);
        assert!(!cfg.swap_scroll);
        assert!(!cfg.send_middle_click);
        assert!(!cfg.keyboard_hook);
        assert!(!cfg.vh_adjuster_mode);
        assert!(cfg.first_prefer_vertical);
        assert!(cfg.admin_check);

        assert_eq!(cfg.poll_timeout, 200);
        assert_eq!(cfg.scroll_locktime, 200);
        assert_eq!(cfg.vertical_threshold, 0);
        assert_eq!(cfg.horizontal_threshold, 75);
        assert_eq!(cfg.wheel_delta, 120);
        assert_eq!(cfg.v_wheel_move, 60);
        assert_eq!(cfg.h_wheel_move, 60);
        assert_eq!(cfg.first_min_threshold, 5);
        assert_eq!(cfg.switching_threshold, 50);
        assert!(!cfg.notch_sound);
        assert_eq!(cfg.notch_sound_type, NotchSoundKind::Ratchet);
        assert_eq!(cfg.notch_sound_volume, 50);
        assert_eq!(cfg.drag_threshold, 3);
        assert!(!cfg.ignore_drag_with_shift);
        assert!(!cfg.ignore_drag_with_ctrl);
        assert!(!cfg.ignore_drag_with_alt);
        assert!(!cfg.ignore_drag_with_win);
        assert!(cfg.reinstall_hooks);

        let serialized = cfg.to_property_map();
        assert_eq!(serialized.len(), 44);
        assert!(!serialized.contains_key("passMode"));
        assert!(!serialized.contains_key(keys::CUSTOM_ACCEL_THRESHOLD));
        assert!(!serialized.contains_key(keys::CUSTOM_ACCEL_MULTIPLIER));
        assert_eq!(
            serialized.get(keys::FIRST_TRIGGER).map(String::as_str),
            Some("RightDragTrigger")
        );
    }

    #[test]
    fn parses_short_and_full_triggers_priorities_and_keys() {
        for (short, full, expected) in [
            ("LR", "LRTrigger", Trigger::Lr),
            ("Left", "LeftTrigger", Trigger::Left),
            ("Right", "RightTrigger", Trigger::Right),
            ("LX1", "LX1Trigger", Trigger::Lx1),
            ("LX2", "LX2Trigger", Trigger::Lx2),
            ("RX1", "RX1Trigger", Trigger::Rx1),
            ("RX2", "RX2Trigger", Trigger::Rx2),
            ("Middle", "MiddleTrigger", Trigger::Middle),
            ("X1", "X1Trigger", Trigger::X1),
            ("X2", "X2Trigger", Trigger::X2),
            ("LeftDrag", "LeftDragTrigger", Trigger::LeftDrag),
            ("RightDrag", "RightDragTrigger", Trigger::RightDrag),
            ("MiddleDrag", "MiddleDragTrigger", Trigger::MiddleDrag),
            ("X1Drag", "X1DragTrigger", Trigger::X1Drag),
            ("X2Drag", "X2DragTrigger", Trigger::X2Drag),
            ("None", "NoneTrigger", Trigger::None),
        ] {
            assert_eq!(Trigger::parse(short), Some(expected));
            assert_eq!(Trigger::parse(full), Some(expected));
            assert_eq!(expected.as_property_value(), full);
        }
        assert_eq!(Trigger::parse("invalid"), Option::None);

        assert_eq!(
            ProcessPriority::parse("Above Normal"),
            Some(ProcessPriority::AboveNormal)
        );
        assert_eq!(
            ProcessPriority::parse("AboveNormal"),
            Some(ProcessPriority::AboveNormal)
        );
        assert_eq!(ProcessPriority::parse("High"), Some(ProcessPriority::High));
        assert_eq!(
            ProcessPriority::parse("Normal"),
            Some(ProcessPriority::Normal)
        );
        assert_eq!(ProcessPriority::parse("Low"), Option::None);

        assert_eq!(TriggerKey::VkNonconvert.vk_code(), 0x1D);
        assert_eq!(TriggerKey::parse("None"), Some(TriggerKey::None));
        assert_eq!(TriggerKey::parse("VK_RMENU"), Some(TriggerKey::VkRmenu));
        // Each key by its name as written (VK_ and the name of the key, as in the other versions)
        for name in [
            "None", "VK_TAB", "VK_PAUSE", "VK_CAPITAL", "VK_CONVERT", "VK_NONCONVERT", "VK_PRIOR",
            "VK_NEXT", "VK_END", "VK_HOME", "VK_SNAPSHOT", "VK_INSERT", "VK_DELETE", "VK_LWIN",
            "VK_RWIN", "VK_APPS", "VK_NUMLOCK", "VK_SCROLL", "VK_LSHIFT", "VK_RSHIFT",
            "VK_LCONTROL", "VK_RCONTROL", "VK_LMENU", "VK_RMENU",
        ] {
            let key = TriggerKey::parse(name).unwrap();
            assert_eq!(key.as_property_value(), name);
        }
        assert_eq!(ProcessPriority::AboveNormal.as_property_value(), "AboveNormal");
        assert_eq!(UiLanguage::Ja.as_property_value(), "ja");
        assert_eq!(UiLanguage::parse("en"), Some(UiLanguage::En));

        assert_eq!(DEFAULT_ACCEL_THRESHOLD.len(), 12);
        assert_eq!(AccelPreset::M5.multipliers()[0], 1.0);
        assert_eq!(AccelPreset::M9.multipliers()[11], 8.7);
    }

    #[test]
    fn from_property_map_enforces_ranges_and_case_insensitive_booleans() {
        let mut map = BTreeMap::new();
        map.insert(keys::FIRST_TRIGGER.into(), "LR".into());
        map.insert(keys::PROCESS_PRIORITY.into(), "Above Normal".into());
        map.insert(keys::ACCEL_MULTIPLIER.into(), "M8".into());
        map.insert(keys::TARGET_VK_CODE.into(), "VK_LWIN".into());
        map.insert(keys::VH_ADJUSTER_METHOD.into(), "Fixed".into());
        map.insert(keys::UI_LANGUAGE.into(), "ja".into());

        // .NET writes "True"/"False"
        map.insert(keys::ACCEL_TABLE.into(), "False".into());
        map.insert(keys::REVERSE_SCROLL.into(), "True".into());
        map.insert(keys::ADMIN_CHECK.into(), "FALSE".into());
        map.insert(keys::SWAP_SCROLL.into(), "yes".into()); // invalid -> default false

        // Boundary values & out-of-range fallback
        map.insert(keys::POLL_TIMEOUT.into(), "50".into());
        map.insert(keys::SCROLL_LOCKTIME.into(), "500".into());
        map.insert(keys::VERTICAL_THRESHOLD.into(), "500".into());
        map.insert(keys::HORIZONTAL_THRESHOLD.into(), "501".into()); // out of bounds -> 75
        map.insert(keys::WHEEL_DELTA.into(), "9".into()); // out of bounds -> 120
        map.insert(keys::V_WHEEL_MOVE.into(), "10".into());
        map.insert(keys::H_WHEEL_MOVE.into(), "500".into());
        map.insert(keys::FIRST_MIN_THRESHOLD.into(), "10".into());
        map.insert(keys::SWITCHING_THRESHOLD.into(), "9".into()); // out of bounds -> 50

        let (cfg, table) = Config::from_property_map(&map, UiLanguage::En);
        assert_eq!(cfg.first_trigger, Trigger::Lr);
        assert_eq!(cfg.process_priority, ProcessPriority::AboveNormal);
        assert_eq!(cfg.accel_multiplier, AccelPreset::M8);
        assert_eq!(cfg.target_vk_code, TriggerKey::VkLwin);
        assert_eq!(cfg.vh_adjuster_method, VhAdjusterMethod::Fixed);
        assert_eq!(cfg.ui_language, UiLanguage::Ja);

        assert!(!cfg.accel_table);
        assert!(cfg.reverse_scroll);
        assert!(!cfg.admin_check);
        assert!(!cfg.swap_scroll);

        assert_eq!(cfg.poll_timeout, 50);
        assert_eq!(cfg.scroll_locktime, 500);
        assert_eq!(cfg.vertical_threshold, 500);
        assert_eq!(cfg.horizontal_threshold, 75);
        assert_eq!(cfg.wheel_delta, 120);
        assert_eq!(cfg.v_wheel_move, 10);
        assert_eq!(cfg.h_wheel_move, 500);
        assert_eq!(cfg.first_min_threshold, 10);
        assert_eq!(cfg.switching_threshold, 50);
        assert_eq!(table, CustomTableState::NotWritten);
    }

    #[test]
    fn notch_sound_settings_are_loaded_an_invalid_one_is_its_default_and_stored_as_set() {
        let load = |pairs: &[(&str, &str)]| {
            let map: BTreeMap<String, String> = pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            let cfg = Config::from_property_map(&map, UiLanguage::En).0;
            (cfg.notch_sound, cfg.notch_sound_type, cfg.notch_sound_volume)
        };
        let not_defaults = [
            (keys::NOTCH_SOUND, "True"),
            (keys::NOTCH_SOUND_TYPE, "Plastic"),
            (keys::NOTCH_SOUND_VOLUME, "80"),
        ];
        assert_eq!(load(&not_defaults), (true, NotchSoundKind::Plastic, 80));
        // Out of the range (1-100) or unknown: the default, whatever was loaded before
        assert_eq!(
            load(&[
                (keys::NOTCH_SOUND, "true"),
                (keys::NOTCH_SOUND_TYPE, "Bell"),
                (keys::NOTCH_SOUND_VOLUME, "0"),
            ]),
            (true, NotchSoundKind::Ratchet, 50)
        );
        assert_eq!(
            load(&[
                (keys::NOTCH_SOUND, "yes"),
                (keys::NOTCH_SOUND_TYPE, "Click"),
                (keys::NOTCH_SOUND_VOLUME, "101"),
            ]),
            (false, NotchSoundKind::Click, 50)
        );
        assert_eq!(load(&[(keys::NOTCH_SOUND_VOLUME, "1")]).2, 1);
        assert_eq!(load(&[(keys::NOTCH_SOUND_VOLUME, "100")]).2, 100);

        for kind in NotchSoundKind::ALL {
            assert_eq!(NotchSoundKind::parse(kind.as_property_value()), Some(kind));
        }

        // Stored as set, read back
        let cfg = Config {
            notch_sound: true,
            notch_sound_type: NotchSoundKind::Click,
            notch_sound_volume: 1,
            ..Config::default()
        };
        let map = cfg.to_property_map();
        assert_eq!(map.get(keys::NOTCH_SOUND).map(String::as_str), Some("true"));
        assert_eq!(map.get(keys::NOTCH_SOUND_TYPE).map(String::as_str), Some("Click"));
        assert_eq!(map.get(keys::NOTCH_SOUND_VOLUME).map(String::as_str), Some("1"));
        assert_eq!(Config::from_property_map(&map, UiLanguage::En).0, cfg);
    }

    #[test]
    fn inertial_scroll_settings_are_loaded_an_invalid_one_is_its_default_and_stored_as_set() {
        let load = |on: &str, strength: &str| {
            let map = [(keys::INERTIAL_SCROLL, on), (keys::INERTIAL_SCROLL_STRENGTH, strength)]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .into();
            let cfg = Config::from_property_map(&map, UiLanguage::En).0;
            (cfg.inertial_scroll, cfg.inertial_scroll_strength)
        };
        let default = Config::default();
        assert_eq!((default.inertial_scroll, default.inertial_scroll_strength), (false, 5));
        assert_eq!(load("true", "1"), (true, 1));
        assert_eq!(load("True", "10"), (true, 10));
        for strength in ["0", "11", "Strong"] {
            assert_eq!(load("yes", strength), (false, 5));
        }

        let cfg = Config { inertial_scroll: true, inertial_scroll_strength: 2, ..default };
        let map = cfg.to_property_map();
        assert_eq!(map.get("inertialScroll").map(String::as_str), Some("true"));
        assert_eq!(map.get("inertialScrollStrength").map(String::as_str), Some("2"));
        assert_eq!(Config::from_property_map(&map, UiLanguage::En).0, cfg);
    }

    #[test]
    fn scroll_speeds_are_loaded_an_invalid_one_is_its_default_and_stored_as_set() {
        let load = |vertical: &str, horizontal: &str| {
            let map = [
                ("verticalScrollSpeed", vertical),
                ("horizontalScrollSpeed", horizontal),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
            let cfg = Config::from_property_map(&map, UiLanguage::En).0;
            (cfg.vertical_scroll_speed, cfg.horizontal_scroll_speed)
        };
        let default = Config::default();
        assert_eq!((default.vertical_scroll_speed, default.horizontal_scroll_speed), (100, 100));
        assert_eq!(load("10", "200"), (10, 200));
        // Not only the tens of the slider
        assert_eq!(load("75", "123"), (75, 123));
        for speed in ["9", "201", "fast", "-50"] {
            assert_eq!(load(speed, "50"), (100, 50));
            assert_eq!(load("50", speed), (50, 100));
        }

        let cfg = Config { vertical_scroll_speed: 40, horizontal_scroll_speed: 150, ..default };
        let map = cfg.to_property_map();
        assert_eq!(map.get("verticalScrollSpeed").map(String::as_str), Some("40"));
        assert_eq!(map.get("horizontalScrollSpeed").map(String::as_str), Some("150"));
        assert_eq!(Config::from_property_map(&map, UiLanguage::En).0, cfg);
    }

    #[test]
    fn the_horizontal_scroll_is_reversed_as_the_vertical_one_unless_the_file_says() {
        let load = |pairs: &[(&str, &str)]| {
            let map = pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            let cfg = Config::from_property_map(&map, UiLanguage::En).0;
            (cfg.reverse_scroll, cfg.reverse_horizontal_scroll)
        };
        let (vertical, horizontal) = ("reverseScroll", "reverseHorizontalScroll");
        assert_eq!(load(&[]), (false, false));
        assert_eq!(load(&[(vertical, "true")]), (true, true));
        assert_eq!(load(&[(vertical, "true"), (horizontal, "yes")]), (true, true));
        assert_eq!(load(&[(horizontal, "")]), (false, false));
        assert_eq!(load(&[(vertical, "true"), (horizontal, "false")]), (true, false));
        assert_eq!(load(&[(horizontal, "True")]), (false, true));
    }

    #[test]
    fn drag_threshold_is_loaded_in_0_500_else_its_default_3() {
        let load = |value: Option<&str>| {
            let map: BTreeMap<String, String> = value
                .map(|v| (keys::DRAG_THRESHOLD.to_owned(), v.to_owned()))
                .into_iter()
                .collect();
            Config::from_property_map(&map, UiLanguage::En).0.drag_threshold
        };
        assert_eq!(Config::default().drag_threshold, 3);
        assert_eq!(load(Some("500")), 500);
        assert_eq!(load(Some("7")), 7);
        // 0 stored (the default before 3) is kept
        assert_eq!(load(Some("0")), 0);
        assert_eq!(load(Some("501")), 3);
        assert_eq!(load(Some("-1")), 3);
        assert_eq!(load(Some("x")), 3);
        // Missing (the properties of 2.16.0 and before)
        assert_eq!(load(None), 3);

        let cfg = Config {
            drag_threshold: 7,
            ..Config::default()
        };
        let map = cfg.to_property_map();
        assert_eq!(map.get(keys::DRAG_THRESHOLD).map(String::as_str), Some("7"));
        assert_eq!(Config::from_property_map(&map, UiLanguage::En).0, cfg);
    }

    #[test]
    fn modifier_keys_of_the_drag_triggers_and_reinstall_hooks_are_loaded_and_stored() {
        let load = |pairs: &[(&str, &str)]| {
            let map: BTreeMap<String, String> = pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            let cfg = Config::from_property_map(&map, UiLanguage::En).0;
            (
                [
                    cfg.ignore_drag_with_shift,
                    cfg.ignore_drag_with_ctrl,
                    cfg.ignore_drag_with_alt,
                    cfg.ignore_drag_with_win,
                ],
                cfg.reinstall_hooks,
            )
        };
        // Missing (the properties of 2.17.0 and before): the defaults
        assert_eq!(load(&[]), ([false; 4], true));
        // .NET writes "True"/"False"
        assert_eq!(
            load(&[
                (keys::IGNORE_DRAG_WITH_SHIFT, "True"),
                (keys::IGNORE_DRAG_WITH_CTRL, "true"),
                (keys::IGNORE_DRAG_WITH_ALT, "TRUE"),
                (keys::IGNORE_DRAG_WITH_WIN, "True"),
                (keys::REINSTALL_HOOKS, "False"),
            ]),
            ([true; 4], false)
        );
        // Invalid: the default
        assert_eq!(
            load(&[(keys::IGNORE_DRAG_WITH_ALT, "yes"), (keys::REINSTALL_HOOKS, "no")]),
            ([false; 4], true)
        );

        let cfg = Config {
            ignore_drag_with_alt: true,
            ignore_drag_with_win: true,
            reinstall_hooks: false,
            ..Config::default()
        };
        let map = cfg.to_property_map();
        assert_eq!(map.get(keys::IGNORE_DRAG_WITH_SHIFT).map(String::as_str), Some("false"));
        assert_eq!(map.get(keys::IGNORE_DRAG_WITH_ALT).map(String::as_str), Some("true"));
        assert_eq!(map.get(keys::REINSTALL_HOOKS).map(String::as_str), Some("false"));
        assert_eq!(Config::from_property_map(&map, UiLanguage::En).0, cfg);
    }

    #[test]
    fn custom_accel_table_validation_covers_all_cases() {
        let parse = |t: Option<&str>, m: Option<&str>| {
            let mut map = BTreeMap::new();
            if let Some(v) = t {
                map.insert(keys::CUSTOM_ACCEL_THRESHOLD.into(), v.into());
            }
            if let Some(v) = m {
                map.insert(keys::CUSTOM_ACCEL_MULTIPLIER.into(), v.into());
            }
            Config::from_property_map(&map, UiLanguage::En).1
        };

        assert_eq!(parse(Option::None, Option::None), CustomTableState::NotWritten);
        assert_eq!(parse(Some(","), Some(", ")), CustomTableState::NotWritten);
        assert_eq!(
            parse(Some("1, 2"), Option::None),
            CustomTableState::Invalid(CustomTableError::MissingPair)
        );
        assert_eq!(
            parse(Option::None, Some("1.0")),
            CustomTableState::Invalid(CustomTableError::MissingPair)
        );
        assert_eq!(
            parse(Some("1, abc"), Some("1.0, 2.0")),
            CustomTableState::Invalid(CustomTableError::ParseError)
        );
        assert_eq!(
            parse(Some("1, 2, 3"), Some("1.0, 2.0")),
            CustomTableState::Invalid(CustomTableError::LengthMismatch)
        );
        assert_eq!(
            parse(Some("1, 2, 2"), Some("1.0, 2.0, 3.0")),
            CustomTableState::Invalid(CustomTableError::InvalidThresholds)
        );
        assert_eq!(
            parse(Some("-1, 2"), Some("1.0, 2.0")),
            CustomTableState::Invalid(CustomTableError::InvalidThresholds)
        );
        assert_eq!(
            parse(Some("1, 5"), Some("1.0, NaN")),
            CustomTableState::Invalid(CustomTableError::InvalidMultipliers)
        );
        assert_eq!(
            parse(Some("1, 5"), Some("1.0, Infinity")),
            CustomTableState::Invalid(CustomTableError::InvalidMultipliers)
        );
        assert_eq!(
            parse(Some("1, 5"), Some("1.0, -0.5")),
            CustomTableState::Invalid(CustomTableError::InvalidMultipliers)
        );
        assert_eq!(
            parse(Some("0, 5, 10"), Some("0.5, 1.5, 3")),
            CustomTableState::Loaded {
                thresholds: vec![0, 5, 10],
                multipliers: vec![0.5, 1.5, 3.0],
            }
        );
    }

    #[test]
    fn a_custom_table_is_written_with_the_decimal_points_and_read_back() {
        let (t, m) = format_custom_table(&[0, 5, 10], &[1.0, 2.5, 0.1 + 0.2]);
        assert_eq!(t, "0, 5, 10");
        assert_eq!(m, "1.0, 2.5, 0.30000000000000004");
        let map = BTreeMap::from([
            (keys::CUSTOM_ACCEL_THRESHOLD.to_owned(), t),
            (keys::CUSTOM_ACCEL_MULTIPLIER.to_owned(), m),
        ]);
        assert_eq!(
            Config::from_property_map(&map, UiLanguage::En).1,
            CustomTableState::Loaded {
                thresholds: vec![0, 5, 10],
                multipliers: vec![1.0, 2.5, 0.1 + 0.2],
            }
        );
        assert_eq!(multiplier_text(1e21), "1000000000000000000000.0");
        assert_eq!(multiplier_text(-0.0), "0.0");
        assert_eq!(check_custom_table(&[1, 2], &[1.0]), Some(CustomTableError::LengthMismatch));
        assert_eq!(check_custom_table(&[], &[]), None);
    }
}
