//! The settings window: the properties above (switch, add, delete, open the folder, reload), the
//! pages (gpui-component's Settings: the list of the pages, a search), and below them Reset to
//! defaults and whether the changes are saved. A change is applied and stored at once. Dark or
//! light as Windows, followed while open.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::SelectAll;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::setting::{SelectIndex, SettingItem, Settings, SettingsState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::autostart::{self, Found, Status};
use w10wheel::cli::OpenDialog;
use w10wheel::config::{
    AccelPreset, CustomTableState, INERTIAL_SCROLL_STRENGTH_RANGE, NOTCH_SOUND_VOLUME_RANGE, NotchSoundKind,
    ProcessPriority, SCROLL_SPEED_RANGE, Trigger, TriggerKey, UiLanguage, VhAdjusterMethod,
};
use w10wheel::locale::{
    LATEST_RELEASE_URL, PROJECT_URL, device_remap_paused_text, format_custom_table_status, readme_url, remap_paused_text, store_status_key, tr,
    update_state_text,
};
use w10wheel::properties::{DEFAULT_PROFILE, validate_new_profile_name};
use w10wheel::locale::profile_name_error_key;
use w10wheel::remap::RemapState;
use w10wheel::update_check::{self, UpdateState};
use w10wheel::{ListKind, SettingUses, ipc, is_process_elevated, notch_sound, set_process_priority};

use super::dialog::{self, Level, Message};
use gpui_kit::component::group_box::GroupBoxVariant;
use super::fields::{
    Cards, Note, check, check_setting, choice, config, explanation, keyed, note, note_element, number, radios, slider,
};
use super::switch::Switch;
use super::{custom_table, lists};
use crate::app::{
    AppState, PROGRAM_VERSION, autostart_status, exe_path, mutate_config, on_settings_changed, restart_admin,
    restarting_admin, show_error, show_properties_read_error, store_config, unsaved_loss,
};

const PAGE_TITLES: [&str; 6] = [
    "General",
    "Trigger",
    "Scroll",
    "Accel Table",
    "Real Wheel Mode",
    "VH Adjuster",
];

const IGNORE_DRAG_TIP: &str = "A Drag trigger pressed with a key checked is not a trigger: the button works as it is\n(e.g. Alt + right drag of another tool)";
const MOUSE_TIP: &str = "The mouse buttons that start scroll mode\nOff: no mouse trigger (the keyboard trigger only)";
const KEYBOARD_TIP: &str = "The key that starts scroll mode\nThe keys sent by other software (autofill, macros, key remapping tools) are not triggers";

/// In the order of the list: LX1 and the others after it last, the ones before them where they were
const ACTIVE_MOUSE_TRIGGERS: [Trigger; 15] = [
    Trigger::Lr,
    Trigger::Left,
    Trigger::Right,
    Trigger::Middle,
    Trigger::X1,
    Trigger::X2,
    Trigger::LeftDrag,
    Trigger::RightDrag,
    Trigger::MiddleDrag,
    Trigger::X1Drag,
    Trigger::X2Drag,
    Trigger::Lx1,
    Trigger::Lx2,
    Trigger::Rx1,
    Trigger::Rx2,
];

const KEYBOARD_KEYS: [(TriggerKey, &str); 23] = [
    (TriggerKey::VkTab, "VK_TAB (Tab)"),
    (TriggerKey::VkPause, "VK_PAUSE (Pause)"),
    (TriggerKey::VkCapital, "VK_CAPITAL (Caps Lock)"),
    (TriggerKey::VkConvert, "VK_CONVERT (Henkan)"),
    (TriggerKey::VkNonconvert, "VK_NONCONVERT (Muhenkan)"),
    (TriggerKey::VkPrior, "VK_PRIOR (Page Up)"),
    (TriggerKey::VkNext, "VK_NEXT (Page Down)"),
    (TriggerKey::VkEnd, "VK_END (End)"),
    (TriggerKey::VkHome, "VK_HOME (Home)"),
    (TriggerKey::VkSnapshot, "VK_SNAPSHOT (Print Screen)"),
    (TriggerKey::VkInsert, "VK_INSERT (Insert)"),
    (TriggerKey::VkDelete, "VK_DELETE (Delete)"),
    (TriggerKey::VkLwin, "VK_LWIN (Left Windows)"),
    (TriggerKey::VkRwin, "VK_RWIN (Right Windows)"),
    (TriggerKey::VkApps, "VK_APPS (Application)"),
    (TriggerKey::VkNumlock, "VK_NUMLOCK (Number Lock)"),
    (TriggerKey::VkScroll, "VK_SCROLL (Scroll Lock)"),
    (TriggerKey::VkLshift, "VK_LSHIFT (Left Shift)"),
    (TriggerKey::VkRshift, "VK_RSHIFT (Right Shift)"),
    (TriggerKey::VkLcontrol, "VK_LCONTROL (Left Ctrl)"),
    (TriggerKey::VkRcontrol, "VK_RCONTROL (Right Ctrl)"),
    (TriggerKey::VkLmenu, "VK_LMENU (Left Alt)"),
    (TriggerKey::VkRmenu, "VK_RMENU (Right Alt)"),
];

pub(crate) const ACCEL_PRESETS: [(AccelPreset, &str); 5] = [
    (AccelPreset::M5, "M5 (1.0 ... 4.8)"),
    (AccelPreset::M6, "M6 (1.2 ... 5.8)"),
    (AccelPreset::M7, "M7 (1.4 ... 6.7)"),
    (AccelPreset::M8, "M8 (1.6 ... 7.7)"),
    (AccelPreset::M9, "M9 (1.8 ... 8.7)"),
];

/// The name of a mouse trigger in the list, as the .NET version shows it: as in the Readme, with
/// how the buttons are pressed for the two-button ones, and in Japanese the X buttons as they are
/// called there
fn mouse_trigger_label(lang: UiLanguage, trigger: Trigger) -> &'static str {
    match trigger {
        Trigger::Lr => tr(lang, "LR (Left <<-->> Right)"),
        Trigger::Left => tr(lang, "Left (Left -->> Right)"),
        Trigger::Right => tr(lang, "Right (Right -->> Left)"),
        Trigger::Lx1 => tr(lang, "LX1 (Left <<-->> X1)"),
        Trigger::Lx2 => tr(lang, "LX2 (Left <<-->> X2)"),
        Trigger::Rx1 => tr(lang, "RX1 (Right <<-->> X1)"),
        Trigger::Rx2 => tr(lang, "RX2 (Right <<-->> X2)"),
        Trigger::X1 => tr(lang, "X1"),
        Trigger::X2 => tr(lang, "X2"),
        _ => {
            let name = trigger.as_property_value();
            name.strip_suffix("Trigger").unwrap_or(name)
        }
    }
}

pub(crate) struct SettingsView {
    /// The auto start as read (None: not read yet)
    autostart: Option<Result<Status, String>>,
    /// Being read as the window opens: the switch disabled meanwhile (AUTOSTART_BUSY while it is
    /// registered or unregistered)
    autostart_reading: bool,
    /// The language of the title of the window
    title_lang: Option<UiLanguage>,
    /// The mouse trigger turned on again by its check box: the last one chosen
    last_mouse_trigger: Trigger,
    pub(crate) lists: lists::ListsState,
    /// The check for updates, of this window only: W10Wheel runs for days, and an old result would be
    /// taken for that of today
    update: UpdateState,
    /// The page shown (and the search), kept here to show a page (About from the tray)
    state: Entity<SettingsState>,
    _appearance: Subscription,
    _search_keys: Subscription,
}

/// The page of About (the last)
pub(crate) const ABOUT_PAGE: usize = 9;

/// Opens the settings window, or brings it to the front
pub(crate) fn open(cx: &mut App) {
    open_page(cx, None);
}

