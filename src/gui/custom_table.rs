//! Edit... of the Accel Table page: the custom table edited in a window of its own, as
//! W10Wheel.NET. A row for each step, its threshold and its multiplier, in the order of the file
//! (the thresholds ascending); a row is added on the last one (empty), inserted before the current
//! one (Insert Row), deleted (Delete Row); a row left empty is not a step. Started from the custom
//! table (its numbers as read if it is not valid, to be fixed), else from the table chosen; one of
//! the tables can be copied into it. The numbers are checked as they are typed: why they cannot be
//! used is shown under the rows, the cells that are not numbers marked. OK sets it, chooses it and
//! stores it. One at a time, closed with the settings window, and as a profile is loaded
//! (Reload, a switch...): the table edited may not be theirs any more.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::config::{CustomTableError, DEFAULT_ACCEL_THRESHOLD, UiLanguage, check_custom_table, multiplier_text};
use w10wheel::locale::tr;

use super::dialog::{CONTEXT, Cancel, Confirm};
use super::fields::{Note, note_element};
use super::settings::{ACCEL_PRESETS, current_view, same_profile};
use crate::app::{AppState, on_settings_changed};

thread_local! {
    /// The editor is being opened (its handle is kept once it is open)
    static OPENING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The editor open now
    static OPEN: std::cell::Cell<Option<AnyWindowHandle>> = const { std::cell::Cell::new(None) };
}

/// The editor is being opened or is open (Edit... waits for it)
pub(crate) fn editing() -> bool {
    OPENING.get() || OPEN.get().is_some()
}

