//! A team on stand-in CLIs for tests of the views: `claude`, `codex` and `agy` are copies of the `standin` program of
//! `fstack-runtime` (src/bin/standin.rs), answering from a script, so a view can be driven the way a person drives it and
//! what it did read off the runtime's own state. The runtime's tests do the same without a window (tests/common/mod.rs).
//!
//! Everything here waits in real time on the runtime's threads (polling every 20 ms, 30 s at most): GPUI's test clock only
//! moves when `pump` moves it, and the runtime's threads must never wake a GPUI task (its test scheduler aborts on that).

use crate::backend::Env;
use crate::prefs::{self, Prefs};
use fstack_core::{Locale, SessionStatus, StreamEvent, Workspace, WorkspaceState};
use fstack_runtime::Options;
use gpui_kit::TestAppContext;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, Instant};

/// The app's globals for a test window, in English whatever the system speaks, and a scheduler that lets a view wait on a
/// timer (`pump` moves it).
pub fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::init(cx);
        prefs::init(
            Prefs {
                locale: Locale::En,
                ..Prefs::default()
            },
            None,
            cx,
        );
    });
    cx.executor().allow_parking();
}

/// Lets time pass for a view that waits on a runtime call (`backend::Answer`): moves GPUI's clock a little, runs what that
/// made ready, and looks at `until`, for at most 30 s of real time. Says `what` was waited for when it never came.
pub fn pump(cx: &mut TestAppContext, what: &str, mut until: impl FnMut(&mut TestAppContext) -> bool) {
    let start = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(25));
        cx.run_until_parked();
        if until(cx) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "waited 30 s for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Shutting a runtime down stops the language servers of the whole process: a test that does so holds this to write, and
/// one that completes code holds it to read.
pub static SERVERS: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

/// Where `cargo` puts a `[[bin]]` of the workspace: the standin is the runtime's, and `cargo test -p fstack-app` does not
/// build it on its own.
fn standin() -> PathBuf {
    static BUILT: Once = Once::new();
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
    let exe = target
        .join(profile)
        .join(format!("standin{}", std::env::consts::EXE_SUFFIX));
    BUILT.call_once(|| {
        if exe.exists() {
            return;
        }
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut build = std::process::Command::new(cargo);
        build.args(["build", "-p", "fstack-runtime", "--bin", "standin"]);
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        assert!(build.status().is_ok_and(|s| s.success()), "the standin did not build");
    });
    assert!(exe.exists(), "no standin at {}", exe.display());
    exe
}

/// A folder to work in, one for the data and one for the stand-ins, and the runtime on them.
pub struct Lab {
    _dir: tempfile::TempDir,
    pub work: PathBuf,
    pub bin: PathBuf,
    pub env: Env,
}

