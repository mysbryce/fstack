//! What the runtime does when a CLI hangs or fails: the hang watch, rests and fallbacks, failures reported to whoever
//! waits, state that moves with a session, and the ids and arguments of each turn.

mod common;

use common::{Lab, block_on, notes, said, show};
use fstack_core::{AgentKind, HealthState, LogKind, Outcome, SessionStatus, WorkspaceState};
use fstack_runtime::state::now_ms;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const DISPATCH: &str = "Sending it to alpha.\n<dispatch to=\"alpha\">\nGoal: Write it\nWrite the thing.\n</dispatch>";
const LIMIT: &str = "usage limit reached, try again in 3 hours";
const HOURS: u64 = 3_600_000;

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn kill(pid: u32) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(fstack_folder::exec::kill(pid));
}

/// How many times a stand-in CLI has been launched.
fn launches(lab: &Lab, agent: &str) -> usize {
    lab.calls_of(agent).len()
}

/// Waits until a stand-in CLI has been launched `n` times: running means taken up, and the CLI starts a moment later.
fn wait_for_launch(lab: &Lab, agent: &str, n: usize) {
    let start = Instant::now();
    while launches(lab, agent) < n {
        assert!(start.elapsed().as_secs() < 10, "{agent} was not launched {n} times");
        pause(10);
    }
}

/// Rules for a worker whose CLI starts, prints `printed` and then goes silent, with `extra` rules after them.
fn hung_worker(printed: &str, extra: Value) -> Value {
    let mut rules = vec![
        json!({ "for": "claude", "match": ["[from user]\nbuild it"], "reply": DISPATCH }),
        json!({ "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"], "stdout": printed, "hang": true }),
    ];
    rules.extend(extra.as_array().cloned().unwrap_or_default());
    json!(rules)
}

/// The `[from app]` messages that tell the orchestrator a worker looks stuck.
fn stuck_messages(s: &WorkspaceState) -> usize {
    s.log
        .iter()
        .filter(|e| e.from == "app" && e.to.as_deref() == Some("orchestrator") && e.text.contains("alpha looks stuck"))
        .count()
}

/// A workspace whose worker alpha is running a turn that never ends.
fn start_hung(lab: &mut Lab) -> fstack_core::Workspace {
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    wait_for_launch(lab, "codex", 1);
    ws
}

/// The two readings that make a silent CLI stalled: the first has nothing to compare its CPU with, so the second reads
/// the same tree 15 s later by the check's clock. A real pause between them lets the process list move on.
fn read_stalled(lab: &Lab, from: u64) {
    block_on(lab.rt().check_health(from + 250_000));
    pause(300);
    block_on(lab.rt().check_health(from + 265_000));
}

#[test]
fn a_worker_silent_for_four_minutes_with_no_cpu_is_flagged_stalled_once_and_the_orchestrator_is_told_once() {
    let mut lab = Lab::new(hung_worker(
        "",
        json!([{ "for": "claude", "match": ["alpha looks stuck"], "reply": "Noted." }]),
    ));
    let ws = start_hung(&mut lab);
    let now = now_ms();

    // The first reading has no CPU to compare: silent, but not yet called stuck.
    block_on(lab.rt().check_health(now + 250_000));
    let s = lab.state(&ws.id);
    assert_eq!(s.health["alpha"].state, HealthState::Quiet, "{:?}", s.health);
    assert!(notes(&s, "note.stalled").is_empty());
    assert_eq!(stuck_messages(&s), 0);

    pause(300);
    block_on(lab.rt().check_health(now + 265_000));
    let s = lab.state(&ws.id);
    assert_eq!(s.health["alpha"].state, HealthState::Stalled, "{:?}", s.health);
    assert!(!s.health["alpha"].procs.is_empty(), "the CLI's process is listed");
    let flagged = notes(&s, "note.stalled");
    assert_eq!(flagged.len(), 1, "{}", show(&s));
    assert!(
        flagged[0].text.contains("alpha has been quiet for"),
        "{}",
        flagged[0].text
    );
    assert!(flagged[0].text.contains("almost no CPU"));
    assert!(notes(&s, "note.waiting").is_empty());

    // The orchestrator hears of it, and its turn on that message runs.
    assert_eq!(stuck_messages(&s), 1, "{}", show(&s));
    let told = s.log.iter().find(|e| e.text.contains("alpha looks stuck")).unwrap();
    assert!(told.text.contains("with almost no CPU"), "{}", told.text);
    let s = lab.wait(&ws.id, "the orchestrator to answer", |s| {
        s.log.iter().any(|e| e.from == "orchestrator" && e.text == "Noted.")
    });

    // However often it is looked at after that, neither the notice nor the message comes again.
    for later in [270_000, 280_000, 300_000] {
        block_on(lab.rt().check_health(now + later));
        pause(150);
    }
    let s2 = lab.state(&ws.id);
    assert_eq!(s2.health["alpha"].state, HealthState::Stalled, "{:?}", s2.health);
    assert_eq!(notes(&s2, "note.stalled").len(), 1, "{}", show(&s2));
    assert_eq!(stuck_messages(&s2), 1);
    assert_eq!(s2.log.len(), s.log.len(), "nothing new was written:\n{}", show(&s2));
    let prompts = lab.calls_of("claude");
    assert_eq!(
        prompts
            .iter()
            .filter(|c| c.prompt.contains("alpha looks stuck"))
            .count(),
        1
    );
    lab.stop();
}

