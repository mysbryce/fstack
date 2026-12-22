//! The team on stand-in CLIs: who talks to whom, and what the runtime writes down.

mod common;

use common::{Lab, block_on, notes, said};
use fstack_core::{LogKind, Outcome, SessionStatus, TaskStatus};
use serde_json::json;

const DISPATCH: &str = "Sending it to alpha.\n<dispatch to=\"alpha\">\nGoal: Write it\nWrite the thing.\n</dispatch>";
const REPORT: &str = "Wrote it.\n<report status=\"done\">\nchanged: thing.txt\n</report>";

fn round_trip() -> serde_json::Value {
    json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": DISPATCH, "usage": [100, 60, 20] },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"], "reply": REPORT, "usage": [50, 0, 10] },
        { "for": "claude", "match": ["[from alpha]"], "reply": "All done: the thing is written.", "usage": [120, 100, 8] },
    ])
}

#[test]
fn an_orchestrator_dispatches_a_worker_reports_and_the_orchestrator_answers() {
    let mut lab = Lab::new(round_trip());
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let s = lab.settle(&ws.id);

    let texts: Vec<(LogKind, &str, &str)> = s
        .log
        .iter()
        .filter(|e| e.kind != LogKind::Notice)
        .map(|e| (e.kind, e.from.as_str(), e.to.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(
        texts,
        [
            (LogKind::Message, "user", "orchestrator"),
            (LogKind::Reply, "orchestrator", ""),
            (LogKind::Message, "orchestrator", "alpha"),
            (LogKind::Reply, "alpha", ""),
            (LogKind::Message, "alpha", "orchestrator"),
            (LogKind::Reply, "orchestrator", ""),
        ],
        "{}",
        common::show(&s)
    );
    // The blocks are not what the user reads: the reply keeps its prose, and the report sits beside it.
    assert_eq!(said(&s, "orchestrator", LogKind::Reply)[0].text, "Sending it to alpha.");
    let report = said(&s, "alpha", LogKind::Reply)[0]
        .report
        .clone()
        .expect("the report is kept");
    assert!(report.body.contains("thing.txt"));
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply)[1].text,
        "All done: the thing is written."
    );

    let outcomes: Vec<(&str, Outcome)> = s.turns.iter().map(|t| (t.session.as_str(), t.outcome)).collect();
    assert_eq!(
        outcomes,
        [
            ("orchestrator", Outcome::Ok),
            ("alpha", Outcome::Done),
            ("orchestrator", Outcome::Ok)
        ]
    );
    // Each turn's own tokens, and what the sessions add up to.
    assert_eq!((s.turns[0].input, s.turns[0].cached, s.turns[0].output), (100, 60, 20));
    let lead = s.sessions.iter().find(|x| x.name == "orchestrator").unwrap();
    assert_eq!((lead.usage.input, lead.usage.output), (220, 28));
    assert!(s.sessions.iter().all(|x| x.status == SessionStatus::Idle));

    // The dispatch's Goal line titles the worker's task; the report settles it.
    let task = &s.board.tasks[0];
    assert_eq!(
        (task.title.as_str(), task.owner.as_str(), task.status),
        ("Write it", "alpha", TaskStatus::Done)
    );
    lab.stop();
}

#[test]
fn a_batch_held_for_review_runs_only_when_approved() {
    let mut lab = Lab::new(round_trip());
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let held = lab.wait(&ws.id, "a batch held for review", |s| s.review.is_some());
    let review = held.review.unwrap();
    assert_eq!(
        (review.dispatches.len(), review.dispatches[0].to.as_str()),
        (1, "alpha")
    );
    assert!(review.dispatches[0].effective.is_new);
    assert_eq!(notes(&lab.settle(&ws.id), "note.reviewWaiting").len(), 1);
    // Held: the worker has not been started.
    assert_eq!(lab.state(&ws.id).sessions.len(), 1);

    // A card for another batch is no decision for this one.
    assert!(!block_on(lab.rt().review(&ws.id, review.id + 1, true, "")).unwrap());
    assert!(block_on(lab.rt().review(&ws.id, review.id, true, "")).unwrap());
    let s = lab.settle(&ws.id);
    assert!(s.review.is_none());
    assert_eq!(s.turns.len(), 3, "{}", common::show(&s));
    assert_eq!(notes(&s, "note.reviewApproved").len(), 1);
    // Deciding twice is a no-op.
    assert!(!block_on(lab.rt().review(&ws.id, review.id, true, "")).unwrap());
    lab.stop();
}

