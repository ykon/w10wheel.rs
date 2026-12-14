//! The settings window: the pages of the settings (gpui-component's Settings), the General page
//! made, the others placeholders. Dark or light as Windows, followed while open.

use std::time::Instant;

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage, Settings};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Theme, h_flex, v_flex};
use gpui_kit::*;
use w10wheel::autostart::{self, Status};
use w10wheel::cli::OpenDialog;
use w10wheel::config::{ProcessPriority, UiLanguage};
use w10wheel::locale::tr;
use w10wheel::{AdminStartResult, is_process_elevated, restart_as_admin, set_process_priority};

use crate::{Poc, log, mutate_config};

const REINSTALL_HOOKS_TIP: &str = "W10Wheel gets the mouse input first again, before other software that installs its hook again then (e.g. X-Mouse Button Control)\nUnchecked: the software started after W10Wheel stays first (e.g. PowerToys Grab and Move)";

const PAGES: [&str; 7] = [
    "Trigger",
    "Scroll",
    "Accel Table",
    "Real Wheel Mode",
    "VH Adjuster",
    "Excluded Programs",
    "H-Scroll Compatibility",
];

pub struct SettingsView {
    // The auto start as read (None: not read yet), and the result of the last action
    autostart: Option<Result<Status, String>>,
    autostart_note: Option<String>,
    _appearance: Subscription,
}

/// Opens the settings window, or brings it to the front
pub fn open(cx: &mut App) {
    if let Some(handle) = cx.global::<Poc>().settings {
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return;
        }
    }
    let started = Instant::now();
    let lang = cx.global::<Poc>().lang();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(860.), px(600.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(format!("W10Wheel - {}", tr(lang, "Settings")).into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        Theme::sync_system_appearance(Some(window), cx);
        cx.new(|cx| {
            // Windows switched dark or light while open
            let appearance = window.observe_window_appearance(|window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
            });
            let mut view = SettingsView {
                autostart: None,
                autostart_note: None,
                _appearance: appearance,
            };
            view.read_autostart();
            let _ = cx;
            view
        })
    });
    cx.spawn(async move |cx| {
        if let Ok((handle, _)) = task.await {
            log(&format!(
                "settings: opened in {} ms",
                started.elapsed().as_millis()
            ));
            let _ = cx.update(|cx| cx.global_mut::<Poc>().settings = Some(handle));
        }
    })
    .detach();
}

impl SettingsView {
    fn read_autostart(&mut self) {
        self.autostart = Some(autostart::get_status(&exe_path()).map_err(|e| autostart::error_message(&e)));
    }
}

fn exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = cx.global::<Poc>().lang();
        let mut pages = vec![self.general_page(lang, cx)];
        pages.extend(PAGES.iter().map(|name| {
            SettingPage::new(tr(lang, name)).group(SettingGroup::new().item(SettingItem::render(
                |_, _, _| div().child("Not made in the trial"),
            )))
        }));
        div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(Settings::new("settings").pages(pages))
    }
}