/// Opens the settings window at a page (None: as it is, or the first), or brings it to the front. A
/// search is ended for the page: it may not be among those found.
pub(crate) fn open_page(cx: &mut App, page: Option<usize>) {
    let select = move |state: &mut SettingsState, window: &mut Window, cx: &mut Context<SettingsState>| {
        if let Some(page_ix) = page {
            state.set_query("", window, cx);
            state.set_selected_index(SelectIndex { page_ix, group_ix: None }, cx);
        }
    };
    if let Some(handle) = cx.global::<AppState>().settings
        && handle
            .update(cx, |root, window, cx| {
                window.activate_window();
                if let Ok(root) = root.downcast::<gpui_kit::base::Root>()
                    && let Ok(view) = root.read(cx).view().clone().downcast::<SettingsView>()
                {
                    let state = view.read(cx).state.clone();
                    state.update(cx, |state, cx| select(state, window, cx));
                }
            })
            .is_ok()
    {
        return;
    }
    // Being opened (asked twice at once): one window
    if OPENING.replace(true) {
        return;
    }
    let lang = cx.global::<AppState>().lang();
    // As wide as each sentence of the Japanese explanations is on a line (the longest beside a
    // number: that of the drag threshold)
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(720.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(window_title(lang).into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        crate::gui::sync_theme(Some(window), cx);
        cx.new(|cx| {
            let appearance = window.observe_window_appearance(|window, cx| {
                crate::gui::sync_theme(Some(window), cx);
            });
            let trigger = config(cx).first_trigger;
            let state = cx.new(|cx| SettingsState::new(window, cx));
            state.update(cx, |state, cx| select(state, window, cx));
            let search_keys = search_keys(&state, window, cx);
            SettingsView {
                state,
                autostart: None,
                autostart_reading: true,
                // As before: Right Drag when the mouse trigger is turned on from off
                last_mouse_trigger: if trigger.is_none() { Trigger::RightDrag } else { trigger },
                lists: lists::ListsState::default(),
                update: UpdateState::default(),
                title_lang: None,
                _appearance: appearance,
                _search_keys: search_keys,
            }
        })
    });
    cx.spawn(async move |cx| {
        if let Ok((handle, _)) = task.await {
            cx.update(|cx| {
                cx.global_mut::<AppState>().settings = Some(handle);
                read_autostart(cx);
            });
        }
        OPENING.set(false);
    })
    .detach();
}

/// The keys of the search, wherever the focus is in the settings window (or nowhere), as the .NET
/// version. Ctrl+F: to the search box, the text of the last search selected, to be typed over. Esc:
/// the search ended, the focus in its box (what has it may be hidden then); in a menu, it closes the
/// menu. Before the bindings of the keys: a box of text has its own of Ctrl+F.
fn search_keys(state: &Entity<SettingsState>, window: &Window, cx: &mut App) -> Subscription {
    let id = window.window_handle().window_id();
    let state = state.downgrade();
    cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle().window_id() != id {
            return;
        }
        let Some(state) = state.upgrade() else {
            return;
        };
        let (key, modifiers) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if key == "f" && modifiers == Modifiers::control() {
            state.focus_handle(cx).focus(window, cx);
            window.dispatch_action(Box::new(SelectAll), cx);
            cx.stop_propagation();
        } else if key == "escape"
            && modifiers == Modifiers::none()
            && !state.read(cx).query(cx).is_empty()
            && !event.context_stack.iter().any(|context| context.contains("PopupMenu"))
        {
            state.update(cx, |state, cx| state.set_query("", window, cx));
            state.focus_handle(cx).focus(window, cx);
            cx.stop_propagation();
        }
    })
}

/// The auto start read for the settings window just opened (once it is the one open now), off the
/// UI thread (Task Scheduler): the switch waits for it. If it is being registered or unregistered
/// (from a window closed), it is not read: that shows the state in this window when done.
fn read_autostart(cx: &mut App) {
    let Some(view) = current_view(cx) else {
        return;
    };
    if AUTOSTART_BUSY.get() {
        view.update(cx, |view, cx| {
            view.autostart_reading = false;
            cx.notify();
        });
        return;
    }
    cx.spawn(async move |cx| {
        let status = cx.background_executor().spawn(async { autostart_status() }).await;
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.autostart = Some(status);
                view.autostart_reading = false;
                cx.notify();
            })
        });
    })
    .detach();
}

thread_local! {
    /// The settings window is being opened (its handle is kept once it is open)
    static OPENING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A window was closed (any way, even while a task still holds the view): if it is the settings
/// window, what was opened from it goes with it (else a new settings window and a dialog of the
/// closed one would be open together). A slider still dragged has not stored its setting: stored here.
pub(crate) fn on_window_closed(cx: &mut App, closed: WindowId) {
    if cx.global::<AppState>().settings.is_some_and(|handle| handle.window_id() == closed) {
        lists::close_choosers(cx);
        custom_table::close(cx);
        if cx.global::<AppState>().store.has_unsaved_changes() {
            store_config(cx);
        }
    }
    custom_table::on_window_closed(cx, closed);
}

/// The settings window open now (a question or a picker may outlive the window it was opened from)
pub(crate) fn current_view(cx: &mut App) -> Option<Entity<SettingsView>> {
    let handle = cx.global::<AppState>().settings?;
    handle
        .update(cx, |root, _, cx| {
            let root = root.downcast::<gpui_kit::base::Root>().ok()?;
            root.read(cx).view().clone().downcast::<SettingsView>().ok()
        })
        .ok()
        .flatten()
}

/// The title of the settings window (as the .NET version: the program, then the dialog)
fn window_title(lang: UiLanguage) -> String {
    format!("W10Wheel - {}", tr(lang, "Settings"))
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = cx.global::<AppState>().lang();
        // When the language changes only (each call sets the text of the window)
        if self.title_lang != Some(lang) {
            self.title_lang = Some(lang);
            window.set_window_title(&window_title(lang));
        }
        let trigger = config(cx).first_trigger;
        if !trigger.is_none() {
            self.last_mouse_trigger = trigger;
        }
        let view = cx.entity();
        let query = self.state.read(cx).query(cx);
        let pages = vec![
            self.general_page(lang, cx).build(&query),
            self.trigger_page(lang, cx).build(&query),
            scroll_page(lang, cx).build(&query),
            accel_page(lang, cx).build(&query),
            real_wheel_page(lang, cx).build(&query),
            vh_adjuster_page(lang, cx).build(&query),
            lists::page(lang, ListKind::Programs, &mut self.lists, view.clone(), cx),
            lists::page(lang, ListKind::Exclusions, &mut self.lists, view.clone(), cx),
            lists::page(lang, ListKind::HScroll, &mut self.lists, view, cx),
            about_page(lang, self.update, cx.weak_entity()).build(&query),
        ];
        v_flex()
            .size_full()
            .bg(super::theme::window_background(cx))
            .text_color(cx.theme().foreground)
            .child(profile_bar(lang, cx))
            .child(div().flex_1().min_h_0().child(Settings::new("settings")
                        .state(&self.state)
                        .with_group_variant(GroupBoxVariant::Fill)
                        .pages(pages)))
            .child(bottom_bar(lang, window, cx))
    }
}

/// Only Default is translated: the other names are the user's
pub(crate) fn shown_profile_name(lang: UiLanguage, name: &str) -> String {
    if name == DEFAULT_PROFILE { tr(lang, "Default").to_owned() } else { name.to_owned() }
}