#[test]
fn a_rejected_batch_tells_the_orchestrator_and_starts_nothing() {
    let mut script = round_trip().as_array().unwrap().clone();
    script.push(json!({ "for": "claude", "match": ["The user rejected your last batch"], "reply": "Understood." }));
    let mut lab = Lab::new(json!(script));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let review = lab
        .wait(&ws.id, "a batch held for review", |s| s.review.is_some())
        .review
        .unwrap();
    assert!(block_on(lab.rt().review(&ws.id, review.id, false, "do it later")).unwrap());
    let s = lab.settle(&ws.id);
    assert_eq!(notes(&s, "note.reviewRejected").len(), 1);
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply).last().unwrap().text,
        "Understood."
    );
    assert!(s.log.iter().any(|e| e.text.contains("Their note: do it later")));
    assert_eq!(s.sessions.len(), 1);
    lab.stop();
}

#[test]
fn a_failed_turn_waits_and_runs_again() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nhello"], "times": 1, "error": "Rate limit reached. Retry-After: 1" },
        { "for": "claude", "match": ["[from user]\nhello"], "reply": "Hi." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    // A limit that lifts within two minutes is waited out, not handed over: the shortest wait is five seconds.
    let waiting = lab.wait(&ws.id, "a retry to be scheduled", |s| s.sessions[0].retry.is_some());
    assert_eq!(notes(&waiting, "note.retry").len(), 1, "{}", common::show(&waiting));
    let s = lab.settle(&ws.id);
    let outcomes: Vec<Outcome> = s.turns.iter().map(|t| t.outcome).collect();
    assert_eq!(outcomes, [Outcome::Retry, Outcome::Ok]);
    assert_eq!(said(&s, "orchestrator", LogKind::Reply)[0].text, "Hi.");
    assert!(s.sessions[0].retry.is_none() && s.sessions[0].error.is_none());
    lab.stop();
}

#[test]
fn an_orchestrator_that_cannot_run_moves_to_its_fallback() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "error": "Invalid API key. Please run /login" },
        { "for": "codex", "match": ["[from user]\nhello"], "reply": "Hi from codex." },
    ]));
    lab.start();
    let ws = lab.create(json!({ "fallbacks": [{ "agent": "codex", "model": "", "effort": "" }] }));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    let s = lab.settle(&ws.id);
    let lead = &s.sessions[0];
    assert_eq!(
        (lead.agent, lead.fallback),
        (fstack_core::AgentKind::Codex, 1),
        "{}",
        common::show(&s)
    );
    assert_eq!(notes(&s, "note.toFallback").len(), 1);
    assert_eq!(said(&s, "orchestrator", LogKind::Reply)[0].text, "Hi from codex.");
    // The failed turn is on the record, and the user message was not sent twice.
    let outcomes: Vec<Outcome> = s.turns.iter().map(|t| t.outcome).collect();
    assert_eq!(outcomes, [Outcome::Retry, Outcome::Ok]);
    assert_eq!(s.log.iter().filter(|e| e.kind == LogKind::Message).count(), 1);
    // Back on the primary when the user says so.
    lab.rt().use_primary(&ws.id).unwrap();
    assert_eq!(lab.state(&ws.id).sessions[0].agent, fstack_core::AgentKind::Claude);
    lab.stop();
}

fn hanging_worker(extra: serde_json::Value) -> serde_json::Value {
    let mut rules = vec![
        json!({ "for": "claude", "match": ["[from user]\nbuild it"], "reply": DISPATCH }),
        json!({ "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"], "stdout": "Overwrite file? (y/n)\n", "hang": true }),
    ];
    rules.extend(extra.as_array().cloned().unwrap_or_default());
    json!(rules)
}

