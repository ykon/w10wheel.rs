//! The window of what belongs to the devices, common to all the profiles, as .NET (DeviceForm.fs):
//! apart from the settings. A tab for which of them W10Wheel is used with, applied and saved at
//! once, and one for the remapping of their buttons, applied and saved only by Apply, and asked
//! about when closed.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::cli::OpenDialog;
use w10wheel::config::UiLanguage;
use w10wheel::config_store::{ConfigStore, RemapApplyError, StoreStatus};
use w10wheel::device_settings::same_id;
use w10wheel::devices::{ListedDevice, list_devices, may_be_connected};
use w10wheel::locale::{
    device_remap_paused_text, remap_button_label, remap_error_text, remap_paused_text, remap_target_label, tr,
};
use w10wheel::remap::{MappingStopped, RemapChoice, RemapError, RemapMaps, RemapState, RemapTarget};
use w10wheel::{MouseButton, is_process_elevated, product_name};

use super::device_drafts::Drafts;
use super::dialog::{self, Level, Message};
use super::fields::{Note, card_box, explanation, note_element};
use super::switch::Switch;
use crate::app::{AppState, restart_admin, restarting_admin, show_error};

pub(crate) const TARGET_DEVICES_TAB: usize = 0;
pub(crate) const REMAPPING_TAB: usize = 1;
const TABS: [&str; 2] = ["Target Devices", "Remapping"];

const CHOICES: [(RemapChoice, &str); 3] = [
    (RemapChoice::Common, "Common mapping"),
    (RemapChoice::Own, "Own mapping"),
    (RemapChoice::Off, "No remapping"),
];

const NOT_SAVED: &str = "The changes could not be saved to the settings file";

thread_local! {
    /// The window is being opened (its handle is kept once it is open)
    static OPENING: Cell<bool> = const { Cell::new(false) };
    /// The tab shown last
    static LAST_TAB: Cell<usize> = const { Cell::new(TARGET_DEVICES_TAB) };
    /// The names of the products, by hardware ID: kept, also of a device removed meanwhile
    static NAMES: RefCell<HashMap<String, String>> = RefCell::default();
}

fn name_of(id: &str) -> Option<String> {
    NAMES.with_borrow(|names| names.get(&id.to_ascii_uppercase()).cloned())
}

/// Nothing can be changed while the settings file cannot be read: it could not be stored
fn load_error_key(store: &ConfigStore) -> Option<&'static str> {
    match store.store_status()? {
        StoreStatus::NotRead => Some("The settings file could not be read: the devices cannot be changed"),
        StoreStatus::NewerVersion => Some("The settings file is of a newer version: the devices cannot be changed"),
        StoreStatus::NotStored => None,
    }
}

pub(crate) struct DevicesView {
    tab: usize,
    drafts: Drafts,
    /// The device turned on last, since the window was opened: if its mapping is stopped, that is told
    /// first
    turned_on: Option<String>,
    /// The last Apply could not be written: ConfigStore::writes then
    not_saved: Option<u32>,
    /// The devices whose names were asked for (once while the window is open)
    asked: HashSet<String>,
    /// A question of this window is open: nothing is changed, and it is not asked twice
    asking: bool,
    /// The language of the title of the window
    title_lang: Option<UiLanguage>,
    _appearance: Subscription,
}

/// A device in the list of the second tab
struct Choosable {
    id: String,
    name: String,
    is_last_used: bool,
    is_connected: bool,
}

impl Choosable {
    fn label(&self, lang: UiLanguage) -> String {
        if self.is_connected { self.name.clone() } else { not_connected(lang, &self.name) }
    }
}

fn not_connected(lang: UiLanguage, name: &str) -> String {
    format!("{name} ({})", tr(lang, "Not connected"))
}

/// A name for a sentence: the middle of a long one is cut (the end tells apart those of the same name)
fn shorten_middle(name: &str) -> String {
    const MAX: usize = 40;
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= MAX {
        return name.to_owned();
    }
    let (start, end) = (&chars[..MAX / 2 - 1], &chars[chars.len() - MAX / 2..]);
    start.iter().chain(&['…']).chain(end).collect()
}

