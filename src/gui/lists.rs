//! The pages of the lists of programs (Program Settings, with the settings of the program selected
//! under the list: `program_details`; Excluded Programs, H-Scroll Compatibility): the programs with
//! their icons, a warning icon on those not found; Add from Window..., Browse..., Remove.
//! What an entry is (an app's name, whether it is installed) and its icon are looked up off the
//! UI thread, once.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::button::Button;
use gpui_kit::component::group_box::GroupBoxVariant;
use gpui_kit::component::setting::{SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::ListKind;
use w10wheel::config::UiLanguage;
use w10wheel::locale::{format_non_exe_warning, tr};

use super::dialog::{self, Level, Message};
use super::fields::{TabScroll, card_box, explanation, render_item};
use super::program_details;
use super::settings::{SettingsView, current_view, same_profile};
use super::windows_picker;
use crate::app::AppState;
use crate::apps;
use crate::win;

struct Spec {
    title: &'static str,
    heading: &'static str,
    windows_title: &'static str,
    programs_title: &'static str,
    tip: &'static str,
}

fn spec(kind: ListKind) -> Spec {
    match kind {
        ListKind::Exclusions => Spec {
            title: "Excluded Programs",
            heading: "Scrolling Disabled",
            windows_title: "Select windows to exclude",
            programs_title: "Select programs to exclude",
            tip: "The programs whose windows have scrolling disabled\nJudged by the window under the cursor when a trigger is pressed",
        },
        ListKind::HScroll => Spec {
            title: "H-Scroll Compatibility",
            heading: "Horizontal Scroll by Scroll Bar",
            windows_title: "Select windows for H-Scroll Compatibility",
            programs_title: "Select programs for H-Scroll Compatibility",
            tip: "The programs that do not scroll horizontally with the horizontal wheel (e.g. Explorer)\nThe horizontal scroll is sent to their scroll bars (WM_HSCROLL)",
        },
        ListKind::Programs => Spec {
            title: "Program Settings",
            heading: "Settings by Program",
            windows_title: "Select windows to add",
            programs_title: "Select programs to add",
            tip: "The programs that scroll with settings of their own\nJudged by the window under the cursor when the scroll starts",
        },
    }
}

#[derive(Clone)]
struct Described {
    text: String,
    found: bool,
    icon: Option<Arc<RenderImage>>,
}

#[derive(Default)]
pub(crate) struct ListsState {
    described: HashMap<String, Described>,
    pending: HashSet<String>,
    selected: [HashSet<String>; ListKind::ALL.len()],
}

thread_local! {
    /// The file dialog of Browse... is open: one at a time, even if the settings window is closed
    /// and opened again meanwhile
    static BROWSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Counts the file dialogs of Browse...: the one to close is not one opened after it
    static BROWSE_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The file dialog of Browse... is open
pub(crate) fn browsing() -> bool {
    BROWSING.get()
}

/// The thread of the file dialog of Browse... while it is open (0: none)
static BROWSE_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Closes the file dialog of Browse... and the picker of Add from Window... (canceled), as the
/// settings window they were opened from is closed. The file dialog may not be there yet (its
/// thread is starting): it is closed again for a while, till its thread tells it is over.
pub(crate) fn close_choosers(cx: &mut App) {
    windows_picker::close(cx);
    if !BROWSING.get() {
        return;
    }
    let generation = BROWSE_GENERATION.get();
    cx.spawn(async move |cx| {
        for _ in 0..50 {
            if !BROWSING.get() || BROWSE_GENERATION.get() != generation {
                break;
            }
            let thread = BROWSE_THREAD.load(std::sync::atomic::Ordering::SeqCst);
            if thread != 0 {
                win::close_thread_windows(thread);
            }
            cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
        }
    })
    .detach();
}

pub(crate) fn page(
    lang: UiLanguage,
    kind: ListKind,
    state: &mut ListsState,
    view: Entity<SettingsView>,
    cx: &mut Context<SettingsView>,
) -> SettingPage {
    let spec = spec(kind);
    let entries: Vec<String> = cx
        .global::<AppState>()
        .store
        .list(kind)
        .entries()
        .map(str::to_owned)
        .collect();
    describe_missing(state, &entries, cx);
    let selected = &mut state.selected[kind.index()];
    selected.retain(|e| entries.contains(e));
    let rows: Vec<(String, Option<Described>, bool)> = entries
        .iter()
        .map(|e| (e.clone(), state.described.get(e).cloned(), selected.contains(e)))
        .collect();
    let any_selected = !selected.is_empty();
    // Under the list: the settings of the program selected, if it is the only one
    let details = (kind == ListKind::Programs).then(|| {
        let only = selected.iter().next().filter(|_| selected.len() == 1);
        let shown = |entry: &String| state.described.get(entry).map(|d| d.text.as_str());
        program_details::build(lang, only.map(|e| (e.as_str(), apps::short_name(e, shown(e)))), cx)
    });
    let has_details = details.is_some();
    let any_missing = rows.iter().any(|(_, d, _)| d.as_ref().is_some_and(|d| !d.found));
    let missing_note = tr(lang, "A warning icon: not found (e.g. uninstalled, or updated to another folder)");
    let tip = tr(lang, spec.tip);
    // Translated by the picker
    let windows_title = spec.windows_title;
    // Translated by browse
    let programs_title = spec.programs_title;
    let browsing = BROWSING.get();
    let item = SettingItem::render(move |options, window, cx| {
        let rows = rows.iter().enumerate().map(|(i, (entry, described, is_selected))| {
            let view = view.clone();
            let entry_key = entry.clone();
            let (text, found, icon) = match described {
                Some(d) => (d.text.clone(), d.found, d.icon.clone()),
                None => (entry.clone(), true, None),
            };
            h_flex()
                .id(("program", i))
                .gap_2()
                .px_2()
                .py_1()
                .rounded_sm()
                // The one selected is still told from the others under the cursor
                .map(|this| match *is_selected {
                    true => this.bg(cx.theme().list_active),
                    false => this.hover(|this| this.bg(cx.theme().list_hover)),
                })
                .child(match icon {
                    Some(icon) => img(icon).size(px(16.)).flex_none().into_any_element(),
                    None => div().size(px(16.)).flex_none().into_any_element(),
                })
                .child(div().flex_1().min_w_0().truncate().text_sm().child(text))
                .when(!found, |this| {
                    this.child(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
                })
                .on_click(move |event, _, cx| {
                    let entry = entry_key.clone();
                    // To change the settings of a program after another: a click selects it only
                    // (with Ctrl: it too)
                    let only = has_details && !event.modifiers().control;
                    view.update(cx, |view, cx| {
                        let selected = &mut view.lists.selected[kind.index()];
                        if only {
                            selected.clear();
                        }
                        if !selected.remove(&entry) {
                            selected.insert(entry);
                        }
                        cx.notify();
                    });
                })
        });
        let remove_view = view.clone();
        let list = v_flex()
            .gap_2()
            .child(explanation(tip, true, cx))
            .child(
                div()
                    .id(("programs", kind.index()))
                    // Lower with the settings of a program under it, to see them
                    .h(px(if has_details { 150. } else { 260. }))
                    .overflow_y_scroll()
                    .p_1()
                    .border_1()
                    .rounded_md()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("add-window", kind.index()))
                            .label(tr(lang, ADD_FROM_WINDOW))
                            .disabled(windows_picker::picking())
                            .on_click(move |_, _, cx| add_from_window(kind, windows_title, cx)),
                    )
                    .child(
                        Button::new(("browse", kind.index()))
                            .label(tr(lang, BROWSE))
                            .disabled(browsing)
                            .on_click(move |_, _, cx| browse(kind, programs_title, cx)),
                    )
                    .child(
                        Button::new(("remove", kind.index()))
                            .label(tr(lang, REMOVE))
                            .disabled(!any_selected)
                            .on_click(move |_, _, cx| remove(remove_view.clone(), kind, cx)),
                    ),
            )
            .when(any_missing, |this| this.child(explanation(missing_note, true, cx)));
        let Some(details) = &details else {
            return list.into_any_element();
        };
        let tab_scroll = TabScroll::new(window, cx);
        let cards = details.cards.iter().enumerate().map(|(card_ix, card)| {
            let items: Vec<_> = card
                .items
                .iter()
                .enumerate()
                .map(|(ix, item)| {
                    let content = render_item(item, options, window, cx);
                    // After the card of the list
                    tab_scroll.item((card_ix + 1, ix), content)
                })
                .collect();
            card_box(("card", card_ix), !card.is_note).children(items)
        });
        let cards: Vec<_> = cards.collect();
        v_flex()
            .gap_1()
            .child(card_box("list", true).child(tab_scroll.item((0, 0), list)))
            // As the title of a group
            .when_some(details.title.clone(), |this, title| {
                this.child(
                    div()
                        .mt_3()
                        .mb_1()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(title),
                )
            })
            .children(cards)
            .into_any_element()
    })
    .keywords(keywords(lang, &spec));
    let mut group = SettingGroup::new().title(tr(lang, spec.heading)).item(item);
    if has_details {
        // The cards are drawn above
        group = group.variant(GroupBoxVariant::Normal);
    }
    SettingPage::new(tr(lang, spec.title)).group(group)
}

const ADD_FROM_WINDOW: &str = "Add from Window...";
const BROWSE: &str = "Browse...";
const REMOVE: &str = "Remove";

/// What the search finds a page by, as the .NET version: its texts and its buttons. Not the
/// settings of a program: those are found in the pages of the settings of all the programs.
fn keywords(lang: UiLanguage, spec: &Spec) -> [&'static str; 6] {
    [spec.title, spec.heading, spec.tip, ADD_FROM_WINDOW, BROWSE, REMOVE].map(|text| tr(lang, text))
}

/// The entries not described yet, looked up on a thread (COM: the names of the apps)
fn describe_missing(state: &mut ListsState, entries: &[String], cx: &mut Context<SettingsView>) {
    let missing: Vec<String> = entries
        .iter()
        .filter(|e| !state.described.contains_key(*e) && !state.pending.contains(*e))
        .cloned()
        .collect();
    if missing.is_empty() {
        return;
    }
    state.pending.extend(missing.iter().cloned());
    cx.spawn(async move |this, cx| {
        let results = cx
            .background_executor()
            .spawn(async move {
                let _com = w10wheel::ComApartment::init();
                missing
                    .into_iter()
                    .map(|entry| {
                        let (text, found) = apps::describe_entry(&entry);
                        let icon = apps::entry_icon(&entry).and_then(|icon| icon.to_image());
                        (entry, Described { text, found, icon })
                    })
                    .collect::<Vec<_>>()
            })
            .await;
        let _ = this.update(cx, |view, cx| {
            for (entry, described) in results {
                view.lists.pending.remove(&entry);
                view.lists.described.insert(entry, described);
            }
            cx.notify();
        });
    })
    .detach();
}

/// Programs chosen: added (those not in yet), then selected in the list, the new ones and those
/// already in, as the .NET version. In the settings window open now: the one the picker was opened
/// from may have been closed meanwhile.
fn add_programs(kind: ListKind, chosen: Vec<String>, cx: &mut App) {
    if chosen.is_empty() {
        return;
    }
    let state = cx.global_mut::<AppState>();
    let mut added_any = false;
    for entry in &chosen {
        added_any |= state.store.list_mut(kind).add(entry);
    }
    if added_any {
        state.apply_change();
    }
    // As they are in the list: one already in can be written there in another case
    let list = cx.global::<AppState>().store.list(kind);
    let chosen: Vec<String> = chosen.iter().filter_map(|entry| list.find(entry)).map(str::to_owned).collect();
    if let Some(view) = current_view(cx) {
        view.update(cx, |view, cx| {
            let selected = &mut view.lists.selected[kind.index()];
            selected.clear();
            selected.extend(chosen);
            cx.notify();
        });
    }
}

fn add_from_window(kind: ListKind, title: &'static str, cx: &mut App) {
    let profile = cx.global::<AppState>().store.selected_profile().to_owned();
    // From now until they are added: not switched to other properties just before the picker
    let shown = dialog::Shown::new();
    cx.spawn(async move |cx| {
        let _shown = shown;
        let chosen = windows_picker::pick(cx, title).await;
        cx.update(|cx| {
            if same_profile(cx, &profile) {
                add_programs(kind, chosen, cx);
            }
        });
    })
    .detach();
}

fn browse(kind: ListKind, title: &'static str, cx: &mut App) {
    let lang = cx.global::<AppState>().lang();
    let profile = cx.global::<AppState>().store.selected_profile().to_owned();
    // The programs only, as the .NET version: "Programs (*.exe)" is the only filter
    let filter_label = format!("{} (*.exe)", tr(lang, "Programs"));
    if BROWSING.replace(true) {
        return;
    }
    BROWSE_GENERATION.set(BROWSE_GENERATION.get() + 1);
    cx.refresh_windows();
    // A thread of its own (not of the pool of GPUI): the dialog runs its message loop there, in a
    // COM apartment of its own, as long as it is open
    let (sender, receiver) = async_channel::bounded(1);
    let title = tr(lang, title);
    std::thread::spawn(move || {
        use std::sync::atomic::Ordering;
        /// The thread is told over even if the dialog panics
        struct Over;
        impl Drop for Over {
            fn drop(&mut self) {
                BROWSE_THREAD.store(0, Ordering::SeqCst);
            }
        }
        BROWSE_THREAD.store(win::current_thread_id(), Ordering::SeqCst);
        let _over = Over;
        let _ = sender.send_blocking(win::pick_programs(title, &filter_label));
    });
    cx.spawn(async move |cx| {
        let picked = receiver.recv().await.ok().flatten();
        // Until they are added: not switched to other properties just before the warning
        let _shown = dialog::Shown::new();
        cx.update(|cx| {
            BROWSING.set(false);
            cx.refresh_windows();
        });
        let Some((valid, rejected)) = picked else {
            return;
        };
        if !rejected.is_empty() {
            let message = Message::new(
                Level::Warning,
                tr(lang, spec(kind).title),
                format_non_exe_warning(lang, &rejected),
            )
            .buttons([tr(lang, "OK")]);
            dialog::ask(cx, message).await;
        }
        cx.update(|cx| {
            if same_profile(cx, &profile) {
                add_programs(kind, valid, cx);
            }
        });
    })
    .detach();
}

fn remove(view: Entity<SettingsView>, kind: ListKind, cx: &mut App) {
    let selected: Vec<String> = view.read(cx).lists.selected[kind.index()].iter().cloned().collect();
    let state = cx.global_mut::<AppState>();
    let mut removed_any = false;
    for entry in &selected {
        removed_any |= state.store.list_mut(kind).remove(entry);
    }
    if removed_any {
        state.apply_change();
    }
    view.update(cx, |view, cx| {
        view.lists.selected[kind.index()].clear();
        cx.notify();
    });
}

#[cfg(test)]
mod tests {
    use super::{ListKind, UiLanguage, keywords, spec};

    #[test]
    fn a_page_is_found_by_its_texts_and_its_buttons_not_by_the_settings_of_a_program() {
        for kind in ListKind::ALL {
            let found = |lang, text: &str| keywords(lang, &spec(kind)).iter().any(|keyword| keyword.contains(text));
            for text in ["ウィンドウから追加", "参照", "削除"] {
                assert!(found(UiLanguage::Ja, text), "{text}");
            }
            for text in ["Add from Window", "Browse", "Remove"] {
                assert!(found(UiLanguage::En, text), "{text}");
            }
        }
        let texts = keywords(UiLanguage::En, &spec(ListKind::Programs));
        for text in ["Program Settings", "Settings by Program"] {
            assert!(texts.contains(&text), "{text}");
        }
        for text in ["Inertial Scroll", "Real Wheel Mode", "Vertical scroll speed", "Global setting", "Custom"] {
            assert!(!texts.iter().any(|keyword| keyword.contains(text)), "{text}");
        }
    }
}