fn start_hanging(lab: &mut Lab) -> fstack_core::Workspace {
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    lab.wait(&ws.id, "alpha to run", |s| {
        s.sessions
            .iter()
            .any(|x| x.name == "alpha" && x.status == SessionStatus::Running)
    });
    // Running means taken up: the CLI starts a moment later, and a stop before that ends a turn that never began.
    let started = lab.bin.join("standin-1.used");
    let start = std::time::Instant::now();
    while !started.exists() {
        assert!(start.elapsed().as_secs() < 10, "alpha's CLI did not start");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    ws
}

#[test]
fn a_worker_the_user_stops_is_reported_to_the_orchestrator() {
    let mut lab = Lab::new(hanging_worker(json!([
        { "for": "claude", "match": ["The user stopped alpha"], "reply": "Noted." },
    ])));
    let ws = start_hanging(&mut lab);
    assert!(lab.rt().busy(), "alpha's turn is running");
    lab.rt().stop(&ws.id, Some("alpha")).unwrap();
    let s = lab.settle(&ws.id);
    assert!(!lab.rt().busy());
    assert_eq!(notes(&s, "note.stopped").len(), 1, "{}", common::show(&s));
    assert!(
        s.turns
            .iter()
            .any(|t| t.session == "alpha" && t.outcome == Outcome::Stopped)
    );
    assert_eq!(said(&s, "orchestrator", LogKind::Reply).last().unwrap().text, "Noted.");
    assert!(!s.paused, "stopping one session leaves the team running");
    // Stopping everything pauses the workspace.
    lab.rt().stop(&ws.id, None).unwrap();
    assert!(lab.state(&ws.id).paused);
    lab.stop();
}

#[test]
fn a_worker_the_orchestrator_stops_is_not_reported_back() {
    let mut lab = Lab::new(hanging_worker(json!([
        { "for": "claude", "match": ["[from user]\nstop alpha"], "reply": "Stopping it.\n<member to=\"alpha\" action=\"stop\"/>" },
    ])));
    let ws = start_hanging(&mut lab);
    lab.rt()
        .send(&ws.id, "orchestrator", "stop alpha", None, false)
        .unwrap();
    let s = lab.wait(&ws.id, "alpha to stop", |s| {
        s.turns.iter().any(|t| t.session == "alpha")
    });
    let s = lab.settle(&s.workspace.id);
    assert!(
        s.turns
            .iter()
            .any(|t| t.session == "alpha" && t.outcome == Outcome::Stopped),
        "{}",
        common::show(&s)
    );
    assert!(
        s.sessions
            .iter()
            .all(|x| x.status == SessionStatus::Idle && x.queued == 0)
    );
    // It asked for the stop: the orchestrator is not sent a message that the user did.
    assert!(
        !s.log.iter().any(|e| e.text.contains("The user stopped")),
        "{}",
        common::show(&s)
    );
    assert_eq!(s.turns.iter().filter(|t| t.session == "orchestrator").count(), 2);
    lab.stop();
}

#[test]
fn a_worker_stuck_on_a_prompt_is_reported_to_the_orchestrator() {
    let mut lab = Lab::new(hanging_worker(json!([
        { "for": "claude", "match": ["alpha looks stuck"], "reply": "Stopping it.\n<member to=\"alpha\" action=\"stop\"/>" },
    ])));
    let ws = start_hanging(&mut lab);
    // The watch runs every 15 s; a clock a minute ahead makes the worker's silence long enough to be looked at.
    let start = std::time::Instant::now();
    let s = loop {
        block_on(lab.rt().check_health(fstack_runtime::state::now_ms() + 60_000));
        let s = lab.state(&ws.id);
        if !notes(&s, "note.waiting").is_empty() {
            break s;
        }
        assert!(start.elapsed().as_secs() < 20, "no warning:\n{}", common::show(&s));
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    assert!(
        s.log
            .iter()
            .any(|e| e.text.contains("alpha looks stuck") && e.from == "app")
    );
    // It warns once, however often it looks.
    block_on(lab.rt().check_health(fstack_runtime::state::now_ms() + 120_000));
    let s = lab.settle(&ws.id);
    assert_eq!(notes(&s, "note.waiting").len(), 1);
    assert!(
        s.turns
            .iter()
            .any(|t| t.session == "alpha" && t.outcome == Outcome::Stopped),
        "{}",
        common::show(&s)
    );
    lab.stop();
}

#[test]
fn a_worker_that_ends_without_a_reply_still_answers_whoever_waits() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": DISPATCH },
        { "for": "codex", "reply": "" },
        { "for": "claude", "match": ["alpha ended its turn without a report or a reply"], "reply": "I will ask again." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let s = lab.wait(&ws.id, "the orchestrator to hear", |s| {
        s.log.iter().any(|e| e.text == "I will ask again.")
    });
    let silent = s
        .log
        .iter()
        .find(|e| e.from == "app" && e.text.contains("ended its turn without a report"))
        .unwrap();
    assert_eq!(silent.to.as_deref(), Some("orchestrator"));
    assert!(said(&s, "alpha", LogKind::Reply).is_empty());
    lab.stop();
}

#[test]
fn a_restart_keeps_what_was_queued_and_ends_what_was_running() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nfirst"], "hang": true },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "first", None, false).unwrap();
    lab.wait(&ws.id, "the orchestrator to run", |s| {
        s.sessions[0].status == SessionStatus::Running
    });
    lab.rt().send(&ws.id, "orchestrator", "second", None, false).unwrap();
    assert_eq!(lab.state(&ws.id).sessions[0].queued, 1);
    lab.stop();

    // The app starts again on the same data: the turn that was running is over, the message that waited still waits.
    lab.script(json!([{ "for": "claude", "match": ["[from user]\nsecond", "[from user]\nthird"], "reply": "Both." }]));
    lab.start();
    let s = lab.state(&ws.id);
    assert_eq!(
        (s.sessions[0].status, s.sessions[0].queued),
        (SessionStatus::Idle, 1),
        "{}",
        common::show(&s)
    );
    assert_eq!(notes(&s, "note.appStopped").len(), 1);
    assert_eq!(s.workspace.id, ws.id);
    // The queue is taken up with the next message, and both go in one turn.
    lab.rt().send(&ws.id, "orchestrator", "third", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply).last().unwrap().text,
        "Both.",
        "{}",
        common::show(&s)
    );
    assert_eq!(s.sessions[0].queued, 0);
    lab.stop();
}

