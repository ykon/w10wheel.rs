//! The windows of W10Wheel, on GPUI (gpui-kit): the settings, the remap settings and the dialogs

pub(crate) mod custom_table;
pub(crate) mod dialog;
mod fields;
pub(crate) mod lists;
mod program_details;
pub(crate) mod remap;
mod selection;
pub(crate) mod settings;
mod switch;
mod theme;
pub(crate) mod windows_picker;

pub(crate) use theme::sync_theme;
