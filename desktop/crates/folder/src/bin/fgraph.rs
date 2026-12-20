//! `fgraph` as a console program of its own. The app is a window program: a shell neither waits for one nor gives it a
//! console, so the command sessions run beside it (`<data>/bin/fgraph`) is this program instead.

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    fstack_folder::fgraph::main(&args)
}
