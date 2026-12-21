//! The token budget, and what a turn's record says: when the workspace warns, pauses and grants an extra turn, and the
//! numbers each turn is kept with. Usage is input (cached tokens counted once, inside it) plus output, over every session.

mod common;

use common::{Lab, notes, said, show};
use fstack_core::{LogKind, Outcome, Session, SessionStatus, Workspace, WorkspaceState};
use serde_json::{Value, json};
use std::time::Duration;

const DISPATCH: &str = "Sending it to alpha.\n<dispatch to=\"alpha\">\nGoal: Write it\nWrite the thing.\n</dispatch>";
const REPORT: &str = "Wrote it.\n<report status=\"done\">\nchanged: thing.txt\n</report>";

fn idle(s: &WorkspaceState) -> bool {
    s.sessions.iter().all(|x| x.status != SessionStatus::Running)
}

fn lead(s: &WorkspaceState) -> &Session {
    s.sessions.iter().find(|x| x.name == "orchestrator").expect("a lead")
}

/// What the budget counts.
fn used(s: &WorkspaceState) -> u64 {
    s.sessions.iter().map(|x| x.usage.input + x.usage.output).sum::<u64>() + s.retired.input + s.retired.output
}

/// The body `Lab::create` sends, for an update that must keep everything but what `extra` changes.
fn config(lab: &Lab, extra: Value) -> Value {
    let mut body = json!({
        "name": "team",
        "cwd": lab.work,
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
    body
}

fn pause(lab: &Lab, id: &str) -> WorkspaceState {
    lab.wait(id, "the workspace to pause", |s| s.paused && idle(s))
}

/// A budget of 1000: 'fill' takes it to 1010 (the stand-in answers after 500 ms, so a message sent once it has launched
/// queues behind it) and 'more' answers with a dispatch to alpha.
fn over_budget_rules() -> Value {
    json!([
        { "for": "claude", "match": ["[from user]\nfill"], "reply": "Filled.", "usage": [990, 0, 20], "delay_ms": 500 },
        { "for": "claude", "match": ["[from user]\nmore"], "reply": DISPATCH, "usage": [10, 0, 5] },
        { "for": "claude", "match": ["[from user]\nnext"], "reply": "Next.", "usage": [10, 0, 5] },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"], "reply": REPORT, "usage": [10, 0, 5] },
    ])
}

/// Over the budget with 'more' queued: the workspace has paused, and 'more' has not run.
fn paused_over_budget(lab: &mut Lab) -> Workspace {
    lab.start();
    let ws = lab.create(json!({ "budget": 1000 }));
    lab.rt().send(&ws.id, "orchestrator", "fill", None, false).unwrap();
    lab.wait(&ws.id, "fill to launch", |_| lab.calls_of("claude").len() == 1);
    lab.rt().send(&ws.id, "orchestrator", "more", None, false).unwrap();
    let s = pause(lab, &ws.id);
    assert_eq!(used(&s), 1010, "{}", show(&s));
    assert_eq!(notes(&s, "note.budgetPause").len(), 1, "{}", show(&s));
    assert_eq!((lead(&s).status, lead(&s).queued), (SessionStatus::Idle, 1));
    ws
}

/// Over the budget with nothing queued: nothing pauses, as a pause needs a message waiting for its turn.
fn over_budget_and_idle(lab: &mut Lab) -> Workspace {
    lab.start();
    let ws = lab.create(json!({ "budget": 1000 }));
    lab.rt().send(&ws.id, "orchestrator", "fill", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(used(&s), 1010);
    assert!(!s.paused);
    ws
}

#[test]
fn the_workspace_warns_once_at_80_percent_and_pauses_at_100_with_the_queue_kept() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nm1"], "reply": "One.", "usage": [700, 0, 50] },
        { "for": "claude", "match": ["[from user]\nm2"], "reply": "Two.", "usage": [100, 0, 10] },
        { "for": "claude", "match": ["[from user]\nm3"], "reply": "Three.", "usage": [140, 0, 10], "delay_ms": 500 },
        { "for": "claude", "match": ["[from user]\nm4"], "reply": "Four.", "usage": [10, 0, 5] },
    ]));
    lab.start();
    let ws = lab.create(json!({ "budget": 1000 }));

    // 750 of 1000: nothing yet.
    lab.rt().send(&ws.id, "orchestrator", "m1", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert!(notes(&s, "note.budgetWarn").is_empty() && !s.paused, "{}", show(&s));

    // 860: one note, and the team carries on.
    lab.rt().send(&ws.id, "orchestrator", "m2", None, false).unwrap();
    let s = lab.settle(&ws.id);
    let warned = notes(&s, "note.budgetWarn");
    assert_eq!(warned.len(), 1, "{}", show(&s));
    assert!(
        warned[0].text.contains("860 of the 1000-token budget"),
        "{}",
        warned[0].text
    );
    assert!(!s.paused);

    // 1010 while m4 waits: the turn that ran past the budget finishes, and m4 is not started.
    lab.rt().send(&ws.id, "orchestrator", "m3", None, false).unwrap();
    lab.wait(&ws.id, "m3 to launch", |_| lab.calls_of("claude").len() == 3);
    lab.rt().send(&ws.id, "orchestrator", "m4", None, false).unwrap();
    let s = pause(&lab, &ws.id);
    assert_eq!(used(&s), 1010);
    assert_eq!(notes(&s, "note.budgetPause").len(), 1, "{}", show(&s));
    // Past 80% for the third turn running, and still one note.
    assert_eq!(notes(&s, "note.budgetWarn").len(), 1);
    assert_eq!(lead(&s).queued, 1);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(lab.calls_of("claude").len(), 3, "no turn starts over the budget");

    // A restart keeps the pause, the queue and the fact that the 80% note was written.
    lab.stop();
    lab.start();
    let s = lab.state(&ws.id);
    assert!(s.paused);
    assert_eq!(lead(&s).queued, 1);
    assert_eq!(notes(&s, "note.budgetWarn").len(), 1);

    // The extra turn runs m4 and ends past 80% again: the note is not written a second time.
    lab.rt().resume(&ws.id).unwrap();
    let s = lab.wait(&ws.id, "m4 to be answered", |s| s.log.iter().any(|e| e.text == "Four."));
    assert_eq!(lab.calls_of("claude").len(), 4);
    assert!(lab.calls_of("claude")[3].prompt.contains("[from user]\nm4"));
    assert_eq!(notes(&s, "note.budgetWarn").len(), 1, "{}", show(&s));
    lab.stop();
}

