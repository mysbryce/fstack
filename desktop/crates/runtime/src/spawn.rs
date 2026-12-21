//! Running a CLI: where it is found, what it inherits, the fgraph command beside it and how its tree is stopped.

use crate::state::{Options, Shared};
use fstack_agents::cli::Command as CliCommand;
use fstack_agents::cli::agy_models_command;
use fstack_core::{AgentCatalog, AgentKind, Catalog};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

// Set by the Claude Code session that may have launched this app; a child claude must not inherit them.
const PARENT_ENV_KEYS: [&str; 10] = [
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_PROJECT_DIR",
    "CLAUDE_PLUGIN_ROOT",
    "CLAUDE_PLUGIN_DATA",
];

/// Commands fstack puts first on its sessions' PATH.
pub fn bin_dir(data: &Path) -> PathBuf {
    data.join("bin")
}

/// The folders a session finds commands in: fstack's own, the ones the app was told of, then the PATH it started with
/// (unless the app was told to keep to its own).
fn search_path(data: &Path, options: &Options) -> OsString {
    let Options { path, isolated, .. } = options;
    let mut dirs = vec![bin_dir(data)];
    dirs.extend(path.iter().cloned());
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    if !isolated {
        dirs.extend(std::env::split_paths(&inherited));
    }
    std::env::join_paths(dirs).unwrap_or(inherited)
}

/// A command to run in `cwd` as a session runs its CLI: hidden, without the launching session's variables, with
/// fgraph first on the PATH and the folder it works on in `FSTACK_CWD`. `.cmd` and `.bat` shims are found as well as
/// `.exe`: `Command::new` alone finds only the latter.
pub fn command(shared: &Shared, bin: &str, cwd: &Path) -> io::Result<Command> {
    let path = search_path(&shared.data, &shared.options);
    let program = which::which_in(bin, Some(&path), cwd).map_err(|_| {
        io::Error::new(
            io::ErrorKind::NotFound,
            // Bun's own words for it, which the page shows.
            format!("Executable not found in $PATH: \"{bin}\""),
        )
    })?;
    let mut c = fstack_folder::exec::command(program);
    for key in PARENT_ENV_KEYS {
        c.env_remove(key);
    }
    c.env("PATH", path)
        .env("FSTACK_CWD", cwd)
        .env("FSTACK_DATA", &shared.data)
        .current_dir(cwd);
    Ok(c)
}

/// Stops a process and everything it started: a CLI's tests and dev servers must not outlive its turn.
pub async fn kill(pid: u32) {
    #[cfg(windows)]
    let (program, args) = (
        "taskkill",
        ["/pid".to_string(), pid.to_string(), "/T".into(), "/F".into()],
    );
    // shortcut: the CLI itself only, with no tree, since Windows is the first target; use a process group on unix.
    #[cfg(not(windows))]
    let (program, args) = ("kill", ["-TERM".to_string(), pid.to_string()]);
    let run = fstack_folder::exec::command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if let Err(err) = run.await {
        eprintln!("{program} failed: {err}");
    }
}

pub fn kill_tree(shared: &Shared, pid: u32) {
    shared.handle.spawn(kill(pid));
}

