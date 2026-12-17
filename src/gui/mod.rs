//! The windows of W10Wheel, on GPUI (gpui-kit): the settings, the remap settings and the dialogs

mod custom_table;
pub(crate) mod dialog;
mod fields;
mod lists;
pub(crate) mod remap;
pub(crate) mod settings;
mod switch;
mod theme;
mod windows_picker;

pub(crate) use theme::sync_theme;
