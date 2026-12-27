#![windows_subsystem = "windows"]
#![allow(non_snake_case)]

mod app;
mod apps;
mod cursor;
mod gui;
mod host;
mod tray_menu;
mod win;

fn main() -> std::process::ExitCode {
    app::main()
}
