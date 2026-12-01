#![windows_subsystem = "windows"]
#![allow(non_snake_case)]

mod app;
// Used by the settings dialog from the next steps of the port (the list, and Add from Window)
#[allow(dead_code)]
mod apps;
mod cursor;
mod dialogs;
mod icons;
mod list_search;
mod remap_ui;
mod settings_ui;
mod theme;
mod ui_win32;

fn main() -> std::process::ExitCode {
    app::main()
}
