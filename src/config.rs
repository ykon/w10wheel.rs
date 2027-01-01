use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::str::FromStr;

use serde_json::{Map, Value};
use strum::{EnumString, IntoStaticStr};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_APPS, VK_CAPITAL, VK_CONVERT, VK_DELETE, VK_END, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_NEXT, VK_NONCONVERT, VK_NUMLOCK, VK_PAUSE, VK_PRIOR, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SNAPSHOT, VK_TAB,
};

/// The names of the settings in the settings file, shared with the Java and .NET versions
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

    // The custom acceleration table, two arrays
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

/// The sound of the notch sound (notch_sound): its name in the settings as in Java and .NET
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

    /// The settings with their names in the settings file, those of a choice first
    fn fields(&mut self) -> Vec<(&'static str, Field<'_>)> {
        use Field::{Choice, OnOff};
        let number = |value, range| Field::Number(value, range);
        vec![
            (keys::FIRST_TRIGGER, Choice(&mut self.first_trigger)),
            (keys::ACCEL_MULTIPLIER, Choice(&mut self.accel_multiplier)),
            (keys::PROCESS_PRIORITY, Choice(&mut self.process_priority)),
            (keys::TARGET_VK_CODE, Choice(&mut self.target_vk_code)),
            (keys::VH_ADJUSTER_METHOD, Choice(&mut self.vh_adjuster_method)),
            (keys::UI_LANGUAGE, Choice(&mut self.ui_language)),
            (keys::NOTCH_SOUND_TYPE, Choice(&mut self.notch_sound_type)),
            (keys::REAL_WHEEL_MODE, OnOff(&mut self.real_wheel_mode)),
            (keys::CURSOR_CHANGE, OnOff(&mut self.cursor_change)),
            (keys::HORIZONTAL_SCROLL, OnOff(&mut self.horizontal_scroll)),
            (keys::REVERSE_SCROLL, OnOff(&mut self.reverse_scroll)),
            (keys::REVERSE_HORIZONTAL_SCROLL, OnOff(&mut self.reverse_horizontal_scroll)),
            (keys::QUICK_FIRST, OnOff(&mut self.quick_first)),
            (keys::QUICK_TURN, OnOff(&mut self.quick_turn)),
            (keys::ACCEL_TABLE, OnOff(&mut self.accel_table)),
            (keys::CUSTOM_ACCEL_TABLE, OnOff(&mut self.custom_accel_table)),
            (keys::DRAGGED_LOCK, OnOff(&mut self.dragged_lock)),
            (keys::SWAP_SCROLL, OnOff(&mut self.swap_scroll)),
            (keys::SEND_MIDDLE_CLICK, OnOff(&mut self.send_middle_click)),
            (keys::KEYBOARD_HOOK, OnOff(&mut self.keyboard_hook)),
            (keys::VH_ADJUSTER_MODE, OnOff(&mut self.vh_adjuster_mode)),
            (keys::FIRST_PREFER_VERTICAL, OnOff(&mut self.first_prefer_vertical)),
            (keys::ADMIN_CHECK, OnOff(&mut self.admin_check)),
            (keys::NOTCH_SOUND, OnOff(&mut self.notch_sound)),
            (keys::INERTIAL_SCROLL, OnOff(&mut self.inertial_scroll)),
            (keys::IGNORE_DRAG_WITH_SHIFT, OnOff(&mut self.ignore_drag_with_shift)),
            (keys::IGNORE_DRAG_WITH_CTRL, OnOff(&mut self.ignore_drag_with_ctrl)),
            (keys::IGNORE_DRAG_WITH_ALT, OnOff(&mut self.ignore_drag_with_alt)),
            (keys::IGNORE_DRAG_WITH_WIN, OnOff(&mut self.ignore_drag_with_win)),
            (keys::REINSTALL_HOOKS, OnOff(&mut self.reinstall_hooks)),
            (keys::POLL_TIMEOUT, number(&mut self.poll_timeout, POLL_TIMEOUT_RANGE)),
            (keys::SCROLL_LOCKTIME, number(&mut self.scroll_locktime, SCROLL_LOCKTIME_RANGE)),
            (keys::VERTICAL_THRESHOLD, number(&mut self.vertical_threshold, VERTICAL_THRESHOLD_RANGE)),
            (keys::HORIZONTAL_THRESHOLD, number(&mut self.horizontal_threshold, HORIZONTAL_THRESHOLD_RANGE)),
            (keys::VERTICAL_SCROLL_SPEED, number(&mut self.vertical_scroll_speed, SCROLL_SPEED_RANGE)),
            (keys::HORIZONTAL_SCROLL_SPEED, number(&mut self.horizontal_scroll_speed, SCROLL_SPEED_RANGE)),
            (keys::WHEEL_DELTA, number(&mut self.wheel_delta, WHEEL_DELTA_RANGE)),
            (keys::V_WHEEL_MOVE, number(&mut self.v_wheel_move, V_WHEEL_MOVE_RANGE)),
            (keys::H_WHEEL_MOVE, number(&mut self.h_wheel_move, H_WHEEL_MOVE_RANGE)),
            (keys::FIRST_MIN_THRESHOLD, number(&mut self.first_min_threshold, FIRST_MIN_THRESHOLD_RANGE)),
            (keys::SWITCHING_THRESHOLD, number(&mut self.switching_threshold, SWITCHING_THRESHOLD_RANGE)),
            (keys::NOTCH_SOUND_VOLUME, number(&mut self.notch_sound_volume, NOTCH_SOUND_VOLUME_RANGE)),
            (
                keys::INERTIAL_SCROLL_STRENGTH,
                number(&mut self.inertial_scroll_strength, INERTIAL_SCROLL_STRENGTH_RANGE),
            ),
            (keys::DRAG_THRESHOLD, number(&mut self.drag_threshold, DRAG_THRESHOLD_RANGE)),
        ]
    }

    /// The settings of a profile (`settings` in the settings file): each that is not there, or not
    /// valid, has its default value
    pub fn from_settings(settings: &Map<String, Value>, system_lang: UiLanguage) -> Self {
        let mut config = Self::default_for_language(system_lang);
        for (key, field) in config.fields() {
            if let Some(value) = settings.get(key) {
                field.set(value);
            }
        }
        config
    }

    /// All of them, by their names in the settings file
    pub fn to_settings(&self) -> Map<String, Value> {
        self.clone().fields().into_iter().map(|(key, field)| (key.to_owned(), field.value())).collect()
    }

    /// The settings of the properties file of an older version (names and texts): those valid, as in
    /// the settings file. Not a choice that is not known: as it is written, from_settings ignores it.
    pub(crate) fn settings_of_texts(texts: &BTreeMap<String, String>) -> Map<String, Value> {
        let read = |key: &str, field: &Field| -> Option<Value> {
            let text = texts.get(key)?;
            match field {
                Field::OnOff(_) => parse_bool(text).map(Value::from),
                Field::Number(_, range) => text.parse().ok().filter(|n| range.contains(n)).map(Value::from),
                Field::Choice(_) => Some(Value::from(text.as_str())),
            }
        };
        let mut config = Self::default();
        let mut settings: Map<_, _> =
            config.fields().iter().filter_map(|(key, field)| Some(((*key).to_owned(), read(key, field)?))).collect();
        // That was of both directions before there was one for the horizontal scroll
        if !settings.contains_key(keys::REVERSE_HORIZONTAL_SCROLL)
            && let Some(reverse) = settings.get(keys::REVERSE_SCROLL).cloned()
        {
            settings.insert(keys::REVERSE_HORIZONTAL_SCROLL.to_owned(), reverse);
        }
        settings
    }
}