#[test]
fn a_stuck_orchestrator_is_flagged_in_the_feed_but_no_one_is_messaged() {
    let mut lab = Lab::new(json!([{ "for": "claude", "match": ["[from user]\nhello"], "hang": true }]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    wait_for_launch(&lab, "claude", 1);
    let now = now_ms();

    read_stalled(&lab, now);
    let s = lab.state(&ws.id);
    assert_eq!(s.health["orchestrator"].state, HealthState::Stalled, "{:?}", s.health);
    let flagged = notes(&s, "note.stalled");
    assert_eq!(flagged.len(), 1, "{}", show(&s));
    assert!(flagged[0].text.starts_with("orchestrator has been quiet for"));

    // It would be told about itself, and no worker can act on it: only the user is told.
    block_on(lab.rt().check_health(now + 300_000));
    pause(300);
    let s = lab.state(&ws.id);
    assert_eq!(notes(&s, "note.stalled").len(), 1);
    assert!(
        s.log.iter().all(|e| e.kind != LogKind::Message || e.from != "app"),
        "{}",
        show(&s)
    );
    assert!(s.sessions.iter().all(|x| x.queued == 0), "{}", show(&s));
    assert_eq!(s.sessions[0].status, SessionStatus::Running);
    assert_eq!(lab.calls().len(), 1, "no other CLI was launched");
    lab.stop();
}

#[test]
fn a_worker_at_a_prompt_is_reported_once_a_turn_however_often_it_is_checked_and_again_on_its_next_turn() {
    let mut lab = Lab::new(hung_worker(
        "Overwrite file? (y/n)\n",
        json!([{ "for": "claude", "match": ["alpha looks stuck"], "reply": "Stopping it.\n<member to=\"alpha\" action=\"stop\"/>" }]),
    ));
    let ws = start_hung(&mut lab);

    // A watch pass that finds another one running is skipped, so the first reading is tried until it lands.
    let warned = |lab: &Lab, notices: usize, at: u64| {
        let start = Instant::now();
        loop {
            block_on(lab.rt().check_health(at));
            let s = lab.state(&ws.id);
            if notes(&s, "note.waiting").len() == notices {
                return s;
            }
            assert!(start.elapsed().as_secs() < 20, "no warning:\n{}", show(&s));
            pause(100);
        }
    };
    let s = warned(&lab, 1, now_ms() + 60_000);
    assert_eq!(s.health["alpha"].state, HealthState::Waiting);
    assert_eq!(stuck_messages(&s), 1);
    let told = s.log.iter().find(|e| e.text.contains("alpha looks stuck")).unwrap();
    assert!(told.text.contains("looks like a prompt"), "{}", told.text);
    assert!(told.text.contains("Overwrite file?"), "{}", told.text);

    // The orchestrator stops it, as it was told it could; the many readings in the meantime change nothing.
    let base = now_ms();
    for i in 2..8 {
        block_on(lab.rt().check_health(base + 60_000 * i));
        pause(100);
    }
    let s = lab.settle(&ws.id);
    assert_eq!(notes(&s, "note.waiting").len(), 1, "{}", show(&s));
    assert_eq!(stuck_messages(&s), 1, "{}", show(&s));
    assert!(
        s.turns
            .iter()
            .any(|t| t.session == "alpha" && t.outcome == Outcome::Stopped),
        "{}",
        show(&s)
    );

    // Its next turn is a new process with a fresh record of what was said: it is flagged and reported again.
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    wait_for_launch(&lab, "codex", 2);
    let s = warned(&lab, 2, now_ms() + 60_000);
    assert_eq!(stuck_messages(&s), 2, "{}", show(&s));
    lab.stop();
}

/// Rules for an orchestrator on claude whose fallback codex fails the same way: both limited for 3 hours, once each.
fn limited_twice() -> Value {
    json!([
        { "for": "claude", "times": 1, "error": LIMIT },
        { "for": "codex", "times": 1, "error": LIMIT },
        { "for": "claude", "reply": "Back on claude." },
    ])
}

#[test]
fn when_every_orchestrator_config_rests_the_messages_wait_and_try_now_runs_the_primary_again() {
    let mut lab = Lab::new(limited_twice());
    lab.start();
    let ws = lab.create(json!({ "fallbacks": [{ "agent": "codex", "model": "", "effort": "" }] }));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    let s = lab.wait(&ws.id, "every config to rest", |s| {
        !notes(s, "note.allLimited").is_empty()
    });
    let lead = &s.sessions[0];
    let before = now_ms();

    // Claude rested and the message went to codex; codex failed the same way and nothing is left to move to.
    assert_eq!(notes(&s, "note.toFallback").len(), 1, "{}", show(&s));
    assert_eq!(notes(&s, "note.limited").len(), 2, "{}", show(&s));
    assert_eq!(notes(&s, "note.allLimited").len(), 1);
    let rests = lead.rests.clone().expect("rests are kept");
    assert_eq!(rests.len(), 2);
    for r in &rests {
        assert_eq!(r.strikes, 1);
        assert!(
            r.until > before + 2 * HOURS && r.until < before + 4 * HOURS,
            "rests for about 3 hours: {r:?}"
        );
    }
    // The message waits, not running and not lost, with a retry set for when the first config is back.
    let retry = lead.retry.clone().expect("a retry is set");
    assert!(retry.at > before + 2 * HOURS, "{retry:?}");
    assert_eq!((lead.status, lead.queued), (SessionStatus::Idle, 1), "{}", show(&s));
    assert_eq!(
        s.log
            .iter()
            .filter(|e| e.kind == LogKind::Message && e.from == "user")
            .count(),
        1
    );

    // No endless relaunch: each CLI was tried once, and a pause later they still have been.
    pause(500);
    assert_eq!((lab.calls_of("claude").len(), lab.calls_of("codex").len()), (1, 1));
    assert_eq!(lab.state(&ws.id).sessions[0].queued, 1);

    // "Try now": the rests are forgotten, the orchestrator goes back to its primary, and the waiting message runs on it.
    lab.script(json!([{ "for": "claude", "reply": "Back on claude." }]));
    lab.rt().use_primary(&ws.id).unwrap();
    let s = lab.wait(&ws.id, "claude to answer", |s| {
        s.log.iter().any(|e| e.text == "Back on claude.")
    });
    let lead = &s.sessions[0];
    assert_eq!(lead.agent, AgentKind::Claude);
    assert!(lead.retry.is_none());
    assert!(lead.rests.iter().flatten().all(|r| r.until == 0), "{:?}", lead.rests);
    assert_eq!(notes(&s, "note.primary").len(), 1);
    assert_eq!(lab.calls_of("claude").len(), 2);
    assert!(lab.calls_of("claude")[1].prompt.contains("[from user]\nhello"));
    assert_eq!(lab.calls_of("codex").len(), 1);
    lab.stop();
}

#[test]
fn a_fatal_failure_rests_the_primary_until_the_settings_change() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "times": 1, "error": "Invalid API key. Please run /login" },
        { "for": "claude", "reply": "Back on claude." },
        { "for": "codex", "reply": "Hi from codex." },
    ]));
    lab.start();
    let ws = lab.create(json!({ "fallbacks": [{ "agent": "codex", "model": "", "effort": "" }] }));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    let s = lab.settle(&ws.id);
    let lead = &s.sessions[0];
    assert_eq!((lead.agent, lead.fallback), (AgentKind::Codex, 1), "{}", show(&s));
    assert_eq!(notes(&s, "note.disabled").len(), 1, "{}", show(&s));
    assert!(notes(&s, "note.limited").is_empty());
    // Forever: nothing but a change of settings brings it back.
    let rests = lead.rests.clone().expect("rests are kept");
    assert!(rests[0].until >= fstack_runtime::retry::FOREVER, "{rests:?}");
    assert_eq!(lab.calls_of("claude").len(), 1);

    // The primary is not tried again for a later message, though its rule would now answer.
    lab.rt().send(&ws.id, "orchestrator", "again", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(said(&s, "orchestrator", LogKind::Reply).len(), 2, "{}", show(&s));
    assert_eq!(lab.calls_of("claude").len(), 1, "{}", show(&s));
    assert_eq!(lab.calls_of("codex").len(), 2);

    // The user fixes the primary's model: every rest is cleared.
    let mut body = serde_json::to_value(&ws.config).unwrap();
    body["orchestrator"]["model"] = json!("fixed-model");
    lab.rt().update(&ws.id, &body).unwrap();
    let lead = lab.state(&ws.id).sessions.remove(0);
    assert!(lead.rests.iter().flatten().all(|r| r.until == 0), "{:?}", lead.rests);

    lab.rt().send(&ws.id, "orchestrator", "once more", None, false).unwrap();
    let s = lab.settle(&ws.id);
    let lead = &s.sessions[0];
    assert_eq!((lead.agent, lead.fallback), (AgentKind::Claude, 0), "{}", show(&s));
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply).last().unwrap().text,
        "Back on claude."
    );
    assert_eq!(notes(&s, "note.primary").len(), 1);
    let calls = lab.calls_of("claude");
    assert_eq!(calls.len(), 2, "{}", show(&s));
    assert!(
        calls[1].args.windows(2).any(|w| w == ["--model", "fixed-model"]),
        "{:?}",
        calls[1].args
    );
    lab.stop();
}

