//! `fstack update --check` and `fstack update --apply`: the updater without a window, for the headless checks of an update
//! (`desktop/tools/update-e2e.ts`).
//!
//! shortcut: this process has no runtime, so `--apply` cannot see a turn another fstack is running; the app's own update
//! asks its runtime. Fine for a test path, so keep it out of the UI.

use crate::{UpdateError, Updater};
use fstack_core::Locale;
use std::process::ExitCode;

/// `args` are what follows `update`. `--check` prints the notice's data as one line of JSON. `--apply` updates and starts
/// the new program with `update --check`, so its output shows which version came back.
pub fn main(args: &[String]) -> ExitCode {
    // What the last update left beside the program.
    crate::cleanup();
    let updater = Updater::new();
    match args.first().map(String::as_str) {
        Some("--check") => {
            let info = updater.info(Locale::En, false);
            println!("{}", serde_json::to_string(&info).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Some("--apply") => {
            let applied = match updater.apply(|| false) {
                Ok(applied) => applied,
                Err(err) => return fail(&err),
            };
            println!("updated to {}", applied.version);
            match applied.restart(&["update".to_owned(), "--check".to_owned()]) {
                Err(err) => fail(&err),
                Ok(never) => match never {},
            }
        }
        _ => {
            eprintln!("usage: fstack update --check | --apply");
            ExitCode::from(2)
        }
    }
}

fn fail(err: &UpdateError) -> ExitCode {
    eprintln!("error {}: {err}", err.key);
    ExitCode::FAILURE
}
