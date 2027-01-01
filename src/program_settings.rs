//! The settings of the scroll by program (`ListKind::Programs`), as .NET (ProgramSettings.fs): for
//! each program in the list, only those set for it, used instead of the settings of all the
//! programs. How they are written in the settings file, what a scroll uses with them, and which
//! settings of all the programs are used with them (`SettingUses`).

use serde_json::{Map, Value};

use crate::config::{Config, SCROLL_SPEED_RANGE, as_i32, keys, parse_bool};
use crate::program_list::ProgramList;

/// The settings set for a program: None, as for all the programs
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    pub horizontal_scroll: Option<bool>,
    pub vertical_scroll_speed: Option<i32>,
    pub horizontal_scroll_speed: Option<i32>,
    pub inertial_scroll: Option<bool>,
    pub real_wheel_mode: Option<bool>,
}

impl Overrides {
    /// A line of the file of an older version in the brackets of a program. A value not valid (e.g. out of its range)
    /// is as not set: the last line of a name wins, as in the properties file.
    fn set_line(&mut self, line: &str) {
        let Some((key, value)) = line.split_once('=') else {
            return;
        };
        let value = value.trim();
        let speed = || value.parse().ok().filter(|n| SCROLL_SPEED_RANGE.contains(n));
        match key.trim() {
            keys::HORIZONTAL_SCROLL => self.horizontal_scroll = parse_bool(value),
            keys::VERTICAL_SCROLL_SPEED => self.vertical_scroll_speed = speed(),
            keys::HORIZONTAL_SCROLL_SPEED => self.horizontal_scroll_speed = speed(),
            keys::INERTIAL_SCROLL => self.inertial_scroll = parse_bool(value),
            keys::REAL_WHEEL_MODE => self.real_wheel_mode = parse_bool(value),
            _ => {}
        }
    }

    /// Those of an element of the list of the settings file: one not valid is as not set
    pub(crate) fn read(program: &Map<String, Value>) -> Self {
        let on_off = |key| program.get(key)?.as_bool();
        let speed = |key| as_i32(program.get(key)?).filter(|n| SCROLL_SPEED_RANGE.contains(n));
        Self {
            horizontal_scroll: on_off(keys::HORIZONTAL_SCROLL),
            vertical_scroll_speed: speed(keys::VERTICAL_SCROLL_SPEED),
            horizontal_scroll_speed: speed(keys::HORIZONTAL_SCROLL_SPEED),
            inertial_scroll: on_off(keys::INERTIAL_SCROLL),
            real_wheel_mode: on_off(keys::REAL_WHEEL_MODE),
        }
    }

    /// By their names in the settings file, None for one not set
    fn values(&self) -> [(&'static str, Option<Value>); 5] {
        [
            (keys::HORIZONTAL_SCROLL, self.horizontal_scroll.map(Value::from)),
            (keys::VERTICAL_SCROLL_SPEED, self.vertical_scroll_speed.map(Value::from)),
            (keys::HORIZONTAL_SCROLL_SPEED, self.horizontal_scroll_speed.map(Value::from)),
            (keys::INERTIAL_SCROLL, self.inertial_scroll.map(Value::from)),
            (keys::REAL_WHEEL_MODE, self.real_wheel_mode.map(Value::from)),
        ]
    }

    /// Only those that change are written in the element of the program. Whether some do.
    pub(crate) fn write(&self, program: &mut Map<String, Value>) -> bool {
        let current = Self::read(program);
        for ((key, value), (_, before)) in self.values().into_iter().zip(current.values()) {
            if value == before {
                continue;
            }
            match value {
                Some(value) => program.insert(key.to_owned(), value),
                None => program.shift_remove(key),
            };
        }
        *self != current
    }
}

/// The programs and their settings from the lines of the file of an older version: each program in brackets (the
/// first and the last of its line: a path can have some), then its settings, by their names in the
/// properties file (key=value). Not lines of the properties file: a path can have "#", which starts
/// a comment there. The settings after a program already in, a line in brackets that is not valid,
/// or before the first program, are dropped: never given to another program.
pub(crate) fn parse(lines: &[String]) -> ProgramList {
    let mut programs = ProgramList::new();
    let mut current: Option<&str> = None;
    for line in lines {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('[') {
            // `add` is false for an empty one and for one already in
            current = rest.strip_suffix(']').filter(|entry| programs.add(entry));
        } else if let Some(entry) = current {
            programs.update(entry, |overrides| overrides.set_line(line));
        }
    }
    programs
}

/// The settings that a program can have of its own, as a scroll uses them
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollSettings {
    pub horizontal_scroll: bool,
    pub vertical_scroll_speed: i32,
    pub horizontal_scroll_speed: i32,
    pub inertial_scroll: bool,
    pub real_wheel_mode: bool,
}

impl ScrollSettings {
    /// Those of all the programs
    pub fn of(config: &Config) -> Self {
        Self {
            horizontal_scroll: config.horizontal_scroll,
            vertical_scroll_speed: config.vertical_scroll_speed,
            horizontal_scroll_speed: config.horizontal_scroll_speed,
            inertial_scroll: config.inertial_scroll,
            real_wheel_mode: config.real_wheel_mode,
        }
    }