#[test]
fn a_user_message_does_not_get_past_the_pause_and_each_resume_runs_exactly_one_more_turn() {
    let mut lab = Lab::new(over_budget_rules());
    let ws = paused_over_budget(&mut lab);

    // The message takes the pause away, and the budget puts it back before anything starts.
    lab.rt().send(&ws.id, "orchestrator", "again", None, false).unwrap();
    let s = lab.state(&ws.id);
    assert!(s.paused, "{}", show(&s));
    assert_eq!(lead(&s).queued, 2);
    assert_eq!(notes(&s, "note.budgetPause").len(), 2);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(lab.calls_of("claude").len(), 1);

    // One turn, which takes both messages. Its dispatch then waits in alpha's queue, behind the pause.
    lab.rt().resume(&ws.id).unwrap();
    let s = lab.wait(&ws.id, "alpha's dispatch to wait behind the pause", |s| {
        s.paused && idle(s) && s.sessions.iter().any(|x| x.name == "alpha")
    });
    let claude = lab.calls_of("claude");
    assert_eq!(claude.len(), 2, "{}", show(&s));
    assert!(claude[1].prompt.contains("[from user]\nmore\n\n[from user]\nagain"));
    let alpha = s.sessions.iter().find(|x| x.name == "alpha").unwrap();
    assert_eq!((alpha.status, alpha.queued), (SessionStatus::Idle, 1));
    assert_eq!(lead(&s).queued, 0);
    assert!(lab.calls_of("codex").is_empty());

    // The next resume is one more turn: alpha's, whose report then waits for the orchestrator.
    lab.rt().resume(&ws.id).unwrap();
    let s = lab.wait(&ws.id, "alpha's report to wait behind the pause", |s| {
        s.paused && idle(s) && lead(s).queued == 1
    });
    assert_eq!(lab.calls_of("codex").len(), 1, "{}", show(&s));
    assert_eq!(lab.calls_of("claude").len(), 2);
    lab.stop();
}