// The properties: the selected ones, and the buttons to change them
fn profile_bar(lang: UiLanguage, cx: &App) -> impl IntoElement {
    let store = &cx.global::<AppState>().store;
    let selected = store.selected_profile().to_owned();
    let names = store.profile_names();
    let has_dir = store.dir().is_some();
    h_flex()
        .gap_2()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(div().text_sm().child(tr(lang, "Properties")))
        .child(
            Button::new("profile")
                .label(shown_profile_name(lang, &selected))
                .dropdown_caret(true)
                .min_w(px(180.))
                .outline()
                .dropdown_menu(move |mut menu, _, _| {
                    for name in &names {
                        let target = name.clone();
                        menu = menu.item(
                            PopupMenuItem::new(shown_profile_name(lang, name))
                                .checked(*name == selected)
                                .on_click(move |_, _, cx| switch_profile(cx, target.clone())),
                        );
                    }
                    menu
                }),
        )
        .child(
            Button::new("profile-add")
                .icon(IconName::Plus)
                .label(tr(lang, "Add"))
                .ghost()
                .disabled(!has_dir)
                .on_click(|_, _, cx| add_profile(cx)),
        )
        .child(
            Button::new("profile-delete")
                .icon(IconName::Delete)
                .label(tr(lang, "Delete"))
                .ghost()
                .disabled(store.selected_profile() == DEFAULT_PROFILE)
                .on_click(|_, _, cx| delete_profile(cx)),
        )
        .child(div().flex_1())
        .child(
            Button::new("profile-open-dir")
                .icon(IconName::ExternalLink)
                .label(tr(lang, "Open Dir"))
                .ghost()
                .disabled(!has_dir)
                .on_click(|_, _, cx| {
                    if let Some(dir) = cx.global::<AppState>().store.dir() {
                        cx.open_with_system(dir);
                    }
                }),
        )
        .child(
            Button::new("profile-reload")
                .icon(IconName::RefreshCw)
                .label(tr(lang, "Reload"))
                .ghost()
                .on_click(|_, _, cx| reload(cx)),
        )
}

// Reset to defaults, whether the changes are saved, and Close
fn bottom_bar(lang: UiLanguage, window: &Window, cx: &App) -> impl IntoElement {
    let _ = window;
    let status = cx.global::<AppState>().store.store_status();
    let text: SharedString = match status {
        Some(status) => tr(lang, store_status_key(status)).into(),
        None => tr(lang, "Changes are applied and saved at once").into(),
    };
    let kind = if status.is_some() { Note::Warning } else { Note::Plain };
    h_flex()
        .gap_3()
        .px_4()
        .py_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            Button::new("reset-defaults")
                .label(tr(lang, "Reset to defaults"))
                .outline()
                .on_click(|_, _, cx| reset_defaults(cx)),
        )
        .child(div().flex_1().child(note_element(kind, text, cx)))
        .child(
            Button::new("close")
                .label(tr(lang, "Close"))
                .on_click(|_, window, _| window.remove_window()),
        )
}

impl SettingsView {
    /// Nothing if a check is in progress. GitHub is asked off the UI thread; the answer that comes after
    /// the window is closed is dropped with the view (another window has its own).
    fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.update == UpdateState::Checking {
            return;
        }
        self.update = UpdateState::Checking;
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let latest = executor
                .spawn(async { update_check::fetch_latest() })
                .with_timeout(update_check::TIMEOUT, &executor)
                .await;
            let _ = this.update(cx, |view, cx| {
                view.update = UpdateState::of(update_check::Version::current(), latest.ok().flatten());
                cx.notify();
            });
        })
        .detach();
    }

    fn general_page(&self, lang: UiLanguage, cx: &App) -> Cards {
        let cfg = config(cx);
        let language = choice(
            "uiLanguage",
            lang,
            "Language",
            "The language of the menu and the dialogs",
            vec![
                // Each in its own language: found by those who cannot read the one shown
                ("en".into(), "English".into()),
                ("ja".into(), "日本語".into()),
            ],
            |cx| config(cx).ui_language.as_property_value().into(),
            |value, cx| {
                let lang = UiLanguage::parse(&value).unwrap_or(UiLanguage::En);
                mutate_config(cx, |c| c.ui_language = lang);
            },
            true,
        );
        let priority = choice(
            "processPriority",
            lang,
            "Priority",
            "The priority of the process of W10Wheel",
            [
                (ProcessPriority::High, "High"),
                (ProcessPriority::AboveNormal, "Above Normal"),
                (ProcessPriority::Normal, "Normal"),
            ]
            .into_iter()
            .map(|(p, label)| (p.as_property_value().into(), tr(lang, label).into()))
            .collect(),
            |cx| config(cx).process_priority.as_property_value().into(),
            |value, cx| {
                let priority = ProcessPriority::parse(&value).unwrap_or(ProcessPriority::AboveNormal);
                mutate_config(cx, |c| c.process_priority = priority);
                let _ = set_process_priority(priority);
            },
            true,
        );

        let restarting = restarting_admin();
        let mut cards = Cards::new(tr(lang, PAGE_TITLES[0])).card(language).card(priority).gap();
        if !is_process_elevated() {
            cards = cards.card(SettingItem::render(move |_, _, cx| {
                v_flex()
                    .gap_2()
                    // The name of the card: as large as the other names
                    .child(
                        note_element(Note::Warning, tr(lang, "W10Wheel is not running as administrator").into(), cx)
                            .text_sm(),
                    )
                    .child(
                        h_flex().child(
                            Button::new("restart-admin")
                                .label(tr(lang, "Restart as administrator"))
                                .tooltip(tr(lang, "Windows asks for permission (User Account Control)"))
                                .disabled(restarting)
                                .on_click(|_, _, cx| restart_admin(cx, OpenDialog::Settings)),
                        ),
                    )
            })
            .keywords([
                tr(lang, "W10Wheel is not running as administrator"),
                tr(lang, "Restart as administrator"),
            ]));
        }
        cards = cards
            .card(check_setting(
                "adminCheck",
                lang,
                "Ask to restart as administrator at startup",
                "Asked when W10Wheel is not running as administrator",
                cx,
                |c| c.admin_check,
                |c, v| c.admin_check = v,
                true,
            ))
            .card(check_setting(
                "reinstallHooks",
                lang,
                "Install the hooks again after a resume or an unlock",
                "Helps prevent the triggers from stopping working after them",
                cx,
                |c| c.reinstall_hooks,
                |c, v| c.reinstall_hooks = v,
                true,
            ));

        // The auto start, a switch: on while registered for this program (a task of Task Scheduler).
        // Turned on, it is registered (a task disabled, changed or of another W10Wheel.exe is
        // repaired or replaced: off till then); turned off, unregistered. As administrator only
        // (the task runs with the highest privileges), after a question.
        let admin = is_process_elevated() && !restarting;
        let can_change = admin && !self.autostart_reading && !AUTOSTART_BUSY.get();
        let registered = matches!(self.autostart, Some(Ok(Status::Registered)));
        let (note_kind, note_text) = autostart_note(&self.autostart);
        let title = tr(lang, "Auto start");
        let tip = tr(
            lang,
            "W10Wheel starts as administrator when you sign in, without the confirmation of User Account Control\nRegistered as a task of Task Scheduler",
        );
        let autostart = SettingItem::render(move |_, _, cx| {
            h_flex()
                .gap_4()
                .items_center()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            v_flex()
                                .when(!admin, |this| this.opacity(0.5))
                                .child(div().text_sm().child(title))
                                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(tip)),
                        )
                        .when(!note_text.trim().is_empty(), |this| {
                            this.child(note_element(note_kind, tr(lang, note_text).into(), cx))
                        }),
                )
                .child(
                    Switch::new("autostart", title)
                        .checked(registered)
                        .disabled(!can_change)
                        .on_click(move |on, _, cx| {
                            if *on {
                                register_autostart(cx);
                            } else {
                                unregister_autostart(cx);
                            }
                        }),
                )
        })
        .keywords([title, tip]);

        let _ = cfg;
        cards.gap().card(autostart)
    }

    fn trigger_page(&self, lang: UiLanguage, cx: &App) -> Cards {
        let cfg = config(cx);
        let trigger = cfg.first_trigger;
        let mouse_on = !trigger.is_none();
        let last = self.last_mouse_trigger;
        let mouse = Cards::default()
            .card(check("firstTrigger", lang, "Mouse", MOUSE_TIP, mouse_on, true, move |on, cx| {
                let next = if on { last } else { Trigger::None };
                mutate_config(cx, |c| c.first_trigger = next);
            }))
            .item_if(mouse_on, choice(
                "firstTrigger",
                lang,
                "Mouse trigger",
                "",
                ACTIVE_MOUSE_TRIGGERS
                    .iter()
                    .map(|t| (t.as_property_value().into(), mouse_trigger_label(lang, *t).into()))
                    .collect(),
                move |cx| {
                    let t = config(cx).first_trigger;
                    if t.is_none() { last } else { t }.as_property_value().into()
                },
                |value, cx| {
                    if let Some(trigger) = Trigger::parse(&value) {
                        mutate_config(cx, |c| c.first_trigger = trigger);
                    }
                },
                mouse_on,
            ))
            .card_if(trigger.is_single(), check_setting(
                "sendMiddleClick",
                lang,
                "Send MiddleClick",
                "The trigger pressed with Shift, Ctrl or Alt sends a middle click (Middle, X1, X2 only)",
                cx,
                |c| c.send_middle_click,
                |c, v| c.send_middle_click = v,
                trigger.is_single(),
            ))
            .card_if(trigger.is_drag(), check_setting(
                "draggedLock",
                lang,
                "Dragged Lock",
                "After a drag with a Drag trigger, scroll mode stays locked",
                cx,
                |c| c.dragged_lock,
                |c, v| c.dragged_lock = v,
                trigger.is_drag(),
            ))
            .card_if(trigger.is_drag(), ignore_drag_item(lang, cx));

        let kb_active = cfg.keyboard_hook && cfg.target_vk_code != TriggerKey::None;
        let keyboard = Cards::default()
            .card(check("keyboardHook", lang, "Keyboard", KEYBOARD_TIP, kb_active, true, |on, cx| {
                mutate_config(cx, |c| {
                    c.keyboard_hook = on;
                    if on && c.target_vk_code == TriggerKey::None {
                        c.target_vk_code = TriggerKey::VkNonconvert;
                    }
                })
            }))
            .item_if(kb_active, choice(
                "targetVKCode",
                lang,
                "Trigger key",
                "",
                KEYBOARD_KEYS
                    .iter()
                    .map(|(k, label)| (k.as_property_value().into(), tr(lang, label).into()))
                    .collect(),
                |cx| config(cx).target_vk_code.as_property_value().into(),
                |value, cx| {
                    if let Some(key) = TriggerKey::parse(&value) {
                        mutate_config(cx, |c| c.target_vk_code = key);
                    }
                },
                kb_active,
            ));

        let double = trigger.is_double();
        let locks = trigger.is_single() || double || kb_active;
        let times = Cards::default()
            .card_if(double, number(
                "pollTimeout",
                lang,
                "Simultaneous press time",
                "How long the two-button triggers wait for the other button",
                (50, 500, Some("ms")),
                |c| c.poll_timeout,
                |c, v| c.poll_timeout = v,
                double,
            ))
            .card_if(locks, number(
                "scrollLocktime",
                lang,
                "Scroll mode lock time",
                "A trigger released within this time locks scroll mode",
                (150, 500, Some("ms")),
                |c| c.scroll_locktime,
                |c, v| c.scroll_locktime = v,
                locks,
            ))
            .card_if(trigger.is_drag(), number(
                "dragThreshold",
                lang,
                "Drag threshold",
                "A move of a Drag trigger up to this is not a drag: it does not scroll, and its release sends a click",
                (0, 500, None),
                |c| c.drag_threshold,
                |c, v| c.drag_threshold = v,
                trigger.is_drag(),
            ));

        // Neither trigger: nothing starts scroll mode; or the mouse trigger pauses the remapping,
        // else that of a device (as .NET: only as administrator, where it works)
        let maps = cx.global::<AppState>().remap_maps();
        let remap_paused = match maps.common_state() {
            _ if !is_process_elevated() => None,
            RemapState::Paused(button) => Some(remap_paused_text(lang, button)),
            _ => maps.device_paused().map(|button| device_remap_paused_text(lang, button)),
        };
        let status = if !mouse_on && !kb_active {
            Some(tr(lang, "Scrolling is disabled").to_owned())
        } else {
            remap_paused
        };

        Cards::new(tr(lang, PAGE_TITLES[1]))
            .note_if(status.is_some(), note(Note::Warning, status.unwrap_or_default()))
            .group(mouse)
            .group(keyboard)
            .gap()
            .group(times)
    }
}