/// Rules for a worker alpha whose CLI fails with `error`, and an orchestrator that answers the report of it.
fn failing_worker(error: &str) -> Value {
    json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": DISPATCH },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"], "error": error },
        { "for": "claude", "match": ["Session \"alpha\""], "reply": "I will give it to someone else." },
    ])
}

/// Runs `failing_worker(error)` to its end and returns the state.
fn run_failing_worker(lab: &mut Lab, error: &str) -> WorkspaceState {
    lab.script(failing_worker(error));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    lab.settle(&ws.id)
}

#[test]
fn a_worker_that_hit_a_usage_limit_is_reported_to_the_orchestrator_with_when_it_resets() {
    let mut lab = Lab::new(json!([]));
    let s = run_failing_worker(&mut lab, LIMIT);
    let alpha = s.sessions.iter().find(|x| x.name == "alpha").unwrap();
    assert_eq!(alpha.status, SessionStatus::Error, "{}", show(&s));
    assert!(
        alpha.error.as_deref().unwrap_or("").contains(LIMIT),
        "{:?}",
        alpha.error
    );
    assert!(alpha.retry.is_none(), "a limit of hours is not waited out in place");
    assert_eq!(lab.calls_of("codex").len(), 1);

    let failed = notes(&s, "note.failed");
    assert_eq!(failed.len(), 1, "{}", show(&s));
    assert!(failed[0].text.starts_with("alpha failed:"), "{}", failed[0].text);
    let report: Vec<_> = s
        .log
        .iter()
        .filter(|e| e.from == "app" && e.text.contains("Session \"alpha\""))
        .collect();
    assert_eq!(report.len(), 1, "{}", show(&s));
    assert_eq!(report[0].to.as_deref(), Some("orchestrator"));
    assert!(
        report[0]
            .text
            .starts_with("Session \"alpha\" (codex) hit a usage limit that resets at "),
        "{}",
        report[0].text
    );
    assert!(report[0].text.contains("Give it to a session on another CLI"));
    assert!(report[0].text.ends_with(LIMIT), "{}", report[0].text);
    // The orchestrator was run on it: the CLI saw the report as a message from the app.
    let last = lab.calls_of("claude").pop().unwrap();
    assert!(
        last.prompt
            .contains("[from app]\nSession \"alpha\" (codex) hit a usage limit")
    );
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply).last().unwrap().text,
        "I will give it to someone else."
    );
    assert!(
        s.turns
            .iter()
            .any(|t| t.session == "alpha" && t.outcome == Outcome::Error)
    );
    lab.stop();
}

