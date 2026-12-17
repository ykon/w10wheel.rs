//! The items of the pages of the settings: a switch with its text, a number with its range, a
//! list to choose from, a note. Each reads the settings as they are, and a change is applied and
//! stored at once (mutate_config).

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::group_box::GroupBoxVariant;
use gpui_kit::component::setting::{SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::config::{Config, UiLanguage};
use w10wheel::locale::tr;

use super::switch::Switch;
use crate::app::{AppState, mutate_config};

pub(crate) fn config(cx: &App) -> &Config {
    cx.global::<AppState>().store.config()
}

/// The name of the setting in the properties file (key), shown over its item (dimmed too): to find
/// it in the file and the Readme, as W10Wheel.NET; and found by the search
pub(crate) fn keyed(key: &'static str, mut item: SettingItem) -> SettingItem {
    if let SettingItem::Element { render, keywords, .. } = &mut item {
        // Added here: SettingItem::keywords replaces those of the item
        keywords.push(key.into());
        let inner = render.clone();
        *render = Rc::new(move |options, window, cx| {
            key_tooltip(key, true, inner(options, window, cx)).into_any_element()
        });
    }
    item
}

fn key_tooltip(key: &'static str, shown: bool, row: impl IntoElement) -> impl IntoElement {
    div()
        .id(key)
        .w_full()
        .when(shown, |this| this.tooltip(move |window, cx| Tooltip::new(key).build(window, cx)))
        .child(row)
}

/// A switch on the right, as the numbers and the lists to choose from: its title and its
/// explanation on the left, the whole width (not in the narrow column of the titles of
/// gpui-component: a long Japanese text would wrap). key: its name in the properties file (keyed)
pub(crate) fn check(
    key: &'static str,
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    value: bool,
    enabled: bool,
    on: impl Fn(bool, &mut App) + 'static,
) -> SettingItem {
    let on = Rc::new(on);
    let (title, tip) = (tr(lang, title), tr(lang, tip));
    let item = SettingItem::render(move |_, _, cx| {
        let on = on.clone();
        h_flex()
            .gap_4()
            .items_center()
            .child(
                v_flex()
                    .when(!enabled, |this| this.opacity(0.5))
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().child(title))
                    .when(!tip.is_empty(), |this| {
                        this.child(div().text_sm().text_color(cx.theme().muted_foreground).child(tip))
                    }),
            )
            .child(
                Switch::new(key, title)
                    .checked(value)
                    .disabled(!enabled)
                    .on_click(move |checked, _, cx| on(*checked, cx)),
            )
    })
    .keywords([title, tip]);
    keyed(key, item)
}

/// A check box of a setting of the properties (most of them)
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_setting(
    key: &'static str,
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    cx: &App,
    get: fn(&Config) -> bool,
    set: fn(&mut Config, bool),
    enabled: bool,
) -> SettingItem {
    check(key, lang, title, tip, get(config(cx)), enabled, move |v, cx| {
        mutate_config(cx, |c| set(c, v))
    })
}

/// A number of the properties in its range, the range under the box. Laid out here, not by
/// gpui-component (SettingField::number_input): its text is held to 60% of the width, which wraps
/// the Japanese explanations. Each number typed is applied and stored at once, clamped to the
/// range (the text is left as typed until the box loses the focus; "" shows the value then).
#[allow(clippy::too_many_arguments)]
pub(crate) fn number(
    key: &'static str,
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
    let (title, tip) = (tr(lang, title), tr(lang, tip));
    let item = SettingItem::render(move |_, window, cx| {
        let value = get(config(cx));
        let loads = cx.global::<AppState>().loads;
        let state = window.use_keyed_state(key, cx, |window, cx| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value.to_string())
                    .step(1.0)
                    .min(f64::from(low))
                    .max(f64::from(high))
            });
            let subscription = cx.subscribe(&input, move |_: &mut NumberState, input, event: &InputEvent, cx| {
                // Stored as typed, clamped: what is stored is always what the text gives, even if
                // the window is closed while it is being edited (no focus lost then). "1" of "15"
                // is stored for a moment (clamped), as the box shows it.
                if let InputEvent::Change = event
                    && let Ok(parsed) = input.read(cx).value().trim().parse::<i32>()
                {
                    let clamped = parsed.clamp(low, high);
                    if get(config(cx)) != clamped {
                        mutate_config(cx, |c| set(c, clamped));
                    }
                }
            });
            NumberState { input, loads, _subscription: subscription }
        });
        // A load (Reload, switching) is shown, even in the box being edited. Else, out of the
        // focus: a number out of the range (left by the edit) is shown clamped, other text ("")
        // shows the value, and so does a value changed elsewhere (other properties, Reset to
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
                // Stored clamped already (as typed)
                Some(parsed) if !(low..=high).contains(&parsed) => Some(parsed.clamp(low, high)),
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
    .keywords([title, tip]);
    keyed(key, item)
}