    pub fn with(&self, o: &Overrides) -> Self {
        Self {
            horizontal_scroll: o.horizontal_scroll.unwrap_or(self.horizontal_scroll),
            vertical_scroll_speed: o.vertical_scroll_speed.unwrap_or(self.vertical_scroll_speed),
            horizontal_scroll_speed: o.horizontal_scroll_speed.unwrap_or(self.horizontal_scroll_speed),
            inertial_scroll: o.inertial_scroll.unwrap_or(self.inertial_scroll),
            real_wheel_mode: o.real_wheel_mode.unwrap_or(self.real_wheel_mode),
        }
    }
}

/// Which settings of all the programs are used by some scroll, with the settings of the programs:
/// the settings window shows and enables them by it (e.g. those of Real Wheel Mode also when only a
/// program has it on). A setting that a program can have of its own is used only by the scrolls
/// without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingUses {
    /// Some scroll is horizontal too
    pub horizontal_scroll: bool,
    /// Some scroll is in Real Wheel Mode
    pub real_wheel_mode: bool,
    /// Some scroll is not in Real Wheel Mode (its speed follows that of the ball)
    pub smooth: bool,
    /// Some scroll is horizontal in Real Wheel Mode
    pub horizontal_real_wheel: bool,
    /// Some scroll is with the VH Adjuster
    pub vh_adjuster: bool,
    /// Some scroll (horizontal too) is without the VH Adjuster: it has the thresholds
    pub vertical_threshold: bool,
    pub horizontal_threshold: bool,
    pub inertial_scroll: bool,
    /// ... and not in Real Wheel Mode
    pub inertial_scroll_strength: bool,
    /// The setting of all the programs is used, by those without their own
    pub common_vertical_speed: bool,
    pub common_horizontal_speed: bool,
    /// The same, but for Real Wheel Mode: its row stays, disabled
    pub common_horizontal_speed_shown: bool,
    pub common_inertial_scroll: bool,
}

