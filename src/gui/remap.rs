//! The remap settings window, as .NET (RemapForm.fs): apart from the settings. Unlike the other
//! settings, the changes are saved and applied only by Apply, and asked about when closed.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use w10wheel::cli::OpenDialog;
use w10wheel::config::UiLanguage;
use w10wheel::locale::{remap_button_label, remap_error_text, remap_paused_text, remap_target_label, tr};
use w10wheel::remap::{RemapApplyError, RemapConfig, RemapLoadError, RemapState, RemapTarget};
use w10wheel::{MouseButton, is_process_elevated};

use super::dialog::{self, Level, Message, fit_height};
use super::fields::{Note, note_element};
use super::switch::Switch;
use crate::app::{AppState, restart_admin, show_error};

struct RemapView {
    enabled: bool,
    targets: [RemapTarget; MouseButton::COUNT],
    /// The last Apply could not save the file
    save_failed: bool,
    /// Closing asked about the changes: not asked twice
    asking: bool,
    /// The language of the title of the window
    title_lang: Option<UiLanguage>,
    _appearance: Subscription,
}

/// The choices of a button: as it is, the other buttons, and Disable
fn choices_of(physical: MouseButton) -> Vec<RemapTarget> {
    let mut choices = vec![RemapTarget::NoChange];
    choices.extend(
        MouseButton::ALL
            .into_iter()
            .filter(|&b| b != physical)
            .map(RemapTarget::Button),
    );
    choices.push(RemapTarget::Disabled);
    choices
}

/// A choice as shown: as .NET, none for "as it is", here a dash (an empty item of a menu is not
/// seen)
fn target_text(lang: UiLanguage, target: RemapTarget) -> &'static str {
    match target {
        RemapTarget::NoChange => "—",
        target => remap_target_label(lang, target),
    }
}

fn window_title(lang: UiLanguage) -> String {
    format!("W10Wheel - {}", tr(lang, "Remap Settings"))
}

/// Opens the remap settings, or brings them to the front
pub(crate) fn open(cx: &mut App) {
    if let Some(handle) = cx.global::<AppState>().remap_window
        && handle.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return;
    }
    // Being opened (asked twice at once): one window
    if OPENING.replace(true) {
        return;
    }
    let lang = cx.global::<AppState>().lang();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(420.), px(400.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(window_title(lang).into()),
            ..Default::default()
        }),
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
            let mut view = RemapView {
                enabled: false,
                targets: [RemapTarget::NoChange; MouseButton::COUNT],
                save_failed: false,
                asking: false,
                title_lang: None,
                _appearance: appearance,
            };
            view.load_from_applied(cx);
            view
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
            cx.update(|cx| cx.global_mut::<AppState>().remap_window = Some(handle));
        }
        OPENING.set(false);
    })
    .detach();
}