#[test]
fn a_resume_with_nothing_waiting_leaves_its_extra_turn_to_the_next_message() {
    let mut lab = Lab::new(over_budget_rules());
    let ws = over_budget_and_idle(&mut lab);

    lab.rt().resume(&ws.id).unwrap();
    lab.rt().send(&ws.id, "orchestrator", "next", None, false).unwrap();
    lab.wait(&ws.id, "next to be answered", |s| {
        s.log.iter().any(|e| e.text == "Next.")
    });
    assert_eq!(lab.calls_of("claude").len(), 2);

    // The extra turn is spent: a second message waits behind the pause.
    lab.rt().send(&ws.id, "orchestrator", "more", None, false).unwrap();
    let s = pause(&lab, &ws.id);
    assert_eq!(lead(&s).queued, 1);
    assert_eq!(lab.calls_of("claude").len(), 2);
    lab.stop();
}

#[test]
fn the_extra_turn_lapses_when_the_budget_changes() {
    let mut lab = Lab::new(over_budget_rules());
    let ws = over_budget_and_idle(&mut lab);

    lab.rt().resume(&ws.id).unwrap();
    // 900 is still under what was used (1010): the budget is another one, and the extra turn was for the old one.
    lab.rt()
        .update(&ws.id, &config(&lab, json!({ "budget": 900 })))
        .unwrap();
    lab.rt().send(&ws.id, "orchestrator", "next", None, false).unwrap();
    let s = pause(&lab, &ws.id);
    assert_eq!(lead(&s).queued, 1, "{}", show(&s));
    assert_eq!(notes(&s, "note.budgetPause").len(), 1);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(lab.calls_of("claude").len(), 1, "no turn starts over the new budget");

    // Raised past what was used, the message runs as any other, and nothing is left of the pause.
    lab.rt()
        .update(&ws.id, &config(&lab, json!({ "budget": 100_000 })))
        .unwrap();
    lab.rt().resume(&ws.id).unwrap();
    lab.wait(&ws.id, "next to be answered", |s| {
        s.log.iter().any(|e| e.text == "Next.")
    });
    assert!(!lab.state(&ws.id).paused);
    lab.stop();
}

#[test]
fn changing_the_budget_arms_the_80_percent_note_again() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nm1"], "reply": "One.", "usage": [850, 0, 10] },
    ]));
    lab.start();
    let ws = lab.create(json!({ "budget": 1000 }));
    lab.rt().send(&ws.id, "orchestrator", "m1", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(notes(&s, "note.budgetWarn").len(), 1, "{}", show(&s));

    // Not the budget: nothing to say again.
    lab.rt()
        .update(&ws.id, &config(&lab, json!({ "budget": 1000, "name": "renamed" })))
        .unwrap();
    assert_eq!(notes(&lab.state(&ws.id), "note.budgetWarn").len(), 1);
    // A budget with room: 860 is under 80% of 2000.
    lab.rt()
        .update(&ws.id, &config(&lab, json!({ "budget": 2000 })))
        .unwrap();
    assert_eq!(notes(&lab.state(&ws.id), "note.budgetWarn").len(), 1);
    // Back to a budget that 860 is past 80% of: the note comes at once, without another turn.
    lab.rt()
        .update(&ws.id, &config(&lab, json!({ "budget": 1000 })))
        .unwrap();
    let s = lab.state(&ws.id);
    let warned = notes(&s, "note.budgetWarn");
    assert_eq!(warned.len(), 2, "{}", show(&s));
    assert!(warned[1].text.contains("860 of the 1000-token budget"));
    assert!(!s.paused);
    lab.stop();
}

