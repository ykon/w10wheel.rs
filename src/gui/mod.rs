//! The windows of W10Wheel, on GPUI (gpui-kit): the settings, the remap settings and the dialogs

pub(crate) mod dialog;
mod fields;
mod lists;
pub(crate) mod remap;
pub(crate) mod settings;
mod windows_picker;

use gpui_kit::component::Theme;
use gpui_kit::{App, Window};

/// The theme of Windows (dark or light), and the cards of the settings between the background and
/// the buttons (the theme gives them the color of the background, where they are not seen; the
/// color of the buttons would hide the buttons in them)
pub(crate) fn sync_theme(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    let theme = Theme::global_mut(cx);
    theme.tokens.group_box = theme.background.blend(theme.secondary.opacity(0.5)).into();
}