/// Brings the editor to the front if it is open
pub(crate) fn bring_to_front(cx: &mut App) {
    if let Some(handle) = OPEN.get() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

/// Closes the editor if it is open (nothing set)
pub(crate) fn close(cx: &mut App) {
    if let Some(handle) = OPEN.take() {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

/// A window was closed (any way): if it is the editor, Edit... can open it again
pub(crate) fn on_window_closed(cx: &mut App, closed: WindowId) {
    if OPEN.get().is_some_and(|handle| handle.window_id() == closed) {
        OPEN.set(None);
        cx.refresh_windows();
    }
}

/// Opens the editor, or brings it to the front
pub(crate) fn open(cx: &mut App) {
    if let Some(handle) = OPEN.get() {
        if handle.update(cx, |_, window, _| window.activate_window()).is_ok() {
            return;
        }
        OPEN.set(None);
    }
    if OPENING.replace(true) {
        return;
    }
    let state = cx.global::<AppState>();
    let lang = state.lang();
    let profile = state.store.selected_profile().to_owned();
    let loads = state.loads;
    let (thresholds, multipliers) = state.store.custom_table_texts().unwrap_or_else(|| {
        let preset = state.store.config().accel_multiplier;
        texts(&DEFAULT_ACCEL_THRESHOLD, preset.multipliers())
    });
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(440.), px(600.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(tr(lang, "Custom Table").into()),
            ..Default::default()
        }),
        is_minimizable: false,
        ..Default::default()
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        crate::gui::sync_theme(Some(window), cx);
        cx.new(|cx| {
            let appearance = window.observe_window_appearance(|window, cx| {
                crate::gui::sync_theme(Some(window), cx);
            });
            let mut view = CustomTableView {
                rows: Vec::new(),
                current: None,
                copy_from: 0,
                scroll: ScrollHandle::new(),
                profile,
                loads,
                title_lang: Some(lang),
                button_focus: std::array::from_fn(|_| cx.focus_handle()),
                _appearance: appearance,
            };
            view.set_rows(&thresholds, &multipliers, window, cx);
            view.focus_row(0, window, cx);
            view
        })
    });
    // Edit... disabled meanwhile
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        if let Ok((handle, _)) = task.await {
            cx.update(|cx| {
                if current_view(cx).is_some() {
                    OPEN.set(Some(handle));
                } else {
                    // The settings window was closed while this one was being opened
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
            });
        }
        OPENING.set(false);
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// The numbers of a table as the cells show them (the multipliers as the tables show them: 1.0)
fn texts(thresholds: &[i32], multipliers: &[f64]) -> (Vec<String>, Vec<String>) {
    (
        thresholds.iter().map(i32::to_string).collect(),
        multipliers.iter().map(|&d| multiplier_text(d)).collect(),
    )
}

/// The rows as they are checked: the table, or why it cannot be used (a key of tr); and the cells
/// that are not numbers (the threshold, the multiplier of each row)
#[derive(Debug, PartialEq)]
struct Checked {
    table: Result<(Vec<i32>, Vec<f64>), &'static str>,
    bad: Vec<(bool, bool)>,
}

/// A multiplier as typed: with a decimal point, else a decimal comma (as the numbers of the
/// language of Windows may be typed)
fn parse_multiplier(text: &str) -> Option<f64> {
    text.parse().ok().or_else(|| text.replace(',', ".").parse().ok())
}

/// The steps of the rows (the threshold, the multiplier of each), an empty row skipped, checked as
/// the lines of the file are
fn check(rows: &[(String, String)]) -> Checked {
    let mut why = None;
    let mut steps = Vec::new();
    let bad = rows
        .iter()
        .map(|(t, m)| {
            let (t, m) = (t.trim(), m.trim());
            if t.is_empty() && m.is_empty() {
                return (false, false);
            }
            let threshold = t.parse::<i32>().ok();
            let multiplier = parse_multiplier(m);
            if threshold.is_none() {
                why.get_or_insert("The thresholds must be whole numbers");
            }
            if multiplier.is_none() {
                why.get_or_insert("The multipliers must be numbers");
            }
            if let (Some(t), Some(m)) = (threshold, multiplier) {
                steps.push((t, m));
            }
            (threshold.is_none(), multiplier.is_none())
        })
        .collect();
    let table = match why {
        Some(why) => Err(why),
        None if steps.is_empty() => Err("Enter at least one row"),
        None => {
            let (t, m): (Vec<i32>, Vec<f64>) = steps.into_iter().unzip();
            match check_custom_table(&t, &m) {
                Some(CustomTableError::InvalidMultipliers) => Err("The multipliers must be numbers of 0 or more"),
                Some(_) => Err("The thresholds must be ascending numbers of 0 or more"),
                None => Ok((t, m)),
            }
        }
    };
    Checked { table, bad }
}

struct Row {
    threshold: Entity<InputState>,
    multiplier: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl Row {
    fn is_empty(&self, cx: &App) -> bool {
        self.threshold.read(cx).value().trim().is_empty() && self.multiplier.read(cx).value().trim().is_empty()
    }
}

struct CustomTableView {
    /// The last is empty: a row typed in it is added
    rows: Vec<Row>,
    /// The row of the cell focused last (Insert Row, Delete Row)
    current: Option<usize>,
    /// The table chosen in Copy from (ACCEL_PRESETS), copied by Copy
    copy_from: usize,
    /// Of the rows (a row focused is shown)
    scroll: ScrollHandle,
    /// The profile edited: OK does not set the table of another switched to meanwhile
    profile: String,
    /// AppState::loads as it was opened: the profile loaded again since (Reload...), it is
    /// closed, and OK does not set what was edited from the table before
    loads: u64,
    /// The language of the title of the window
    title_lang: Option<UiLanguage>,
    /// Of the buttons (Insert Row, Delete Row, Copy, OK, Cancel): Enter on one of them is its own
    button_focus: [FocusHandle; 5],
    _appearance: Subscription,
}

impl CustomTableView {
    fn new_row(threshold: &str, multiplier: &str, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let mut input = |value: &str| {
            let value = value.to_owned();
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let (threshold, multiplier) = (input(threshold), input(multiplier));
        let subscribe = |input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>| {
            cx.subscribe_in(input, window, |view, input, event: &InputEvent, window, cx| {
                let row = view.rows.iter().position(|r| &r.threshold == input || &r.multiplier == input);
                match event {
                    // Shown (Tab, a row focused out of the view)
                    InputEvent::Focus => {
                        view.current = row;
                        if let Some(row) = row {
                            view.scroll.scroll_to_item(row);
                        }
                    }
                    InputEvent::Change => view.keep_last_empty(window, cx),
                    _ => return,
                }
                cx.notify();
            })
        };
        let subscriptions = [subscribe(&threshold, window, cx), subscribe(&multiplier, window, cx)];
        Row { threshold, multiplier, _subscriptions: subscriptions }
    }

    /// The rows of a table (the texts of its cells), and the empty one after them
    fn set_rows(&mut self, thresholds: &[String], multipliers: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let at = |a: &[String], i: usize| a.get(i).cloned().unwrap_or_default();
        self.rows = (0..thresholds.len().max(multipliers.len()))
            .map(|i| Self::new_row(&at(thresholds, i), &at(multipliers, i), window, cx))
            .collect();
        self.current = None;
        self.keep_last_empty(window, cx);
        cx.notify();
    }

    /// A row to type in after the last one with a text
    fn keep_last_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.last().is_none_or(|row| !row.is_empty(cx)) {
            let row = Self::new_row("", "", window, cx);
            self.rows.push(row);
        }
    }

    fn checked(&self, cx: &App) -> Checked {
        let rows: Vec<(String, String)> = self
            .rows
            .iter()
            .map(|r| (r.threshold.read(cx).value().to_string(), r.multiplier.read(cx).value().to_string()))
            .collect();
        check(&rows)
    }

    /// The current row (not the empty one after the rows)
    fn current_row(&self) -> Option<usize> {
        self.current.filter(|&i| i + 1 < self.rows.len())
    }

    /// An empty row before the current one, else after the rows (the empty one after them)
    fn insert_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.current_row().unwrap_or(self.rows.len() - 1);
        let row = Self::new_row("", "", window, cx);
        self.rows.insert(index, row);
        self.focus_row(index, window, cx);
    }

    /// The current row deleted: the one after it is the current one (deleted next). The focus on
    /// it (the cell focused is gone with its row: Esc, Enter would go nowhere), not if it is on
    /// Delete Row (Enter again deletes the next).
    fn delete_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.current_row() {
            self.rows.remove(index);
            if self.button_focus[1].is_focused(window) {
                self.current = Some(index);
                cx.notify();
            } else {
                self.focus_row(index, window, cx);
            }
        }
    }

    /// The rows of the table chosen in Copy from, the first focused: the cells before are gone
    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (preset, _) = ACCEL_PRESETS[self.copy_from];
        let (t, m) = texts(&DEFAULT_ACCEL_THRESHOLD, preset.multipliers());
        self.set_rows(&t, &m, window, cx);
        self.focus_row(0, window, cx);
    }

    /// The threshold of a row focused: the current row
    fn focus_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            row.threshold.update(cx, |input, cx| input.focus(window, cx));
            self.current = Some(index);
        }
        cx.notify();
    }

    /// The profile is still the one edited, not loaded again since
    fn same_profile_loaded(&self, cx: &App) -> bool {
        same_profile(cx, &self.profile) && cx.global::<AppState>().loads == self.loads
    }

    /// Set, chosen and stored if it can be used (the profile still the one edited), and closed
    fn ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok((thresholds, multipliers)) = self.checked(cx).table else {
            return;
        };
        if self.same_profile_loaded(cx) {
            let state = cx.global_mut::<AppState>();
            state.store.set_custom_table(thresholds, multipliers);
            state.store.config_mut().custom_accel_table = true;
            state.apply_change();
            on_settings_changed(cx);
        }
        window.remove_window();
    }
}

