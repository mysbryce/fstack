//! Running git: no shell, no console window, no prompts or pagers, and a limit on what it may print and how long it
//! may take.

use crate::job::Job;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

/// External diff and textconv helpers off, so a repository's config cannot run a program.
const BASE: [&str; 6] = [
    "-c",
    "core.quotepath=off",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "diff.external=",
];
const MAX: usize = 8_000_000;
/// How long git's last words are waited for once it has ended.
const LAST_OUTPUT: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct Run {
    pub code: i32,
    pub out: String,
    /// What git wrote to stderr: why a command failed.
    pub err: String,
    /// There is no git to run.
    pub missing: bool,
    /// Output went past `max` bytes: `out` holds the first `max`.
    pub cut: bool,
}

/// A command that opens no console window, as `windowsHide` does for the Bun server: a window app has no console of
/// its own to give a child, so Windows would make one.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

/// Stops a process and everything it started: a CLI's tests and dev servers must not outlive its turn, nor a
/// language server the npm shim that started it.
pub async fn kill(pid: u32) {
    #[cfg(windows)]
    let (program, args) = (
        "taskkill",
        ["/pid".to_string(), pid.to_string(), "/T".into(), "/F".into()],
    );
    // shortcut: the CLI itself only, with no tree, since Windows is the first target; use a process group on unix.
    #[cfg(not(windows))]
    let (program, args) = ("kill", ["-TERM".to_string(), pid.to_string()]);
    let run = command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if let Err(err) = run.await {
        eprintln!("{program} failed: {err}");
    }
}

pub async fn git(cwd: &Path, args: &[&str]) -> Run {
    git_with(cwd, args, MAX, None).await
}

/// `max` bytes of output at most. `timeout` kills a command that hangs, such as a push waiting on the network.
pub async fn git_with(cwd: &Path, args: &[&str], max: usize, timeout: Option<Duration>) -> Run {
    let spawned = command("git")
        .args(BASE)
        .args(args)
        .current_dir(cwd)
        .env("GIT_EXTERNAL_DIFF", "")
        .env("GIT_PAGER", "cat")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Run {
                code: -1,
                missing: true,
                ..Run::default()
            };
        }
        Err(e) => {
            return Run {
                code: -1,
                err: e.to_string(),
                ..Run::default()
            };
        }
    };
    // Only a command that may be stopped: hooks and helpers of one that ends by itself are left alone.
    let job = timeout.map(|_| Job::new());
    if let Some(job) = &job {
        job.add(&child);
    }
    let (mut stdout, stderr) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let said = tokio::spawn(read_all(stderr));
    let mut out = Vec::new();
    let work = async {
        let cut = read_capped(&mut stdout, &mut out, max).await;
        if cut {
            let _ = child.start_kill();
        }
        (cut, child.wait().await)
    };
    let done = match timeout {
        Some(t) => tokio::time::timeout(t, work).await.ok(),
        None => Some(work.await),
    };
    let timed_out = done.is_none();
    if timed_out {
        // With its hooks and helpers, which would otherwise go on and hold its output open.
        if !job.is_some_and(|job| job.kill())
            && let Some(pid) = child.id()
        {
            kill(pid).await;
        }
        let _ = child.kill().await;
    }
    // What git wrote is there to read by now: only a process it left running can still hold the pipe open.
    let said = tokio::time::timeout(LAST_OUTPUT, said).await;
    let said = said.ok().and_then(Result::ok).unwrap_or_default();
    let mut err = String::from_utf8_lossy(&said).into_owned();
    let (cut, status) = done.unwrap_or((false, Ok(Default::default())));
    if cut {
        // A character the cut splits is dropped, as the limit is in bytes.
        out.truncate(max);
        return Run {
            out: lossy_whole_chars(&out),
            err,
            cut,
            ..Run::default()
        };
    }
    let mut code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
    if timed_out {
        err = format!(
            "{err}\ngit took longer than {} s and was stopped.",
            timeout.map_or(0, |t| t.as_secs())
        );
        if code == 0 {
            code = 1;
        }
    }
    Run {
        code,
        out: String::from_utf8_lossy(&out).into_owned(),
        err,
        ..Run::default()
    }
}

async fn read_all(mut from: impl AsyncRead + Unpin) -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = from.read_to_end(&mut buf).await;
    buf
}

/// Reads into `buf` until the end or past `max` bytes; true when it went past.
async fn read_capped(from: &mut (impl AsyncRead + Unpin), buf: &mut Vec<u8>, max: usize) -> bool {
    let mut chunk = vec![0; 1 << 16];
    loop {
        match from.read(&mut chunk).await {
            Ok(0) | Err(_) => return false,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
        if buf.len() > max {
            return true;
        }
    }
}

fn lossy_whole_chars(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Paths split into groups so each git command line stays well under Windows' 32,767-character limit.
pub fn chunks<S: AsRef<str>>(paths: &[S], max: usize) -> Vec<&[S]> {
    let (mut out, mut start, mut len) = (Vec::new(), 0, 0);
    for (i, p) in paths.iter().enumerate() {
        // +3: the space before it and quotes, when it needs them.
        let n = p.as_ref().encode_utf16().count() + 3;
        if i > start && len + n > max {
            out.push(&paths[start..i]);
            (start, len) = (i, 0);
        }
        len += n;
    }
    if start < paths.len() {
        out.push(&paths[start..]);
    }
    out
}

/// The default size of a group of paths on one command line.
pub const GROUP: usize = 16_000;

/// `head` then `tail`, as one argument list.
pub fn with<'a, S: AsRef<str>>(head: &[&'a str], tail: &'a [S]) -> Vec<&'a str> {
    head.iter().copied().chain(tail.iter().map(AsRef::as_ref)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_paths_stay_under_the_command_line_limit() {
        assert_eq!(chunks(&["a", "b", "c"], 8), [&["a", "b"][..], &["c"][..]]);
        assert!(chunks::<&str>(&[], 8).is_empty());
        let long: Vec<String> = (0..1000).map(|i| format!("{}{i}.txt", "x".repeat(36))).collect();
        assert!(chunks(&long, GROUP).iter().all(|c| c.join("   ").len() < 20_000));
        assert_eq!(chunks(&long, GROUP).iter().map(|c| c.len()).sum::<usize>(), 1000);
    }

    #[tokio::test]
    async fn a_cut_keeps_whole_characters_and_a_failure_says_why() {
        let dir = tempfile::tempdir().unwrap();
        // 3 bytes a letter: a cut at 4 bytes lands inside the second.
        let r = git_with(dir.path(), &["-c", "user.name=ภาษาไทย", "config", "user.name"], 4, None).await;
        assert!(r.cut && r.code == 0 && r.out == "ภ");
        let r = git(dir.path(), &["no-such-command"]).await;
        assert!(r.code != 0 && !r.err.is_empty() && !r.missing);
    }

    #[test]
    fn a_timeout_stops_git_and_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let hang = ["-c", "alias.hang=!sleep 60", "hang"];
        let from = std::time::Instant::now();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let r = rt.block_on(git_with(dir.path(), &hang, MAX, Some(Duration::from_millis(300))));
        assert!(r.code != 0 && r.err.contains("took longer than 0 s"));
        // Waits for the read of git's output, which goes on for as long as a process holds it.
        drop(rt);
        assert!(from.elapsed() < Duration::from_secs(30), "`sleep` is still running");
    }
}