#[test]
fn deleting_a_workspace_stops_its_cli_and_removes_its_file() {
    let mut lab = Lab::new(hanging_worker(json!([])));
    let ws = start_hanging(&mut lab);
    let file = lab.data.join("workspaces").join(format!("{}.json", ws.id));
    assert!(file.exists());
    lab.rt().delete(&ws.id).unwrap();
    assert!(lab.rt().workspaces().is_empty());
    // Nothing the stopped CLIs report afterwards writes the file back.
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert!(!file.exists());
    assert_eq!(lab.rt().delete(&ws.id).unwrap_err().status, 404);
    lab.stop();
}

#[cfg(windows)]
#[test]
fn a_cli_installed_as_a_cmd_shim_is_found_and_run() {
    let mut lab = Lab::new(json!([{ "for": "claude", "reply": "From a shim." }]));
    // npm installs claude as claude.cmd beside a script, not as an .exe.
    std::fs::remove_file(lab.bin.join("claude.exe")).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_standin"), lab.bin.join("standin.exe")).unwrap();
    std::fs::write(
        lab.bin.join("claude.cmd"),
        "@set STANDIN_AS=claude\r\n@\"%~dp0standin.exe\" %*\r\n",
    )
    .unwrap();
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply)[0].text,
        "From a shim.",
        "{}",
        common::show(&s)
    );
    lab.stop();
}

fn alive(pid: u32) -> bool {
    use sysinfo::{ProcessesToUpdate, System};
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]));
    system.process(sysinfo::Pid::from_u32(pid)).is_some()
}