impl Render for CustomTableView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The profile loaded again (the windows are refreshed then)
        if !self.same_profile_loaded(cx) {
            window.remove_window();
        }
        let lang = cx.global::<AppState>().lang();
        if self.title_lang != Some(lang) {
            self.title_lang = Some(lang);
            window.set_window_title(tr(lang, "Custom Table"));
        }
        let checked = self.checked(cx);
        let danger = cx.theme().danger;
        let current = self.current_row();
        let rows = self.rows.iter().enumerate().map(|(i, row)| {
            let (bad_t, bad_m) = checked.bad.get(i).copied().unwrap_or_default();
            h_flex()
                .gap_2()
                .p_1()
                .rounded_sm()
                .when(current == Some(i), |this| this.bg(cx.theme().list_active))
                .child(Input::new(&row.threshold).flex_1().when(bad_t, |this| this.border_color(danger)))
                .child(Input::new(&row.multiplier).flex_1().when(bad_m, |this| this.border_color(danger)))
        });
        let view = cx.entity();
        let copy_from = self.copy_from;
        let (_, copy_label) = ACCEL_PRESETS[copy_from];
        let copy_menu = Button::new("copy-from")
            .accessibility_label(format!("{} {copy_label}", tr(lang, "Copy from:")))
            .label(copy_label)
            .dropdown_caret(true)
            .outline()
            .dropdown_menu(move |mut menu, _, _| {
                for (i, (_, label)) in ACCEL_PRESETS.into_iter().enumerate() {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(i == copy_from).on_click(move |_, _, cx| {
                        view.update(cx, |view, cx| {
                            view.copy_from = i;
                            cx.notify();
                        });
                    }));
                }
                menu
            });
        let header = |text: &'static str| div().flex_1().px_1().child(tr(lang, text));
        v_flex()
            .key_context(CONTEXT)
            // Enter: the button that has the focus (Tab), else OK (the binding comes before the
            // button)
            .on_action(cx.listener(|view, _: &Confirm, window, cx| {
                match view.button_focus.iter().position(|focus| focus.is_focused(window)) {
                    Some(0) => view.insert_row(window, cx),
                    Some(1) => view.delete_row(window, cx),
                    Some(2) => view.copy(window, cx),
                    Some(4) => window.remove_window(),
                    _ => view.ok(window, cx),
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .size_full()
            .p_4()
            .gap_2()
            .bg(super::theme::window_background(cx))
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "A move is multiplied by the multiplier of the nearest threshold")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .px_1()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(header("Threshold"))
                    .child(header("Multiplier")),
            )
            .child(
                div()
                    .id("rows")
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_1()
                    .border_1()
                    .rounded_md()
                    .border_color(cx.theme().border)
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("insert-row")
                            .track_focus(&self.button_focus[0])
                            .label(tr(lang, "Insert Row"))
                            .on_click(cx.listener(|view, _, window, cx| view.insert_row(window, cx))),
                    )
                    .child(
                        Button::new("delete-row")
                            .track_focus(&self.button_focus[1])
                            .label(tr(lang, "Delete Row"))
                            .disabled(current.is_none())
                            .on_click(cx.listener(|view, _, window, cx| view.delete_row(window, cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_sm().child(tr(lang, "Copy from:")))
                    .child(copy_menu)
                    .child(
                        Button::new("copy")
                            .track_focus(&self.button_focus[2])
                            .label(tr(lang, "Copy"))
                            .on_click(cx.listener(|view, _, window, cx| view.copy(window, cx))),
                    ),
            )
            // Why the rows cannot be used, a line kept when there is none (the window does not
            // change as they are typed)
            .child(div().min_h(px(40.)).when_some(checked.table.as_ref().err(), |this, why| {
                this.child(note_element(Note::Warning, tr(lang, why).into(), cx))
            }))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("ok")
                            .track_focus(&self.button_focus[3])
                            .primary()
                            .min_w(px(88.))
                            .label(tr(lang, "OK"))
                            .disabled(checked.table.is_err())
                            .on_click(cx.listener(|view, _, window, cx| view.ok(window, cx))),
                    )
                    .child(
                        Button::new("cancel")
                            .track_focus(&self.button_focus[4])
                            .min_w(px(88.))
                            .label(tr(lang, "Cancel"))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Checked, check};

    fn rows(rows: &[(&str, &str)]) -> Vec<(String, String)> {
        rows.iter().map(|&(t, m)| (t.to_owned(), m.to_owned())).collect()
    }

    #[test]
    fn the_table_is_read_from_the_rows_an_empty_row_skipped() {
        assert_eq!(
            check(&rows(&[("1", "1.0"), (" ", ""), ("10", " 2,5 "), ("", "")])),
            Checked { table: Ok((vec![1, 10], vec![1.0, 2.5])), bad: vec![(false, false); 4] }
        );
    }

    #[test]
    fn why_the_rows_cannot_be_used_is_told_the_cells_that_are_not_numbers_marked() {
        // As read from a file: more thresholds than multipliers, not ascending
        let checked = check(&rows(&[("5", "1.0"), ("1", "2.0"), ("x", "")]));
        assert_eq!(checked.table, Err("The thresholds must be whole numbers"));
        assert_eq!(checked.bad, vec![(false, false), (false, false), (true, true)]);
        assert_eq!(
            check(&rows(&[("5", "1.0"), ("1", "x")])).table,
            Err("The multipliers must be numbers")
        );
        assert_eq!(
            check(&rows(&[("5", "1.0"), ("1", "2.0")])).table,
            Err("The thresholds must be ascending numbers of 0 or more")
        );
        assert_eq!(
            check(&rows(&[("1", "1.0"), ("2", "-1")])).table,
            Err("The multipliers must be numbers of 0 or more")
        );
        assert_eq!(check(&rows(&[("1", "1.0"), ("2", "inf")])).table, Err("The multipliers must be numbers of 0 or more"));
        assert_eq!(check(&rows(&[("", "")])).table, Err("Enter at least one row"));
        assert_eq!(check(&[]).table, Err("Enter at least one row"));
    }
}