/// The choices of a button: as it is, the other buttons, and Disable
fn choices_of(physical: MouseButton) -> Vec<RemapTarget> {
    let mut choices = vec![RemapTarget::NoChange];
    choices.extend(MouseButton::ALL.into_iter().filter(|&b| b != physical).map(RemapTarget::Button));
    choices.push(RemapTarget::Disabled);
    choices
}

fn window_title(lang: UiLanguage) -> String {
    format!("W10Wheel - {}", tr(lang, "Device Settings"))
}

/// Opens the window, or brings it to the front, on a tab (None: the last one shown)
pub(crate) fn open(cx: &mut App, tab: Option<usize>) {
    if let Some(handle) = cx.global::<AppState>().devices_window
        && handle.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        if let Some(tab) = tab {
            update_view(cx, |view| view.show_tab(tab));
        }
        return;
    }
    // Being opened (asked twice at once): one window
    if OPENING.replace(true) {
        return;
    }
    let tab = tab.unwrap_or(LAST_TAB.get());
    LAST_TAB.set(tab);
    let lang = cx.global::<AppState>().lang();
    let options = WindowOptions {
        // The same for both tabs
        window_bounds: Some(WindowBounds::centered(None, size(px(500.), px(630.)), cx)),
        titlebar: Some(TitlebarOptions { title: Some(window_title(lang).into()), ..Default::default() }),
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        crate::gui::sync_theme(Some(window), cx);
        let view = cx.new(|cx| {
            let appearance = window.observe_window_appearance(|window, cx| {
                crate::gui::sync_theme(Some(window), cx);
            });
            let mut drafts = Drafts::default();
            drafts.load(&cx.global::<AppState>().store.remap_maps());
            DevicesView {
                tab,
                drafts,
                turned_on: None,
                not_saved: None,
                asked: HashSet::new(),
                asking: false,
                title_lang: None,
                _appearance: appearance,
            }
        });
        // The close box: asked first what to do with the changes not applied
        let closing = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            closing.update(cx, |view, cx| view.close(window, cx))
        });
        view
    });
    cx.spawn(async move |cx| {
        if let Ok((handle, _)) = task.await {
            cx.update(|cx| {
                let state = cx.global_mut::<AppState>();
                state.devices_window = Some(handle);
                // The devices are told until the window is closed (on_window_closed)
                let _ = state.control.show_devices(true);
            });
        }
        OPENING.set(false);
    })
    .detach();
}

pub(crate) fn on_window_closed(cx: &mut App, closed: WindowId) {
    let state = cx.global_mut::<AppState>();
    if state.devices_window.is_some_and(|handle| handle.window_id() == closed) {
        state.devices_window = None;
        let _ = state.control.show_devices(false);
    }
}

fn update_view(cx: &mut App, change: impl FnOnce(&mut DevicesView)) {
    if let Some(handle) = cx.global::<AppState>().devices_window {
        let _ = handle.update(cx, |root, _, cx| {
            if let Ok(root) = root.downcast::<gpui_kit::base::Root>()
                && let Ok(view) = root.read(cx).view().clone().downcast::<DevicesView>()
            {
                view.update(cx, |view, cx| {
                    change(view);
                    cx.notify();
                });
            }
        });
    }
}

/// The devices connected changed
pub(crate) fn refresh(cx: &mut App) {
    update_view(cx, |_| {});
}

/// The settings file was read again: what was not applied is dropped, as it would be compared with what
/// has been read
pub(crate) fn show_loaded(cx: &mut App) {
    let maps = cx.global::<AppState>().store.remap_maps();
    update_view(cx, |view| {
        view.drafts.load(&maps);
        view.not_saved = None;
    });
}

/// The settings of the devices changed by the first tab: in use and saved at once
fn change_devices(cx: &mut App, change: impl FnOnce(&mut ConfigStore)) {
    let state = cx.global_mut::<AppState>();
    change(&mut state.store);
    let _ = state.control.set_devices(state.store.devices().clone());
    // The Trigger page tells whether a mapping is paused
    cx.refresh_windows();
}

