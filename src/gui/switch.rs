//! The toggle switch of Windows 11: filled with the accent color when on; an outline with a gray
//! thumb when off (the switch of gpui-component has one color of the thumb, and no outline)

use std::rc::Rc;

use gpui_kit::base::{Switch as BaseSwitch, SwitchThumb, SwitchTrack, spring};
use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

type OnClick = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct Switch {
    id: ElementId,
    /// Its name for the screen readers, also shown on its right if labeled
    name: SharedString,
    labeled: bool,
    checked: bool,
    disabled: bool,
    on_click: Option<OnClick>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            labeled: false,
            checked: false,
            disabled: false,
            on_click: None,
        }
    }

    /// Its name shown on its right
    pub fn labeled(mut self) -> Self {
        self.labeled = true;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }
}

fn by_mode(dark: u32, light: u32, cx: &App) -> Hsla {
    rgba(if cx.theme().is_dark() { dark } else { light }).into()
}

/// The colors of the track, its outline and the thumb (ToggleSwitch_themeresources.xaml of WinUI)
fn colors(checked: bool, disabled: bool, cx: &App) -> (Hsla, Hsla, Hsla) {
    let theme = cx.theme();
    let none = transparent_black();
    let by_mode = |dark, light| by_mode(dark, light, cx);
    match (checked, disabled) {
        (true, false) => (theme.primary, none, theme.primary_foreground),
        (true, true) => (by_mode(0xffffff28, 0x00000037), none, by_mode(0xffffff87, 0xffffffff)),
        (false, false) => (
            by_mode(0x00000019, 0x00000006),
            by_mode(0xffffff8b, 0x0000009c),
            by_mode(0xffffffc5, 0x0000009e),
        ),
        (false, true) => (none, by_mode(0xffffff28, 0x00000037), by_mode(0xffffff5d, 0x0000005c)),
    }
}

/// The colors of the track under the mouse, and pressed
fn track_feedback(checked: bool, cx: &App) -> (Hsla, Hsla) {
    if checked {
        (cx.theme().primary_hover, cx.theme().primary_active)
    } else {
        (by_mode(0xffffff0b, 0x0000000f, cx), by_mode(0xffffff12, 0x00000018, cx))
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let focus_visible = focus_handle.is_focused(window) && window.last_input_was_keyboard();
        let (track, outline, thumb) = colors(self.checked, self.disabled, cx);
        let (hover, active) = track_feedback(self.checked, cx);
        // The thumb, 4 px from the edges of the track (its outline included)
        let x = spring(
            (self.id.clone(), "thumb"),
            if self.checked { px(20.) } else { px(0.) },
            cx.theme().motion_tokens().spring_move,
            window,
            cx,
        );
        let text_color = if self.disabled { cx.theme().muted_foreground } else { cx.theme().foreground };
        BaseSwitch::new(self.id.clone())
            .checked(self.checked)
            .disabled(self.disabled)
            .accessibility_label(self.name.clone())
            .track_focus(&focus_handle)
            .when_some(self.on_click, |this, on_click| {
                this.on_change(move |next, _, window, cx| on_click(&next, window, cx))
            })
            .flex()
            .items_center()
            .gap_2()
            .when(self.disabled, |this| this.cursor_not_allowed())
            .child(
                SwitchTrack::new((self.id, "track"))
                    .checked(self.checked)
                    .disabled(self.disabled)
                    .relative()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .w(px(40.))
                    .h(px(20.))
                    .px(px(3.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(outline)
                    .bg(track)
                    .when(!self.disabled, |this| {
                        this.hover(|style| style.bg(hover)).active(|style| style.bg(active))
                    })
                    .when(focus_visible, |this| this.focus_ring_style(window, cx))
                    .child(SwitchThumb::new(self.checked).relative().left(x).size(px(12.)).rounded(px(6.)).bg(thumb)),
            )
            .when(self.labeled, |this| {
                this.child(div().min_w_0().text_sm().text_color(text_color).child(self.name))
            })
    }
}
