// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--course-audio-worker"))
    {
        let success =
            std::env::args_os().count() == 2 && ccie_terminal_lib::courses::audio_worker::run();
        std::process::exit(if success { 0 } else { 1 });
    }
    ccie_terminal_lib::run();
}