impl SettingUses {
    pub fn of(config: &Config, programs: &ProgramList) -> Self {
        let common = ScrollSettings::of(config);
        let scrolls: Vec<(Overrides, ScrollSettings)> =
            std::iter::once((Overrides::default(), common))
                .chain(programs.programs().map(|(_, o)| (*o, common.with(o))))
                .collect();
        let used = |f: &dyn Fn(&ScrollSettings) -> bool| scrolls.iter().any(|(_, s)| f(s));
        let common_used = |own: &dyn Fn(&Overrides) -> bool, f: &dyn Fn(&ScrollSettings) -> bool| {
            scrolls.iter().any(|(o, s)| !own(o) && f(s))
        };
        let vh_adjuster = |s: &ScrollSettings| s.horizontal_scroll && config.vh_adjuster_mode;
        let own_horizontal_speed = |o: &Overrides| o.horizontal_scroll_speed.is_some();
        Self {
            horizontal_scroll: used(&|s| s.horizontal_scroll),
            real_wheel_mode: used(&|s| s.real_wheel_mode),
            smooth: used(&|s| !s.real_wheel_mode),
            horizontal_real_wheel: used(&|s| s.real_wheel_mode && s.horizontal_scroll),
            vh_adjuster: used(&vh_adjuster),
            vertical_threshold: used(&|s| !vh_adjuster(s)),
            horizontal_threshold: used(&|s| s.horizontal_scroll && !vh_adjuster(s)),
            inertial_scroll: used(&|s| s.inertial_scroll),
            inertial_scroll_strength: used(&|s| s.inertial_scroll && !s.real_wheel_mode),
            common_vertical_speed: common_used(&|o| o.vertical_scroll_speed.is_some(), &|s| {
                !s.real_wheel_mode
            }),
            common_horizontal_speed: common_used(&own_horizontal_speed, &|s| {
                s.horizontal_scroll && !s.real_wheel_mode
            }),
            common_horizontal_speed_shown: common_used(&own_horizontal_speed, &|s| {
                s.horizontal_scroll
            }),
            common_inertial_scroll: common_used(&|o| o.inertial_scroll.is_some(), &|s| {
                !s.real_wheel_mode
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parsed(text: &str) -> Vec<(String, Overrides)> {
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        parse(&lines).programs().map(|(e, o)| (e.to_owned(), *o)).collect()
    }

    fn programs(all: &[(&str, Overrides)]) -> ProgramList {
        let mut list = ProgramList::new();
        for (entry, overrides) in all {
            assert!(list.add(entry));
            list.update(entry, |o| *o = *overrides);
        }
        list
    }

    const ALL_SET: Overrides = Overrides {
        horizontal_scroll: Some(false),
        vertical_scroll_speed: Some(50),
        horizontal_scroll_speed: Some(200),
        inertial_scroll: Some(true),
        real_wheel_mode: Some(false),
    };

    #[test]
    fn the_settings_are_written_and_read_back_and_only_those_changed_are() {
        let object = |json: Value| json.as_object().unwrap().clone();
        let mut program = object(json!({ "program": "C:\\a.exe" }));
        assert!(ALL_SET.write(&mut program));
        let written = json!({
            "program": "C:\\a.exe", "horizontalScroll": false, "verticalScrollSpeed": 50,
            "horizontalScrollSpeed": 200, "inertialScroll": true, "realWheelMode": false
        });
        assert_eq!(Value::Object(program.clone()), written);
        assert_eq!(Overrides::read(&program), ALL_SET);
        assert!(!ALL_SET.write(&mut program));

        // Not valid: as not set, and kept
        let mut program = object(json!({
            "verticalScrollSpeed": 9, "horizontalScroll": "true", "inertialScroll": null, "realWheelMode": true
        }));
        let read = Overrides::read(&program);
        assert_eq!(read, Overrides { real_wheel_mode: Some(true), ..Default::default() });
        assert!(Overrides { vertical_scroll_speed: Some(30), real_wheel_mode: None, ..read }.write(&mut program));
        assert_eq!(
            Value::Object(program),
            json!({ "verticalScrollSpeed": 30, "horizontalScroll": "true", "inertialScroll": null })
        );
    }

    #[test]
    fn the_spaces_and_the_case_of_a_value_are_free_and_what_is_not_valid_is_not_set() {
        let read = parsed(
            " [ \"C:/Apps/a.exe\" ] \n horizontalScroll = TRUE \nverticalScrollSpeed=9\n\
             horizontalScrollSpeed=201\ninertialScroll=1\nunknown=1\nno line\nrealWheelMode=False",
        );
        let expected = Overrides {
            horizontal_scroll: Some(true),
            real_wheel_mode: Some(false),
            ..Default::default()
        };
        assert_eq!(read, [("C:\\Apps\\a.exe".to_owned(), expected)]);

        // The last of a name, also if it is not valid
        let speed = |lines: &str| parsed(&format!("[C:\\a.exe]\n{lines}"))[0].1.vertical_scroll_speed;
        assert_eq!(speed("verticalScrollSpeed=50\nverticalScrollSpeed=10"), Some(10));
        assert_eq!(speed("verticalScrollSpeed=50\nverticalScrollSpeed=x"), None);
        assert_eq!(speed("verticalScrollSpeed=200"), Some(200));
    }

    #[test]
    fn the_settings_of_no_valid_program_are_never_given_to_another() {
        let read = parsed(
            "verticalScrollSpeed=20\n[C:\\a.exe]\n[]\nverticalScrollSpeed=30\n[ ]\n\
             verticalScrollSpeed=40\n[C:\\b.exe\nverticalScrollSpeed=50\n[\nverticalScrollSpeed=55\n\
             [c:\\A.EXE]\nverticalScrollSpeed=60\n[C:\\c.exe]\nverticalScrollSpeed=70",
        );
        let speeds: Vec<_> = read.iter().map(|(e, o)| (e.as_str(), o.vertical_scroll_speed)).collect();
        assert_eq!(speeds, [("C:\\a.exe", None), ("C:\\c.exe", Some(70))]);
    }

    #[test]
    fn a_program_keeps_the_settings_of_all_it_does_not_set() {
        let common = ScrollSettings::of(&Config::default());
        assert_eq!(common.with(&Overrides::default()), common);
        let some = Overrides { vertical_scroll_speed: Some(30), ..Default::default() };
        assert_eq!(common.with(&some), ScrollSettings { vertical_scroll_speed: 30, ..common });
        assert_eq!(
            common.with(&ALL_SET),
            ScrollSettings {
                horizontal_scroll: false,
                vertical_scroll_speed: 50,
                horizontal_scroll_speed: 200,
                inertial_scroll: true,
                real_wheel_mode: false,
            }
        );
    }

    fn uses(config: &Config, overrides: &[Overrides]) -> SettingUses {
        let entries: Vec<String> = (0..overrides.len()).map(|i| format!("C:\\{i}.exe")).collect();
        let all: Vec<_> = entries.iter().map(String::as_str).zip(overrides.iter().copied()).collect();
        SettingUses::of(config, &programs(&all))
    }

    #[test]
    fn with_no_program_the_uses_are_those_of_the_settings_of_all() {
        for bits in 0..16 {
            let config = Config {
                horizontal_scroll: bits & 1 != 0,
                real_wheel_mode: bits & 2 != 0,
                inertial_scroll: bits & 4 != 0,
                vh_adjuster_mode: bits & 8 != 0,
                ..Config::default()
            };
            let (h, real) = (config.horizontal_scroll, config.real_wheel_mode);
            let vha = h && config.vh_adjuster_mode;
            let expected = SettingUses {
                horizontal_scroll: h,
                real_wheel_mode: real,
                smooth: !real,
                horizontal_real_wheel: h && real,
                vh_adjuster: vha,
                vertical_threshold: !vha,
                horizontal_threshold: h && !vha,
                inertial_scroll: config.inertial_scroll,
                inertial_scroll_strength: config.inertial_scroll && !real,
                common_vertical_speed: !real,
                common_horizontal_speed: h && !real,
                common_horizontal_speed_shown: h,
                common_inertial_scroll: !real,
            };
            assert_eq!(uses(&config, &[]), expected);
            // A program with nothing set changes nothing
            assert_eq!(uses(&config, &[Overrides::default()]), expected);
        }
    }

    #[test]
    fn the_settings_used_by_a_program_only_are_used() {
        let config = Config {
            horizontal_scroll: false,
            real_wheel_mode: false,
            inertial_scroll: false,
            vh_adjuster_mode: true,
            ..Config::default()
        };
        let real = Overrides { real_wheel_mode: Some(true), ..Default::default() };
        let horizontal = Overrides { horizontal_scroll: Some(true), ..Default::default() };
        let u = uses(&config, &[real]);
        assert!(u.real_wheel_mode && u.smooth && !u.horizontal_real_wheel);
        // One in Real Wheel Mode, another horizontal: none is both
        let u = uses(&config, &[real, horizontal]);
        assert!(u.horizontal_scroll && !u.horizontal_real_wheel);
        assert!(u.vh_adjuster && u.vertical_threshold && !u.horizontal_threshold);
        assert!(u.common_horizontal_speed && u.common_horizontal_speed_shown);
        let both = Overrides { real_wheel_mode: Some(true), ..horizontal };
        let u = uses(&config, &[both]);
        assert!(u.horizontal_real_wheel && u.common_horizontal_speed_shown && !u.common_horizontal_speed);
        let u = uses(&config, &[Overrides { inertial_scroll: Some(true), ..Default::default() }]);
        assert!(u.inertial_scroll && u.inertial_scroll_strength);
        let u = uses(&config, &[Overrides { inertial_scroll: Some(true), ..real }]);
        assert!(u.inertial_scroll && !u.inertial_scroll_strength);
    }

    #[test]
    fn a_setting_of_all_is_not_used_by_a_program_with_its_own() {
        let config = Config { real_wheel_mode: true, horizontal_scroll: false, ..Config::default() };
        let smooth = Overrides { real_wheel_mode: Some(false), ..Default::default() };
        let u = uses(&config, &[smooth]);
        assert!(u.common_vertical_speed && u.common_inertial_scroll);
        let own = Overrides {
            horizontal_scroll: Some(true),
            vertical_scroll_speed: Some(50),
            horizontal_scroll_speed: Some(50),
            inertial_scroll: Some(true),
            ..smooth
        };
        let u = uses(&config, &[own]);
        assert!(!u.common_vertical_speed && !u.common_inertial_scroll);
        assert!(!u.common_horizontal_speed && !u.common_horizontal_speed_shown);
        assert!(u.inertial_scroll_strength && u.horizontal_scroll && u.smooth);
    }
}