#[test]
fn a_worker_that_cannot_run_for_good_is_reported_as_not_worth_sending_again() {
    let mut lab = Lab::new(json!([]));
    let s = run_failing_worker(&mut lab, "Invalid API key. Please run /login");
    let alpha = s.sessions.iter().find(|x| x.name == "alpha").unwrap();
    assert_eq!(alpha.status, SessionStatus::Error, "{}", show(&s));
    assert_eq!(lab.calls_of("codex").len(), 1, "a fatal failure is not retried");
    let report = s
        .log
        .iter()
        .find(|e| e.from == "app" && e.text.contains("Session \"alpha\""))
        .expect("the orchestrator was told");
    assert_eq!(report.to.as_deref(), Some("orchestrator"));
    assert!(
        report.text.starts_with(
            "Session \"alpha\" (codex) failed, and sending the same task again will not help until the cause is fixed:\n"
        ),
        "{}",
        report.text
    );
    assert!(
        report.text.ends_with("Invalid API key. Please run /login"),
        "{}",
        report.text
    );
    assert_eq!(notes(&s, "note.failed").len(), 1);
    lab.stop();
}

#[test]
fn a_fallback_gets_the_pending_message_the_board_the_shared_context_and_the_earlier_conversation() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nfirst question"], "reply": "First answer." },
        { "for": "claude", "match": ["[from user]\nsecond question"], "error": "Invalid API key. Please run /login" },
        { "for": "codex", "match": ["[from user]\nsecond question"], "reply": "Second answer from codex." },
    ]));
    lab.start();
    let ws = lab.create(json!({ "fallbacks": [{ "agent": "codex", "model": "", "effort": "" }] }));
    lab.rt()
        .edit_board(&ws.id, &json!({ "op": "goal", "goal": "Ship the thing" }))
        .unwrap();
    lab.rt()
        .edit_board(
            &ws.id,
            &json!({ "op": "add", "title": "Write the docs", "owner": "alpha" }),
        )
        .unwrap();
    lab.rt().set_shared(&ws.id, "We indent with tabs.").unwrap();
    lab.rt()
        .send(&ws.id, "orchestrator", "first question", None, false)
        .unwrap();
    lab.settle(&ws.id);
    assert!(lab.calls_of("codex").is_empty());
    lab.rt()
        .send(&ws.id, "orchestrator", "second question", None, false)
        .unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(notes(&s, "note.toFallback").len(), 1, "{}", show(&s));
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply).last().unwrap().text,
        "Second answer from codex."
    );

    // codex starts a conversation of its own, so everything claude knew has to come in its first prompt.
    let calls = lab.calls_of("codex");
    assert_eq!(calls.len(), 1);
    let prompt = &calls[0].prompt;
    assert!(
        prompt.contains("[from user]\nsecond question"),
        "the message that did not run: {prompt}"
    );
    assert!(prompt.contains("You continue from an earlier orchestrator CLI conversation"));
    assert!(prompt.contains("[user to orchestrator]\nfirst question"), "{prompt}");
    assert!(prompt.contains("[orchestrator]\nFirst answer."), "{prompt}");
    assert!(prompt.contains("[task board, revision"), "{prompt}");
    assert!(prompt.contains("goal: Ship the thing"), "{prompt}");
    assert!(prompt.contains("Write the docs"), "{prompt}");
    assert!(prompt.contains("[shared context, revision 1"), "{prompt}");
    assert!(prompt.contains("We indent with tabs."), "{prompt}");
    // The pending message is the task, not history: it is not in the earlier conversation too.
    assert_eq!(prompt.matches("second question").count(), 1, "{prompt}");
    assert!(!prompt.contains("--resume"));
    assert!(!calls[0].args.iter().any(|a| a == "resume"), "{:?}", calls[0].args);
    lab.stop();
}