/// Not with: the modifier keys of the drag triggers, in a row
fn ignore_drag_item(lang: UiLanguage, cx: &App) -> SettingItem {
    use gpui_kit::component::checkbox::Checkbox;
    let cfg = config(cx);
    let enabled = cfg.first_trigger.is_drag();
    let values = [
        cfg.ignore_drag_with_shift,
        cfg.ignore_drag_with_ctrl,
        cfg.ignore_drag_with_alt,
        cfg.ignore_drag_with_win,
    ];
    let title = tr(lang, "Not with");
    let tip = tr(lang, IGNORE_DRAG_TIP);
    let item = SettingItem::render(move |_, _, cx| {
        let boxes = ["Shift", "Ctrl", "Alt", "Win"].into_iter().enumerate().map(|(i, key)| {
            Checkbox::new(("ignore-drag", i))
                .label(key)
                .checked(values[i])
                .disabled(!enabled)
                .on_click(move |checked, _, cx| {
                    let v = *checked;
                    mutate_config(cx, |c| match i {
                        0 => c.ignore_drag_with_shift = v,
                        1 => c.ignore_drag_with_ctrl = v,
                        2 => c.ignore_drag_with_alt = v,
                        _ => c.ignore_drag_with_win = v,
                    });
                })
        });
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_4()
                    .child(div().text_sm().when(!enabled, |this| this.opacity(0.5)).child(title))
                    .children(boxes),
            )
            .child(explanation(tip, enabled, cx))
    })
    .keywords([title, tip]);
    keyed("ignoreDragWithShift, ignoreDragWithCtrl, ignoreDragWithAlt, ignoreDragWithWin", item)
}

/// Which settings are used by some scroll, also only by that of a program with its own (Program
/// Settings)
fn setting_uses(cx: &App) -> SettingUses {
    let store = &cx.global::<AppState>().store;
    SettingUses::of(store.config(), store.list(ListKind::Programs))
}

