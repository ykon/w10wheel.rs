//! The items of the pages of the settings: a check box with its text, a number with its range, a
//! list to choose from, a note. Each reads the settings as they are, and a change is applied and
//! stored at once (mutate_config).

use std::rc::Rc;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::group_box::GroupBoxVariant;
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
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

/// A number of the properties in its range, the range under the box. Laid out here, not by
/// gpui-component (SettingField::number_input): its text is held to 60% of the width, which wraps
/// the Japanese explanations. Each change in the range is applied and stored at once; out of the
/// range, it is clamped when the box loses the focus (an unfinished one, as "", shows the value).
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
    let range_text: SharedString = match unit {
        Some(unit) => format!("{low} - {high} {unit}"),
        None => format!("{low} - {high}"),
    }
    .into();
    // Of the property (not of its text, which changes with the language)
    let key = SharedString::from(format!("number-{title}"));
    let (title, tip) = (tr(lang, title), tr(lang, tip));
    SettingItem::render(move |_, window, cx| {
        let value = get(config(cx));
        let loads = cx.global::<AppState>().loads;
        let state = window.use_keyed_state(key.clone(), cx, |window, cx| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value.to_string())
                    .step(1.0)
                    .min(f64::from(low))
                    .max(f64::from(high))
            });
            let subscription = cx.subscribe(&input, move |_: &mut NumberState, input, event: &InputEvent, cx| {
                let parsed = input.read(cx).value().trim().parse::<i32>().ok();
                match event {
                    // Text out of the range or unfinished ("", "1") is left: clamped when the
                    // box loses the focus
                    InputEvent::Change => {
                        if let Some(parsed) = parsed
                            && (low..=high).contains(&parsed)
                            && get(config(cx)) != parsed
                        {
                            mutate_config(cx, |c| set(c, parsed));
                        }
                    }
                    // Stored here, even if the page is left or the window closed (the box is not
                    // drawn again); the box shows it when drawn (below)
                    InputEvent::Blur => {
                        if let Some(parsed) = parsed {
                            let clamped = parsed.clamp(low, high);
                            if get(config(cx)) != clamped {
                                mutate_config(cx, |c| set(c, clamped));
                            }
                        }
                    }
                    _ => {}
                }
            });
            NumberState { input, loads, _subscription: subscription }
        });
        // A load (Reload, switching) is shown, even in the box being edited. Else, out of the
        // focus: a number out of the range (left by the edit) is clamped and stored, other text
        // ("") shows the value, and so does a value changed elsewhere (other properties, Reset to
        // defaults); while being edited, "1" of "15" is not changed back.
        let input = state.read(cx).input.clone();
        let loaded = state.read(cx).loads != loads;
        let parsed = input.read(cx).value().trim().parse::<i32>().ok();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let shown = if loaded {
            state.update(cx, |state, _| state.loads = loads);
            Some(value)
        } else if focused || parsed == Some(value) {
            None
        } else {
            match parsed {
                Some(parsed) if !(low..=high).contains(&parsed) => {
                    let clamped = parsed.clamp(low, high);
                    if clamped != value {
                        cx.defer(move |cx| mutate_config(cx, |c| set(c, clamped)));
                    }
                    Some(clamped)
                }
                _ => Some(value),
            }
        };
        if let Some(shown) = shown
            && parsed != Some(shown)
        {
            input.update(cx, |input, cx| input.set_value(SharedString::from(shown.to_string()), window, cx));
        }
        h_flex()
            .gap_4()
            .items_center()
            .child(
                // The box is dimmed by itself (disabled)
                v_flex()
                    .when(!enabled, |this| this.opacity(0.5))
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().child(title))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(tip)),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap_0p5()
                    .child(NumberInput::new(&input).accessibility_label(title).disabled(!enabled).w_32())
                    .child(
                        div()
                            .when(!enabled, |this| this.opacity(0.5))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(range_text.clone()),
                    ),
            )
    })
    .keywords([title, tip])
}

struct NumberState {
    input: Entity<InputState>,
    /// AppState::loads when the value was last shown
    loads: u64,
    _subscription: Subscription,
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
    let item = SettingItem::new(
        tr(lang, title),
        SettingField::scrollable_dropdown(options, get, set),
    )
    .disabled(!enabled);
    // None without a text: an empty one would leave a line under the title
    if tip.is_empty() { item } else { item.description(tr(lang, tip)) }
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
    // Found by the search: the choices and the explanation
    let keywords: Vec<SharedString> = labels.iter().cloned().chain([tip.into()]).collect();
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
    .keywords(keywords)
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

/// The groups of a page as cards: each setting in a card of its own (Fill, set in Settings), with
/// the items that belong to it (e.g. Mouse and its trigger), so that it is clear which text is of
/// which setting; the notes of the page out of the cards
#[derive(Default)]
pub(crate) struct Cards {
    title: Option<SharedString>,
    groups: Vec<SettingGroup>,
    card: Option<SettingGroup>,
}

impl Cards {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: Some(title.into()),
            ..Default::default()
        }
    }

    fn flush(&mut self) {
        if let Some(card) = self.card.take() {
            self.groups.push(card);
        }
    }

    /// The groups of the page closer: gpui-component puts 16 px above and under each, which is
    /// wide between cards
    fn closer(group: SettingGroup) -> SettingGroup {
        group.my(px(-10.))
    }

    /// A card of a setting, starting with this item
    pub fn card(mut self, item: SettingItem) -> Self {
        self.flush();
        self.card = Some(SettingGroup::new().item(item));
        self
    }

    /// A card with a title (e.g. Auto start, which the list of the pages also shows)
    pub fn titled(mut self, title: impl Into<SharedString>, item: SettingItem) -> Self {
        self.flush();
        self.card = Some(SettingGroup::new().title(title).item(item));
        self
    }

    /// An item of the setting of the card (an option of it)
    pub fn item(mut self, item: SettingItem) -> Self {
        self.card = Some(self.card.take().unwrap_or_else(SettingGroup::new).item(item));
        self
    }

    /// A note of the page, out of the cards
    pub fn note(mut self, item: SettingItem) -> Self {
        self.flush();
        self.groups.push(SettingGroup::new().variant(GroupBoxVariant::Normal).item(item));
        self
    }

    /// The cards of another part of the page, after these
    pub fn group(mut self, mut other: Cards) -> Self {
        self.flush();
        other.flush();
        self.groups.extend(other.groups);
        self
    }

    pub fn build(mut self) -> SettingPage {
        self.flush();
        SettingPage::new(self.title.unwrap_or_default()).groups(self.groups.into_iter().map(Self::closer))
    }
}
