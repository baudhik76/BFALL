#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "desktop/mic.rs"]
mod mic;
#[cfg(windows)]
#[path = "desktop/ui.rs"]
mod ui;
#[cfg(windows)]
#[path = "desktop/worker.rs"]
mod worker;

#[cfg(windows)]
fn main() {
    if let Err(error) = ui::run() {
        ui::startup_error(&error.to_string());
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("BFALL Desktop runs on Windows.");
    std::process::exit(2);
}