fn scroll_page(lang: UiLanguage, cx: &App) -> Cards {
    let uses = setting_uses(cx);
    Cards::new(tr(lang, PAGE_TITLES[2]))
        .group(
            Cards::default()
                .card(check_setting(
                    "cursorChange",
                    lang,
                    "Cursor Change",
                    "Changes the cursor in scroll mode",
                    cx,
                    |c| c.cursor_change,
                    |c, v| c.cursor_change = v,
                    true,
                ))
                .card(check_setting(
                    "horizontalScroll",
                    lang,
                    "Horizontal Scroll",
                    "Scrolls horizontally too (disable it if you do not use it)",
                    cx,
                    |c| c.horizontal_scroll,
                    |c, v| c.horizontal_scroll = v,
                    true,
                ))
                .card(check_setting(
                    "reverseScroll",
                    lang,
                    "Reverse Vertical Scroll",
                    "Reverses the direction of the vertical scroll",
                    cx,
                    |c| c.reverse_scroll,
                    |c, v| c.reverse_scroll = v,
                    true,
                ))
                .card_if(uses.horizontal_scroll, check_setting(
                    "reverseHorizontalScroll",
                    lang,
                    "Reverse Horizontal Scroll",
                    "Reverses the direction of the horizontal scroll",
                    cx,
                    |c| c.reverse_horizontal_scroll,
                    |c, v| c.reverse_horizontal_scroll = v,
                    uses.horizontal_scroll,
                ))
                .card(check_setting(
                    "swapScroll",
                    lang,
                    "Swap Scroll (V.H)",
                    "Swaps the vertical and the horizontal scroll",
                    cx,
                    |c| c.swap_scroll,
                    |c, v| c.swap_scroll = v,
                    true,
                )),
        )
        .gap()
        // Not used in Real Wheel Mode: told by the note under them
        .group(
            Cards::default()
                .card(slider(
                    "verticalScrollSpeed",
                    lang,
                    "Vertical scroll speed",
                    "Changes the speed of the vertical scroll",
                    (SCROLL_SPEED_RANGE, 10, "%"),
                    |c| c.vertical_scroll_speed,
                    |c, v| c.vertical_scroll_speed = v,
                    |_| {},
                    uses.common_vertical_speed,
                ))
                .card_if(uses.common_horizontal_speed_shown, slider(
                    "horizontalScrollSpeed",
                    lang,
                    "Horizontal scroll speed",
                    "Changes the speed of the horizontal scroll",
                    (SCROLL_SPEED_RANGE, 10, "%"),
                    |c| c.horizontal_scroll_speed,
                    |c, v| c.horizontal_scroll_speed = v,
                    |_| {},
                    uses.common_horizontal_speed,
                ))
                .card(check_setting(
                    "inertialScroll",
                    lang,
                    "Inertial Scroll",
                    "Keeps scrolling after a flick of the ball",
                    cx,
                    |c| c.inertial_scroll,
                    |c, v| c.inertial_scroll = v,
                    uses.common_inertial_scroll,
                ))
                .item_if(uses.inertial_scroll, slider(
                    "inertialScrollStrength",
                    lang,
                    "Strength",
                    "",
                    (INERTIAL_SCROLL_STRENGTH_RANGE, 1, ""),
                    |c| c.inertial_scroll_strength,
                    |c, v| c.inertial_scroll_strength = v,
                    |_| {},
                    uses.inertial_scroll_strength,
                ))
                // Of the speeds and the inertial scroll: the search shows it with them only
                .note_of(3, note(
                    Note::Info,
                    tr(lang, "The scroll speed and Inertial Scroll are not used while Real Wheel Mode is enabled"),
                )),
        )
        .gap()
        .group(
            Cards::default()
                .card(number(
                    "verticalThreshold",
                    lang,
                    "Vertical scroll threshold",
                    "A vertical move up to this does not scroll",
                    (0, 500, None),
                    |c| c.vertical_threshold,
                    |c, v| c.vertical_threshold = v,
                    uses.vertical_threshold,
                ))
                .card_if(uses.horizontal_scroll, number(
                    "horizontalThreshold",
                    lang,
                    "Horizontal scroll threshold",
                    "A horizontal move up to this does not scroll\nToo small, the vertical scroll becomes hard to use",
                    (0, 500, None),
                    |c| c.horizontal_threshold,
                    |c, v| c.horizontal_threshold = v,
                    uses.horizontal_threshold,
                ))
                // Of the thresholds: as the note above
                .note_of(2, note(
                    Note::Info,
                    tr(lang, "The thresholds are not used while VH Adjuster is enabled"),
                )),
        )
}

fn accel_page(lang: UiLanguage, cx: &App) -> Cards {
    let store = &cx.global::<AppState>().store;
    let cfg = store.config();
    let accel_used = setting_uses(cx).smooth;
    let custom_loaded = matches!(store.custom_table(), CustomTableState::Loaded { .. });
    let custom_used = cfg.custom_accel_table && custom_loaded;
    let (custom_warn, custom_text) = format_custom_table_status(lang, store.custom_table());
    let table_used = accel_used && cfg.accel_table;
    // The custom table is one of the choices of the table (the last): chosen, it is used instead
    // of the multipliers, which are kept (customAccelTable and accelMultiplier stay two settings,
    // as in the files). Only a valid one can be chosen: if it is not (e.g. edited in the file),
    // the multipliers used are shown chosen.
    let custom_index = ACCEL_PRESETS.len();
    let selected = if custom_used {
        Some(custom_index)
    } else {
        ACCEL_PRESETS.iter().position(|(p, _)| *p == cfg.accel_multiplier)
    };
    let labels = ACCEL_PRESETS
        .iter()
        .map(|(_, label)| (SharedString::from(*label), true))
        .chain([(tr(lang, "Custom Table").into(), custom_loaded)])
        .collect();
    let editing = custom_table::editing();
    Cards::new(tr(lang, PAGE_TITLES[3])).group(
        Cards::default()
            .card(check_setting(
                "accelTable",
                lang,
                "Enabled",
                "Accelerates the scroll by the speed of the move, with the multipliers of the table",
                cx,
                |c| c.accel_table,
                |c, v| c.accel_table = v,
                accel_used,
            ))
            .card_if(table_used, radios(
                "accelMultiplier, customAccelTable",
                lang,
                labels,
                "The multipliers of the table",
                selected,
                table_used,
                move |index, cx| {
                    mutate_config(cx, |c| match ACCEL_PRESETS.get(index) {
                        Some((preset, _)) => {
                            c.accel_multiplier = *preset;
                            c.custom_accel_table = false;
                        }
                        None => c.custom_accel_table = true,
                    });
                },
            ))
            // The custom table as read or made: why it cannot be chosen, or its range; and Edit...
            .item_if(table_used, keyed("customAccelThreshold, customAccelMultiplier", SettingItem::render(move |_, _, cx| {
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(note_element(
                                if custom_warn { Note::Warning } else { Note::Plain },
                                custom_text.clone().into(),
                                cx,
                            ))
                            .child(explanation(
                                tr(lang, "Makes the custom table: the multiplier of each threshold of the move"),
                                table_used,
                                cx,
                            )),
                    )
                    .child(
                        Button::new("custom-edit")
                            .label(tr(lang, "Edit..."))
                            .disabled(!table_used || editing)
                            .on_click(|_, _, cx| custom_table::open(cx)),
                    )
            })
            // Found by the search as the custom table, and by what Edit... makes
            .keywords([
                tr(lang, "Custom Table"),
                tr(lang, "Edit..."),
                tr(lang, "Makes the custom table: the multiplier of each threshold of the move"),
                tr(lang, "Threshold"),
                tr(lang, "Multiplier"),
            ])))
            .note(note(Note::Info, tr(lang, "Not used while Real Wheel Mode is enabled"))),
    )
}

fn real_wheel_page(lang: UiLanguage, cx: &App) -> Cards {
    let cfg = config(cx);
    let uses = setting_uses(cx);
    let rw = uses.real_wheel_mode;
    let sound = rw && cfg.notch_sound;
    let preview = |cx: &mut App| {
        let cfg = config(cx);
        notch_sound::preview(cfg.notch_sound_type, cfg.notch_sound_volume);
    };
    Cards::new(tr(lang, PAGE_TITLES[4]))
        .group(
            Cards::default()
                .card(check_setting(
                    "realWheelMode",
                    lang,
                    "Enabled",
                    "Scrolls as a real wheel does, a notch at a time\nThe accel table, the scroll speed and Inertial Scroll are not used",
                    cx,
                    |c| c.real_wheel_mode,
                    |c, v| c.real_wheel_mode = v,
                    true,
                ))
                .gap()
                .card_if(rw, number(
                    "wheelDelta",
                    lang,
                    "Wheel delta",
                    "The wheel value of a notch (a usual mouse sends 120)",
                    (10, 500, None),
                    |c| c.wheel_delta,
                    |c, v| c.wheel_delta = v,
                    rw,
                ))
                .card_if(rw, number(
                    "vWheelMove",
                    lang,
                    "Vertical move per notch",
                    "The vertical move made into a notch",
                    (10, 500, None),
                    |c| c.v_wheel_move,
                    |c, v| c.v_wheel_move = v,
                    rw,
                ))
                .card_if(rw, number(
                    "hWheelMove",
                    lang,
                    "Horizontal move per notch",
                    "The horizontal move made into a notch\nUsed when Horizontal Scroll is enabled",
                    (10, 500, None),
                    |c| c.h_wheel_move,
                    |c, v| c.h_wheel_move = v,
                    uses.horizontal_real_wheel,
                ))
                .gap()
                .card_if(rw, check_setting(
                    "quickFirst",
                    lang,
                    "Quick first response",
                    "Sends the first notch whatever the move (else after half of the move)",
                    cx,
                    |c| c.quick_first,
                    |c, v| c.quick_first = v,
                    rw,
                ))
                .card_if(rw, check_setting(
                    "quickTurn",
                    lang,
                    "Quick turn response",
                    "Sends a notch at once when the move turns back, whatever the move",
                    cx,
                    |c| c.quick_turn,
                    |c, v| c.quick_turn = v,
                    rw,
                )),
        )
        .gap()
        // The vertical wheel only. Checking it, choosing a sound or changing the volume plays a
        // click.
        .group(
            Cards::default()
                .card_if(rw, check(
                    "notchSound",
                    lang,
                    "Notch Sound",
                    "Plays a click for each notch of the vertical wheel",
                    cfg.notch_sound,
                    rw,
                    move |on, cx| {
                        mutate_config(cx, |c| c.notch_sound = on);
                        if on {
                            preview(cx);
                        }
                    },
                ))
                .item_if(sound, choice(
                    "notchSoundType",
                    lang,
                    "Sound",
                    "",
                    NotchSoundKind::ALL
                        .iter()
                        .map(|k| (k.as_property_value().into(), tr(lang, k.as_property_value()).into()))
                        .collect(),
                    |cx| config(cx).notch_sound_type.as_property_value().into(),
                    move |value, cx| {
                        if let Some(kind) = NotchSoundKind::parse(&value) {
                            mutate_config(cx, |c| c.notch_sound_type = kind);
                            preview(cx);
                        }
                    },
                    sound,
                ))
                .item_if(sound, slider(
                    "notchSoundVolume",
                    lang,
                    "Notch sound volume",
                    "The volume of the notch sound (the volume mixer of Windows also sets it)",
                    (NOTCH_SOUND_VOLUME_RANGE, 1, ""),
                    |c| c.notch_sound_volume,
                    |c, v| c.notch_sound_volume = v,
                    |c| notch_sound::preview(c.notch_sound_type, c.notch_sound_volume),
                    sound,
                )),
        )
}