/// A setting as it is read and written in the settings file
enum Field<'a> {
    OnOff(&'a mut bool),
    Number(&'a mut i32, RangeInclusive<i32>),
    Choice(&'a mut dyn ChoiceField),
}

/// One of the enums above
trait ChoiceField {
    fn set_name(&mut self, name: &str);
    fn name(&self) -> &'static str;
}

impl<T: Copy + FromStr + Into<&'static str>> ChoiceField for T {
    fn set_name(&mut self, name: &str) {
        if let Ok(value) = name.parse() {
            *self = value;
        }
    }

    fn name(&self) -> &'static str {
        (*self).into()
    }
}

impl Field<'_> {
    /// Not changed if `value` is not valid
    fn set(self, value: &Value) {
        match self {
            Self::OnOff(b) => *b = value.as_bool().unwrap_or(*b),
            Self::Number(n, range) => *n = as_i32(value).filter(|n| range.contains(n)).unwrap_or(*n),
            Self::Choice(choice) => {
                if let Some(name) = value.as_str() {
                    choice.set_name(name);
                }
            }
        }
    }

    fn value(self) -> Value {
        match self {
            Self::OnOff(b) => (*b).into(),
            Self::Number(n, _) => (*n).into(),
            Self::Choice(choice) => choice.name().into(),
        }
    }
}

