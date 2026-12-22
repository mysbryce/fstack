//! Session rotation: a turn that leaves the CLI conversation at FSTACK_ROTATE_AT tokens or more makes the session write a
//! handoff note, and its next turn starts a new CLI conversation that carries the note.

mod common;

use common::{Lab, notes, said, show};
use fstack_core::{LogKind, Outcome, SessionStatus, WorkspaceState};
use serde_json::{Value, json};
use std::sync::Once;
use std::time::Duration;

/// The first lines of the app's request, and of the block that carries the note into the next conversation.
const ASK: &str = "Your CLI conversation has grown large";
const CARRIED: &str = "[your handoff note from your previous CLI conversation";
/// A note that holds a dispatch: it is plain text for the next conversation, so no worker may start from it.
const NOTE: &str = "Working on login: the form is done, the API call is left.\n<dispatch to=\"alpha\">\nGoal: Not a task\nA block in a note.\n</dispatch>";

/// Every test of this file rotates at 50 input tokens, and any turn that should not uses fewer.
fn rotate_at_50() {
    static ONCE: Once = Once::new();
    // SAFETY: set once, before this file's first runtime starts, and never changed after; each test waits here first.
    ONCE.call_once(|| unsafe { std::env::set_var("FSTACK_ROTATE_AT", "50") });
}

fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn idle(s: &WorkspaceState) -> bool {
    s.sessions.iter().all(|x| x.status != SessionStatus::Running)
}

#[test]
fn a_long_turn_is_followed_by_a_handoff_note_and_the_next_turn_starts_a_new_conversation_with_it() {
    rotate_at_50();
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": [ASK], "reply": NOTE, "usage": [10, 0, 5] },
        { "for": "claude", "match": ["[from user]\nfirst"], "reply": "One.", "usage": [200, 0, 5], "delay_ms": 600 },
        { "for": "claude", "match": ["[from user]\nsecond"], "reply": "Two.", "usage": [10, 0, 5] },
        { "for": "claude", "match": ["[from user]\nthird"], "reply": "Three.", "usage": [10, 0, 5] },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "first", None, false).unwrap();
    // Queued while the first turn runs: it must reach the new conversation, not the old one.
    lab.wait(&ws.id, "the first turn to launch", |_| {
        lab.calls_of("claude").len() == 1
    });
    lab.rt().send(&ws.id, "orchestrator", "second", None, false).unwrap();
    let s = lab.settle(&ws.id);

    let claude = lab.calls_of("claude");
    assert_eq!(claude.len(), 3, "{}", show(&s));
    // The request goes first, in the conversation that has grown, ahead of what was already waiting.
    assert!(claude[0].prompt.contains("[from user]\nfirst") && after(&claude[0].args, "--resume").is_none());
    assert!(claude[1].prompt.contains(ASK), "{}", claude[1].prompt);
    let old = after(&claude[0].args, "--session-id").expect("the first conversation's id");
    assert_eq!(after(&claude[1].args, "--resume"), Some(old));
    // Then a new conversation, with the note, and the message that waited.
    assert!(after(&claude[2].args, "--resume").is_none(), "{:?}", claude[2].args);
    assert_ne!(after(&claude[2].args, "--session-id"), Some(old));
    assert!(claude[2].prompt.contains("[from user]\nsecond"));
    assert!(claude[2].prompt.contains(CARRIED) && claude[2].prompt.contains("the API call is left"));
    assert!(!claude[2].prompt.contains(ASK));

    // The feed has the request and the note, and one line that the session started over.
    let flagged: Vec<(LogKind, &str)> = s
        .log
        .iter()
        .filter(|e| e.handoff == Some(true))
        .map(|e| (e.kind, e.from.as_str()))
        .collect();
    assert_eq!(
        flagged,
        [(LogKind::Message, "app"), (LogKind::Reply, "orchestrator")],
        "{}",
        show(&s)
    );
    let note = said(&s, "orchestrator", LogKind::Reply)
        .into_iter()
        .find(|e| e.handoff == Some(true))
        .unwrap();
    assert_eq!(note.text, NOTE);
    assert_eq!(note.stat.as_ref().map(|t| t.outcome), Some(Outcome::Ok));
    assert_eq!(notes(&s, "note.rotated").len(), 1);

    // Blocks in the note are not read: no worker, no task, no launch.
    assert_eq!(s.sessions.len(), 1, "{}", show(&s));
    assert!(s.board.tasks.is_empty());
    assert!(lab.calls_of("codex").is_empty());

    // The note went once: the conversation that carried it goes on without it, and no second rotation starts.
    lab.rt().send(&ws.id, "orchestrator", "third", None, false).unwrap();
    lab.settle(&ws.id);
    let claude = lab.calls_of("claude");
    assert_eq!(claude.len(), 4);
    assert_eq!(
        after(&claude[3].args, "--resume"),
        after(&claude[2].args, "--session-id")
    );
    assert!(claude[3].prompt.contains("[from user]\nthird") && !claude[3].prompt.contains(CARRIED));
    lab.stop();
}

