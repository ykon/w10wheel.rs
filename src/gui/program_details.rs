//! The settings of the program selected in the page of Program Settings (`lists`): each as the
//! setting of all the programs, or its own.

use std::rc::Rc;

use gpui_kit::component::setting::SettingItem;
use gpui_kit::*;
use w10wheel::config::{SCROLL_SPEED_RANGE, UiLanguage};
use w10wheel::locale::tr;
use w10wheel::{ListKind, Overrides, ScrollSettings};

use super::fields::{Note, SliderValue, choice, config, note, slider_of};
use crate::app::{AppState, mutate_store, mutate_unstored};

/// What is under the list: the settings of a program, or how to have them shown
pub(crate) struct Details {
    pub title: Option<SharedString>,
    pub cards: Vec<DetailCard>,
}

pub(crate) struct DetailCard {
    pub items: Vec<SettingItem>,
    pub is_note: bool,
}

impl DetailCard {
    fn note(item: SettingItem) -> Self {
        Self { items: vec![item], is_note: true }
    }
}

fn overrides_of(entry: &str, cx: &App) -> Overrides {
    cx.global::<AppState>().store.list(ListKind::Programs).overrides(entry)
}

/// The choices, by their values: "" is the setting of all the programs
const GLOBAL: &str = "";
const ON: &str = "on";
const OFF: &str = "off";
const CUSTOM: &str = "custom";

fn global_label(lang: UiLanguage, value: &str) -> SharedString {
    tr(lang, "Global setting ({0})").replace("{0}", value).into()
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

struct Switch {
    key: &'static str,
    title: &'static str,
    get: fn(&Overrides) -> Option<bool>,
    set: fn(&mut Overrides, Option<bool>),
}

/// As the setting of all the programs (which it is now), On or Off
fn switch(lang: UiLanguage, entry: &str, switch: Switch, global: bool, enabled: bool) -> SettingItem {
    let Switch { key, title, get, set } = switch;
    let (of_get, of_set) = (entry.to_owned(), entry.to_owned());
    choice(
        key,
        lang,
        title,
        "",
        vec![
            (GLOBAL.into(), global_label(lang, tr(lang, on_off(global)))),
            (ON.into(), tr(lang, "On").into()),
            (OFF.into(), tr(lang, "Off").into()),
        ],
        move |cx| match get(&overrides_of(&of_get, cx)) {
            None => GLOBAL.into(),
            Some(true) => ON.into(),
            Some(false) => OFF.into(),
        },
        move |value, cx| {
            let value = match value.as_ref() {
                ON => Some(true),
                OFF => Some(false),
                _ => None,
            };
            mutate_store(cx, |store| store.list_mut(ListKind::Programs).update(&of_set, |o| set(o, value)));
        },
        enabled,
    )
}

struct Speed {
    key: &'static str,
    title: &'static str,
    get: fn(&Overrides) -> Option<i32>,
    set: fn(&mut Overrides, Option<i32>),
}

/// As the speed of all the programs, or its own, set by a slider under it (from that of all)
fn speed(lang: UiLanguage, entry: &str, speed: Speed, global: i32, own: bool, enabled: bool) -> Vec<SettingItem> {
    let Speed { key, title, get, set } = speed;
    let (of_get, of_set) = (entry.to_owned(), entry.to_owned());
    let chosen = choice(
        key,
        lang,
        title,
        "",
        vec![
            (GLOBAL.into(), global_label(lang, &format!("{global}%"))),
            (CUSTOM.into(), tr(lang, "Custom").into()),
        ],
        move |cx| if get(&overrides_of(&of_get, cx)).is_some() { CUSTOM.into() } else { GLOBAL.into() },
        move |value, cx| {
            let is_own = value.as_ref() == CUSTOM;
            mutate_store(cx, |store| {
                store.list_mut(ListKind::Programs).update(&of_set, |o| {
                    // Custom chosen again: its speed stays
                    let value = is_own.then(|| get(o).unwrap_or(global));
                    set(o, value);
                });
            });
        },
        enabled,
    );
    let mut items = vec![chosen];
    if own {
        let (of_get, of_set) = (entry.to_owned(), entry.to_owned());
        let value = SliderValue {
            // Of this program: see SliderValue::id
            id: format!("{key} {entry}").into(),
            get: Rc::new(move |cx| get(&overrides_of(&of_get, cx)).unwrap_or(global)),
            set: Rc::new(move |value, cx| {
                mutate_unstored(cx, |store| {
                    store.list_mut(ListKind::Programs).update(&of_set, |o| set(o, Some(value)));
                });
            }),
            chosen: Rc::new(|_| {}),
        };
        items.push(slider_of(value, key, lang, "Speed", "", (SCROLL_SPEED_RANGE, 10, "%"), enabled));
    }
    items
}

/// `program`: the entry selected and its short name, None if not one is
pub(crate) fn build(lang: UiLanguage, program: Option<(&str, &str)>, cx: &App) -> Details {
    let Some((entry, name)) = program else {
        let hint = tr(lang, "Select one program to change its settings");
        return Details { title: None, cards: vec![DetailCard::note(note(Note::Info, hint))] };
    };
    let global = ScrollSettings::of(config(cx));
    let own = overrides_of(entry, cx);
    let used = global.with(&own);
    // Not used in Real Wheel Mode: told by the note under them
    let smooth = !used.real_wheel_mode;
    let mut cards = Vec::new();
    let mut card = |items| cards.push(DetailCard { items, is_note: false });
    card(vec![switch(
        lang,
        entry,
        Switch {
            key: "horizontalScroll",
            title: "Horizontal Scroll",
            get: |o| o.horizontal_scroll,
            set: |o, v| o.horizontal_scroll = v,
        },
        global.horizontal_scroll,
        true,
    )]);
    card(speed(
        lang,
        entry,
        Speed {
            key: "verticalScrollSpeed",
            title: "Vertical scroll speed",
            get: |o| o.vertical_scroll_speed,
            set: |o, v| o.vertical_scroll_speed = v,
        },
        global.vertical_scroll_speed,
        own.vertical_scroll_speed.is_some(),
        smooth,
    ));
    if used.horizontal_scroll {
        card(speed(
            lang,
            entry,
            Speed {
                key: "horizontalScrollSpeed",
                title: "Horizontal scroll speed",
                get: |o| o.horizontal_scroll_speed,
                set: |o, v| o.horizontal_scroll_speed = v,
            },
            global.horizontal_scroll_speed,
            own.horizontal_scroll_speed.is_some(),
            smooth,
        ));
    }
    card(vec![switch(
        lang,
        entry,
        Switch {
            key: "inertialScroll",
            title: "Inertial Scroll",
            get: |o| o.inertial_scroll,
            set: |o, v| o.inertial_scroll = v,
        },
        global.inertial_scroll,
        smooth,
    )]);
    let unused = tr(lang, "The scroll speed and Inertial Scroll are not used while Real Wheel Mode is enabled");
    cards.push(DetailCard::note(note(Note::Info, unused)));
    cards.push(DetailCard {
        items: vec![switch(
            lang,
            entry,
            Switch {
                key: "realWheelMode",
                title: "Real Wheel Mode",
                get: |o| o.real_wheel_mode,
                set: |o, v| o.real_wheel_mode = v,
            },
            global.real_wheel_mode,
            true,
        )],
        is_note: false,
    });
    Details { title: Some(tr(lang, "Settings of {0}").replace("{0}", name).into()), cards }
}
