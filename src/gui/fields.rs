//! The items of the pages of the settings: a switch with its text, a number with its range, a
//! list to choose from, a note. Each reads the settings as they are, and a change is applied and
//! stored at once (mutate_config).

use std::cell::Cell;
use std::ops::RangeInclusive;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariant, GroupBoxVariants as _};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::setting::{RenderOptions, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::config::{Config, UiLanguage};
use w10wheel::locale::tr;

use super::switch::Switch;
use crate::app::{AppState, mutate_config, mutate_unstored, store_config};

pub(crate) fn config(cx: &App) -> &Config {
    cx.global::<AppState>().store.config()
}

/// The name of the setting in the settings file (key), shown over its item (dimmed too): to find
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
/// gpui-component: a long Japanese text would wrap). key: its name in the settings file (keyed)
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
                        this.child(div().text_xs().text_color(cx.theme().muted_foreground).child(tip))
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

/// A check box of a setting of the profile (most of them)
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

/// A number of the profile in its range, the range under the box. Laid out here, not by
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
        // shows the value, and so does a value changed elsewhere (another profile, Reset to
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
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(tip)),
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

/// A number set with a slider, shown before it: for one that means little by itself (a strength, a
/// volume); for the others: number. A drag is applied at once and stored at its end. range: with its
/// step and its unit (e.g. %); a value between the steps (set in the file) is shown as it is, until
/// it is moved. chosen: called when the user has chosen a number, by a key or at the end of a drag
/// (e.g. to play it).
#[allow(clippy::too_many_arguments)]
pub(crate) fn slider(
    key: &'static str,
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    range: (RangeInclusive<i32>, i32, &'static str),
    get: fn(&Config) -> i32,
    set: fn(&mut Config, i32),
    chosen: fn(&Config),
    enabled: bool,
) -> SettingItem {
    let value = SliderValue {
        id: key.into(),
        get: Rc::new(move |cx| get(config(cx))),
        set: Rc::new(move |value, cx| mutate_unstored(cx, |store| set(store.config_mut(), value))),
        chosen: Rc::new(move |cx| chosen(config(cx))),
    };
    slider_of(value, key, lang, title, tip, range, enabled)
}

type SetNumber = Rc<dyn Fn(i32, &mut App)>;

/// The number a slider sets
#[derive(Clone)]
pub(crate) struct SliderValue {
    /// The slider keeps its state (and the number it sets) while this is the same: of this number
    /// only (e.g. of a program), else a drag would set that of another
    pub id: SharedString,
    pub get: Rc<dyn Fn(&App) -> i32>,
    /// Not stored yet (mutate_unstored): stored at the end of the drag
    pub set: SetNumber,
    pub chosen: Rc<dyn Fn(&App)>,
}

/// As slider, of any number
pub(crate) fn slider_of(
    value: SliderValue,
    key: &'static str,
    lang: UiLanguage,
    title: &'static str,
    tip: &'static str,
    range: (RangeInclusive<i32>, i32, &'static str),
    enabled: bool,
) -> SettingItem {
    let SliderValue { id, get, set, chosen } = value;
    let (range, step, unit) = range;
    let (title, tip) = (tr(lang, title), if tip.is_empty() { "" } else { tr(lang, tip) });
    let item = SettingItem::render(move |_, window, cx| {
        let value = get(cx);
        let (low, high) = (*range.start() as f32, *range.end() as f32);
        let chosen = chosen.clone();
        let (get, set, on_release) = (get.clone(), set.clone(), chosen.clone());
        let state = window.use_keyed_state(id.clone(), cx, |_, cx| {
            let pressed = Rc::new(Cell::new(false));
            let unmoved = pressed.clone();
            let slider = cx.new(|_| SliderState::new().min(low).max(high).step(step as f32).default_value(value as f32));
            let subscription = cx.subscribe(&slider, move |_: &mut SliderField, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(value) => {
                    unmoved.set(false);
                    let value = value.end().round() as i32;
                    if get(cx) != value {
                        set(value, cx);
                    }
                }
                SliderEvent::Release(_) => {
                    store_config(cx);
                    on_release(cx);
                }
            });
            SliderField { slider, pressed, _subscription: subscription }
        });
        let slider = state.read(cx).slider.clone();
        let pressed = state.read(cx).pressed.clone();
        let (released, left) = (pressed.clone(), pressed.clone());
        // Changed elsewhere (a reload, another profile, Reset to defaults)
        if slider.read(cx).value().end() != value as f32 {
            slider.update(cx, |slider, cx| slider.set_value(value as f32, window, cx));
        }
        h_flex()
            .gap_4()
            .items_center()
            // The slider fades by itself
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .when(!enabled, |this| this.opacity(0.5))
                    .child(div().text_sm().child(title))
                    .when(!tip.is_empty(), |this| {
                        this.child(div().text_xs().text_color(cx.theme().muted_foreground).child(tip))
                    }),
            )
            // As wide as 3 digits and the unit: the slider keeps its place
            .child(
                div()
                    .flex_none()
                    .w(px(if unit.is_empty() { 32. } else { 48. }))
                    .text_right()
                    .text_sm()
                    .when(!enabled, |this| this.opacity(0.5))
                    .child(format!("{value}{unit}")),
            )
            .child(
                // As wide as the thumb at both ends, half of it out of the rail
                div()
                    .flex_none()
                    .mx_neg_2()
                    .px_2()
                    // The thumb pressed and released where it is chooses its number again (e.g. to
                    // hear it): the slider tells nothing of it
                    .when(enabled, |this| {
                        this.capture_any_mouse_down(move |event, _, _| {
                            pressed.set(event.button == MouseButton::Left);
                        })
                        .capture_any_mouse_up(move |event, _, cx| {
                            if event.button == MouseButton::Left && released.take() {
                                chosen(cx);
                            }
                        })
                        .on_mouse_up_out(MouseButton::Left, move |_, _, _| left.set(false))
                    })
                    .child(
                        div().w(px(200.)).child(
                            // The colors of the rail and of the thumb: as the switches
                            Slider::new(&slider)
                                .bg(if enabled { cx.theme().primary } else { cx.theme().muted_foreground })
                                .text_color(cx.theme().primary_foreground)
                                .accessibility_label(title)
                                .disabled(!enabled),
                        ),
                    ),
            )
    })
    .keywords([title, tip]);
    keyed(key, item)
}

