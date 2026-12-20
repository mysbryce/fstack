// A release build is a window app with no console; a debug build keeps it for logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    fstack_app::run();
}