/// An orchestrator on claude whose turn on `first` takes 2 s to fail, and a workspace config with it moved to codex.
fn failing_slowly(first: &str) -> Value {
    json!([
        { "for": "claude", "match": [first], "delay_ms": 2000, "error": "Invalid API key. Please run /login" },
        { "for": "codex", "reply": "Hi from codex." },
    ])
}

fn moved_to_codex(ws: &fstack_core::Workspace) -> Value {
    let mut body = serde_json::to_value(&ws.config).unwrap();
    body["orchestrator"] = json!({ "agent": "codex", "model": "", "effort": "" });
    body
}

#[test]
fn a_turn_that_fails_after_the_orchestrator_moved_to_codex_rests_nothing_and_drops_what_was_for_claude() {
    let mut lab = Lab::new(failing_slowly("[from user]\nfirst"));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "first", None, false).unwrap();
    wait_for_launch(&lab, "claude", 1);
    // Queued behind the running turn for the CLI the user saw.
    lab.rt()
        .send(&ws.id, "orchestrator", "/review", Some(AgentKind::Claude), false)
        .unwrap();
    lab.rt().update(&ws.id, &moved_to_codex(&ws)).unwrap();
    // And a command typed for claude after the move is refused outright.
    let refused = lab
        .rt()
        .send(&ws.id, "orchestrator", "/other", Some(AgentKind::Claude), false)
        .unwrap_err();
    assert_eq!((refused.status, refused.key.as_str()), (409, "err.agentChanged"));

    let s = lab.settle(&ws.id);
    let lead = &s.sessions[0];
    assert_eq!(lead.agent, AgentKind::Codex);
    // claude's failure is not codex's: nothing rests or waits, and the message ran at once on codex.
    assert!(lead.rests.iter().flatten().all(|r| r.until == 0), "{:?}", lead.rests);
    assert!(lead.retry.is_none() && lead.error.is_none());
    for key in ["note.limited", "note.disabled", "note.allLimited", "note.failed"] {
        assert!(notes(&s, key).is_empty(), "{key}:\n{}", show(&s));
    }
    assert_eq!(notes(&s, "note.retry").len(), 1, "{}", show(&s));
    assert_eq!(said(&s, "orchestrator", LogKind::Reply)[0].text, "Hi from codex.");
    let outcomes: Vec<Outcome> = s.turns.iter().map(|t| t.outcome).collect();
    assert_eq!(outcomes, [Outcome::Retry, Outcome::Ok], "{}", show(&s));
    let codex = lab.calls_of("codex");
    assert_eq!(codex.len(), 1);
    assert!(codex[0].prompt.contains("[from user]\nfirst"));

    // The command was for claude: dropped with a note, never run, and kept out of what codex reads.
    let dropped = notes(&s, "note.cmdAgentChanged");
    assert_eq!(dropped.len(), 1, "{}", show(&s));
    assert_eq!(
        dropped[0].text,
        "/review was not sent to orchestrator: it switched from claude to codex before the turn started."
    );
    let command = s.log.iter().find(|e| e.text == "/review").unwrap();
    assert_eq!(command.unsent, Some(true));
    assert!(!codex[0].prompt.contains("/review"));
    assert_eq!(lab.calls_of("claude").len(), 1, "claude was not asked again");
    lab.stop();
}

