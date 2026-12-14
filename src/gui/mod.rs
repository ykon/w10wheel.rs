//! The windows of W10Wheel, on GPUI (gpui-kit): the settings, the remap settings and the dialogs

pub(crate) mod dialog;
mod fields;
mod lists;
pub(crate) mod remap;
pub(crate) mod settings;
mod windows_picker;

use gpui_kit::component::Theme;
use gpui_kit::{App, Window};

/// The theme of Windows (dark or light), and the cards of the settings a little lighter than the
/// background (the theme gives them its color: the cards would not be seen)
pub(crate) fn sync_theme(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    let theme = Theme::global_mut(cx);
    theme.tokens.group_box = theme.secondary.into();
}
