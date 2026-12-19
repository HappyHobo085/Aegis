// Design notes: src-tauri/DESIGN-NOTES.md § src/main.rs
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    app_lib::run();
}