fn vh_adjuster_page(lang: UiLanguage, cx: &App) -> Cards {
    let cfg = config(cx);
    let uses = setting_uses(cx);
    let vha_active = uses.vh_adjuster;
    let switching = vha_active && cfg.vh_adjuster_method == VhAdjusterMethod::Switching;
    let method = match cfg.vh_adjuster_method {
        VhAdjusterMethod::Fixed => 0,
        VhAdjusterMethod::Switching => 1,
    };
    Cards::new(tr(lang, PAGE_TITLES[5])).group(
        Cards::default()
            .card(check_setting(
                "vhAdjusterMode",
                lang,
                "Enabled",
                "Scrolls in one direction at a time, vertical or horizontal",
                cx,
                |c| c.vh_adjuster_mode,
                |c, v| c.vh_adjuster_mode = v,
                uses.horizontal_scroll,
            ))
            .card_if(vha_active, radios(
                "vhAdjusterMethod",
                lang,
                vec![(tr(lang, "Fixed").into(), true), (tr(lang, "Switching").into(), true)],
                "Fixed: the direction of the larger first move\nSwitching: also switched by a move above the switching threshold",
                Some(method),
                vha_active,
                |index, cx| {
                    let method = if index == 0 {
                        VhAdjusterMethod::Fixed
                    } else {
                        VhAdjusterMethod::Switching
                    };
                    mutate_config(cx, |c| c.vh_adjuster_method = method);
                },
            ))
            .gap()
            .card_if(vha_active, check_setting(
                "firstPreferVertical",
                lang,
                "Prefer vertical first",
                "The first direction prefers vertical",
                cx,
                |c| c.first_prefer_vertical,
                |c, v| c.first_prefer_vertical = v,
                vha_active,
            ))
            .card_if(vha_active, number(
                "firstMinThreshold",
                lang,
                "First direction threshold",
                "The first direction is decided by a move above this (smaller moves are ignored)",
                (1, 10, None),
                |c| c.first_min_threshold,
                |c, v| c.first_min_threshold = v,
                vha_active,
            ))
            .card_if(switching, number(
                "switchingThreshold",
                lang,
                "Switching threshold",
                "A move above this switches the direction (Switching)",
                (10, 500, None),
                |c| c.switching_threshold,
                |c, v| c.switching_threshold = v,
                switching,
            ))
            .note(note(Note::Info, tr(lang, "Used when Horizontal Scroll is enabled"))),
    )
}

/// About: the version, as administrator or not, the architecture (a page here, not a dialog), and
/// the pages of W10Wheel opened in the browser, the check for updates, then the libraries
fn about_page(lang: UiLanguage, update: UpdateState, view: WeakEntity<SettingsView>) -> Cards {
    let admin = tr(lang, if is_process_elevated() { "Yes" } else { "No" });
    let rows: [(&'static str, String); 4] = [
        ("Version", PROGRAM_VERSION.to_owned()),
        ("Running as administrator", admin.to_owned()),
        ("Architecture", "x64".to_owned()),
        ("License", "MIT".to_owned()),
    ];
    let rows_keys: Vec<&'static str> = rows.iter().map(|(key, _)| *key).collect();
    let item = SettingItem::render(move |_, _, cx| {
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().text_lg().child("W10Wheel"))
                    .child(link_button("about-github", "GitHub", PROJECT_URL))
                    .child(link_button("about-readme", "README", readme_url(lang))),
            )
            .children(rows.iter().map(|(key, value)| {
                h_flex()
                    .gap_4()
                    .text_sm()
                    .child(div().w(px(160.)).text_color(cx.theme().muted_foreground).child(tr(lang, key)))
                    .child(value.clone())
            }))
    });
    // The main libraries and their licenses (the texts are in Library.txt)
    let libraries = SettingItem::render(move |_, _, cx| {
        v_flex()
            .gap_3()
            .children(LIBRARIES.iter().map(|(name, license)| {
                v_flex()
                    .child(div().text_sm().child(*name))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(*license))
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "The license texts are in Library.txt")),
            )
    });
    let item = item.keywords(
        [tr(lang, "About"), "W10Wheel", "GitHub", "README"]
            .into_iter()
            .chain(rows_keys.iter().map(|key| tr(lang, key))),
    );
    let libraries = libraries.keywords(
        [tr(lang, "Libraries"), tr(lang, "License")]
            .into_iter()
            .chain(LIBRARIES.iter().map(|(name, _)| *name)),
    );
    Cards::new(tr(lang, "About"))
        .card(item)
        .card(update_item(lang, update, view))
        .titled(tr(lang, "Libraries"), libraries)
}

/// The check for updates: its button, the page of the latest release beside it (always shown: the
/// address opened is this one, not one from the answer), and the result in place of the explanation,
/// larger, to be seen when it comes
fn update_item(lang: UiLanguage, state: UpdateState, view: WeakEntity<SettingsView>) -> SettingItem {
    let (check, tip) = (tr(lang, "Check for updates"), tr(lang, "Asks GitHub for the latest version"));
    let release = tr(lang, "Release page");
    SettingItem::render(move |_, _, cx| {
        let view = view.clone();
        let icon = match state {
            UpdateState::NotChecked | UpdateState::Checking => None,
            UpdateState::NoNewer | UpdateState::Newer(_) => {
                Some(Icon::new(IconName::Info).text_color(cx.theme().muted_foreground))
            }
            UpdateState::Failed => Some(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning)),
        };
        let text = match update_state_text(lang, state) {
            None => explanation(tip, true, cx),
            Some(result) => h_flex()
                .gap_2()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .children(icon)
                .child(div().flex_1().min_w_0().child(result)),
        };
        h_flex()
            .gap_2()
            .items_center()
            .child(text.flex_1().min_w_0())
            .child(
                // Not disabled while checking: the focus would be lost
                Button::new("update-check").label(check).outline().on_click(move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| view.check_for_updates(cx));
                }),
            )
            .child(link_button("update-release", release, LATEST_RELEASE_URL))
    })
    .keywords([check, tip, release])
}

/// A button that opens a page in the browser
fn link_button(id: &'static str, text: &'static str, url: &'static str) -> Button {
    Button::new(id)
        .icon(IconName::ExternalLink)
        .label(text)
        .outline()
        .on_click(move |_, _, cx| cx.open_url(url))
}

const LIBRARIES: [(&str, &str); 8] = [
    ("GPUI", "Apache-2.0"),
    ("GPUI Kit (gpui-kit, gpui-component)", "Apache-2.0"),
    ("gpui-tray", "Apache-2.0"),
    ("Lucide icons", "ISC"),
    ("windows-rs", "MIT / Apache-2.0"),
    ("time, indexmap, image, async-channel", "MIT / Apache-2.0"),
    ("strum", "MIT"),
    ("Rust", "MIT / Apache-2.0"),
];

