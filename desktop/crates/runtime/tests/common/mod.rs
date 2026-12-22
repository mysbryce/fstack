//! A team on stand-in CLIs: `claude`, `codex` and `agy` are copies of the `standin` program on a folder the runtime is told
//! to search first, answering from a script (see src/bin/standin.rs).

#![allow(dead_code)]

use fstack_core::{LogEntry, LogKind, SessionStatus, StreamEvent, Workspace, WorkspaceState};
use fstack_runtime::{Options, Runtime};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Awaits on a thread of the test's own, as the app awaits on its UI's executor: the runtime does not depend on the caller's.
pub fn block_on<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime")
        .block_on(f)
}

/// One launch of a stand-in CLI: which it was, its arguments, and the prompt it was given.
#[derive(Debug, Clone)]
pub struct Call {
    pub agent: String,
    pub args: Vec<String>,
    pub prompt: String,
}

pub struct Lab {
    pub dir: tempfile::TempDir,
    pub data: PathBuf,
    pub work: PathBuf,
    pub bin: PathBuf,
    pub rt: Option<Runtime>,
}

const AGENTS: [&str; 3] = ["claude", "codex", "agy"];

impl Lab {
    /// A folder to work in, one for the data and one for the stand-ins, answering `rules`.
    pub fn new(rules: Value) -> Lab {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (data, work, bin) = (dir.path().join("data"), dir.path().join("work"), dir.path().join("bin"));
        for d in [&data, &work, &bin, &dir.path().join("home")] {
            std::fs::create_dir_all(d).expect("a folder");
        }
        let standin = env!("CARGO_BIN_EXE_standin");
        for name in AGENTS {
            std::fs::copy(standin, bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))).expect("a stand-in");
        }
        let lab = Lab {
            dir,
            data,
            work,
            bin,
            rt: None,
        };
        lab.script(rules);
        lab
    }

    /// Replaces what the stand-ins answer.
    pub fn script(&self, rules: Value) {
        std::fs::write(self.bin.join("standin.json"), json!({ "rules": rules }).to_string()).expect("a script");
    }

    /// Starts the runtime on this lab's data folder, as the app does at launch.
    pub fn start(&mut self) {
        let options = Options {
            path: vec![self.bin.clone()],
            home: Some(self.dir.path().join("home")),
            ..Default::default()
        };
        self.rt = Some(Runtime::start(&self.data, options).expect("the runtime starts"));
    }

    pub fn rt(&self) -> &Runtime {
        self.rt.as_ref().expect("started")
    }

    /// Stops the runtime as the app does when it closes.
    pub fn stop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown();
        }
    }

    /// A workspace in the work folder: an orchestrator on claude, workers alpha (codex) and beta (agy), and what `extra`
    /// sets over that.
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
            .unwrap()
            .extend(extra.as_object().cloned().unwrap_or_default());
        self.rt().create(&body).expect("the workspace is made")
    }

    /// What a page that opened now would be shown.
    pub fn state(&self, id: &str) -> WorkspaceState {
        let mut events = self.rt().subscribe(id).expect("the workspace exists");
        match events.try_recv() {
            Ok(StreamEvent::Snapshot { state }) => *state,
            other => panic!("a stream starts with a snapshot, not {other:?}"),
        }
    }

    /// Every launch of a stand-in so far, oldest first.
    pub fn calls(&self) -> Vec<Call> {
        std::fs::read_to_string(self.bin.join("standin-calls.jsonl"))
            .unwrap_or_default()
            .lines()
            // A line a launch is still writing is not a call yet.
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .map(|v| Call {
                agent: v["as"].as_str().unwrap_or_default().into(),
                args: v["args"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default(),
                prompt: v["prompt"].as_str().unwrap_or_default().into(),
            })
            .collect()
    }

    /// The launches of one CLI.
    pub fn calls_of(&self, agent: &str) -> Vec<Call> {
        self.calls().into_iter().filter(|c| c.agent == agent).collect()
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

pub fn said<'a>(s: &'a WorkspaceState, from: &str, kind: LogKind) -> Vec<&'a LogEntry> {
    s.log.iter().filter(|e| e.from == from && e.kind == kind).collect()
}

/// The notices with this key.
pub fn notes<'a>(s: &'a WorkspaceState, key: &str) -> Vec<&'a LogEntry> {
    s.log.iter().filter(|e| e.key.as_deref() == Some(key)).collect()
}

pub fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn alive(pid: u32) -> bool {
    use sysinfo::{ProcessesToUpdate, System};
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]));
    system.process(sysinfo::Pid::from_u32(pid)).is_some()
}