impl DevicesView {
    /// Not while a question is open: what it is about stays shown
    fn show_tab(&mut self, tab: usize) {
        if !self.asking {
            self.tab = tab;
            LAST_TAB.set(tab);
        }
    }

    /// The name of a device is looked up on another thread, once: shown when it is known
    fn ask_name(&mut self, device: &ListedDevice, cx: &mut Context<Self>) {
        let id = device.id.to_ascii_uppercase();
        if let Some(path) = device.path.clone()
            && name_of(&id).is_none()
            && self.asked.insert(id.clone())
        {
            cx.spawn(async move |this, cx| {
                let name = cx.background_executor().spawn(async move { product_name(&path) }).await;
                if let Some(name) = name {
                    NAMES.with_borrow_mut(|names| names.insert(id, name));
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
        }
    }

    /// Of the second tab: those listed, and those edited, also removed meanwhile. Those of the same
    /// name with their IDs.
    fn choosable(&self, listed: &[ListedDevice], maps: &RemapMaps) -> Vec<Choosable> {
        let mut devices = listed.to_vec();
        for change in self.drafts.changes(maps) {
            if !devices.iter().any(|device| same_id(&device.id, &change.id)) {
                devices.push(ListedDevice { id: change.id, path: None, is_last_used: false });
            }
        }
        let names: Vec<_> = devices.iter().map(|device| name_of(&device.id)).collect();
        let named = devices.into_iter().zip(&names).map(|(device, name)| Choosable {
            name: match name {
                Some(name) if names.iter().filter(|n| n.as_ref() == Some(name)).count() > 1 => {
                    format!("{name} - {}", device.id)
                }
                Some(name) => name.clone(),
                None => device.id.clone(),
            },
            id: device.id,
            is_last_used: device.is_last_used,
            is_connected: device.path.is_some(),
        });
        named.collect()
    }

    fn errors(&self, cx: &App) -> Vec<(Option<String>, RemapError)> {
        let state = cx.global::<AppState>();
        let maps = state.store.remap_maps();
        if !self.drafts.is_changed(&maps) {
            return Vec::new();
        }
        state.store.validate_remap(self.drafts.config(), &self.drafts.changes(&maps))
    }

    /// Saves and applies the changes of all the mappings: true if they were
    fn try_apply(&mut self, cx: &mut Context<Self>) -> bool {
        let state = cx.global_mut::<AppState>();
        let lang = state.lang();
        let changes = self.drafts.changes(&state.store.remap_maps());
        match state.store.apply_remap(self.drafts.config(), &changes) {
            Ok(()) => {
                state.push_mappings();
                self.not_saved = None;
                self.drafts.load(&state.store.remap_maps());
                // The Trigger page tells whether the remapping is paused
                cx.refresh_windows();
                true
            }
            // Apply is disabled then
            Err(RemapApplyError::Invalid(_)) => false,
            Err(RemapApplyError::NotStored(error)) => {
                self.not_saved = Some(state.store.writes());
                show_error(cx, tr(lang, NOT_SAVED), &format!("{error}\n{}", tr(lang, "Nothing was applied.")));
                cx.notify();
                false
            }
        }
    }

    /// Whether the window may close now: else the changes are asked about first, and it is closed
    /// after the answer (as .NET, confirmAndClose)
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.asking {
            return false;
        }
        if !is_process_elevated() || !self.drafts.is_changed(&cx.global::<AppState>().store.remap_maps()) {
            return true;
        }
        // The window is not changed while the question is open (it is not modal): the answer is
        // for what was asked about, which is shown
        self.show_tab(REMAPPING_TAB);
        self.asking = true;
        cx.notify();
        let state = cx.global::<AppState>();
        let lang = state.lang();
        let valid = state.store.is_loaded() && self.errors(cx).is_empty();
        let message = if valid {
            Message::new(Level::Warning, tr(lang, "Do you want to save your changes?"), "").buttons([
                tr(lang, "Apply and Close"),
                tr(lang, "Discard and Close"),
                tr(lang, "Cancel"),
            ])
        } else {
            Message::new(
                Level::Warning,
                tr(lang, "Discard changes and close?"),
                tr(lang, "This configuration cannot be saved. Your changes will be lost."),
            )
            .buttons([tr(lang, "Discard and Close"), tr(lang, "Cancel")])
        };
        let handle = window.window_handle();
        // From now until it is done: the settings are not read again by a command just before or after the
        // question
        let shown = dialog::Shown::new();
        cx.spawn(async move |this, cx| {
            let _shown = shown;
            let answer = dialog::ask(cx, message).await.button;
            let _ = this.update(cx, |view, cx| {
                view.asking = false;
                cx.notify();
                let close = match (valid, answer) {
                    (true, Some(0)) => view.try_apply(cx),
                    (true, Some(1)) | (false, Some(0)) => true,
                    _ => false,
                };
                if close {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
            });
        })
        .detach();
        false
    }

    /// The settings of a device not connected deleted, asked first
    fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        self.asking = true;
        cx.notify();
        let lang = cx.global::<AppState>().lang();
        let detail = name_of(&id).map_or(id.clone(), |name| format!("{name}\n{id}"));
        let message = Message::new(Level::Warning, tr(lang, "Delete the settings of this device?"), detail)
            .buttons([tr(lang, "Delete"), tr(lang, "Cancel")]);
        // As in close
        let shown = dialog::Shown::new();
        cx.spawn(async move |this, cx| {
            let _shown = shown;
            let answer = dialog::ask(cx, message).await.button;
            let _ = this.update(cx, |view, cx| {
                view.asking = false;
                cx.notify();
                // Not if it was connected meanwhile
                if answer == Some(0) && !may_be_connected(&cx.global::<AppState>().connected, &id) {
                    // With what was not applied: it would be listed still on the second tab
                    view.drafts.remove(&id);
                    change_devices(cx, |store| store.remove_device(&id));
                }
            });
        })
        .detach();
    }

    // The first tab

    fn device_card(&self, i: usize, device: &ListedDevice, lang: UiLanguage, cx: &Context<Self>) -> impl IntoElement {
        let state = cx.global::<AppState>();
        let is_connected = device.path.is_some();
        // One not connected is told on the line of its name
        let (name, detail) = match name_of(&device.id) {
            Some(name) if is_connected => (name, Some(device.id.clone())),
            Some(name) => (not_connected(lang, &name), Some(device.id.clone())),
            None if is_connected => (device.id.clone(), None),
            None => (tr(lang, "Not connected").to_owned(), Some(device.id.clone())),
        };
        let editable = state.store.is_loaded() && !self.asking;
        let (switched, deleted) = (device.id.clone(), device.id.clone());
        let row = h_flex()
            .w_full()
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().child(name.clone()))
                    .when_some(detail, |this, detail| {
                        this.child(div().text_xs().text_color(cx.theme().muted_foreground).child(detail))
                    }),
            )
            .when(device.is_last_used, |this| {
                this.child(
                    div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(tr(lang, "In use")),
                )
            })
            .when(!is_connected, |this| {
                this.child(
                    Button::new(("delete", i))
                        .label(tr(lang, "Delete"))
                        .accessibility_label(format!("{}: {name}", tr(lang, "Delete")))
                        .disabled(!editable)
                        .on_click(cx.listener(move |view, _, _, cx| view.delete(deleted.clone(), cx))),
                )
            })
            .child(
                Switch::new(("scroll", i), name)
                    .checked(!state.store.devices().is_excluded(&device.id))
                    .disabled(!editable)
                    .on_click(cx.listener(move |view, on: &bool, _, cx| {
                        if *on {
                            view.turned_on = Some(switched.clone());
                        }
                        change_devices(cx, |store| store.set_device_scroll(&switched, *on));
                    })),
            );
        card_box(("device", i), true).child(row)
    }