#[test]
fn a_command_for_claude_that_fails_after_the_move_is_dropped_and_the_next_message_runs_on_codex() {
    let mut lab = Lab::new(failing_slowly("/review"));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt()
        .send(&ws.id, "orchestrator", "/review", Some(AgentKind::Claude), false)
        .unwrap();
    wait_for_launch(&lab, "claude", 1);
    lab.rt().update(&ws.id, &moved_to_codex(&ws)).unwrap();

    let s = lab.settle(&ws.id);
    let lead = &s.sessions[0];
    // The one message was the command, so there is nothing to carry on with; it is not tried on codex as text.
    assert_eq!(notes(&s, "note.cmdAgentChanged").len(), 1, "{}", show(&s));
    assert_eq!(s.log.iter().find(|e| e.text == "/review").unwrap().unsent, Some(true));
    assert!(lead.rests.iter().flatten().all(|r| r.until == 0), "{:?}", lead.rests);
    for key in ["note.limited", "note.disabled", "note.allLimited"] {
        assert!(notes(&s, key).is_empty(), "{key}:\n{}", show(&s));
    }
    assert!(lab.calls_of("codex").is_empty());

    // Not resting: the next message goes straight to codex, which never saw the command.
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply).last().unwrap().text,
        "Hi from codex."
    );
    let codex = lab.calls_of("codex");
    assert_eq!(codex.len(), 1);
    assert!(codex[0].prompt.contains("[from user]\nhello"));
    assert!(!codex[0].prompt.contains("/review"));
    assert_eq!(lab.calls_of("claude").len(), 1);
    lab.stop();
}

/// The text after `flag` in a launch's arguments.
fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn dispatch_both(round: &str) -> String {
    format!(
        "<dispatch to=\"alpha\">\nGoal: {round} A\nDo it.\n</dispatch>\n<dispatch to=\"beta\">\nGoal: {round} B\nDo it.\n</dispatch>"
    )
}