/// An integer written as one: neither 1.0 nor 1e2
pub(crate) fn as_i32(value: &Value) -> Option<i32> {
    value.as_i64().and_then(|n| n.try_into().ok())
}

/// "true" or "false" in any case, as the older versions wrote them
pub(crate) fn parse_bool(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        Option::None
    }
}

impl CustomTableState {
    /// The custom table of the settings of a profile: its two arrays are read together
    pub fn from_settings(settings: &Map<String, Value>) -> Self {
        // None: not an array, or one of its values is not a number (of the type)
        fn numbers<T>(value: &Value, read: fn(&Value) -> Option<T>) -> Option<Vec<T>> {
            value.as_array()?.iter().map(read).collect()
        }
        let (thresholds, multipliers) =
            match (settings.get(keys::CUSTOM_ACCEL_THRESHOLD), settings.get(keys::CUSTOM_ACCEL_MULTIPLIER)) {
                (None, None) => return Self::NotWritten,
                (Some(t), Some(m)) => (numbers(t, as_i32), numbers(m, Value::as_f64)),
                _ => return Self::Invalid(CustomTableError::MissingPair),
            };
        let (Some(thresholds), Some(multipliers)) = (thresholds, multipliers) else {
            return Self::Invalid(CustomTableError::ParseError);
        };
        if thresholds.is_empty() && multipliers.is_empty() {
            return Self::NotWritten;
        }
        match check_custom_table(&thresholds, &multipliers) {
            Some(err) => Self::Invalid(err),
            None => Self::Loaded { thresholds, multipliers },
        }
    }
}

/// What the dialog that edits the custom table starts from if it is not valid: the numbers and the
/// texts as they are written, another value empty
pub fn custom_table_texts(settings: &Map<String, Value>) -> (Vec<String>, Vec<String>) {
    let text = |value: &Value| match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let texts = |key| {
        settings.get(key).and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().map(text).collect())
    };
    (texts(keys::CUSTOM_ACCEL_THRESHOLD), texts(keys::CUSTOM_ACCEL_MULTIPLIER))
}

/// The custom table of the properties file of an older version, even if it is not valid (the settings
/// window tells why). Neither of its lines if one has something that is not a number: it cannot be
/// written.
pub(crate) fn custom_table_of_texts(texts: &BTreeMap<String, String>) -> Map<String, Value> {
    fn numbers<T: Into<Value>>(text: &str, read: fn(&str) -> Option<T>) -> Option<Value> {
        text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| read(s).map(T::into)).collect()
    }
    let thresholds = texts.get(keys::CUSTOM_ACCEL_THRESHOLD).map(|s| numbers(s, |s| s.parse::<i32>().ok()));
    let multipliers = texts
        .get(keys::CUSTOM_ACCEL_MULTIPLIER)
        .map(|s| numbers(s, |s| s.parse::<f64>().ok().filter(|d| d.is_finite())));
    if thresholds == Some(None) || multipliers == Some(None) {
        return Map::new();
    }
    [(keys::CUSTOM_ACCEL_THRESHOLD, thresholds), (keys::CUSTOM_ACCEL_MULTIPLIER, multipliers)]
        .into_iter()
        .filter_map(|(key, numbers)| Some((key.to_owned(), numbers??)))
        .collect()
}

/// Why a custom table cannot be used (LengthMismatch, InvalidThresholds or InvalidMultipliers),
/// as it is checked when read: the thresholds are looked up in ascending order, and a multiplier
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

