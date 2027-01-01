//! The dialogs: a small window of its own (a question, an error, About...), in the colors and the
//! language of the settings, shown from the settings, the tray or the startup alike. Not modal:
//! the answer is awaited.

use std::cell::{Cell, RefCell};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

actions!(w10wheel_dialog, [Confirm, Cancel]);

/// Of the dialogs, and of the windows answered as them (Enter, Esc)
pub(crate) const CONTEXT: &str = "W10WheelDialog";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Warning,
    Error,
    Question,
}

pub(crate) struct Message {
    pub level: Level,
    pub heading: String,
    pub detail: String,
    /// The first is the default (Enter); Esc and the close box answer None
    pub buttons: Vec<String>,
    /// A check box under the text (e.g. "Don't ask again"), checked or not at first
    pub check: Option<(String, bool)>,
    /// A text to type (e.g. the name of a new profile), with its first value
    pub input: Option<String>,
}

impl Message {
    pub fn new(level: Level, heading: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            level,
            heading: heading.into(),
            detail: detail.into(),
            buttons: vec!["OK".into()],
            check: None,
            input: None,
        }
    }

    pub fn buttons(mut self, buttons: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.buttons = buttons.into_iter().map(Into::into).collect();
        self
    }

    pub fn check(mut self, label: impl Into<String>, checked: bool) -> Self {
        self.check = Some((label.into(), checked));
        self
    }

    pub fn input(mut self, value: impl Into<String>) -> Self {
        self.input = Some(value.into());
        self
    }
}

#[derive(Default)]
pub(crate) struct Answer {
    /// The button clicked, None if closed
    pub button: Option<usize>,
    pub checked: bool,
    pub text: String,
}

/// Binds the keys of the dialogs: once, at startup
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Confirm, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
    ]);
}

thread_local! {
    static SHOWN: Cell<usize> = const { Cell::new(0) };
    /// The windows of those open, the last one opened at the end
    static OPEN: RefCell<Vec<AnyWindowHandle>> = const { RefCell::new(Vec::new()) };
}

/// Whether a dialog is shown (or being opened)
pub(crate) fn is_shown() -> bool {
    SHOWN.get() > 0
}

/// Brings the dialog open to the front, if one is: the last one opened
pub(crate) fn bring_to_front(cx: &mut App) {
    if let Some(handle) = OPEN.with_borrow(|open| open.last().copied()) {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

/// The window of a dialog is open until it is dropped with it
struct Open(AnyWindowHandle);

impl Open {
    fn new(handle: AnyWindowHandle) -> Self {
        OPEN.with_borrow_mut(|open| open.push(handle));
        Self(handle)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        OPEN.with_borrow_mut(|open| open.retain(|handle| handle.window_id() != self.0.window_id()));
    }
}

/// Counts a dialog as shown until it is dropped with it. Also held by a task that will show one: it
/// runs later.
pub(crate) struct Shown;

impl Shown {
    pub(crate) fn new() -> Self {
        SHOWN.set(SHOWN.get() + 1);
        Self
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        SHOWN.set(SHOWN.get() - 1);
    }
}

/// Shows the dialog (titled W10Wheel) and waits for its answer
pub(crate) async fn ask(cx: &mut AsyncApp, message: Message) -> Answer {
    let (sender, receiver) = async_channel::bounded(1);
    cx.update(|cx| open(cx, message, sender));
    receiver.recv().await.unwrap_or_default()
}

/// Shows the dialog without waiting (e.g. an error, About)
pub(crate) fn show(cx: &mut App, message: Message) {
    let (sender, _) = async_channel::bounded(1);
    open(cx, message, sender);
}

fn open(cx: &mut App, message: Message, sender: async_channel::Sender<Answer>) {
    // A height for the text (no measure before the window is shown): the lines of the detail,
    // and those the heading and the detail wrap to, roughly; then made as tall as the content
    // (fit_height)
    let lines = |s: &str| {
        s.lines()
            .map(|l| 1 + l.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>() / 58)
            .sum::<usize>()
    };
    let text_lines = lines(&message.heading) + if message.detail.is_empty() { 0 } else { lines(&message.detail) };
    let height = 96.
        + 22. * text_lines.min(20) as f32
        + if message.check.is_some() { 32. } else { 0. }
        + if message.input.is_some() { 44. } else { 0. };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(480.), px(height)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("W10Wheel".into()),
            ..Default::default()
        }),
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    let shown = Shown::new();
    gpui_kit::open_window(options, cx, move |window, cx| {
        let open = Open::new(window.window_handle());
        crate::gui::sync_theme(Some(window), cx);
        cx.new(|cx| {
            let focus = cx.focus_handle();
            let input = message.input.as_ref().map(|value| {
                let value = value.clone();
                cx.new(|cx| InputState::new(window, cx).default_value(value))
            });
            match &input {
                Some(input) => input.update(cx, |input, cx| input.focus(window, cx)),
                None => window.focus(&focus, cx),
            }
            let appearance = window.observe_window_appearance(|window, cx| {
                crate::gui::sync_theme(Some(window), cx);
            });
            DialogView {
                button_focus: message.buttons.iter().map(|_| cx.focus_handle()).collect(),
                checked: message.check.as_ref().is_some_and(|(_, checked)| *checked),
                message,
                input,
                sender,
                focus,
                _appearance: appearance,
                _shown: shown,
                _open: open,
            }
        })
    })
    .detach();
}