struct SliderField {
    slider: Entity<SliderState>,
    /// Pressed by the mouse, its value not told since (SliderEvent::Change)
    pressed: Rc<Cell<bool>>,
    _subscription: Subscription,
}

/// A list to choose from: (its value, its text) and the value chosen. Laid out here as the others
/// (check, number): the name in the settings file is shown over it, not while its menu is open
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
                        this.child(div().text_xs().text_color(cx.theme().muted_foreground).child(tip))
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
/// under them. key: its name in the settings file (keyed)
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

pub(crate) fn note_element(kind: Note, text: SharedString, cx: &App) -> Div {
    let (icon, color) = match kind {
        Note::Info => (Some(IconName::Info), cx.theme().muted_foreground),
        Note::Warning => (Some(IconName::TriangleAlert), cx.theme().warning),
        Note::Plain => (None, cx.theme().muted_foreground),
    };
    h_flex()
        .gap_2()
        .items_start()
        .text_xs()
        .text_color(color)
        .when_some(icon, |this, icon| this.child(Icon::new(icon).mt(px(2.))))
        // A long word (e.g. the ID of a device) is wrapped too
        .child(div().flex_1().min_w_0().child(text))
}

/// The gray explanation of a setting, grayed more with it: smaller (12 pixels) than the names and the
/// controls (14), as the notes and as the settings of Windows 11
pub(crate) fn explanation(text: &'static str, enabled: bool, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .when(!enabled, |this| this.opacity(0.5))
        .child(text)
}