fn autostart_note(status: &Option<Result<Status, String>>) -> (Note, &'static str) {
    if !is_process_elevated() {
        return (Note::Info, "Available when W10Wheel is running as administrator");
    }
    match status {
        Some(Ok(Status::OtherW10Wheel(_))) => (Note::Warning, "Registered for another W10Wheel.exe (turned on, it is replaced)"),
        Some(Ok(Status::Disabled)) => (Note::Warning, "Disabled in Task Scheduler (turned on, it is enabled)"),
        Some(Ok(Status::Changed)) => (Note::Warning, "Changed in Task Scheduler (turned on, it is repaired)"),
        Some(Err(_)) => (Note::Warning, "The task could not be read"),
        _ => (Note::Plain, " "),
    }
}

// The properties

/// The settings of the selected properties are stored first. If some could not be, switching loses
/// them, which is asked. Else switched at once: of the commands taken together, the last one stays.
pub(crate) fn switch_profile(cx: &mut App, target: String) {
    let state = cx.global_mut::<AppState>();
    if target == state.store.selected_profile() {
        return;
    }
    let _ = state.store.store();
    let lang = state.lang();
    let from = state.store.selected_profile().to_owned();
    let Some(message) = unsaved_loss(state, "Switching loses the changes that could not be saved.") else {
        load_profile(cx, &target);
        return;
    };
    // Why they could not be stored (maybe known only now) is shown in the settings window
    cx.refresh_windows();
    // From now until the switch is over: a command taken with this one is not to ask too
    let shown = dialog::Shown::new();
    cx.spawn(async move |cx| {
        let answer = dialog::ask(cx, message.buttons([tr(lang, "Switch"), tr(lang, "Cancel")])).await;
        cx.update(|cx| {
            // Not if the exit was asked during the question
            if answer.button == Some(0) && !ipc::is_exit_requested() && same_profile(cx, &from) {
                load_profile(cx, &target);
            }
        });
        drop(shown);
    })
    .detach();
}

/// The properties switched to, or why they cannot be read (nothing changes then)
fn load_profile(cx: &mut App, name: &str) {
    let state = cx.global_mut::<AppState>();
    let result = state.store.switch_profile(name);
    if result.is_ok() {
        state.apply_load();
    }
    on_settings_changed(cx);
    if let Err(error) = result {
        show_properties_read_error(cx, name, &error.to_string());
    }
}

fn add_profile(cx: &mut App) {
    let state = cx.global::<AppState>();
    let lang = state.lang();
    let Some(dir) = state.store.dir().map(std::path::Path::to_path_buf) else {
        return;
    };
    // A copy of these: not of others switched to meanwhile
    let from = state.store.selected_profile().to_owned();
    // From now until it is done: not switched to others by a command just before the question
    let shown = dialog::Shown::new();
    cx.spawn(async move |cx| {
        let _shown = shown;
        let mut name = String::new();
        let mut error: Option<&'static str> = None;
        // Asked again with why the name cannot be used
        loop {
            let detail = error.map_or(String::new(), |key| tr(lang, key).to_owned());
            let message = Message::new(Level::Question, tr(lang, "Properties Name"), detail)
                .buttons([tr(lang, "OK"), tr(lang, "Cancel")])
                .input(name.clone());
            let answer = dialog::ask(cx, message).await;
            if answer.button != Some(0) {
                return;
            }
            name = answer.text;
            match validate_new_profile_name(&dir, &name) {
                Ok(()) => break,
                Err(e) => error = Some(profile_name_error_key(e)),
            }
        }
        if !cx.update(|cx| same_profile(cx, &from)) {
            return;
        }
        cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            let result = state.store.add_profile(&name);
            if result.is_ok() {
                state.load_engine_config();
            }
            on_settings_changed(cx);
            if let Err(error) = result {
                show_error(cx, tr(lang, "Add Properties"), &error.to_string());
            }
        });
    })
    .detach();
}

fn delete_profile(cx: &mut App) {
    let state = cx.global::<AppState>();
    let lang = state.lang();
    let selected = state.store.selected_profile().to_owned();
    if selected == DEFAULT_PROFILE {
        return;
    }
    // As the .NET version: the question, then which properties
    let message = Message::new(
        Level::Warning,
        tr(lang, "Delete these properties?"),
        format!("{}: {selected}", tr(lang, "Properties")),
    )
    .buttons([tr(lang, "Delete"), tr(lang, "Cancel")]);
    // From now until it is done: not switched to others by a command just before the question
    let shown = dialog::Shown::new();
    cx.spawn(async move |cx| {
        let _shown = shown;
        if dialog::ask(cx, message).await.button != Some(0) || !cx.update(|cx| same_profile(cx, &selected)) {
            return;
        }
        cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            let result = state.store.delete_profile(&selected);
            if result.is_ok() {
                state.apply_load();
            }
            on_settings_changed(cx);
            if let Err(error) = result {
                show_error(cx, tr(lang, "Delete Properties"), &error.to_string());
            }
        });
    })
    .detach();
}

fn reload(cx: &mut App) {
    let state = cx.global_mut::<AppState>();
    let name = state.store.selected_profile().to_owned();
    let result = state.store.reload();
    if result.is_ok() {
        state.apply_load();
    }
    on_settings_changed(cx);
    if let Err(error) = result {
        show_properties_read_error(cx, &name, &error.to_string());
    }
}

/// The properties are still those of before a question or a picker (the windows are not modal:
/// they can be switched meanwhile). Else what was asked for them is not done to others.
pub(crate) fn same_profile(cx: &App, profile: &str) -> bool {
    cx.global::<AppState>().store.selected_profile() == profile
}

fn reset_defaults(cx: &mut App) {
    let state = cx.global::<AppState>();
    let lang = state.lang();
    let selected = state.store.selected_profile().to_owned();
    // That the language and the custom table are kept (as the Java version), and which properties
    let shown = shown_profile_name(lang, &selected);
    let message = Message::new(
        Level::Warning,
        tr(lang, "Reset all the settings to their defaults?"),
        format!("{}\n{}: {shown}", tr(lang, "The language and the custom table are kept."), tr(lang, "Properties")),
    )
    .buttons([tr(lang, "Reset to defaults"), tr(lang, "Cancel")]);
    // From now until it is done: not switched to others by a command just before the question
    let shown = dialog::Shown::new();
    cx.spawn(async move |cx| {
        let _shown = shown;
        if dialog::ask(cx, message).await.button != Some(0) || !cx.update(|cx| same_profile(cx, &selected)) {
            return;
        }
        cx.update(|cx| {
            let state = cx.global_mut::<AppState>();
            let result = state.store.reset_to_defaults();
            state.apply_load();
            on_settings_changed(cx);
            if let Err(error) = result {
                show_error(cx, tr(lang, "Reset to defaults"), &error.to_string());
            }
        });
    })
    .detach();
}

// The auto start

