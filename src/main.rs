#![windows_subsystem = "windows"]
#![allow(non_snake_case)]

mod app;
mod apps;
mod cursor;
mod dialogs;
mod icons;
mod list_search;
mod remap_ui;
mod settings_ui;
mod theme;
mod ui_win32;
mod windows_dialog;

fn main() -> std::process::ExitCode {
    app::main()
}
