//! The colors of the windows: those of Windows 11 (WinUI, the Settings app), dark or light, with the
//! accent color chosen in Windows

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{App, Hsla, Window, black, rgb, rgba, white};
use windows::UI::ViewManagement::{UIColorType, UISettings};

/// The colors of Windows, as they are now (dark or light, the accent color)
pub(crate) fn sync_theme(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    Theme::update(cx, |theme| {
        let dark = theme.is_dark();
        set_colors(theme, &Palette::new(dark), accent_color(dark));
    });
}

/// The background of the windows. Not that of the theme, which is the one of the boxes in light
/// (the inputs, the outlined buttons).
pub(crate) fn window_background(cx: &App) -> Hsla {
    cx.theme().sidebar
}

/// The colors of WinUI (Common_themeresources_any.xaml), the translucent ones of a surface or a
/// text as they are seen on the window or a card
struct Palette {
    /// SolidBackgroundFillColorBase
    window: Hsla,
    /// CardBackgroundFillColorDefault
    card: Hsla,
    /// The boxes: the inputs, the lists
    field: Hsla,
    /// The edge of the buttons and the boxes; in dark, gpui-component fills the boxes with it too,
    /// translucent
    field_border: Hsla,
    /// DividerStrokeColorDefault
    divider: Hsla,
    /// The menus and the tooltips
    flyout: Hsla,
    /// TextFillColorPrimary, TextFillColorSecondary
    text: Hsla,
    text_secondary: Hsla,
    /// ControlFillColorDefault, Secondary (hover), Tertiary (pressed)
    control: Hsla,
    control_hover: Hsla,
    control_active: Hsla,
    /// SubtleFillColorSecondary: an item under the mouse, or the one chosen
    subtle: Hsla,
    scrollbar: Hsla,
    /// TextOnAccentFillColorPrimary
    on_accent: Hsla,
    /// SystemFillColorCaution, SystemFillColorCritical
    caution: Hsla,
    critical: Hsla,
}

impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                window: rgb(0x202020).into(),
                card: rgb(0x2b2b2b).into(),
                field: rgb(0x1e1e1e).into(),
                field_border: rgb(0x454545).into(),
                divider: rgb(0x333333).into(),
                flyout: rgb(0x2c2c2c).into(),
                text: white(),
                text_secondary: rgb(0xcfcfcf).into(),
                control: rgba(0xffffff0f).into(),
                control_hover: rgba(0xffffff15).into(),
                control_active: rgba(0xffffff08).into(),
                subtle: rgba(0xffffff0f).into(),
                scrollbar: rgb(0x9a9a9a).into(),
                on_accent: black(),
                caution: rgb(0xfce100).into(),
                critical: rgb(0xff99a4).into(),
            }
        } else {
            Self {
                window: rgb(0xf3f3f3).into(),
                card: rgb(0xfbfbfb).into(),
                field: white(),
                field_border: rgb(0xd6d6d6).into(),
                divider: rgb(0xe5e5e5).into(),
                flyout: rgb(0xf9f9f9).into(),
                text: rgb(0x1b1b1b).into(),
                text_secondary: rgb(0x5f5f5f).into(),
                control: rgb(0xfefefe).into(),
                control_hover: rgb(0xf6f6f6).into(),
                control_active: rgb(0xf5f5f5).into(),
                subtle: rgba(0x0000000a).into(),
                scrollbar: rgb(0x8a8a8a).into(),
                on_accent: white(),
                caution: rgb(0x9d5d00).into(),
                critical: rgb(0xc42b1c).into(),
            }
        }
    }
}

/// The accent color of Windows as WinUI fills the controls with it: lighter in dark, darker in
/// light; that of the blue of Windows if it is not known
fn accent_color(dark: bool) -> Hsla {
    let (kind, default) = if dark {
        (UIColorType::AccentLight2, 0x4cc2ff)
    } else {
        (UIColorType::AccentDark1, 0x0067c0)
    };
    let hex = UISettings::new()
        .and_then(|settings| settings.GetColorValue(kind))
        .map_or(default, |c| u32::from_be_bytes([0, c.R, c.G, c.B]));
    rgb(hex).into()
}

fn set_colors(theme: &mut Theme, p: &Palette, accent: Hsla) {
    theme.background = p.field;
    theme.foreground = p.text;
    theme.muted_foreground = p.text_secondary;
    theme.border = p.divider;
    theme.input = p.field_border;

    theme.sidebar = p.window;
    theme.sidebar_border = p.divider;
    theme.sidebar_foreground = p.text;
    theme.sidebar_accent = p.subtle;
    theme.sidebar_accent_foreground = p.text;
    theme.group_box = p.card;
    theme.group_box_foreground = p.text;
    theme.popover = p.flyout;
    theme.popover_foreground = p.text;

    theme.button = p.control;
    theme.button_hover = p.control_hover;
    theme.button_active = p.control_active;
    theme.button_foreground = p.text;
    theme.secondary_foreground = p.text;
    // In dark, the ghost buttons under the mouse take half of it (gpui-component)
    theme.accent = if theme.is_dark() { p.subtle.alpha(p.subtle.a * 2.) } else { p.subtle };
    theme.accent_foreground = p.text;

    // As AccentFillColorSecondary (hover) and Tertiary (pressed)
    let (hover, active) = (accent.opacity(0.9), accent.opacity(0.8));
    theme.primary = accent;
    theme.primary_hover = hover;
    theme.primary_active = active;
    theme.primary_foreground = p.on_accent;
    theme.button_primary = accent;
    theme.button_primary_hover = hover;
    theme.button_primary_active = active;
    theme.button_primary_foreground = p.on_accent;
    theme.ring = accent;
    theme.drag_border = accent;
    theme.caret = p.text;
    theme.selection = accent.opacity(0.4);
    theme.link = accent;
    theme.link_hover = hover;
    theme.link_active = active;

    theme.list_hover = p.subtle;
    theme.list_active = accent.opacity(0.25);
    theme.scrollbar_thumb = p.scrollbar.opacity(0.8);
    theme.scrollbar_thumb_hover = p.scrollbar;

    theme.warning = p.caution;
    theme.danger = p.critical;
}