/// Registered for this program (a task of Task Scheduler) after a confirmation. The state is read
/// again first: the confirmation says what it does as it is now. If it cannot be read, the error
/// is shown before anything is deleted or confirmed; if it is registered here now, there is
/// nothing to do. Else the other auto starts of W10Wheel are searched: if any, they are deleted
/// before (W10Wheel cannot run twice).
fn register_autostart(cx: &mut App) {
    let lang = cx.global::<AppState>().lang();
    if !autostart_started(cx) {
        return;
    }
    cx.spawn(async move |cx| {
        let (status, others) = cx
            .background_executor()
            .spawn(async move {
                let status = autostart_status();
                let others = match &status {
                    Ok(Status::Registered) | Err(_) => Vec::new(),
                    Ok(_) => autostart::find_others(),
                };
                (status, others)
            })
            .await;
        let done = |cx: &mut AsyncApp, status: Result<Status, String>| cx.update(|cx| autostart_done(cx, status));
        let status = match status {
            Err(error) => {
                cx.update(|cx| show_error(cx, tr(lang, "The auto start could not be registered"), &error));
                return done(cx, Err(error));
            }
            Ok(Status::Registered) => return done(cx, Ok(Status::Registered)),
            Ok(status) => status,
        };
        if !others.is_empty() && !delete_existing_autostarts(cx, lang, others).await {
            let status = cx.background_executor().spawn(async { autostart_status() }).await;
            return done(cx, status);
        }
        let exe = exe_path();
        let replaced = match &status {
            Status::OtherW10Wheel(program) => Some(program.clone()),
            _ => None,
        };
        let (intro, current) = match &replaced {
            Some(program) => (
                format!(
                    "{}\n",
                    tr(lang, "The auto start registered for another W10Wheel.exe is replaced with this program.")
                ),
                format!("{}: {program}\n", tr(lang, "Registered now")),
            ),
            None => (String::new(), String::new()),
        };
        // Not needed if the program is in Program Files already
        let folder_note = if autostart::is_in_program_files(&exe) {
            String::new()
        } else {
            format!(
                "\n\n{}",
                tr(
                    lang,
                    "It starts without the confirmation of User Account Control: a folder that only administrators can change, such as Program Files, is recommended."
                )
            )
        };
        let text = format!(
            "{intro}{}\n\n{current}{}: {exe}\n{}: {}{folder_note}",
            tr(lang, "W10Wheel starts as administrator when this user signs in (a task of Task Scheduler)."),
            tr(lang, "Program"),
            tr(lang, "User"),
            autostart::short_user_name(),
        );
        let (heading, action) = if replaced.is_some() {
            ("Replace the auto start?", "Replace")
        } else {
            ("Register the auto start?", "Register")
        };
        let message = Message::new(Level::Question, tr(lang, heading), text)
            .buttons([tr(lang, action), tr(lang, "Cancel")]);
        let register = dialog::ask(cx, message).await.button == Some(0);
        // Task Scheduler, off the UI thread
        let (result, status) = cx
            .background_executor()
            .spawn(async move {
                let result = if register { autostart::register(&exe) } else { Ok(()) };
                (result, autostart_status())
            })
            .await;
        if let Err(e) = result {
            let detail = autostart::error_message(&e);
            cx.update(|cx| show_error(cx, tr(lang, "The auto start could not be registered"), &detail));
        }
        done(cx, status);
    })
    .detach();
}

/// The other auto starts of W10Wheel found, deleted once Delete is pressed. True if they are all
/// deleted: not registered without it, W10Wheel would be started twice at sign-in.
async fn delete_existing_autostarts(cx: &mut AsyncApp, lang: UiLanguage, others: Vec<Found>) -> bool {
    let kind = |found: &Found| match (found, found.is_for_all_users()) {
        (Found::ScheduledTask { .. }, true) => "Task Scheduler (all users)",
        (Found::ScheduledTask { .. }, false) => "Task Scheduler",
        (Found::Shortcut { .. }, true) => "Startup folder (all users)",
        (Found::Shortcut { .. }, false) => "Startup folder",
        (Found::RunValue { .. }, true) => "Registry (Run, all users)",
        (Found::RunValue { .. }, false) => "Registry (Run)",
    };
    let lines: Vec<String> = others
        .iter()
        .map(|f| format!("{}: {}\n    {}", tr(lang, kind(f)), f.location(), f.command()))
        .collect();
    let detail = format!(
        "{}\n\n{}",
        tr(lang, "W10Wheel cannot run twice: the existing ones are deleted."),
        lines.join("\n")
    );
    let message = Message::new(Level::Warning, tr(lang, "Existing auto starts were found"), detail)
        .buttons([tr(lang, "Delete"), tr(lang, "Cancel")]);
    if dialog::ask(cx, message).await.button != Some(0) {
        return false;
    }
    // Off the UI thread
    let failed: Vec<String> = cx
        .background_executor()
        .spawn(async move {
            others
                .iter()
                .filter_map(|f| {
                    autostart::delete(f)
                        .err()
                        .map(|e| format!("{}: {}", f.location(), autostart::error_message(&e)))
                })
                .collect()
        })
        .await;
    if !failed.is_empty() {
        let detail = failed.join("\n");
        cx.update(|cx| show_error(cx, tr(lang, "Some auto starts could not be deleted"), &detail));
    }
    failed.is_empty()
}

/// The task of W10Wheel deleted after a confirmation (the other auto starts are left as they are)
fn unregister_autostart(cx: &mut App) {
    let lang = cx.global::<AppState>().lang();
    let message = Message::new(
        Level::Warning,
        tr(lang, "Unregister the auto start?"),
        tr(
            lang,
            "The task of W10Wheel is deleted from Task Scheduler: W10Wheel is no longer started at sign-in.",
        ),
    )
    .buttons([tr(lang, "Unregister"), tr(lang, "Cancel")]);
    // The switch is disabled until it is done (the question is not modal)
    if !autostart_started(cx) {
        return;
    }
    cx.spawn(async move |cx| {
        let unregister = dialog::ask(cx, message).await.button == Some(0);
        // Task Scheduler, off the UI thread
        let (result, status) = cx
            .background_executor()
            .spawn(async move {
                let result = if unregister { autostart::unregister() } else { Ok(()) };
                (result, autostart_status())
            })
            .await;
        if let Err(e) = result {
            let detail = autostart::error_message(&e);
            cx.update(|cx| show_error(cx, tr(lang, "The auto start could not be unregistered"), &detail));
        }
        cx.update(|cx| autostart_done(cx, status));
    })
    .detach();
}

thread_local! {
    /// The auto start is being registered or unregistered (a question may be open): one at a time,
    /// even if the settings window is closed and opened again meanwhile
    static AUTOSTART_BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Registering or unregistering starts, false if it is already: the switch disabled meanwhile
fn autostart_started(cx: &mut App) -> bool {
    if AUTOSTART_BUSY.replace(true) {
        return false;
    }
    cx.refresh_windows();
    true
}

/// Registered or unregistered (or not): the state shown in the settings window open now, which
/// may not be the one it was asked from
fn autostart_done(cx: &mut App, status: Result<Status, String>) {
    AUTOSTART_BUSY.set(false);
    if let Some(view) = current_view(cx) {
        view.update(cx, |view, cx| {
            view.autostart = Some(status);
            cx.notify();
        });
    }
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::{ACTIVE_MOUSE_TRIGGERS, SettingItem, UiLanguage, UpdateState, WeakEntity, mouse_trigger_label, update_item};

    /// The card, its two buttons and its result are found as one, by the text of either button
    #[test]
    fn the_check_for_updates_is_found_by_either_button() {
        for (lang, texts) in [
            (UiLanguage::En, ["Check for updates", "Release page"]),
            (UiLanguage::Ja, ["更新を確認", "リリースのページ"]),
        ] {
            let SettingItem::Element { keywords, .. } =
                update_item(lang, UpdateState::NotChecked, WeakEntity::new_invalid())
            else {
                panic!("the items are all SettingItem::render");
            };
            for text in texts {
                assert!(keywords.iter().any(|keyword| keyword == text), "{text}");
            }
        }
    }

    #[test]
    fn the_x_pair_triggers_are_listed_last_and_named_as_lr() {
        let labels = |lang| ACTIVE_MOUSE_TRIGGERS.map(|t| mouse_trigger_label(lang, t));
        let en = labels(UiLanguage::En);
        assert_eq!(en[0], "LR (Left <<-->> Right)");
        assert_eq!(
            en[10..],
            [
                "X2Drag",
                "LX1 (Left <<-->> X1)",
                "LX2 (Left <<-->> X2)",
                "RX1 (Right <<-->> X1)",
                "RX2 (Right <<-->> X2)"
            ]
        );
        assert_eq!(
            labels(UiLanguage::Ja)[10..],
            ["X2Drag", "LX1 (左 <<-->> X1)", "LX2 (左 <<-->> X2)", "RX1 (右 <<-->> X1)", "RX2 (右 <<-->> X2)"]
        );
    }
}
