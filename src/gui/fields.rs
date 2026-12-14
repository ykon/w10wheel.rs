//! The items of the pages of the settings: a check box with its text, a number with its range, a
//! list to choose from, a note. Each reads the settings as they are, and a change is applied and
//! stored at once (mutate_config).

use std::rc::Rc;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::setting::{NumberFieldOptions, SettingField, SettingItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::config::{Config, UiLanguage};
use w10wheel::locale::tr;

use crate::app::{AppState, mutate_config};

pub(crate) fn config(cx: &App) -> &Config {
    cx.global::<AppState>().store.config()
}

/// A check box, its title on its right and its explanation under it, the whole width (not in the
/// narrow column of the titles: a long Japanese text would wrap)
pub(crate) fn check(
    id: &'static str,
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    value: bool,
    enabled: bool,
    on: impl Fn(bool, &mut App) + 'static,
) -> SettingItem {
    let on = Rc::new(on);
    let (title, tip) = (tr(lang, title), tr(lang, tip));
    SettingItem::render(move |_, _, cx| {
        let on = on.clone();
        v_flex()
            .gap_1()
            .child(
                Checkbox::new(id)
                    .label(title)
                    .checked(value)
                    .disabled(!enabled)
                    .on_click(move |checked, _, cx| on(*checked, cx)),
            )
            .when(!tip.is_empty(), |this| this.child(explanation(tip, enabled, cx).pl(px(24.))))
    })
    .keywords([title, tip])
}

/// A check box of a setting of the properties (most of them)
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_setting(
    id: &'static str,
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    cx: &App,
    get: fn(&Config) -> bool,
    set: fn(&mut Config, bool),
    enabled: bool,
) -> SettingItem {
    check(id, lang, title, tip, get(config(cx)), enabled, move |v, cx| {
        mutate_config(cx, |c| set(c, v))
    })
}

/// A number of the properties in its range (shown after the explanation, as .NET: "(50 - 500 ms)")
pub(crate) fn number(
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    range: (i32, i32, Option<&'static str>),
    get: fn(&Config) -> i32,
    set: fn(&mut Config, i32),
    enabled: bool,
) -> SettingItem {
    let (low, high, unit) = range;
    let range_text = match unit {
        Some(unit) => format!("({low} - {high} {unit})"),
        None => format!("({low} - {high})"),
    };
    SettingItem::new(
        tr(lang, title),
        SettingField::number_input(
            NumberFieldOptions {
                min: f64::from(low),
                max: f64::from(high),
                step: 1.0,
            },
            move |cx| f64::from(get(config(cx))),
            move |value, cx| {
                let value = (value.round() as i32).clamp(low, high);
                if get(config(cx)) != value {
                    mutate_config(cx, |c| set(c, value));
                }
            },
        ),
    )
    .description(format!("{}\n{range_text}", tr(lang, tip)))
    .disabled(!enabled)
}

/// A list to choose from: (its value, its text) and the value chosen
pub(crate) fn choice(
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    options: Vec<(SharedString, SharedString)>,
    get: impl Fn(&App) -> SharedString + 'static,
    set: impl Fn(SharedString, &mut App) + 'static,
    enabled: bool,
) -> SettingItem {
    SettingItem::new(
        tr(lang, title),
        SettingField::scrollable_dropdown(options, get, set),
    )
    .description(tr(lang, tip))
    .disabled(!enabled)
}

/// One of a few (radio buttons), its explanation under them
pub(crate) fn radios(
    id: &'static str,
    lang: UiLanguage,
    labels: Vec<SharedString>,
    tip: &'static str,
    selected: Option<usize>,
    enabled: bool,
    on: impl Fn(usize, &mut App) + 'static,
) -> SettingItem {
    let on = Rc::new(on);
    let tip = tr(lang, tip);
    SettingItem::render(move |_, _, cx| {
        let on = on.clone();
        v_flex()
            .gap_1()
            .child(
                RadioGroup::vertical(id)
                    .children(labels.iter().map(|label| Radio::new(label.clone()).label(label.clone())))
                    .selected_index(selected)
                    .disabled(!enabled)
                    .on_click(move |index, _, cx| on(*index, cx)),
            )
            .child(explanation(tip, enabled, cx))
    })
}

/// The kind of a note, as the .NET version: an explanation (Info), a setting that does not work as
/// set (Warning), or plain gray text
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Note {
    Info,
    Warning,
    Plain,
}

pub(crate) fn note(kind: Note, text: impl Into<SharedString>) -> SettingItem {
    let text = text.into();
    SettingItem::render(move |_, _, cx| note_element(kind, text.clone(), cx))
}

pub(crate) fn note_element(kind: Note, text: SharedString, cx: &App) -> impl IntoElement + use<> {
    let (icon, color) = match kind {
        Note::Info => (Some(IconName::Info), cx.theme().muted_foreground),
        Note::Warning => (Some(IconName::TriangleAlert), cx.theme().warning),
        Note::Plain => (None, cx.theme().muted_foreground),
    };
    h_flex()
        .gap_2()
        .items_start()
        .text_sm()
        .text_color(color)
        .when_some(icon, |this, icon| this.child(Icon::new(icon).mt(px(2.))))
        .child(div().flex_1().child(text))
}

/// The gray explanation of a setting, grayed more with it
pub(crate) fn explanation(text: &'static str, enabled: bool, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .when(!enabled, |this| this.opacity(0.5))
        .child(text)
}
