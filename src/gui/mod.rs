//! The windows of W10Wheel, on GPUI (gpui-kit): the settings, those of the devices and the
//! dialogs

pub(crate) mod custom_table;
mod device_drafts;
pub(crate) mod devices;
pub(crate) mod dialog;
mod fields;
pub(crate) mod lists;
mod program_details;
mod selection;
pub(crate) mod settings;
mod switch;
mod theme;
pub(crate) mod windows_picker;

pub(crate) use theme::sync_theme;