/// The content of a window that is as tall as its content: once laid out, the window is made as
/// tall as it (GPUI does not size a window by its content). The content must not depend on the
/// height of the window (no flex_1, no size_full). A height is asked for once: if Windows gives
/// another (e.g. held to the screen), it is not asked for again and again.
pub(crate) fn fit_height(content: impl IntoElement, window: &mut Window, cx: &mut App) -> Div {
    let asked = window.use_keyed_state("fit-height", cx, |_, _| Pixels::ZERO);
    div()
        .size_full()
        .bg(super::theme::window_background(cx))
        .child(content)
        .on_children_prepainted(move |bounds, window, cx| {
            let Some(content) = bounds.first() else {
                return;
            };
            let viewport = window.viewport_size();
            let height = content.size.height.ceil();
            if (height - viewport.height).abs() > px(1.) && (height - *asked.read(cx)).abs() > px(1.) {
                asked.update(cx, |asked, _| *asked = height);
                // Not while drawing: resizing sends WM_SIZE at once
                let handle = window.window_handle();
                let size = size(viewport.width, height);
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.resize(size));
                });
            }
        })
}

struct DialogView {
    message: Message,
    checked: bool,
    input: Option<Entity<InputState>>,
    sender: async_channel::Sender<Answer>,
    focus: FocusHandle,
    /// Of each button
    button_focus: Vec<FocusHandle>,
    _appearance: Subscription,
    _shown: Shown,
    _open: Open,
}

impl DialogView {
    fn answer(&mut self, button: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let _ = self.sender.try_send(Answer {
            button: Some(button),
            checked: self.checked,
            text,
        });
        window.remove_window();
    }
}

impl Render for DialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (icon, color) = match self.message.level {
            Level::Warning => (IconName::TriangleAlert, cx.theme().warning),
            Level::Error => (IconName::CircleX, cx.theme().danger),
            Level::Question => (IconName::Info, cx.theme().primary),
        };
        let buttons = self.message.buttons.iter().enumerate().map(|(i, label)| {
            let button = Button::new(("dialog-button", i))
                .track_focus(&self.button_focus[i])
                .label(label.clone())
                .min_w(px(88.))
                .on_click(cx.listener(move |this, _, window, cx| this.answer(i, window, cx)));
            if i == 0 { button.primary() } else { button }
        });
        let content = v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            // Enter: the button that has the focus (Tab), else the first (the binding comes before
            // the button)
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                let button = this.button_focus.iter().position(|focus| focus.is_focused(window)).unwrap_or(0);
                this.answer(button, window, cx)
            }))
            .on_action(cx.listener(|_, _: &Cancel, window, _| window.remove_window()))
            .w_full()
            .p_4()
            .gap_3()
            .bg(super::theme::window_background(cx))
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(Icon::new(icon).text_color(color).large())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().font_semibold().child(self.message.heading.clone()))
                            .when(!self.message.detail.is_empty(), |this| {
                                // A long one (a list of tasks or files) scrolls: the window and
                                // its buttons stay on the screen
                                this.child(
                                    div()
                                        .id("dialog-detail")
                                        .max_h(px(360.))
                                        .overflow_y_scroll()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(self.message.detail.clone()),
                                )
                            }),
                    ),
            )
            .when_some(self.input.as_ref(), |this, input| this.child(Input::new(input)))
            .when_some(self.message.check.as_ref(), |this, (label, _)| {
                this.child(
                    Checkbox::new("dialog-check")
                        .label(label.clone())
                        .checked(self.checked)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.checked = *checked;
                            cx.notify();
                        })),
                )
            })
            .child(h_flex().justify_end().gap_2().pt_2().children(buttons));
        fit_height(content, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{Shown, is_shown};

    #[test]
    fn a_dialog_is_shown_until_the_last_one_is_closed() {
        assert!(!is_shown());
        let first = Shown::new();
        let second = Shown::new();
        drop(first);
        assert!(is_shown());
        drop(second);
        assert!(!is_shown());
    }
}