/// A page as cards: each setting in a card of its own (filled), with the items that belong to it
/// (e.g. Mouse and its trigger), so that it is clear which text is of which setting; the notes of the
/// page out of the cards
///
/// A setting without a use is not shown if it depends on a setting of its page (card_if, item_if:
/// used), which shows it when it is turned on or chosen; it is disabled if it depends on something
/// else (a setting of another page), which a text of the page tells. The search shows it also without
/// a use, disabled: it was looked for. A page found by its name is shown as without a search (e.g.
/// Real Wheel Mode: the name of its switch is only Enabled). A note is not searched: it is shown with
/// the settings it is of (NoteOf).
///
/// All the cards are drawn here as one item of gpui-component. Its page is a list of the groups, which
/// keeps the height of those out of the window: one not shown before, then shown under the window,
/// could not be scrolled to. And with a group more or less the page is scrolled to its top.
#[derive(Default)]
pub(crate) struct Cards {
    title: SharedString,
    sections: Vec<Section>,
}

/// Cards with a title or not (e.g. Libraries, which the list of the pages also shows)
#[derive(Default)]
struct Section {
    title: Option<SharedString>,
    cards: Vec<Card>,
}

struct Card {
    /// None: the card of a setting
    note: Option<NoteOf>,
    items: Vec<CardItem>,
    /// The last of its group of settings: more space after it (is_after_gap)
    gap_after: bool,
}

/// The settings a note is of: it is shown with any of them (e.g. found by the search)
#[derive(Clone, Copy)]
enum NoteOf {
    Page,
    /// Of this many cards above it
    Above(usize),
}

struct CardItem {
    /// Whether it has a use now
    used: bool,
    item: SettingItem,
}

impl Card {
    /// Whether it is of a setting, and shown
    fn is_setting_shown(&self, search: &Search) -> bool {
        self.note.is_none() && self.items.iter().any(|item| item.is_shown(search))
    }
}

/// Whether an item of the card at card_ix is shown: that of a note with the settings it is of
fn is_shown_in(cards: &[Card], card_ix: usize, item: &CardItem, search: &Search) -> bool {
    let settings = match cards[card_ix].note {
        None => return item.is_shown(search),
        Some(NoteOf::Page) => cards,
        Some(NoteOf::Above(count)) => &cards[card_ix.saturating_sub(count)..card_ix],
    };
    item.used && settings.iter().any(|card| card.is_setting_shown(search))
}

/// Whether more space is before the card at card_ix, itself shown: the first one shown of its group
/// of settings, after another group. Not before a note (e.g. all the settings of the last group not
/// shown), and none while the search shows some of the cards only.
fn is_after_gap(cards: &[Card], card_ix: usize, search: &Search) -> bool {
    let is_shown = |ix: &usize| cards[*ix].items.iter().any(|item| is_shown_in(cards, *ix, item, search));
    search.whole_page
        && cards[card_ix].note.is_none()
        && (0..card_ix)
            .rev()
            .find(is_shown)
            .is_some_and(|before| cards[before..card_ix].iter().any(|card| card.gap_after))
}

impl CardItem {
    fn is_shown(&self, search: &Search) -> bool {
        match &self.item {
            SettingItem::Element { keywords, .. } => is_shown(self.used, keywords, search),
            SettingItem::Item { .. } => unreachable!("the items are all SettingItem::render"),
        }
    }

    fn render(&self, options: &RenderOptions, window: &mut Window, cx: &mut App) -> AnyElement {
        render_item(&self.item, options, window, cx)
    }
}

pub(crate) fn render_item(item: &SettingItem, options: &RenderOptions, window: &mut Window, cx: &mut App) -> AnyElement {
    match item {
        SettingItem::Element { render, .. } => render(options, window, cx),
        SettingItem::Item { .. } => unreachable!("the items are all SettingItem::render"),
    }
}

/// The item of the cards that Tab has moved to (its card, its index), to be scrolled to: it may be
/// out of the window
pub(crate) struct TabScroll(Rc<Cell<Option<(usize, usize)>>>);