impl SettingsView {
    fn general_page(&self, lang: UiLanguage, cx: &mut Context<Self>) -> SettingPage {
        let language = SettingItem::new(
            tr(lang, "Language"),
            SettingField::dropdown(
                vec![
                    ("en".into(), "English".into()),
                    ("ja".into(), "日本語".into()),
                ],
                |cx| cx.global::<Poc>().lang().as_property_value().into(),
                |value, cx| {
                    let lang = UiLanguage::parse(&value).unwrap_or(UiLanguage::En);
                    mutate_config(cx, |c| c.ui_language = lang);
                },
            ),
        )
        .description(tr(lang, "The language of the menu and the dialogs"));

        let priority = SettingItem::new(
            tr(lang, "Priority"),
            SettingField::dropdown(
                [
                    ProcessPriority::High,
                    ProcessPriority::AboveNormal,
                    ProcessPriority::Normal,
                ]
                .into_iter()
                .map(|p| (p.as_property_value().into(), tr(lang, priority_label(p)).into()))
                .collect(),
                |cx| {
                    cx.global::<Poc>()
                        .store
                        .config()
                        .process_priority
                        .as_property_value()
                        .into()
                },
                |value, cx| {
                    let priority = ProcessPriority::parse(&value).unwrap_or(ProcessPriority::AboveNormal);
                    mutate_config(cx, |c| c.process_priority = priority);
                    let _ = set_process_priority(priority);
                },
            ),
        )
        .description(tr(lang, "The priority of the process of W10Wheel"));

        let mut admin = SettingGroup::new();
        if !is_process_elevated() {
            admin = admin.item(SettingItem::render(move |_, _, _| {
                v_flex()
                    .gap_2()
                    .child(Alert::warning(
                        "not-admin",
                        tr(lang, "W10Wheel is not running as administrator"),
                    ))
                    .child(
                        Button::new("restart-admin")
                            .label(tr(lang, "Restart as administrator"))
                            .tooltip(tr(lang, "Windows asks for permission (User Account Control)"))
                            .on_click(|_, _, cx| restart_admin(cx)),
                    )
            }));
        }
        admin = admin
            .item(
                SettingItem::new(
                    tr(lang, "Ask to restart as administrator at startup"),
                    SettingField::checkbox(
                        |cx| cx.global::<Poc>().store.config().admin_check,
                        |v, cx| mutate_config(cx, |c| c.admin_check = v),
                    ),
                )
                .description(tr(lang, "Asked when W10Wheel is not running as administrator")),
            )
            .item(
                SettingItem::new(
                    tr(lang, "Install the hooks again after a resume or an unlock"),
                    SettingField::checkbox(
                        |cx| cx.global::<Poc>().store.config().reinstall_hooks,
                        |v, cx| mutate_config(cx, |c| c.reinstall_hooks = v),
                    ),
                )
                .description(tr(lang, REINSTALL_HOOKS_TIP)),
            );

        let elevated = is_process_elevated();
        let note = self
            .autostart_note
            .clone()
            .unwrap_or_else(|| autostart_text(lang, self.autostart.as_ref()));
        let view = cx.entity();
        let autostart = SettingGroup::new().title(tr(lang, "Auto start")).item(
            SettingItem::render(move |_, _, _| {
                let register = view.clone();
                let unregister = view.clone();
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("autostart-register")
                                    .label(tr(lang, "Register"))
                                    .disabled(!elevated)
                                    .on_click(move |_, _, cx| {
                                        register.update(cx, |view, cx| {
                                            view.autostart_action(lang, true);
                                            cx.notify();
                                        })
                                    }),
                            )
                            .child(
                                Button::new("autostart-unregister")
                                    .label(tr(lang, "Unregister"))
                                    .disabled(!elevated)
                                    .on_click(move |_, _, cx| {
                                        unregister.update(cx, |view, cx| {
                                            view.autostart_action(lang, false);
                                            cx.notify();
                                        })
                                    }),
                            ),
                    )
                    .child(div().text_sm().child(note.clone()))
            }),
        );

        SettingPage::new(tr(lang, "General"))
            .group(SettingGroup::new().item(language).item(priority))
            .group(admin)
            .group(autostart)
    }

    /// Registers or unregisters the auto start (simplified: no confirmation of the other tasks)
    fn autostart_action(&mut self, lang: UiLanguage, register: bool) {
        let result = if register {
            autostart::register(&exe_path())
        } else {
            autostart::unregister()
        };
        self.read_autostart();
        self.autostart_note = Some(match result {
            Ok(()) => autostart_text(lang, self.autostart.as_ref()),
            Err(error) => autostart::error_message(&error),
        });
    }
}

fn autostart_text(lang: UiLanguage, status: Option<&Result<Status, String>>) -> String {
    match status {
        Some(Ok(Status::Registered)) => tr(lang, "Registered").to_owned(),
        Some(Ok(Status::NotRegistered)) | None => tr(lang, "Not registered").to_owned(),
        Some(Ok(other)) => format!("{other:?}"),
        Some(Err(error)) => error.clone(),
    }
}

fn priority_label(priority: ProcessPriority) -> &'static str {
    match priority {
        ProcessPriority::High => "High",
        ProcessPriority::AboveNormal => "Above Normal",
        ProcessPriority::Normal => "Normal",
    }
}

/// Restarts as administrator, the settings opened again: UAC asked on a thread of its own, not to
/// stop the window
fn restart_admin(cx: &mut App) {
    let profile = {
        let store = &cx.global::<Poc>().store;
        let selected = store.selected_profile().to_owned();
        (selected != w10wheel::properties::DEFAULT_PROFILE).then_some(selected)
    };
    let task = cx
        .background_executor()
        .spawn(async move { restart_as_admin(profile.as_deref(), OpenDialog::Settings) });
    cx.spawn(async move |cx| match task.await {
        AdminStartResult::Started => {
            let _ = cx.update(|cx| cx.quit());
        }
        AdminStartResult::Canceled => {}
        AdminStartResult::Failed(error) => log(&format!("restart as admin failed: {error}")),
    })
    .detach();
}