/// What a command prints on stdout, within `limit`.
async fn output_of(shared: &Shared, cmd: &CliCommand, limit: Duration) -> io::Result<String> {
    let mut c = command(shared, &cmd.bin, &std::env::current_dir().unwrap_or_default())?;
    let child = c
        .args(&cmd.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let out = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "timed out"))??;
    if !out.status.success() {
        eprintln!("{} ended with {}", cmd.bin, out.status);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The CLIs' model lists load once; the api agent's follow Settings.
pub async fn get_catalog(shared: &Arc<Shared>) -> Catalog {
    let lists = shared
        .catalog
        .get_or_init(|| async {
            let codex = fstack_agents::cli::codex_catalog(&shared.home());
            let agy = match output_of(shared, &agy_models_command(), Duration::from_secs(30)).await {
                Ok(out) => out,
                Err(err) => {
                    eprintln!("agy model list unavailable: {err}");
                    String::new()
                }
            };
            [
                fstack_agents::cli::claude_catalog(),
                codex,
                fstack_agents::cli::agy_models(&agy),
            ]
        })
        .await;
    shared.with_api(lists)
}

impl Shared {
    /// The user's home folder.
    pub fn home(&self) -> PathBuf {
        self.options.home.clone().or_else(dirs::home_dir).unwrap_or_default()
    }

    /// The catalog once it has loaded, for checks that cannot wait for it.
    pub fn catalog_now(&self) -> Option<Catalog> {
        self.catalog.get().map(|lists| self.with_api(lists))
    }

    fn with_api(&self, lists: &[AgentCatalog; 3]) -> Catalog {
        let [claude, codex, agy] = lists.clone();
        let api = fstack_api::api_catalog(&self.data).unwrap_or(AgentCatalog {
            models: vec![],
            efforts: vec![],
        });
        [
            (AgentKind::Claude, claude),
            (AgentKind::Codex, codex),
            (AgentKind::Agy, agy),
            (AgentKind::Api, api),
        ]
        .into_iter()
        .collect()
    }
}

/// `fgraph` for the sessions' PATH: a script for sh and bash, a .cmd for PowerShell and cmd. They run `fgraph.exe` beside
/// the app (`exe`): a console program, so a shell waits for it and reads what it prints (the app itself is a window
/// program, and a shell neither waits for one nor gives it a console). Without that file, as in a debug build, they run
/// the app's own `fgraph` subcommand.
pub fn write_shims(data: &Path, exe: &Path) -> io::Result<()> {
    let dir = bin_dir(data);
    std::fs::create_dir_all(&dir)?;
    let console = exe.with_file_name(if cfg!(windows) { "fgraph.exe" } else { "fgraph" });
    let (program, arg) = if console.exists() {
        (console.as_path(), "")
    } else {
        (exe, " fgraph")
    };
    let quoted = program.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
    let script = dir.join("fgraph");
    std::fs::write(&script, format!("#!/bin/sh\nexec '{quoted}'{arg} \"$@\"\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
    }
    let program = program.to_string_lossy().replace('%', "%%");
    std::fs::write(dir.join("fgraph.cmd"), format!("@\"{program}\"{arg} %*\r\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fgraph_command_runs_the_console_program_beside_the_app_or_else_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let app = dir.path().join("it's app.exe");
        let console = dir.path().join(if cfg!(windows) { "fgraph.exe" } else { "fgraph" });

        write_shims(&data, &app).unwrap();
        let sh = std::fs::read_to_string(data.join("bin/fgraph")).unwrap();
        assert!(
            sh.starts_with("#!/bin/sh\nexec '") && sh.contains("it'\\''s app.exe' fgraph \"$@\""),
            "{sh}"
        );
        let cmd = std::fs::read_to_string(data.join("bin/fgraph.cmd")).unwrap();
        assert!(cmd.ends_with("app.exe\" fgraph %*\r\n"), "{cmd}");

        std::fs::write(&console, "").unwrap();
        write_shims(&data, &app).unwrap();
        let sh = std::fs::read_to_string(data.join("bin/fgraph")).unwrap();
        assert!(
            sh.contains(&format!("fgraph{} \"$@\"", if cfg!(windows) { ".exe'" } else { "'" })),
            "{sh}"
        );
        let cmd = std::fs::read_to_string(data.join("bin/fgraph.cmd")).unwrap();
        assert!(
            cmd.ends_with(&format!("{}\" %*\r\n", console.file_name().unwrap().to_string_lossy())),
            "{cmd}"
        );
    }

    #[test]
    fn an_isolated_search_leaves_out_the_machines_path() {
        let mut options = Options {
            path: vec!["one".into()],
            ..Default::default()
        };
        let folders = |o: &Options| std::env::split_paths(&search_path(Path::new("data"), o)).count();
        assert!(folders(&options) > 2, "the machine's PATH comes after fstack's folders");
        options.isolated = true;
        assert_eq!(folders(&options), 2);
    }
}
