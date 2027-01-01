//! Add from Window...: the open windows (as Alt+Tab lists them) with the icons and the names of
//! their programs, filtered by a text; the programs (an app by its AUMID) of those chosen are
//! returned. Listed off the UI thread, again with Refresh.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::config::UiLanguage;
use w10wheel::locale::tr;

use super::selection::Selection;
use crate::app::AppState;
use crate::apps::{self, OpenWindow};

struct PickerView {
    lang: UiLanguage,
    filter: Entity<InputState>,
    windows: Vec<OpenWindow>,
    icons: HashMap<String, Arc<RenderImage>>,
    /// The windows chosen (not their programs: another window of the same one is not shown chosen)
    selected: Selection<usize>,
    listing: bool,
    sender: async_channel::Sender<Vec<String>>,
    /// Of the buttons (Refresh, OK, Cancel): Enter on one of them is its own
    button_focus: [FocusHandle; 3],
    _subscriptions: Vec<Subscription>,
}

thread_local! {
    /// A picker is being opened or is open: one at a time
    static PICKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The picker open now
    static OPEN: std::cell::Cell<Option<AnyWindowHandle>> = const { std::cell::Cell::new(None) };
}

/// A picker is being opened or is open (Add from Window... waits for it)
pub(crate) fn picking() -> bool {
    PICKING.get()
}

/// Brings the picker to the front if it is open
pub(crate) fn bring_to_front(cx: &mut App) {
    if let Some(handle) = OPEN.get() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

/// Closes the picker if it is open (nothing chosen)
pub(crate) fn close(cx: &mut App) {
    if let Some(handle) = OPEN.take() {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

/// The programs of the windows chosen: none if canceled or closed. The title is a key of tr.
/// One at a time: if one is open, it is brought to the front and nothing is chosen here.
pub(crate) async fn pick(cx: &mut AsyncApp, title: &'static str) -> Vec<String> {
    if PICKING.replace(true) {
        cx.update(bring_to_front);
        return Vec::new();
    }
    cx.update(|cx| cx.refresh_windows());
    let (sender, receiver) = async_channel::bounded(1);
    let task = cx.update(|cx| {
        let lang = cx.global::<AppState>().lang();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(640.), px(520.)), cx)),
            titlebar: Some(TitlebarOptions {
                title: Some(tr(lang, title).into()),
                ..Default::default()
            }),
            is_minimizable: false,
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            crate::gui::sync_theme(Some(window), cx);
            cx.new(|cx| {
                let filter = cx.new(|cx| InputState::new(window, cx).placeholder(tr(lang, "Filter:")));
                filter.update(cx, |input, cx| input.focus(window, cx));
                let subscriptions = vec![
                    cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify()),
                    window.observe_window_appearance(|window, cx| {
                        crate::gui::sync_theme(Some(window), cx);
                    }),
                ];
                let mut view = PickerView {
                    lang,
                    filter,
                    windows: Vec::new(),
                    icons: HashMap::new(),
                    selected: Selection::default(),
                    listing: false,
                    sender,
                    button_focus: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
                    _subscriptions: subscriptions,
                };
                view.start_listing(cx);
                view
            })
        })
    });
    if let Ok((handle, _)) = task.await {
        cx.update(|cx| {
            if crate::gui::settings::current_view(cx).is_some() {
                OPEN.set(Some(handle));
            } else {
                // The settings window was closed while this one was being opened
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        });
    }
    let chosen = receiver.recv().await.unwrap_or_default();
    OPEN.set(None);
    PICKING.set(false);
    cx.update(|cx| cx.refresh_windows());
    chosen
}

/// Whether a window is kept by the filter (lowercase): its title, program or entry has it, in any
/// case (str::to_lowercase, the comparison of Rust)
fn is_kept(window: &OpenWindow, filter: &str) -> bool {
    filter.is_empty()
        || [&window.title, &window.program, &window.entry]
            .iter()
            .any(|text| text.to_lowercase().contains(filter))
}

impl PickerView {
    fn start_listing(&mut self, cx: &mut Context<Self>) {
        if self.listing {
            return;
        }
        self.listing = true;
        let known: HashSet<String> = self.icons.keys().cloned().collect();
        cx.spawn(async move |this, cx| {
            let (windows, icons) = cx
                .background_executor()
                .spawn(async move {
                    let _com = w10wheel::ComApartment::init();
                    let windows = std::panic::catch_unwind(apps::open_windows).unwrap_or_default();
                    let mut seen = HashSet::new();
                    let icons: Vec<(String, Arc<RenderImage>)> = windows
                        .iter()
                        .filter(|w| !known.contains(&w.entry) && seen.insert(w.entry.clone()))
                        .filter_map(|w| {
                            let icon = apps::entry_icon(&w.entry)?.to_image()?;
                            Some((w.entry.clone(), icon))
                        })
                        .collect();
                    (windows, icons)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.listing = false;
                view.icons.extend(icons);
                view.selected.retain(|window| windows.iter().any(|w| w.window == *window));
                view.windows = windows;
                cx.notify();
            });
        })
        .detach();
    }