#[test]
fn a_turn_of_many_small_requests_keeps_its_conversation_and_counts_its_own_tokens() {
    rotate_at_50();
    let mut lab = Lab::new(json!([
        // Ten requests of 20 tokens: the turn used 200, and the conversation is 20 long.
        { "match": ["go"], "reply": "Done.", "usage": [200, 100, 5], "tools": 9 },
    ]));
    lab.start();
    for agent in ["claude", "codex", "agy"] {
        let ws = lab.create(json!({ "orchestrator": { "agent": agent, "model": "", "effort": "" }, "roster": [] }));
        for _ in 0..3 {
            lab.rt().send(&ws.id, "orchestrator", "go", None, false).unwrap();
            lab.settle(&ws.id);
        }
        let s = lab.state(&ws.id);
        assert_eq!(lab.calls_of(agent).len(), 3, "{}", show(&s));
        assert!(notes(&s, "note.rotated").is_empty(), "{}", show(&s));
        // codex and agy report what the whole conversation used: each turn counts only what it added.
        let turns: Vec<(u64, u64, u64)> = s.turns.iter().map(|t| (t.input, t.cached, t.output)).collect();
        assert_eq!(turns, [(200, 100, 5); 3], "{agent}");
        assert_eq!(s.sessions[0].usage.input, 600, "{agent}");
    }
    lab.stop();
}

#[test]
fn the_handoff_note_is_kept_until_a_turn_that_carried_it_succeeds() {
    rotate_at_50();
    // The second message's turn is waited on and stopped before its CLI says anything, so it carries the note and fails.
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": [ASK], "reply": "Working on login.", "usage": [10, 0, 5] },
        { "for": "claude", "match": ["[from user]\nfirst"], "reply": "One.", "usage": [200, 0, 5] },
        { "for": "claude", "match": ["[from user]\nsecond"], "reply": "Two.", "usage": [10, 0, 5], "delay_ms": 60000 },
        { "for": "claude", "match": ["[from user]\nthird"], "reply": "Three.", "usage": [10, 0, 5] },
        { "for": "claude", "match": ["[from user]\nfourth"], "reply": "Four.", "usage": [10, 0, 5] },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "first", None, false).unwrap();
    lab.settle(&ws.id);
    assert_eq!(lab.calls_of("claude").len(), 2);

    lab.rt().send(&ws.id, "orchestrator", "second", None, false).unwrap();
    lab.wait(&ws.id, "the second turn to launch", |_| {
        lab.calls_of("claude").len() == 3
    });
    assert!(lab.calls_of("claude")[2].prompt.contains(CARRIED));
    lab.rt().stop(&ws.id, Some("orchestrator")).unwrap();
    let s = lab.wait(&ws.id, "the turn to be stopped", |s| {
        idle(s) && !notes(s, "note.stopped").is_empty()
    });
    assert_eq!(s.turns.last().map(|t| t.outcome), Some(Outcome::Stopped));

    // A turn that did not succeed leaves the note where it was: the next conversation starts with it again.
    lab.rt().send(&ws.id, "orchestrator", "third", None, false).unwrap();
    lab.settle(&ws.id);
    let claude = lab.calls_of("claude");
    assert_eq!(claude.len(), 4);
    assert!(after(&claude[3].args, "--resume").is_none(), "{:?}", claude[3].args);
    assert!(claude[3].prompt.contains(CARRIED) && claude[3].prompt.contains("Working on login."));

    // That one succeeded, so the note is spent.
    lab.rt().send(&ws.id, "orchestrator", "fourth", None, false).unwrap();
    lab.settle(&ws.id);
    let claude = lab.calls_of("claude");
    assert_eq!(claude.len(), 5);
    assert!(after(&claude[4].args, "--resume").is_some() && !claude[4].prompt.contains(CARRIED));
    lab.stop();
}

#[test]
fn a_handoff_request_whose_conversation_is_gone_is_dropped() {
    rotate_at_50();
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nfirst"], "reply": "One.", "usage": [200, 0, 5] },
    ]));
    lab.start();
    // The budget holds the request in the queue: the first turn is over it, and nothing starts over the budget.
    let ws = lab.create(json!({ "budget": 100 }));
    lab.rt().send(&ws.id, "orchestrator", "first", None, false).unwrap();
    let s = lab.wait(&ws.id, "the pause", |s| s.paused && idle(s));
    assert_eq!(s.sessions[0].queued, 1, "the request waits: {}", show(&s));
    assert!(
        s.log
            .iter()
            .any(|e| e.handoff == Some(true) && e.kind == LogKind::Message)
    );

    // The session moves to another CLI, which ends its conversation: there is nothing left to hand off.
    let body: Value = json!({
        "name": "team",
        "cwd": lab.work,
        "permission": "edit",
        "budget": 100,
        "orchestrator": { "agent": "codex", "model": "", "effort": "" },
        "roster": [],
    });
    lab.rt().update(&ws.id, &body).unwrap();
    lab.rt().resume(&ws.id).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(s.sessions[0].queued, 0, "{}", show(&s));
    let ask = s.log.iter().find(|e| e.handoff == Some(true)).unwrap();
    assert_eq!(ask.unsent, Some(true));
    assert!(notes(&s, "note.rotated").is_empty());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(lab.calls_of("claude").len(), 1);
    assert!(
        lab.calls_of("codex").is_empty(),
        "the request was never sent to the new CLI"
    );
    lab.stop();
}