#[test]
fn the_second_turn_of_each_cli_resumes_the_conversation_the_first_turn_started() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nround one"], "reply": dispatch_both("One") },
        { "for": "claude", "match": ["[from user]\nround two"], "reply": dispatch_both("Two") },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "round one", None, false).unwrap();
    let s = lab.settle(&ws.id);
    let id = |name: &str| {
        s.sessions
            .iter()
            .find(|x| x.name == name)
            .and_then(|x| x.cli_session_id.clone())
            .unwrap_or_else(|| panic!("{name} has a conversation id:\n{}", show(&s)))
    };
    let (claude, codex, agy) = (id("orchestrator"), id("alpha"), id("beta"));
    assert_eq!(lab.calls_of("codex").len(), 1);
    assert_eq!(lab.calls_of("agy").len(), 1);

    // The first turn of each starts a conversation: claude names it itself, the others have none to resume.
    let first = lab.calls_of("claude").remove(0);
    assert_eq!(
        after(&first.args, "--session-id"),
        Some(claude.as_str()),
        "{:?}",
        first.args
    );
    assert!(!first.args.iter().any(|a| a == "--resume"));
    assert!(!lab.calls_of("codex")[0].args.iter().any(|a| a == "resume"));
    assert!(!lab.calls_of("agy")[0].args.iter().any(|a| a == "--conversation"));

    lab.rt().send(&ws.id, "orchestrator", "round two", None, false).unwrap();
    lab.settle(&ws.id);
    let claude_calls = lab.calls_of("claude");
    assert!(claude_calls.len() >= 3, "the user's two messages and the reports");
    for later in &claude_calls[1..] {
        assert_eq!(
            after(&later.args, "--resume"),
            Some(claude.as_str()),
            "{:?}",
            later.args
        );
        assert!(!later.args.iter().any(|a| a == "--session-id"));
    }
    let codex_calls = lab.calls_of("codex");
    assert_eq!(codex_calls.len(), 2);
    assert_eq!(
        &codex_calls[1].args[..3],
        ["exec", "resume", codex.as_str()],
        "{:?}",
        codex_calls[1].args
    );
    let agy_calls = lab.calls_of("agy");
    assert_eq!(agy_calls.len(), 2);
    assert_eq!(
        after(&agy_calls[1].args, "--conversation"),
        Some(agy.as_str()),
        "{:?}",
        agy_calls[1].args
    );
    // Still the same conversations, not new ones the stand-ins happened to start.
    let s = lab.state(&ws.id);
    for (name, id) in [("orchestrator", &claude), ("alpha", &codex), ("beta", &agy)] {
        let now = s.sessions.iter().find(|x| x.name == name).unwrap();
        assert_eq!(now.cli_session_id.as_ref(), Some(id), "{name}");
    }
    lab.stop();
}

/// Three dispatches to beta on agy: a plain one that starts it, one naming a model and an effort, and a plain one again.
fn three_rounds_to_beta(extra: Value) -> Vec<common::Call> {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nround one"], "reply": "<dispatch to=\"beta\">\nGoal: One\nDo it.\n</dispatch>" },
        {
            "for": "claude",
            "match": ["[from user]\nround two"],
            "reply": "<dispatch to=\"beta\" model=\"gemini-x\" effort=\"low\">\nGoal: Two\nDo it.\n</dispatch>"
        },
        { "for": "claude", "match": ["[from user]\nround three"], "reply": "<dispatch to=\"beta\">\nGoal: Three\nDo it.\n</dispatch>" },
    ]));
    lab.start();
    let ws = lab.create(extra);
    for round in ["round one", "round two", "round three"] {
        lab.rt().send(&ws.id, "orchestrator", round, None, false).unwrap();
        let s = lab.settle(&ws.id);
        // A dispatch the checks refused is sent back to the orchestrator as an error, and beta would not have run.
        assert!(s.log.iter().all(|e| !e.text.contains("Block to=")), "{}", show(&s));
    }
    let calls = lab.calls_of("agy");
    lab.stop();
    assert_eq!(calls.len(), 3, "beta ran once for each round");
    calls
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