    /// The entries chosen and shown (those hidden by the filter are not added), once each, in the
    /// order of the list
    fn chosen(&self, cx: &App) -> Vec<String> {
        let filter = self.filter.read(cx).value().to_lowercase();
        let mut seen = HashSet::new();
        self.windows
            .iter()
            .filter(|w| is_kept(w, &filter) && self.selected.contains(&w.window) && seen.insert(w.entry.clone()))
            .map(|w| w.entry.clone())
            .collect()
    }

    fn choose(&mut self, window: &mut Window, cx: &App) {
        let chosen = self.chosen(cx);
        if chosen.is_empty() {
            return;
        }
        let _ = self.sender.try_send(chosen);
        window.remove_window();
    }
}

impl Render for PickerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let filter = self.filter.read(cx).value().to_lowercase();
        let chosen = self.chosen(cx);
        let rows = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| is_kept(w, &filter))
            .map(|(i, w)| {
                let selected = self.selected.contains(&w.window);
                let clicked = w.window;
                let icon = self.icons.get(&w.entry).cloned();
                h_flex()
                    .id(("window", i))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .rounded_sm()
                    // The one selected is still told from the others under the cursor
                    .map(|this| match selected {
                        true => this.bg(cx.theme().list_active),
                        false => this.hover(|this| this.bg(cx.theme().list_hover)),
                    })
                    .child(match icon {
                        Some(icon) => img(icon).size(px(16.)).flex_none().into_any_element(),
                        None => div().size(px(16.)).flex_none().into_any_element(),
                    })
                    .child(div().flex_1().min_w_0().truncate().child(w.title.clone()))
                    .child(
                        div()
                            .w(px(200.))
                            .flex_none()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(w.program.clone()),
                    )
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        let filter = view.filter.read(cx).value().to_lowercase();
                        let shown: Vec<usize> =
                            view.windows.iter().filter(|w| is_kept(w, &filter)).map(|w| w.window).collect();
                        let modifiers = event.modifiers();
                        view.selected.click(&shown, &clicked, modifiers);
                        // A double click chooses it at once (with Ctrl or Shift: two clicks)
                        if event.click_count() >= 2 && !modifiers.control && !modifiers.shift {
                            view.choose(window, cx);
                            return;
                        }
                        cx.notify();
                    }))
            });
        v_flex()
            // Enter chooses, Esc cancels, as the dialogs (before the filter box takes them). Not with
            // a modifier, nor Enter on a button (it presses that button), nor Enter with nothing
            // chosen (left as it is)
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter" => {
                        if view.button_focus.iter().any(|focus| focus.is_focused(window)) || view.chosen(cx).is_empty()
                        {
                            return;
                        }
                        view.choose(window, cx);
                    }
                    "escape" => window.remove_window(),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .size_full()
            .p_4()
            .gap_2()
            .bg(super::theme::window_background(cx))
            .text_color(cx.theme().foreground)
            .child(Input::new(&self.filter).cleanable(true))
            .child(
                h_flex()
                    .px_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().pl(px(24.)).child(tr(lang, "Window")))
                    .child(div().w(px(200.)).child(tr(lang, "Program"))),
            )
            .child(
                div()
                    .id("windows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_1()
                    .border_1()
                    .rounded_md()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .children(rows),
            )
            // Where the chosen are added from (the path or the AUMID), as the Readme tells
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .child(if chosen.is_empty() { " ".to_owned() } else { chosen.join(", ") }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "A program not listed: open its window, then Refresh")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("refresh")
                            .track_focus(&self.button_focus[0])
                            .label(tr(lang, "Refresh"))
                            .disabled(self.listing)
                            .on_click(cx.listener(|view, _, _, cx| view.start_listing(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("ok")
                            .track_focus(&self.button_focus[1])
                            .primary()
                            .label(tr(lang, "OK"))
                            .disabled(chosen.is_empty())
                            .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx))),
                    )
                    .child(
                        Button::new("cancel")
                            .track_focus(&self.button_focus[2])
                            .label(tr(lang, "Cancel"))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{OpenWindow, is_kept};

    #[test]
    fn the_filter_keeps_a_window_by_its_title_program_or_entry() {
        let w = OpenWindow {
            window: 1,
            title: "タイトルなし - メモ帳".into(),
            entry: "aumid:Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
            program: "メモ帳".into(),
        };
        assert!(is_kept(&w, ""));
        assert!(is_kept(&w, "メモ"));
        assert!(is_kept(&w, "notepad"));
        assert!(!is_kept(&w, "calc"));
        let w = OpenWindow {
            window: 1,
            title: "Readme.ja.txt - Visual Studio Code".into(),
            entry: "C:\\Users\\a\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe".into(),
            program: "Code.exe".into(),
        };
        assert!(is_kept(&w, "readme"));
        assert!(is_kept(&w, "code.exe"));
        assert!(is_kept(&w, "appdata"));
    }
}