impl TabScroll {
    /// Kept while the cards are shown
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let to_show = window.use_keyed_state("to-show", cx, |_, _| Rc::new(Cell::new(None)));
        Self(to_show.read(cx).clone())
    }

    /// An item of a card, at its place
    pub fn item(&self, at: (usize, usize), content: impl IntoElement) -> impl IntoElement {
        let (tabbed_to, scroll_to) = (self.0.clone(), self.0.clone());
        div()
            .on_children_prepainted(move |bounds, window, _| {
                if scroll_to.get() == Some(at)
                    && let Some(bounds) = bounds.first()
                {
                    scroll_to.set(None);
                    // With the padding of the card
                    window.request_autoscroll(bounds.dilate(px(12.)));
                }
            })
            .id(("item", at.1))
            .w_full()
            .on_key_up(move |event, window, _| {
                if event.keystroke.key == "tab" {
                    tabbed_to.set(Some(at));
                    window.refresh();
                }
            })
            .child(content)
    }
}

/// A card of settings (filled), or the place of a note out of the cards
pub(crate) fn card_box(id: impl Into<ElementId>, filled: bool) -> GroupBox {
    GroupBox::new()
        .id(id)
        .with_variant(if filled { GroupBoxVariant::Fill } else { GroupBoxVariant::Normal })
        // As W10Wheel.NET (16 px on all sides by default)
        .when(filled, |this| this.content_style(StyleRefinement::default().px_3().py_2()))
}

/// The search in a page
#[derive(Clone)]
struct Search {
    /// The text of the search box, without the spaces around it (as gpui-component searches)
    query: SharedString,
    /// Found by its name, or no search: all that has a use is shown
    whole_page: bool,
}

impl Search {
    fn new(query: &SharedString, page_title: &str) -> Self {
        let query = query.trim();
        Self {
            query: query.to_owned().into(),
            whole_page: query.is_empty() || is_found(page_title, query),
        }
    }
}

fn is_found(text: &str, query: &str) -> bool {
    text.to_lowercase().contains(&query.to_lowercase())
}

/// An item is shown while it has a use; while searching, if it or its page is found
fn is_shown(used: bool, keywords: &[SharedString], search: &Search) -> bool {
    (used && search.whole_page)
        || (!search.query.is_empty() && keywords.iter().any(|keyword| is_found(keyword, &search.query)))
}

impl Section {
    fn build(self, search: &Search) -> SettingGroup {
        let Self { title, cards } = self;
        // Closer: gpui-component puts 16 px above and under each group
        let mut group = SettingGroup::new().variant(GroupBoxVariant::Normal).gap_3().my(px(-10.));
        if let Some(title) = title {
            group = group.title(title);
        }
        // Without an item, the group is not shown
        if !cards.iter().any(|card| card.is_setting_shown(search)) {
            return group;
        }
        let searched = search.clone();
        let item = SettingItem::render(move |options, window, cx| {
            let tab_scroll = TabScroll::new(window, cx);
            // Those not shown keep their index: the box being edited would lose the focus if that of its
            // card changed
            let shown = cards.iter().enumerate().filter_map(|(card_ix, card)| {
                let items: Vec<_> = card
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| is_shown_in(&cards, card_ix, item, &searched))
                    .map(|(ix, item)| {
                        let content = item.render(options, window, cx);
                        tab_scroll.item((card_ix, ix), content)
                    })
                    .collect();
                (!items.is_empty()).then(|| {
                    card_box(("card", card_ix), card.note.is_none())
                        .when(is_after_gap(&cards, card_ix, &searched), |this| this.mt_3())
                        .children(items)
                })
            });
            // As W10Wheel.NET: 4 px between the cards, 16 px between the groups (mt_3 above)
            v_flex().gap_1().children(shown.collect::<Vec<_>>())
        });
        // What is found is chosen here: found by gpui-component whatever is searched
        group.item(item.keywords([search.query.clone()]))
    }
}