#[test]
fn a_dispatch_sets_the_model_and_effort_of_that_one_turn_and_the_next_has_none() {
    let calls = three_rounds_to_beta(json!({}));
    assert!(
        !has(&calls[0].args, "--model") && !has(&calls[0].args, "--effort"),
        "{:?}",
        calls[0].args
    );
    assert_eq!(
        after(&calls[1].args, "--model"),
        Some("gemini-x"),
        "{:?}",
        calls[1].args
    );
    assert_eq!(after(&calls[1].args, "--effort"), Some("low"), "{:?}", calls[1].args);
    assert!(
        !has(&calls[2].args, "--model") && !has(&calls[2].args, "--effort"),
        "{:?}",
        calls[2].args
    );
    // The conversation goes on through all three: only the settings of the turn were per turn.
    assert!(!has(&calls[0].args, "--conversation"));
    assert!(has(&calls[1].args, "--conversation") && has(&calls[2].args, "--conversation"));
}

#[test]
fn what_the_roster_fixes_wins_over_the_dispatch_and_the_rest_is_still_per_turn() {
    // The roster fixes beta's effort: the dispatch's "low" is not used, and the model it names is for that turn only.
    let calls = three_rounds_to_beta(json!({
        "roster": [
            { "name": "alpha", "agent": "codex", "model": "", "effort": "" },
            { "name": "beta", "agent": "agy", "model": "", "effort": "high" },
        ]
    }));
    for call in &calls {
        assert_eq!(after(&call.args, "--effort"), Some("high"), "{:?}", call.args);
    }
    assert!(!has(&calls[0].args, "--model"), "{:?}", calls[0].args);
    assert_eq!(
        after(&calls[1].args, "--model"),
        Some("gemini-x"),
        "{:?}",
        calls[1].args
    );
    assert!(!has(&calls[2].args, "--model"), "{:?}", calls[2].args);

    // The roster fixes the model instead: the effort stays the dispatch's to set for one turn.
    let calls = three_rounds_to_beta(json!({
        "roster": [
            { "name": "alpha", "agent": "codex", "model": "", "effort": "" },
            { "name": "beta", "agent": "agy", "model": "gemini-x", "effort": "" },
        ]
    }));
    for call in &calls {
        assert_eq!(after(&call.args, "--model"), Some("gemini-x"), "{:?}", call.args);
    }
    assert!(!has(&calls[0].args, "--effort"), "{:?}", calls[0].args);
    assert_eq!(after(&calls[1].args, "--effort"), Some("low"), "{:?}", calls[1].args);
    assert!(!has(&calls[2].args, "--effort"), "{:?}", calls[2].args);
}

#[test]
fn a_workspace_file_that_cannot_be_read_is_named_and_left_as_it_is_while_the_others_open() {
    let mut lab = Lab::new(json!([]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.stop();
    let bad = lab.data.join("workspaces").join("bad.json");
    std::fs::write(&bad, r#"{ "workspace": "#).unwrap();
    lab.start();
    let ids: Vec<String> = lab.rt().workspaces().into_iter().map(|w| w.id).collect();
    assert_eq!(ids, [ws.id]);
    let unread = &lab.rt().unread;
    assert!(unread.len() == 1 && unread[0].contains("bad.json"), "{unread:?}");
    lab.stop();
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), r#"{ "workspace": "#);
}

#[test]
fn a_process_the_cli_leaves_behind_does_not_keep_the_turn_running() {
    let mut lab = Lab::new(json!([{ "for": "claude", "child": true, "reply": "The server is up." }]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt()
        .send(&ws.id, "orchestrator", "start the server", None, false)
        .unwrap();
    let s = lab.settle(&ws.id);
    let left = std::fs::read_to_string(lab.bin.join("child.pid")).unwrap();
    kill(left.trim().parse().unwrap());
    assert_eq!(said(&s, "orchestrator", LogKind::Reply)[0].text, "The server is up.");
    assert_eq!(s.turns[0].outcome, Outcome::Ok, "{}", show(&s));
    lab.stop();
}

#[test]
fn a_long_thai_error_keeps_every_letter() {
    // Three bytes a letter, so a read that ends at a power of two cuts one in half.
    let thai = "ก".repeat(3000);
    let mut lab = Lab::new(json!([{ "for": "claude", "stderr": thai, "error": "Invalid API key" }]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    let s = lab.settle(&ws.id);
    let text = notes(&s, "note.failed")[0].text.clone();
    assert!(text.contains("กกก") && !text.contains('\u{FFFD}'), "{text}");
    lab.stop();
}