    fn target_devices(&self, listed: &[ListedDevice], maps: &RemapMaps, lang: UiLanguage, cx: &Context<Self>) -> Div {
        let state = cx.global::<AppState>();
        let warning = if let Some(key) = load_error_key(&state.store) {
            Some(tr(lang, key).to_owned())
        } else if state.store.store_error().is_some() {
            Some(tr(lang, NOT_SAVED).to_owned())
        } else {
            // A device turned on again: its mapping does not work (e.g. the trigger takes a button of it)
            maps.device_stopped(self.turned_on.as_deref())
                .filter(|_| is_process_elevated())
                .map(|stopped| device_remap_paused_text(lang, stopped))
        };
        let (kind, status) = match warning {
            Some(text) => (Note::Warning, text),
            None => (Note::Plain, tr(lang, "Changes are applied and saved at once").to_owned()),
        };
        let tip =
            "Mice, trackballs and other pointing devices\nTriggers and remapping do not work on a device turned off";
        v_flex()
            .gap_2()
            .child(div().font_semibold().child(tr(lang, "Devices Used with W10Wheel")))
            .child(explanation(tr(lang, tip), true, cx))
            .children(listed.iter().enumerate().map(|(i, device)| self.device_card(i, device, lang, cx)))
            .child(explanation(tr(lang, "Devices of the same model are shown as one"), true, cx))
            .child(note_element(kind, status.into(), cx))
    }