#[test]
fn a_turn_running_when_the_budget_runs_out_finishes_and_keeps_its_tokens() {
    let both = "Starting both.\n<dispatch to=\"slow\" agent=\"codex\">\nGoal: Slow\nGo slowly.\n</dispatch>\n<dispatch to=\"fast\" agent=\"codex\">\nGoal: Fast\nGo fast.\n</dispatch>";
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild"], "reply": both, "usage": [20, 0, 5] },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Fast"], "reply": REPORT, "usage": [500, 0, 10], "delay_ms": 300 },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Slow"], "reply": REPORT, "usage": [30, 0, 5], "delay_ms": 2000 },
    ]));
    lab.start();
    let ws = lab.create(json!({ "budget": 400 }));
    lab.rt().send(&ws.id, "orchestrator", "build", None, false).unwrap();
    // Fast uses up the budget about 300 ms in; slow, launched with it, is still running then and ends 2 s in.
    let s = lab.wait(&ws.id, "the slow worker to end", |s| {
        s.turns.iter().any(|t| t.session == "slow")
    });

    let order: Vec<&str> = s.turns.iter().map(|t| t.session.as_str()).collect();
    assert_eq!(order, ["orchestrator", "fast", "slow"], "{}", show(&s));
    assert_eq!(s.turns[2].outcome, Outcome::Done);
    assert!(said(&s, "slow", LogKind::Reply)[0].report.is_some());
    assert_eq!(used(&s), 25 + 510 + 35, "its tokens count, past the budget");
    // The pause came when fast ended; both reports wait, and the orchestrator is not started for either.
    assert!(s.paused);
    assert_eq!(notes(&s, "note.budgetPause").len(), 1, "{}", show(&s));
    assert_eq!(lead(&s).queued, 2);
    assert_eq!(lab.calls_of("claude").len(), 1);
    assert_eq!(lab.calls_of("codex").len(), 2);
    lab.stop();
}

#[test]
fn every_turn_is_recorded_with_its_time_model_effort_and_tokens_and_shown_once() {
    let check =
        "<dispatch to=\"beta\" model=\"gemini-x\" effort=\"low\">\nGoal: Check it\nCheck the thing.\n</dispatch>";
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild"], "reply": check, "usage": [30, 10, 5], "delay_ms": 300 },
        { "for": "agy", "match": ["[from orchestrator]\nGoal: Check it"], "reply": REPORT },
        { "for": "claude", "match": ["[from beta]"], "reply": "All checked.", "usage": [40, 0, 6] },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build", None, false).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(s.turns.len(), 3, "{}", show(&s));

    // The orchestrator's first turn: from the CLI's launch, so at least what the stand-in waited. The model is the one
    // the CLI reported, and the effort the default one.
    let first = &s.turns[0];
    assert!((300..10_000).contains(&first.ms), "{} ms", first.ms);
    assert_eq!((first.model.as_str(), first.effort.as_str()), ("stand-in", ""));
    assert_eq!((first.input, first.cached, first.output), (30, 10, 5));
    assert_eq!(first.outcome, Outcome::Ok);

    // The worker started with the model and effort the dispatch chose, and the CLI was given them.
    let beta = &s.turns[1];
    assert!(beta.ms > 0);
    assert_eq!((beta.session.as_str(), beta.outcome), ("beta", Outcome::Done));
    assert_eq!((beta.model.as_str(), beta.effort.as_str()), ("gemini-x", "low"));
    let args = &lab.calls_of("agy")[0].args;
    let after = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    assert_eq!(
        (
            after("--model").map(String::as_str),
            after("--effort").map(String::as_str)
        ),
        (Some("gemini-x"), Some("low"))
    );
    assert_eq!(s.turns[2].output, 6);

    // Each turn is on the feed once, with the same numbers: the dispatch-only turn on its notice, the others on a reply.
    let shown: Vec<_> = s.log.iter().filter_map(|e| e.stat.clone()).collect();
    assert_eq!(shown, s.turns, "{}", show(&s));
    let notice = notes(&s, "note.turn");
    assert_eq!(notice.len(), 1);
    assert_eq!(
        notice[0].stat.as_ref().map(|t| t.session.as_str()),
        Some("orchestrator")
    );
    lab.stop();
}

#[test]
fn a_turn_that_fails_for_good_is_recorded_as_an_error_and_not_run_again() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "error": "Invalid API key. Please run /login" },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "hello", None, false).unwrap();
    let s = lab.settle(&ws.id);

    assert_eq!(s.turns.len(), 1, "{}", show(&s));
    let turn = &s.turns[0];
    assert_eq!(turn.outcome, Outcome::Error);
    assert!(turn.ms > 0);
    assert_eq!((turn.input, turn.output), (0, 0));
    // The notice that stands for the turn carries its numbers.
    let failed = notes(&s, "note.failed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].stat.as_ref(), Some(turn));
    assert_eq!(lead(&s).status, SessionStatus::Error);
    assert!(lead(&s).retry.is_none());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        lab.calls_of("claude").len(),
        1,
        "a key that is refused is not tried again"
    );
    lab.stop();
}