struct NumberState {
    input: Entity<InputState>,
    /// AppState::loads when the value was last shown
    loads: u64,
    _subscription: Subscription,
}

/// A list to choose from: (its value, its text) and the value chosen. Laid out here as the others
/// (check, number): the name in the properties file is shown over it, not while its menu is open
/// (it would cover the first choices).
#[allow(clippy::too_many_arguments)]
pub(crate) fn choice(
    key: &'static str,
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    options: Vec<(SharedString, SharedString)>,
    get: impl Fn(&App) -> SharedString + 'static,
    set: impl Fn(SharedString, &mut App) + 'static,
    enabled: bool,
) -> SettingItem {
    let set = Rc::new(set);
    let options = Rc::new(options);
    let (title, tip) = (tr(lang, title), if tip.is_empty() { "" } else { tr(lang, tip) });
    SettingItem::render(move |_, window, cx| {
        let menu_open = window.use_keyed_state(key, cx, |_, _| false);
        let tooltip = !*menu_open.read(cx);
        let chosen = get(cx);
        let label = match options.iter().find(|(value, _)| *value == chosen) {
            Some((_, label)) => label.clone(),
            None => chosen.clone(),
        };
        let (set, options) = (set.clone(), options.clone());
        let row = h_flex()
            .gap_4()
            .items_center()
            .child(
                v_flex()
                    .when(!enabled, |this| this.opacity(0.5))
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().child(title))
                    .when(!tip.is_empty(), |this| {
                        this.child(div().text_sm().text_color(cx.theme().muted_foreground).child(tip))
                    }),
            )
            .child(
                Button::new("choice")
                    .accessibility_label(format!("{title}: {label}"))
                    .label(label)
                    .dropdown_caret(true)
                    .outline()
                    .disabled(!enabled)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        options
                            .iter()
                            .fold(menu, |menu, (value, label)| {
                                let (value, set) = (value.clone(), set.clone());
                                menu.item(
                                    PopupMenuItem::new(label.clone())
                                        .checked(value == chosen)
                                        .on_click(move |_, _, cx| set(value.clone(), cx)),
                                )
                            })
                            .scrollable(true)
                    })
                    .on_open_change(move |open, _, cx| {
                        menu_open.update(cx, |menu_open, cx| {
                            *menu_open = *open;
                            cx.notify();
                        });
                    }),
            );
        key_tooltip(key, tooltip, row)
    })
    .keywords([title, tip, key])
}