    // The second tab

    /// Why the mapping shown does not work, if it is as applied (not that of a device turned off)
    fn stopped_text(&self, maps: &RemapMaps, lang: UiLanguage) -> Option<String> {
        if self.drafts.is_enabled_changed(maps) {
            return None;
        }
        match self.drafts.selected() {
            Some(id) if self.drafts.choice(maps) != RemapChoice::Common => {
                let device = maps.device(id).filter(|_| !self.drafts.is_device_changed(id, maps))?;
                Some(match device.stopped? {
                    MappingStopped::NoButton(err) => remap_paused_text(lang, err),
                    MappingStopped::InvalidFile => {
                        tr(lang, "The settings file contains invalid settings: this device is not remapped").to_owned()
                    }
                })
            }
            _ => match maps.common_state() {
                RemapState::Paused(button) if !self.drafts.is_common_changed(maps) => {
                    Some(remap_paused_text(lang, RemapError::ConflictsWithTrigger(button)))
                }
                _ => None,
            },
        }
    }

    /// An error is that of the mapping shown first, else with the name of its device
    fn error_text(
        &self,
        errors: &[(Option<String>, RemapError)],
        devices: &[Choosable],
        lang: UiLanguage,
    ) -> Option<String> {
        let is_shown = |id: &Option<String>| match (id, self.drafts.selected()) {
            (None, None) => true,
            (Some(id), Some(selected)) => same_id(id, selected),
            _ => false,
        };
        if let Some((_, err)) = errors.iter().find(|(id, _)| is_shown(id)) {
            return Some(remap_error_text(lang, *err));
        }
        errors.first().map(|(id, err)| {
            let name = match id {
                None => tr(lang, "Common mapping").to_owned(),
                Some(id) => devices
                    .iter()
                    .find(|device| same_id(&device.id, id))
                    .map_or(shorten_middle(id), |device| shorten_middle(&device.label(lang))),
            };
            format!("{name}: {}", remap_error_text(lang, *err))
        })
    }

