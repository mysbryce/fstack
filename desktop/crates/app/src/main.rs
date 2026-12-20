// A release build is a window app with no console; a debug build keeps it for logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // The command sessions run to read and keep the code graph.
        Some("fgraph") => fstack_folder::fgraph::main(&args[1..]),
        // The runtime launches `fstack api-turn` for each turn of the api agent, so no window opens for it.
        Some("api-turn") => ExitCode::from(fstack_api::run() as u8),
        // The updater without a window, for the headless checks of an update.
        Some("update") => fstack_updater::main(&args[1..]),
        _ => {
            fstack_app::run();
            ExitCode::SUCCESS
        }
    }
}