#[test]
fn stopping_a_cli_stops_everything_it_started() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": DISPATCH },
        { "for": "codex", "child": true, "hang": true },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let pid_file = lab.bin.join("child.pid");
    let start = std::time::Instant::now();
    while !pid_file.exists() {
        assert!(start.elapsed().as_secs() < 10, "the worker's child did not start");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // Written before the child's id may be read whole.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let child: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    assert!(alive(child));
    lab.rt().stop(&ws.id, Some("alpha")).unwrap();
    lab.settle(&ws.id);
    let start = std::time::Instant::now();
    while alive(child) {
        assert!(
            start.elapsed().as_secs() < 10,
            "the process the CLI started is still running"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    lab.stop();
}

#[test]
fn a_retry_due_when_the_app_stopped_carries_on_after_its_member_is_reset() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nrun it again"], "reply": "Done again." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.stop();
    // A worker that was in a retry when the app stopped, with a reset waiting for its turn to end: the reset clears the
    // retry, and what is queued for the worker still runs, as the Bun server runs it.
    let file = lab.data.join("workspaces").join(format!("{}.json", ws.id));
    let mut saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut worker = saved["sessions"][0].clone();
    worker["name"] = json!("alpha");
    worker["role"] = json!("worker");
    worker["agent"] = json!("codex");
    worker["status"] = json!("running");
    worker["inbox"] = json!([{ "id": 90, "from": "user", "text": "run it again" }]);
    worker["retry"] = json!({ "at": 1, "attempt": 1, "kind": "quota" });
    worker["after"] = json!({ "to": "alpha", "action": "reset", "agent": "claude" });
    saved["sessions"].as_array_mut().unwrap().push(worker);
    std::fs::write(&file, saved.to_string()).unwrap();

    lab.start();
    let s = lab.settle(&ws.id);
    let alpha = s.sessions.iter().find(|x| x.name == "alpha").unwrap();
    assert_eq!(alpha.agent, fstack_core::AgentKind::Claude);
    assert_eq!(
        said(&s, "alpha", LogKind::Reply)[0].text,
        "Done again.",
        "{}",
        common::show(&s)
    );
    lab.stop();
}

#[test]
fn a_turn_that_has_just_started_is_not_flagged_until_it_has_been_silent_for_45_seconds() {
    let mut lab = Lab::new(hanging_worker(json!([])));
    let ws = start_hanging(&mut lab);
    let now = fstack_runtime::state::now_ms();
    // The silence is counted from the launch, and 45 s is the first reading: nothing shows before it.
    block_on(lab.rt().check_health(now));
    block_on(lab.rt().check_health(now + 44_000));
    assert!(lab.state(&ws.id).health.is_empty(), "{:?}", lab.state(&ws.id).health);
    block_on(lab.rt().check_health(now + 46_000));
    let health = lab.state(&ws.id).health;
    assert_eq!(health["alpha"].state, fstack_core::HealthState::Waiting, "{health:?}");
    lab.stop();
}

/// One orchestrator reply that starts 40 workers at once: their 40 turns run together, so the app's own limit of 40
/// agent-to-agent turns is reached without 40 launches in a row. The counter is the real one, and so is the constant. The
/// workers answer after a pause, so that all 40 have been taken up before the first report reaches the orchestrator.
fn forty_workers() -> serde_json::Value {
    let dispatches: String = (0..40)
        .map(|i| format!("<dispatch to=\"w{i:02}\" agent=\"codex\">\nGoal: Job {i}\nDo it.\n</dispatch>\n"))
        .collect();
    json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": format!("Starting 40 workers.\n{dispatches}") },
        { "for": "claude", "match": ["[from user]\ngo on"], "reply": "Carrying on." },
        { "for": "claude", "match": ["[from w00]"], "reply": "All 40 are done." },
        { "for": "codex", "match": ["[from orchestrator]"], "reply": REPORT, "delay_ms": 10000 },
    ])
}

/// A team that has used up its 40 agent-to-agent turns: the workers' 40 reports wait in the orchestrator's inbox.
fn paused_after_forty(lab: &mut Lab) -> fstack_core::Workspace {
    lab.start();
    let ws = lab.create(json!({ "maxWorkers": 0 }));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let s = lab.wait(&ws.id, "the workspace to pause", |s| {
        s.paused && s.sessions.iter().all(|x| x.status != SessionStatus::Running)
    });
    // The orchestrator's own first turn came from the user and is not counted: the 40 workers' turns are the 40.
    assert_eq!(s.turns.len(), 41, "{}", common::show(&s));
    assert_eq!(notes(&s, "note.autoPause").len(), 1);
    let lead = s.sessions.iter().find(|x| x.name == "orchestrator").unwrap();
    assert_eq!(
        (lead.status, lead.queued),
        (SessionStatus::Idle, 40),
        "{}",
        common::show(&s)
    );
    ws
}

#[test]
fn the_workspace_pauses_after_40_agent_turns_and_resume_runs_what_waited() {
    let mut lab = Lab::new(forty_workers());
    let ws = paused_after_forty(&mut lab);
    // Nothing more starts on its own.
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(lab.state(&ws.id).turns.len(), 41);

    lab.rt().resume(&ws.id).unwrap();
    let s = lab.wait(&ws.id, "the orchestrator to answer", |s| {
        s.log.iter().any(|e| e.text == "All 40 are done.")
    });
    assert!(!s.paused);
    assert_eq!(s.turns.len(), 42);
    // One turn took all 40 reports.
    assert_eq!(s.sessions.iter().find(|x| x.name == "orchestrator").unwrap().queued, 0);
    assert_eq!(notes(&s, "note.autoPause").len(), 1);
    lab.stop();
}

#[test]
fn a_message_from_the_user_gets_past_the_pause_and_the_pause_survives_a_restart() {
    let mut lab = Lab::new(forty_workers());
    let ws = paused_after_forty(&mut lab);

    lab.stop();
    lab.start();
    let s = lab.state(&ws.id);
    assert!(s.paused);
    assert_eq!(s.sessions.iter().find(|x| x.name == "orchestrator").unwrap().queued, 40);

    lab.rt().send(&ws.id, "orchestrator", "go on", None, false).unwrap();
    let s = lab.wait(&ws.id, "the orchestrator to answer", |s| {
        s.log.iter().any(|e| e.text == "Carrying on.")
    });
    assert!(!s.paused);
    lab.stop();
}