thread_local! {
    /// The remap window is being opened (its handle is kept once it is open)
    static OPENING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl RemapView {
    fn draft(&self) -> RemapConfig {
        RemapConfig::new(self.enabled, self.targets)
    }

    fn applied(cx: &App) -> RemapConfig {
        cx.global::<AppState>().remap.config()
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.draft() != Self::applied(cx)
    }

    /// The settings applied shown (the changes made are gone)
    fn load_from_applied(&mut self, cx: &App) {
        let applied = Self::applied(cx);
        self.enabled = applied.enabled;
        for (i, &button) in MouseButton::ALL.iter().enumerate() {
            self.targets[i] = applied.target(button);
        }
    }

    /// Saves and applies the settings chosen: true if they were (as .NET, tryApply)
    fn try_apply(&mut self, cx: &mut Context<Self>) -> bool {
        let draft = self.draft();
        let state = cx.global_mut::<AppState>();
        let trigger = state.store.config().first_trigger;
        let result = state.remap.apply(draft, trigger);
        match result {
            Ok(()) => {
                self.save_failed = false;
                cx.global::<AppState>().push_remap();
                self.load_from_applied(cx);
                // The Trigger page tells whether the remapping is paused
                cx.refresh_windows();
                true
            }
            // Apply is disabled then
            Err(RemapApplyError::Invalid(_)) => false,
            Err(RemapApplyError::Store(err)) => {
                self.save_failed = true;
                let lang = cx.global::<AppState>().lang();
                show_error(cx, tr(lang, "The changes could not be saved to the remap file"), &err.to_string());
                cx.notify();
                false
            }
        }
    }

    /// Whether the window may close now: else the changes are asked about first, and it is closed
    /// after the answer (as .NET, confirmAndClose)
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !is_process_elevated() || !self.is_dirty(cx) {
            return true;
        }
        if self.asking {
            return false;
        }
        // The window is not changed while the question is open (it is not modal): the answer is
        // for what was asked about
        self.asking = true;
        cx.notify();
        let lang = cx.global::<AppState>().lang();
        let trigger = cx.global::<AppState>().store.config().first_trigger;
        let valid = self.draft().validate(trigger).is_ok();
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
        cx.spawn(async move |this, cx| {
            let answer = dialog::ask(cx, message).await.button;
            let _ = this.update(cx, |view, cx| {
                view.asking = false;
                cx.notify();
                let close = match (valid, answer) {
                    (true, Some(0)) => view.try_apply(cx),
                    (true, Some(1)) | (false, Some(0)) => {
                        view.load_from_applied(cx);
                        true
                    }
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
}

impl Render for RemapView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = cx.global::<AppState>();
        let lang = state.lang();
        // When the language changes only (each call sets the text of the window)
        if self.title_lang != Some(lang) {
            self.title_lang = Some(lang);
            window.set_window_title(&window_title(lang));
        }
        let admin = is_process_elevated();
        let restarting = state.restarting_admin;
        let trigger = state.store.config().first_trigger;
        let load_error = state.remap.load_error().cloned();
        let applied = Self::applied(cx);
        let draft = self.draft();
        let dirty = draft != applied;
        // Nothing is changed while the question of the close box is open
        let asking = self.asking;
        let editable = admin && draft.enabled && !asking;
        let invalid = draft.validate(trigger).err();

        let (warn, status) = if !dirty && let RemapState::Paused(button) = applied.state(trigger) {
            (true, remap_paused_text(lang, button))
        } else if let Some(err) = invalid {
            (true, remap_error_text(lang, err))
        } else {
            let (warn, key) = if self.save_failed {
                (true, "The changes could not be saved to the remap file")
            } else {
                match load_error {
                    Some(RemapLoadError::Read(_)) => (true, "The remap file could not be read: remapping is disabled"),
                    Some(RemapLoadError::Invalid(_)) => {
                        (true, "The remap file contains invalid settings: remapping is disabled")
                    }
                    None => (false, "Click Apply to save and activate changes"),
                }
            };
            (warn, tr(lang, key).to_owned())
        };

        let rows = MouseButton::ALL.iter().enumerate().map(|(i, &button)| {
            let current = self.targets[i];
            let label = target_text(lang, current);
            let view = cx.entity();
            h_flex()
                .gap_4()
                .child(div().w(px(120.)).child(remap_button_label(lang, button)))
                .child(
                    Button::new(("target", i))
                        .label(label)
                        .outline()
                        .dropdown_caret(true)
                        .w(px(220.))
                        .disabled(!editable)
                        .dropdown_menu(move |mut menu, _, _| {
                            for target in choices_of(button) {
                                let view = view.clone();
                                let text = target_text(lang, target);
                                menu = menu.item(PopupMenuItem::new(text).checked(target == current).on_click(
                                    move |_, _, cx| {
                                        view.update(cx, |view, cx| {
                                            view.targets[i] = target;
                                            cx.notify();
                                        })
                                    },
                                ));
                            }
                            menu
                        }),
                )
        });

        let content = v_flex()
            .w_full()
            .p_4()
            .gap_3()
            .bg(super::theme::window_background(cx))
            .text_color(cx.theme().foreground)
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
                                .disabled(restarting)
                                .on_click(|_, _, cx| restart_admin(cx, OpenDialog::Remap)),
                        ),
                )
            })
            .child(
                Switch::new("enabled", tr(lang, "Enable button remapping"))
                    .labeled()
                    .checked(self.enabled)
                    .disabled(!admin || asking)
                    .on_click(cx.listener(|view, checked: &bool, _, cx| {
                        view.enabled = *checked;
                        cx.notify();
                    })),
            )
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .border_1()
                    .rounded_md()
                    .border_color(cx.theme().border)
                    .children(rows),
            )
            .child(note_element(if warn { Note::Warning } else { Note::Plain }, status.into(), cx))
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("clear")
                            .label(tr(lang, "Clear"))
                            .disabled(!editable)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.targets = [RemapTarget::NoChange; MouseButton::COUNT];
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("apply")
                            .primary()
                            .label(tr(lang, "Apply"))
                            .disabled(!(admin && dirty && invalid.is_none()) || asking)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.try_apply(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("close")
                            .label(tr(lang, "Close"))
                            .disabled(asking)
                            .on_click(cx.listener(|view, _, window, cx| {
                                if view.close(window, cx) {
                                    window.remove_window();
                                }
                            })),
                    ),
            );
        fit_height(content, window, cx)
    }
}