impl Cards {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            ..Default::default()
        }
    }

    /// The section the cards are added to: the last one, without a title if there is none yet
    fn section(&mut self) -> &mut Section {
        if self.sections.is_empty() {
            self.sections.push(Section::default());
        }
        let last = self.sections.len() - 1;
        &mut self.sections[last]
    }

    fn push(mut self, note: Option<NoteOf>, used: bool, item: SettingItem) -> Self {
        self.section().cards.push(Card { note, items: vec![CardItem { used, item }], gap_after: false });
        self
    }

    /// A card of a setting, starting with this item
    pub fn card(self, item: SettingItem) -> Self {
        self.card_if(true, item)
    }

    /// As card, shown only while the setting has a use with the others of its page
    pub fn card_if(self, used: bool, item: SettingItem) -> Self {
        self.push(None, used, item)
    }

    /// A card with a title (e.g. Libraries, which the list of the pages also shows)
    pub fn titled(mut self, title: impl Into<SharedString>, item: SettingItem) -> Self {
        self.sections.push(Section { title: Some(title.into()), cards: Vec::new() });
        self.card(item)
    }

    /// An item of the setting of the card just added (an option of it), shown only while it has a use
    pub fn item_if(mut self, used: bool, item: SettingItem) -> Self {
        if let Some(card) = self.sections.last_mut().and_then(|section| section.cards.last_mut()) {
            card.items.push(CardItem { used, item });
        }
        self
    }

    /// A note of the page, out of the cards: shown with any setting of it
    pub fn note(self, item: SettingItem) -> Self {
        self.note_if(true, item)
    }

    /// As note, shown only while it applies
    pub fn note_if(self, used: bool, item: SettingItem) -> Self {
        self.push(Some(NoteOf::Page), used, item)
    }

    /// As note, of this many cards above it: shown with any of these
    pub fn note_of(self, count: usize, item: SettingItem) -> Self {
        self.push(Some(NoteOf::Above(count)), true, item)
    }

    /// More space after the card just added: another group of settings follows
    pub fn gap(mut self) -> Self {
        if let Some(card) = self.section().cards.last_mut() {
            card.gap_after = true;
        }
        self
    }

    /// The cards of another part of the page, after these
    pub fn group(mut self, other: Cards) -> Self {
        self.section().cards.extend(other.sections.into_iter().flat_map(|section| section.cards));
        self
    }

    /// query: the text of the search box
    pub fn build(self, query: &SharedString) -> SettingPage {
        let search = Search::new(query, &self.title);
        SettingPage::new(self.title).groups(self.sections.into_iter().map(|section| section.build(&search)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Cards, Search, is_after_gap, is_shown, is_shown_in};
    use gpui_kit::component::setting::SettingItem;
    use gpui_kit::div;

    fn search(query: &'static str) -> Search {
        Search::new(&query.into(), "Real Wheel Mode")
    }

    #[test]
    fn an_item_without_a_use_is_shown_only_if_searched_for() {
        let keywords = ["Dragged Lock".into(), "draggedLock".into()];
        assert!(is_shown(true, &keywords, &search("")));
        assert!(!is_shown(false, &keywords, &search("")));
        assert!(is_shown(false, &keywords, &search("dragged l")));
        assert!(!is_shown(true, &keywords, &search("cursor")));
    }

    #[test]
    fn a_page_found_by_its_name_is_shown_as_without_a_search() {
        let keywords = ["Enabled".into(), "realWheelMode".into()];
        assert!(is_shown(true, &keywords, &search("wheel mode")));
        // Without a use: only if it is found itself
        assert!(!is_shown(false, &keywords, &search("wheel mode")));
        assert!(is_shown(false, &keywords, &search("wheelmode")));
        assert!(is_shown(false, &["Wheel delta".into()], &search("wheel")));
    }

    #[test]
    fn the_spaces_around_the_text_searched_for_are_ignored() {
        let keywords = ["Dragged Lock".into()];
        // Also those of Japanese
        for query in [" dragged lock ", "\u{3000}dragged lock\u{3000}"] {
            assert!(is_shown(false, &keywords, &search(query)));
        }
        assert!(is_shown(true, &keywords, &search(" wheel mode ")));
        // Nothing else: no search
        assert!(is_shown(true, &keywords, &search("  ")));
        assert!(!is_shown(false, &keywords, &search("  ")));
    }

    fn item(name: &'static str) -> SettingItem {
        SettingItem::render(|_, _, _| div()).keywords([name])
    }

    /// The items shown, each by its card and its index in it
    fn shown(cards: &Cards, query: &'static str) -> Vec<(usize, usize)> {
        let search = search(query);
        let cards = &cards.sections[0].cards;
        let items = cards.iter().enumerate().flat_map(|(card_ix, card)| {
            card.items.iter().enumerate().map(move |(ix, item)| (card_ix, ix, item))
        });
        items
            .filter(|(card_ix, _, item)| is_shown_in(cards, *card_ix, item, &search))
            .map(|(card_ix, ix, _)| (card_ix, ix))
            .collect()
    }

    #[test]
    fn a_note_is_shown_with_the_settings_it_is_of() {
        let cards = Cards::default()
            .card(item("Reverse"))
            // Its place is counted in its group
            .group(
                Cards::default()
                    .card(item("Vertical"))
                    .card_if(false, item("Horizontal"))
                    .card(item("Inertial"))
                    .item_if(false, item("Strength"))
                    .note_of(3, item("")),
            )
            .group(Cards::default().card(item("Threshold")).note(item("")).note_if(false, item("")));
        let (note, page_note) = ((4, 0), (6, 0));
        // No search, or the page found by its name: all that has a use
        let all = [(0, 0), (1, 0), (3, 0), note, (5, 0), page_note];
        assert_eq!(shown(&cards, ""), all);
        assert_eq!(shown(&cards, "wheel mode"), all);
        // The note of the three settings with any of them, that of the page with any setting
        assert_eq!(shown(&cards, "vertical"), [(1, 0), note, page_note]);
        assert_eq!(shown(&cards, "horizontal"), [(2, 0), note, page_note]);
        assert_eq!(shown(&cards, "inertial"), [(3, 0), note, page_note]);
        assert_eq!(shown(&cards, "strength"), [(3, 1), note, page_note]);
        assert_eq!(shown(&cards, "reverse"), [(0, 0), page_note]);
        assert_eq!(shown(&cards, "threshold"), [(5, 0), page_note]);
        // Nothing found: no note alone
        assert_eq!(shown(&cards, "cursor"), []);
    }

    /// The cards shown with more space before them
    fn after_gaps(cards: &Cards, query: &'static str) -> Vec<usize> {
        let mut shown: Vec<_> = shown(cards, query).into_iter().map(|(card_ix, _)| card_ix).collect();
        shown.dedup();
        shown.retain(|card_ix| is_after_gap(&cards.sections[0].cards, *card_ix, &search(query)));
        shown
    }

    #[test]
    fn the_groups_of_settings_shown_are_apart_not_while_searching() {
        // used: whether the settings of the groups after the first have a use
        let cards = |used: [bool; 3]| {
            Cards::default()
                .card(item("First"))
                .gap()
                .card_if(used[0], item("Second"))
                .card_if(used[1], item("Third"))
                .gap()
                .group(Cards::default().card_if(used[2], item("Last")).note(item("")))
        };
        assert_eq!(after_gaps(&cards([true, true, true]), ""), [1, 3]);
        // The page found by its name: as without a search
        assert_eq!(after_gaps(&cards([true, true, true]), "wheel mode"), [1, 3]);
        assert_eq!(after_gaps(&cards([false, true, true]), ""), [2, 3]);
        // One space, not two, without the group between
        assert_eq!(after_gaps(&cards([false, false, true]), ""), [3]);
        // None before the note alone
        assert_eq!(after_gaps(&cards([true, true, false]), ""), [1]);
        assert!(after_gaps(&cards([false, false, false]), "").is_empty());
        // Found in several groups
        assert_eq!(shown(&cards([true, true, true]), "st"), [(0, 0), (3, 0), (4, 0)]);
        assert!(after_gaps(&cards([true, true, true]), "st").is_empty());
    }
}
