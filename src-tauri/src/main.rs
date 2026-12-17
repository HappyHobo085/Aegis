#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Design notes: src-tauri/DESIGN-NOTES.md § src/main.rs

fn main() {
    app_lib::run();
}