    fn remapping(&self, devices: &[Choosable], maps: &RemapMaps, lang: UiLanguage, cx: &Context<Self>) -> Div {
        let state = cx.global::<AppState>();
        let admin = is_process_elevated();
        let changed = self.drafts.is_changed(maps);
        let choice = self.drafts.choice(maps);
        let targets = self.drafts.targets(maps);
        let selected = self.drafts.selected();
        // The devices can be chosen to look at their settings while they cannot be changed. Nothing is
        // changed while the question of the close box is open.
        let can_change = admin && state.store.is_loaded() && !self.asking;
        // Turned off on the first tab: its mapping does not work, and is only looked at
        let is_off = selected.is_some_and(|id| state.store.devices().is_excluded(id));
        let changeable = can_change && self.drafts.enabled && !is_off;
        let editable = changeable && (selected.is_none() || choice == RemapChoice::Own);
        let errors = self.errors(cx);

        // Until the file is written (another setting)
        let not_saved = changed && self.not_saved == Some(state.store.writes());
        let warning = load_error_key(&state.store)
            .map(|key| tr(lang, key).to_owned())
            .or_else(|| self.error_text(&errors, devices, lang))
            .or_else(|| self.stopped_text(maps, lang).filter(|_| !is_off))
            .or_else(|| {
                let key = if not_saved || state.store.store_error().is_some() {
                    NOT_SAVED
                } else if !state.store.is_remap_valid() {
                    "Invalid remapping in the settings file: remapping is disabled"
                } else {
                    return None;
                };
                Some(tr(lang, key).to_owned())
            });
        let (kind, status) = match warning {
            Some(text) => (Note::Warning, text),
            None if is_off => (Note::Info, tr(lang, "Turned off in Target Devices").to_owned()),
            None => (Note::Plain, tr(lang, "Click Apply to save and activate changes").to_owned()),
        };

        let shown = devices.iter().find(|device| selected.is_some_and(|id| same_id(&device.id, id)));
        let common = tr(lang, "Common mapping");
        let mut items = vec![(common.to_owned(), selected.is_none(), None)];
        items.extend(devices.iter().map(|device| {
            (device.label(lang), shown.is_some_and(|d| d.id == device.id), Some(device.id.clone()))
        }));
        let device_choice = self.dropdown(
            "device",
            tr(lang, "Device"),
            shown.map_or(common.to_owned(), |device| device.label(lang)),
            // The name may be cut
            shown.map(|device| device.label(lang).into()),
            self.asking,
            items,
            |view, id: &Option<String>, _| view.drafts.select(id.clone()),
            cx,
        );
        let last_used = devices.iter().find(|device| device.is_last_used);
        let last_used_tip = last_used.map(|device| SharedString::from(device.name.clone()));
        let last_used = last_used.map_or("-", |device| &device.name);
        let last_used = tr(lang, "Last used device: {0}").replace("{0}", last_used);
        let mapping_choice = selected.is_some().then(|| {
            let label = CHOICES.iter().find(|(c, _)| *c == choice).map_or("", |(_, key)| tr(lang, key));
            let items = CHOICES.map(|(c, key)| (tr(lang, key).to_owned(), c == choice, c));
            let choose = |view: &mut Self, choice: &RemapChoice, maps: &RemapMaps| view.drafts.choose(*choice, maps);
            self.dropdown("mapping", tr(lang, "Remapping"), label.into(), None, !changeable, items.into(), choose, cx)
        });
        let rows = MouseButton::ALL.into_iter().map(|button| {
            let current = targets[button.index()];
            let name = remap_button_label(lang, button);
            let items = choices_of(button).into_iter().map(|target| {
                (remap_target_label(lang, target).to_owned(), target == current, target)
            });
            self.dropdown(
                ("target", button.index()),
                name,
                remap_target_label(lang, current).into(),
                None,
                !editable,
                items.collect(),
                move |view, target: &RemapTarget, maps| view.drafts.set_target(button, *target, maps),
                cx,
            )
        });

        v_flex()
            .gap_3()
            .when(!admin, |this| {
                this.child(
                    h_flex()
                        .gap_3()
                        .child(div().flex_1().child(note_element(
                            Note::Info,
                            tr(lang, "Available only as administrator").into(),
                            cx,
                        )))
                        .child(
                            Button::new("restart-admin")
                                .label(tr(lang, "Restart as administrator"))
                                .tooltip(tr(lang, "Windows asks for permission (User Account Control)"))
                                .disabled(restarting_admin())
                                .on_click(|_, _, cx| restart_admin(cx, OpenDialog::Remapping)),
                        ),
                )
            })
            .child(
                // Not a switch: it is applied by Apply only
                Checkbox::new("enabled")
                    .label(tr(lang, "Enable button remapping"))
                    .checked(self.drafts.enabled)
                    .disabled(!can_change)
                    .on_click(cx.listener(|view, checked: &bool, _, cx| {
                        view.drafts.enabled = *checked;
                        cx.notify();
                    })),
            )
            .child(card_box("device-card", true).child(
                v_flex()
                    .gap_2()
                    .child(device_choice)
                    .child(
                        div()
                            .id("last-used")
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(last_used)
                            // The name may be cut
                            .when_some(last_used_tip, |this, tip| {
                                this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            }),
                    )
                    .children(mapping_choice),
            ))
            .child(card_box("targets-card", true).child(v_flex().gap_2().children(rows)))
            .child(note_element(kind, status.into(), cx))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("clear")
                            .label(tr(lang, "Clear"))
                            .disabled(!editable)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.drafts.clear_targets(&cx.global::<AppState>().store.remap_maps());
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("apply")
                            .primary()
                            .label(tr(lang, "Apply"))
                            .disabled(!(can_change && changed && errors.is_empty()))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.try_apply(cx);
                                cx.notify();
                            })),
                    ),
            )
    }

    /// A row of the second tab: a name, and a list to choose from (the text of each, whether it is the
    /// one chosen, and its value)
    #[allow(clippy::too_many_arguments)]
    fn dropdown<T: 'static>(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        label: String,
        tip: Option<SharedString>,
        disabled: bool,
        items: Vec<(String, bool, T)>,
        on_choose: impl Fn(&mut Self, &T, &RemapMaps) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let choose = std::rc::Rc::new((items, on_choose));
        h_flex()
            .gap_4()
            .child(div().w(px(110.)).flex_none().text_sm().child(name))
            .child(
                Button::new(id)
                    // The label is empty for a button as it is
                    .accessibility_label(format!("{name}: {label}"))
                    .child(div().flex_1().min_w_0().truncate().text_left().child(label))
                    .outline()
                    .dropdown_caret(true)
                    .w(px(318.))
                    .when_some(tip, |this, tip| this.tooltip(tip))
                    .disabled(disabled)
                    .dropdown_menu(move |mut menu, _, _| {
                        for (i, (text, checked, _)) in choose.0.iter().enumerate() {
                            let (view, choose) = (view.clone(), choose.clone());
                            menu = menu.item(PopupMenuItem::new(text.clone()).checked(*checked).on_click(
                                move |_, _, cx| {
                                    let maps = cx.global::<AppState>().store.remap_maps();
                                    view.update(cx, |view, cx| {
                                        (choose.1)(view, &choose.0[i].2, &maps);
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        menu.scrollable(true)
                    }),
            )
            .into_any_element()
    }
}

impl Render for DevicesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = cx.global::<AppState>();
        let lang = state.lang();
        // When the language changes only (each call sets the text of the window)
        if self.title_lang != Some(lang) {
            self.title_lang = Some(lang);
            window.set_window_title(&window_title(lang));
        }
        let maps = state.store.remap_maps();
        let listed = list_devices(&state.connected, state.store.devices());
        for device in &listed {
            self.ask_name(device, cx);
        }
        let content = if self.tab == TARGET_DEVICES_TAB {
            self.target_devices(&listed, &maps, lang, cx)
        } else {
            let devices = self.choosable(&listed, &maps);
            // Removed, with nothing changed: the common mapping
            if self.drafts.selected().is_some_and(|id| !devices.iter().any(|device| same_id(&device.id, id))) {
                self.drafts.select(None);
            }
            self.remapping(&devices, &maps, lang, cx)
        };
        v_flex()
            .size_full()
            .bg(super::theme::window_background(cx))
            .text_color(cx.theme().foreground)
            .child(
                TabBar::new("tabs")
                    .underline()
                    .px_4()
                    .selected_index(self.tab)
                    .children(TABS.map(|tab| Tab::new().label(tr(lang, tab))))
                    .on_click(cx.listener(|view, tab: &usize, _, cx| {
                        view.show_tab(*tab);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id(("tab", self.tab))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(content),
            )
            .child(
                h_flex()
                    .justify_end()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("close")
                            .label(tr(lang, "Close"))
                            .disabled(self.asking)
                            .on_click(cx.listener(|view, _, window, cx| {
                                if view.close(window, cx) {
                                    window.remove_window();
                                }
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::shorten_middle;

    #[test]
    fn a_long_name_is_cut_in_the_middle() {
        let short = "あ".repeat(40);
        assert_eq!(shorten_middle(&short), short);
        let long = shorten_middle("USB Mouse - HID\\VID_1234&PID_5678&REV_0100&MI_01&Col02");
        assert_eq!(long, "USB Mouse - HID\\VID…REV_0100&MI_01&Col02");
        assert_eq!(long.chars().count(), 40);
    }
}