/// One of a few (radio buttons: each its text, and whether it can be chosen), its explanation
/// under them. key: its name in the properties file (keyed)
pub(crate) fn radios(
    key: &'static str,
    lang: UiLanguage,
    labels: Vec<(SharedString, bool)>,
    tip: &'static str,
    selected: Option<usize>,
    enabled: bool,
    on: impl Fn(usize, &mut App) + 'static,
) -> SettingItem {
    let on = Rc::new(on);
    let tip = tr(lang, tip);
    // Found by the search: the choices and the explanation
    let keywords: Vec<SharedString> = labels.iter().map(|(label, _)| label.clone()).chain([tip.into()]).collect();
    let item = SettingItem::render(move |_, _, cx| {
        let on = on.clone();
        v_flex()
            .gap_1()
            .child(
                RadioGroup::vertical(key)
                    .children(labels.iter().map(|(label, can)| {
                        Radio::new(label.clone()).label(label.clone()).disabled(!can)
                    }))
                    .selected_index(selected)
                    .disabled(!enabled)
                    .on_click(move |index, _, cx| on(*index, cx)),
            )
            .child(explanation(tip, enabled, cx))
    })
    .keywords(keywords);
    keyed(key, item)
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
///
/// A setting without a use is not shown if it depends on a setting of its page (card_if, item_if:
/// used), which shows it when it is turned on or chosen; it is disabled if it depends on something
/// else (a setting of another page), which a text of the page tells. The search shows it also without
/// a use, disabled: it was looked for.
#[derive(Default)]
pub(crate) struct Cards {
    title: Option<SharedString>,
    cards: Vec<Card>,
}

/// A group of the page, and its items, each with whether it has a use now
struct Card {
    group: SettingGroup,
    items: Vec<(bool, SettingItem)>,
}

impl Card {
    fn build(self, searching: bool) -> SettingGroup {
        let items = shown_items(self.items, searching);
        if items.is_empty() {
            return Self::hidden();
        }
        // Closer: gpui-component puts 16 px above and under each, which is wide between cards
        self.group.items(items).my(px(-10.))
    }

    /// In the place of a card not shown, without a height: if the groups after it had other indexes,
    /// the page would be scrolled to its top, and the box being edited would lose the focus
    fn hidden() -> SettingGroup {
        SettingGroup::new()
            .variant(GroupBoxVariant::Normal)
            .item(SettingItem::render(|_, _, _| div()))
            .my(px(-16.))
    }
}

/// The items that have a use, all of them while searching (those not found are hidden by the search)
fn shown_items<T>(items: Vec<(bool, T)>, searching: bool) -> Vec<T> {
    items.into_iter().filter(|(used, _)| *used || searching).map(|(_, item)| item).collect()
}

impl Cards {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: Some(title.into()),
            ..Default::default()
        }
    }

    fn push(mut self, group: SettingGroup, used: bool, item: SettingItem) -> Self {
        self.cards.push(Card { group, items: vec![(used, item)] });
        self
    }

    /// A card of a setting, starting with this item
    pub fn card(self, item: SettingItem) -> Self {
        self.card_if(true, item)
    }

    /// As card, shown only while the setting has a use with the others of its page
    pub fn card_if(self, used: bool, item: SettingItem) -> Self {
        self.push(SettingGroup::new(), used, item)
    }

    /// A card with a title (e.g. Auto start, which the list of the pages also shows)
    pub fn titled(self, title: impl Into<SharedString>, item: SettingItem) -> Self {
        self.push(SettingGroup::new().title(title), true, item)
    }

    /// An item of the setting of the card just added (an option of it), shown only while it has a use
    pub fn item_if(mut self, used: bool, item: SettingItem) -> Self {
        if let Some(card) = self.cards.last_mut() {
            card.items.push((used, item));
        }
        self
    }

    /// A note of the page, out of the cards
    pub fn note(self, item: SettingItem) -> Self {
        self.push(SettingGroup::new().variant(GroupBoxVariant::Normal), true, item)
    }

    /// The cards of another part of the page, after these
    pub fn group(mut self, other: Cards) -> Self {
        self.cards.extend(other.cards);
        self
    }

    /// searching: the search box is not empty
    pub fn build(self, searching: bool) -> SettingPage {
        SettingPage::new(self.title.unwrap_or_default())
            .groups(self.cards.into_iter().map(|card| card.build(searching)))
    }
}

#[cfg(test)]
mod tests {
    use super::shown_items;

    #[test]
    fn an_item_without_a_use_is_shown_only_while_searching() {
        let items = || vec![(true, "switch"), (false, "option"), (true, "other")];
        assert_eq!(shown_items(items(), false), ["switch", "other"]);
        assert_eq!(shown_items(items(), true), ["switch", "option", "other"]);
    }
}