impl Lab {
    /// Answers `rules` (the standin's own format: `for`, `match`, `reply`, `usage`, `times`, `delay_ms`, `hang`, `error`,
    /// `stderr`, `exit`, `stdout`, `child`, `chunks` with `chunk_ms`). A prompt no rule fits is answered "ok".
    pub fn new(rules: Value) -> Lab {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (data, work, bin, home) = (
            dir.path().join("data"),
            dir.path().join("work"),
            dir.path().join("bin"),
            dir.path().join("home"),
        );
        for d in [&data, &work, &bin, &home] {
            std::fs::create_dir_all(d).expect("a folder");
        }
        let standin = standin();
        for name in ["claude", "codex", "agy"] {
            std::fs::copy(&standin, bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))).expect("a stand-in");
        }
        let mut env = Env::with(
            data,
            Options {
                path: vec![bin.clone()],
                home: Some(home),
                ..Default::default()
            },
        )
        .expect("the runtime starts");
        env.updater = std::sync::Arc::new(fstack_updater::Updater::with(
            crate::backend::NOWHERE,
            fstack_updater::VERSION,
        ));
        let lab = Lab {
            env,
            _dir: dir,
            work,
            bin,
        };
        lab.script(rules);
        lab
    }

    /// Replaces what the stand-ins answer, from the next run on.
    pub fn script(&self, rules: Value) {
        std::fs::write(self.bin.join("standin.json"), json!({ "rules": rules }).to_string()).expect("a script");
    }

    /// A workspace in the work folder: an orchestrator on claude, workers alpha (codex) and beta (agy), permission `edit`,
    /// and what `extra` sets over that.
    pub fn create(&self, extra: Value) -> Workspace {
        let mut body = json!({
            "name": "team",
            "cwd": self.work,
            "permission": "edit",
            "orchestrator": { "agent": "claude", "model": "", "effort": "" },
            "roster": [
                { "name": "alpha", "agent": "codex", "model": "", "effort": "" },
                { "name": "beta", "agent": "agy", "model": "", "effort": "" },
            ],
        });
        body.as_object_mut()
            .expect("an object")
            .extend(extra.as_object().cloned().unwrap_or_default());
        self.env.runtime.create(&body).expect("the workspace is made")
    }

    /// What a page that opened now would be shown.
    pub fn state(&self, id: &str) -> WorkspaceState {
        let mut events = crate::backend::subscribe(&self.env, id).expect("the workspace exists");
        match events.try_recv() {
            Ok(StreamEvent::Snapshot { state }) => *state,
            other => panic!("a stream starts with a snapshot, not {other:?}"),
        }
    }

    /// Waits for `until` to hold, and says what the workspace looked like when it did not within 30 s.
    pub fn wait(&self, id: &str, what: &str, until: impl Fn(&WorkspaceState) -> bool) -> WorkspaceState {
        let start = Instant::now();
        loop {
            let state = self.state(id);
            if until(&state) {
                return state;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "waited 30 s for {what}:\n{}",
                show(&state)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until no session runs or has anything queued.
    pub fn settle(&self, id: &str) -> WorkspaceState {
        // Idle at once is not settled: the first message may not have been taken yet.
        std::thread::sleep(Duration::from_millis(100));
        self.wait(id, "the team to settle", |s| {
            s.sessions
                .iter()
                .all(|x| x.status != SessionStatus::Running && x.queued == 0)
        })
    }

    /// Waits until the stand-in has started its `n`th rule: a hanging CLI is killed only once it runs.
    pub fn started(&self, n: usize) {
        let marker = self.bin.join(format!("standin-{n}.used"));
        let start = Instant::now();
        while !marker.exists() {
            assert!(start.elapsed() < Duration::from_secs(10), "the CLI did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A worker has a session only once the orchestrator has dispatched to it: this has it call both, and returns how many
    /// log entries that took, for a test to count past. Needs the rules of `meeting` first in the script.
    pub fn meet(&self, id: &str) -> usize {
        crate::backend::send(&self.env, id, "orchestrator", MEET, None, false).expect("the orchestrator takes it");
        self.wait(id, "both workers to have met", |s| {
            ["alpha", "beta"].iter().all(|n| {
                s.sessions
                    .iter()
                    .any(|x| x.name == *n && x.status != SessionStatus::Running && x.queued == 0)
            })
        });
        self.settle(id).log.len()
    }
}

impl Drop for Lab {
    /// Ends every CLI still running: a test that hangs one must not leave it behind.
    fn drop(&mut self) {
        for w in crate::backend::workspaces(&self.env) {
            let _ = crate::backend::stop(&self.env, &w.id, None);
        }
    }
}

/// The log, one line an entry, for a failed wait.
pub fn show(s: &WorkspaceState) -> String {
    let sessions: Vec<String> = s
        .sessions
        .iter()
        .map(|x| format!("{} {:?} queued {}", x.name, x.status, x.queued))
        .collect();
    let log: Vec<String> = s
        .log
        .iter()
        .map(|e| format!("  {:?} {}: {}", e.kind, e.from, e.text.replace('\n', " / ")))
        .collect();
    format!("{}\n{}", sessions.join("; "), log.join("\n"))
}

/// What the user says to have the orchestrator call both workers (see `Lab::meet`).
const MEET: &str = "meet the team";

/// `rules` after the ones that let the orchestrator dispatch to alpha and beta, and the workers report.
pub fn meeting(rules: Value) -> Value {
    let call = "Calling them.\n<dispatch to=\"alpha\">\nGoal: Meet\nSay hello.\n</dispatch>\n<dispatch to=\"beta\">\nGoal: Meet\nSay hello.\n</dispatch>";
    let report = "Hello.\n<report status=\"done\">\nchanged: none.\n</report>";
    let mut all = vec![
        json!({ "for": "claude", "match": [format!("[from user]\n{MEET}")], "reply": call }),
        json!({ "for": "codex", "match": ["Goal: Meet"], "reply": report }),
        json!({ "for": "agy", "match": ["Goal: Meet"], "reply": report }),
        json!({ "for": "claude", "match": ["[from alpha]", "Hello."], "reply": "Met." }),
        json!({ "for": "claude", "match": ["[from beta]", "Hello."], "reply": "Met." }),
    ];
    all.extend(rules.as_array().cloned().unwrap_or_default());
    Value::Array(all)
}