/// A multiplier of an accel table as it is shown: with its decimal point (1.0, as the tables in the
/// Readme), read back as the same number
pub fn multiplier_text(d: f64) -> String {
    // -0 as 0 (a multiplier of 0 or more)
    let s = if d == 0.0 { 0.0 } else { d }.to_string();
    if s.contains(['.', 'e', 'E']) || !d.is_finite() { s } else { s + ".0" }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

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

        let settings = cfg.to_settings();
        assert_eq!(settings.len(), 44);
        assert_eq!(settings[keys::FIRST_TRIGGER], "RightDragTrigger");
        assert_eq!(Config::from_settings(&settings, UiLanguage::En), cfg);
        assert_eq!(Config::from_settings(&Map::new(), UiLanguage::Ja), cfg);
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

    fn settings(json: Value) -> Map<String, Value> {
        json.as_object().unwrap().clone()
    }

    #[test]
    fn a_setting_not_valid_has_its_default_value_and_the_others_are_read() {
        let read = |json| Config::from_settings(&settings(json), UiLanguage::En);
        let config = read(json!({
            "firstTrigger": "LR", "processPriority": "Above Normal", "uiLanguage": "ja",
            "accelTable": false, "verticalThreshold": 500, "dragThreshold": 0, "unknown": 1
        }));
        let expected = Config {
            first_trigger: Trigger::Lr,
            ui_language: UiLanguage::Ja,
            accel_table: false,
            vertical_threshold: 500,
            drag_threshold: 0,
            ..Config::default()
        };
        assert_eq!(config, expected);
        // Written with the whole names
        assert_eq!(config.to_settings()["firstTrigger"], "LRTrigger");
        for (name, value) in [
            ("firstTrigger", json!("lr")),
            ("accelTable", json!("false")),
            ("accelTable", Value::Null),
            ("dragThreshold", json!(501)),
            ("dragThreshold", json!(-1)),
            ("dragThreshold", json!(7.0)),
            ("dragThreshold", json!("7")),
            ("dragThreshold", json!(4_294_967_303_u64)),
        ] {
            assert_eq!(read(json!({ name: value })), Config::default(), "{name}: {value}");
        }
    }

    #[test]
    fn the_texts_of_an_older_version_are_made_settings_if_they_are_valid() {
        let read = |lines: &[(&str, &str)]| {
            let texts = lines.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            Value::Object(Config::settings_of_texts(&texts))
        };
        assert_eq!(
            read(&[
                ("firstTrigger", "LR"),
                ("accelMultiplier", "M4"),
                ("cursorChange", "False"),
                ("quickFirst", "yes"),
                ("wheelDelta", "+50"),
                ("pollTimeout", "49"),
                ("unknown", "1"),
            ]),
            json!({ "firstTrigger": "LR", "accelMultiplier": "M4", "cursorChange": false, "wheelDelta": 50 })
        );
        let reverse = |lines: &[(&str, &str)]| read(lines).get("reverseHorizontalScroll").cloned();
        let (vertical, horizontal) = ("reverseScroll", "reverseHorizontalScroll");
        assert_eq!(reverse(&[]), None);
        assert_eq!(reverse(&[(vertical, "true")]), Some(json!(true)));
        assert_eq!(reverse(&[(vertical, "True"), (horizontal, "yes")]), Some(json!(true)));
        assert_eq!(reverse(&[(vertical, "true"), (horizontal, "false")]), Some(json!(false)));
    }

    #[test]
    fn why_a_custom_table_is_not_valid_is_told() {
        let read = |t: Value, m: Value| {
            let mut map = settings(json!({ "customAccelThreshold": t, "customAccelMultiplier": m }));
            map.retain(|_, value| !value.is_null());
            CustomTableState::from_settings(&map)
        };
        assert_eq!(read(Value::Null, Value::Null), CustomTableState::NotWritten);
        assert_eq!(read(json!([]), json!([])), CustomTableState::NotWritten);
        for (t, m, error) in [
            (json!([1, 2]), Value::Null, CustomTableError::MissingPair),
            (Value::Null, json!([]), CustomTableError::MissingPair),
            (json!([1, "2"]), json!([1, 2]), CustomTableError::ParseError),
            (json!([1, 2.0]), json!([1, 2]), CustomTableError::ParseError),
            (json!("1, 2"), json!([1, 2]), CustomTableError::ParseError),
            (json!([1, 2, 3]), json!([1, 2]), CustomTableError::LengthMismatch),
            (json!([1, 2, 2]), json!([1, 2, 3]), CustomTableError::InvalidThresholds),
            (json!([-1, 2]), json!([1, 2]), CustomTableError::InvalidThresholds),
            (json!([1, 5]), json!([1, -0.5]), CustomTableError::InvalidMultipliers),
        ] {
            assert_eq!(read(t, m), CustomTableState::Invalid(error));
        }
        assert_eq!(
            read(json!([0, 5]), json!([0.5, 3])),
            CustomTableState::Loaded { thresholds: vec![0, 5], multipliers: vec![0.5, 3.0] }
        );
        assert_eq!(multiplier_text(1e21), "1000000000000000000000.0");
        assert_eq!(multiplier_text(-0.0), "0.0");
        assert_eq!(check_custom_table(&[], &[]), None);
    }
}
