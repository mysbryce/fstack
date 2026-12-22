//! What the CLIs are shown besides the messages (the team, the task board and the shared context), and the review that
//! holds an orchestrator's batch before it runs.

mod common;

use common::{Call, Lab, block_on, notes, show};
use fstack_core::{AgentKind, LogKind, SessionStatus, TaskStatus, Workspace, WorkspaceState};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const REPORT: &str = "Wrote it.\n<report status=\"done\">\nchanged: thing.txt\n</report>";
// Each block's first line as `protocol/blocks.rs` writes it; the role preambles name the blocks but never start so.
const TEAM: &str = "[team, as of the start of this turn";
const BOARD: &str = "[task board, revision";
const SHARED: &str = "[shared context, revision";
const CLEARED: &str = "[shared context cleared";

/// A brief for `to` with a Goal line, as an orchestrator writes it.
fn brief(to: &str, goal: &str) -> String {
    format!("<dispatch to=\"{to}\">\nGoal: {goal}\nDo it.\n</dispatch>")
}

/// The orchestrator's answer to a message of the user.
fn on_user(text: &str, reply: &str) -> Value {
    json!({ "for": "claude", "match": [format!("[from user]\n{text}")], "reply": reply })
}

/// A codex worker's answer to a brief whose Goal line starts with `goal`.
fn worker_on(goal: &str, extra: Value) -> Value {
    let mut rule = json!({ "for": "codex", "match": [format!("[from orchestrator]\nGoal: {goal}")] });
    rule.as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap());
    rule
}

/// The settings page's body for the lab's team, and what `extra` sets over it.
fn settings(lab: &Lab, extra: Value) -> Value {
    let mut body = json!({
        "name": "team",
        "cwd": lab.work,
        "permission": "edit",
        "review": true,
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

/// A message from the user to the orchestrator, and the wait until the team is quiet again.
fn tell(lab: &Lab, ws: &Workspace, text: &str) -> WorkspaceState {
    lab.rt().send(&ws.id, "orchestrator", text, None, false).unwrap();
    lab.settle(&ws.id)
}

/// The prompt of the one launch of `agent` that holds `needle`.
fn prompt_with(lab: &Lab, agent: &str, needle: &str) -> String {
    let found: Vec<String> = lab
        .calls_of(agent)
        .into_iter()
        .filter(|c| c.prompt.contains(needle))
        .map(|c| c.prompt)
        .collect();
    assert_eq!(found.len(), 1, "launches of {agent} holding {needle:?}");
    found.into_iter().next().unwrap()
}

/// How many launches of `agent` hold `needle`: the CLIs also get calls that carry no prompt of a session.
fn launches_with(lab: &Lab, agent: &str, needle: &str) -> usize {
    lab.calls_of(agent).iter().filter(|c| c.prompt.contains(needle)).count()
}

/// Waits until the stand-in rule at `index` of the script has answered: its CLI runs.
fn wait_for_rule(lab: &Lab, index: usize) {
    let used = lab.bin.join(format!("standin-{index}.used"));
    let start = Instant::now();
    while !used.exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "rule {index} was never used");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn plain_team() -> Value {
    json!([
        on_user("build it", &brief("alpha", "Write it")),
        on_user("again", &brief("alpha", "Write more")),
        worker_on("Write", json!({ "reply": REPORT })),
        { "for": "claude", "match": ["[from alpha]"], "reply": "All done." },
    ])
}

#[test]
fn the_team_block_comes_when_a_worker_joins_and_busy_or_idle_alone_does_not_bring_it_back() {
    let mut lab = Lab::new(plain_team());
    lab.start();
    let ws = lab.create(json!({}));
    tell(&lab, &ws, "build it");
    tell(&lab, &ws, "again");

    let claude = lab.calls_of("claude");
    assert_eq!(claude.len(), 4);
    // The roster lists alpha, but no session of it exists yet: that is no team.
    assert!(claude[0].prompt.contains("[from user]\nbuild it") && !claude[0].prompt.contains(TEAM));
    // alpha started: its report comes with the team it is now part of.
    assert!(claude[1].prompt.contains("[from alpha]"));
    assert!(claude[1].prompt.contains(TEAM), "{}", claude[1].prompt);
    assert!(
        claude[1]
            .prompt
            .contains("- alpha: codex, model default, effort default; idle")
    );
    // Nothing about the team changed, though alpha went busy and idle again in between.
    assert!(claude[2].prompt.contains("[from user]\nagain") && !claude[2].prompt.contains(TEAM));
    assert!(claude[3].prompt.contains("[from alpha]") && !claude[3].prompt.contains(TEAM));
    lab.stop();
}

#[test]
fn a_worker_that_fails_is_listed_as_failed_in_the_team_block_sent_with_the_failure() {
    let mut lab = Lab::new(json!([
        on_user("build it", &brief("alpha", "Write it")),
        on_user("break it", &brief("alpha", "Break it")),
        worker_on("Write it", json!({ "reply": REPORT })),
        worker_on("Break it", json!({ "error": "Invalid API key. Please run /login" })),
        { "for": "claude", "match": ["[from alpha]"], "reply": "All done." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    tell(&lab, &ws, "build it");
    tell(&lab, &ws, "break it");
    let s = tell(&lab, &ws, "status?");

    assert_eq!(
        s.sessions.iter().find(|x| x.name == "alpha").unwrap().status,
        SessionStatus::Error
    );
    let told = prompt_with(&lab, "claude", "[from app]\nSession \"alpha\" (codex) failed");
    assert!(told.contains(TEAM));
    assert!(told.contains("- alpha: codex, model default, effort default; failed: codex exited with code 1"));
    // It was told once: the next message finds the team as it was.
    assert!(!prompt_with(&lab, "claude", "[from user]\nstatus?").contains(TEAM));
    lab.stop();
}

/// A team whose first round trip is done and whose alpha then changes model: the next orchestrator turn carries it.
fn team_with_a_changed_model(rules: Value) -> (Lab, Workspace) {
    let mut lab = Lab::new(rules);
    lab.start();
    let ws = lab.create(json!({}));
    tell(&lab, &ws, "build it");
    let roster = json!([
        { "name": "alpha", "agent": "codex", "model": "m1", "effort": "" },
        { "name": "beta", "agent": "agy", "model": "", "effort": "" },
    ]);
    let body = settings(&lab, json!({ "roster": roster, "review": false }));
    lab.rt().update(&ws.id, &body).unwrap();
    (lab, ws)
}

#[test]
fn the_team_block_is_sent_again_when_the_turn_that_carried_it_failed() {
    let mut rules = plain_team().as_array().unwrap().clone();
    rules.insert(
        0,
        json!({ "for": "claude", "match": ["[from user]\nagain"], "times": 1, "error": "Invalid API key. Please run /login" }),
    );
    let (mut lab, ws) = team_with_a_changed_model(json!(rules));
    // Its settings changed, so this turn brings the team; the CLI fails before it can have read it.
    let failed = tell(&lab, &ws, "again");
    assert_eq!(failed.sessions[0].status, SessionStatus::Error);
    let first = prompt_with(&lab, "claude", "[from user]\nagain");
    assert!(first.contains(TEAM) && first.contains("model m1"), "{first}");

    tell(&lab, &ws, "once more");
    let next = prompt_with(&lab, "claude", "[from user]\nonce more");
    assert!(next.contains(TEAM) && next.contains("model m1"), "{next}");
    // And a turn after that, which did run, does not repeat it.
    tell(&lab, &ws, "and again");
    assert!(!prompt_with(&lab, "claude", "[from user]\nand again").contains(TEAM));
    lab.stop();
}

#[test]
fn the_team_block_is_sent_again_when_the_turn_that_carried_it_was_stopped() {
    let mut rules = plain_team().as_array().unwrap().clone();
    rules.insert(
        0,
        json!({ "for": "claude", "match": ["[from user]\nagain"], "hang": true }),
    );
    let (mut lab, ws) = team_with_a_changed_model(json!(rules));
    lab.rt().send(&ws.id, "orchestrator", "again", None, false).unwrap();
    wait_for_rule(&lab, 0);
    lab.rt().stop(&ws.id, Some("orchestrator")).unwrap();
    lab.settle(&ws.id);
    assert!(prompt_with(&lab, "claude", "[from user]\nagain").contains(TEAM));

    tell(&lab, &ws, "once more");
    let next = prompt_with(&lab, "claude", "[from user]\nonce more");
    assert!(next.contains(TEAM) && next.contains("model m1"), "{next}");
    lab.stop();
}

fn titles(s: &WorkspaceState) -> Vec<(&str, &str, TaskStatus)> {
    s.board
        .tasks
        .iter()
        .map(|t| (t.title.as_str(), t.owner.as_str(), t.status))
        .collect()
}

#[test]
fn a_board_edit_of_the_user_reaches_the_orchestrator_once() {
    let mut lab = Lab::new(json!([]));
    lab.start();
    let ws = lab.create(json!({}));
    tell(&lab, &ws, "hello");
    lab.rt()
        .edit_board(&ws.id, &json!({ "op": "goal", "goal": "Ship it" }))
        .unwrap();
    let task = json!({ "op": "add", "title": "Write docs", "owner": "alpha" });
    lab.rt().edit_board(&ws.id, &task).unwrap();
    tell(&lab, &ws, "next");
    tell(&lab, &ws, "again");
    lab.rt()
        .edit_board(&ws.id, &json!({ "op": "add", "title": "Test it", "owner": "" }))
        .unwrap();
    tell(&lab, &ws, "last");

    // Nothing on the board yet: nothing to show, though the conversation is new.
    assert!(!prompt_with(&lab, "claude", "[from user]\nhello").contains(BOARD));
    let next = prompt_with(&lab, "claude", "[from user]\nnext");
    assert!(next.contains("[task board, revision 2."), "{next}");
    assert!(next.contains("goal: Ship it") && next.contains("- [todo] @alpha Write docs"));
    // Unchanged since it was shown.
    assert!(!prompt_with(&lab, "claude", "[from user]\nagain").contains(BOARD));
    let last = prompt_with(&lab, "claude", "[from user]\nlast");
    assert!(
        last.contains("[task board, revision 3.") && last.contains("- [todo] Test it"),
        "{last}"
    );
    lab.stop();
}

#[test]
fn the_orchestrators_own_plan_sets_the_board_and_is_not_read_back() {
    let plan = "Planned.\n<plan goal=\"G\">\n@alpha first task\nsecond task\n</plan>";
    let mut lab = Lab::new(json!([on_user("plan it", plan)]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = tell(&lab, &ws, "plan it");
    assert_eq!(s.board.goal, "G");
    assert_eq!(
        titles(&s),
        [
            ("first task", "alpha", TaskStatus::Todo),
            ("second task", "", TaskStatus::Todo)
        ]
    );
    assert_eq!(notes(&s, "note.plan").len(), 1);
    tell(&lab, &ws, "go on");
    assert!(!prompt_with(&lab, "claude", "[from user]\ngo on").contains(BOARD));

    // Someone else moving a task is news to it.
    lab.rt()
        .edit_board(&ws.id, &json!({ "op": "status", "id": 2, "status": "doing" }))
        .unwrap();
    tell(&lab, &ws, "check");
    let seen = prompt_with(&lab, "claude", "[from user]\ncheck");
    assert!(seen.contains(BOARD) && seen.contains("- [doing] second task"), "{seen}");
    lab.stop();
}

/// The first brief of a plan of three tasks starts the first one, and alpha keeps working on it.
fn working_on_a_plan(extra_rules: Value) -> (Lab, Workspace) {
    let plan = "<plan goal=\"G\">\n@alpha first task\nsecond task\nthird task\n</plan>";
    let mut rules = vec![
        on_user("plan it", &format!("{plan}\n{}", brief("alpha", "first task"))),
        worker_on("first task", json!({ "hang": true })),
    ];
    rules.extend(extra_rules.as_array().cloned().unwrap_or_default());
    let mut lab = Lab::new(json!(rules));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "plan it", None, false).unwrap();
    wait_for_rule(&lab, 1);
    (lab, ws)
}

#[test]
fn a_second_plan_keeps_the_task_a_worker_started_and_replaces_the_rest() {
    let replan = "<plan goal=\"G2\">\n@beta other task\nnew task\n</plan>";
    let (mut lab, ws) = working_on_a_plan(json!([on_user("replan", replan)]));
    assert_eq!(
        titles(&lab.state(&ws.id)),
        [
            ("first task", "alpha", TaskStatus::Doing),
            ("second task", "", TaskStatus::Todo),
            ("third task", "", TaskStatus::Todo)
        ]
    );
    lab.rt().send(&ws.id, "orchestrator", "replan", None, false).unwrap();
    let s = lab.wait(&ws.id, "the second plan", |s| s.board.goal == "G2");
    assert_eq!(
        titles(&s),
        [
            ("first task", "alpha", TaskStatus::Doing),
            ("other task", "beta", TaskStatus::Todo),
            ("new task", "", TaskStatus::Todo)
        ]
    );
    lab.stop();
}

#[test]
fn stopping_a_busy_worker_puts_its_task_back_to_todo() {
    let (mut lab, ws) = working_on_a_plan(json!([]));
    lab.rt().stop(&ws.id, Some("alpha")).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(
        titles(&s),
        [
            ("first task", "alpha", TaskStatus::Todo),
            ("second task", "", TaskStatus::Todo),
            ("third task", "", TaskStatus::Todo)
        ],
        "{}",
        common::show(&s)
    );
    lab.stop();
}

fn shared_rules() -> Value {
    let set = "<shared>Use tabs.</shared>";
    json!([
        on_user("setup", &format!("{set}\n{}", brief("alpha", "one"))),
        on_user("two", &brief("alpha", "two")),
        on_user("three", &brief("alpha", "three")),
    ])
}

#[test]
fn a_worker_is_shown_the_shared_context_only_when_it_changed_since_it_last_saw_it() {
    let mut lab = Lab::new(shared_rules());
    lab.start();
    let ws = lab.create(json!({}));
    let s = tell(&lab, &ws, "setup");
    assert_eq!(
        (s.shared.text.as_str(), s.shared.rev, s.shared.by.as_str()),
        ("Use tabs.", 1, "orchestrator")
    );
    assert_eq!(notes(&s, "note.sharedByAgent").len(), 1);
    tell(&lab, &ws, "two");
    lab.rt().set_shared(&ws.id, "Use spaces.").unwrap();
    tell(&lab, &ws, "three");

    let first = prompt_with(&lab, "codex", "Goal: one");
    assert!(
        first.contains("[shared context, revision 1.") && first.contains("Use tabs."),
        "{first}"
    );
    assert!(!prompt_with(&lab, "codex", "Goal: two").contains(SHARED));
    let third = prompt_with(&lab, "codex", "Goal: three");
    assert!(
        third.contains("[shared context, revision 2.") && third.contains("Use spaces."),
        "{third}"
    );
    // The orchestrator wrote the first version itself, so it is shown only the user's change.
    assert!(!prompt_with(&lab, "claude", "[from user]\ntwo").contains(SHARED));
    assert!(prompt_with(&lab, "claude", "[from user]\nthree").contains("Use spaces."));
    lab.stop();
}

#[test]
fn a_dispatch_and_the_roster_can_keep_the_shared_context_from_a_worker() {
    let both = |a: &str, b: &str, g: (&str, &str)| {
        format!(
            "<dispatch to=\"alpha\" shared=\"{a}\">\nGoal: {}\nDo it.\n</dispatch>\n<dispatch to=\"beta\" shared=\"{b}\">\nGoal: {}\nDo it.\n</dispatch>",
            g.0, g.1
        )
    };
    let mut lab = Lab::new(json!([
        on_user("hide", &both("no", "yes", ("h1", "h2"))),
        on_user("show", &both("yes", "yes", ("h3", "h4"))),
    ]));
    lab.start();
    // beta's shared context is never shown, whatever the orchestrator asks.
    let roster = json!([
        { "name": "alpha", "agent": "codex", "model": "", "effort": "" },
        { "name": "beta", "agent": "codex", "model": "", "effort": "", "shared": "off" },
    ]);
    let ws = lab.create(json!({ "roster": roster }));
    lab.rt().set_shared(&ws.id, "Plan: A").unwrap();
    tell(&lab, &ws, "hide");
    let s = tell(&lab, &ws, "show");

    assert!(prompt_with(&lab, "claude", "[from user]\nhide").contains("Plan: A"));
    assert_eq!(
        notes(&s, "note.spawnHidden").len(),
        2,
        "both workers started without it"
    );
    for goal in ["Goal: h1", "Goal: h2", "Goal: h4"] {
        assert!(!prompt_with(&lab, "codex", goal).contains(SHARED), "{goal}");
    }
    // alpha is shown it again on the orchestrator's word: the first version it never saw.
    let shown = prompt_with(&lab, "codex", "Goal: h3");
    assert!(
        shown.contains("[shared context, revision 1.") && shown.contains("Plan: A"),
        "{shown}"
    );
    assert_eq!(notes(&s, "note.sharedShown").len(), 1);
    lab.stop();
}

#[test]
fn clearing_the_shared_context_tells_only_the_sessions_that_saw_it() {
    let mut lab = Lab::new(json!([
        on_user("one", &brief("alpha", "a1")),
        on_user("two", &format!("{}\n{}", brief("alpha", "a2"), brief("beta", "b1"))),
    ]));
    lab.start();
    let roster = json!([
        { "name": "alpha", "agent": "codex", "model": "", "effort": "" },
        { "name": "beta", "agent": "codex", "model": "", "effort": "" },
    ]);
    let ws = lab.create(json!({ "roster": roster }));
    lab.rt().set_shared(&ws.id, "Use tabs.").unwrap();
    tell(&lab, &ws, "one");
    lab.rt().set_shared(&ws.id, "").unwrap();
    let s = tell(&lab, &ws, "two");

    assert_eq!(notes(&s, "note.sharedClearedByUser").len(), 1);
    assert!(prompt_with(&lab, "codex", "Goal: a1").contains("Use tabs."));
    // The ones that saw a version are told it is gone.
    assert!(prompt_with(&lab, "codex", "Goal: a2").contains(CLEARED));
    assert!(prompt_with(&lab, "claude", "[from user]\ntwo").contains(CLEARED));
    // beta starts after it was cleared: it never saw one, so it has nothing to forget.
    let b1 = prompt_with(&lab, "codex", "Goal: b1");
    assert!(!b1.contains(CLEARED) && !b1.contains(SHARED), "{b1}");
    lab.stop();
}

fn round_trip(extra: Value) -> Value {
    let mut rules = vec![
        on_user("build it", &brief("alpha", "Write it")),
        worker_on("Write it", json!({ "reply": REPORT })),
        json!({ "for": "claude", "match": ["[from alpha]"], "reply": "All done: the thing is written." }),
    ];
    rules.extend(extra.as_array().cloned().unwrap_or_default());
    json!(rules)
}

#[test]
fn a_reply_with_only_a_plan_is_held_and_the_plan_applies_when_approved() {
    let plan = "Planned.\n<plan goal=\"G\">\n@alpha one\ntwo\n</plan>";
    let mut lab = Lab::new(json!([on_user("plan it", plan)]));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "plan it", None, false).unwrap();
    let held = lab.wait(&ws.id, "the plan held", |s| s.review.is_some());
    let review = held.review.clone().unwrap();
    assert!(review.dispatches.is_empty() && review.shared.is_none());
    assert_eq!(review.plan.as_ref().unwrap().items.len(), 2);
    // Nothing of it happened yet.
    assert!(held.board.goal.is_empty() && held.board.tasks.is_empty());
    assert_eq!(notes(&lab.settle(&ws.id), "note.reviewWaiting").len(), 1);

    assert!(block_on(lab.rt().review(&ws.id, review.id, true, "")).unwrap());
    let s = lab.settle(&ws.id);
    assert!(s.review.is_none());
    assert_eq!(s.board.goal, "G");
    assert_eq!(
        titles(&s),
        [("one", "alpha", TaskStatus::Todo), ("two", "", TaskStatus::Todo)]
    );
    assert_eq!(notes(&s, "note.reviewApproved").len(), 1);
    assert_eq!(s.sessions.len(), 1, "a plan starts no worker");
    lab.stop();
}

#[test]
fn a_reply_with_only_shared_context_is_held_and_the_text_applies_when_approved() {
    let mut lab = Lab::new(json!([on_user("share it", "Noted.\n<shared>Use tabs.</shared>")]));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "share it", None, false).unwrap();
    let held = lab.wait(&ws.id, "the shared context held", |s| s.review.is_some());
    let review = held.review.clone().unwrap();
    assert_eq!(review.shared.as_deref(), Some("Use tabs."));
    assert!(review.dispatches.is_empty() && review.plan.is_none());
    assert_eq!(held.shared.rev, 0, "{}", held.shared.text);

    assert!(block_on(lab.rt().review(&ws.id, review.id, true, "")).unwrap());
    let s = lab.settle(&ws.id);
    assert!(s.review.is_none());
    assert_eq!(
        (s.shared.text.as_str(), s.shared.rev, s.shared.by.as_str()),
        ("Use tabs.", 1, "orchestrator")
    );
    lab.stop();
}

#[test]
fn a_rejected_plan_and_shared_context_change_nothing_and_the_orchestrator_is_told_so() {
    let both = "<plan goal=\"G\">\none\n</plan>\n<shared>Use tabs.</shared>";
    let mut lab = Lab::new(json!([
        on_user("both", both),
        { "for": "claude", "match": ["The user rejected your last batch"], "reply": "Understood." },
    ]));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "both", None, false).unwrap();
    let review = lab
        .wait(&ws.id, "the batch held", |s| s.review.is_some())
        .review
        .unwrap();
    assert!(block_on(lab.rt().review(&ws.id, review.id, false, "")).unwrap());
    let s = lab.settle(&ws.id);

    assert!(s.board.goal.is_empty() && s.board.tasks.is_empty() && s.shared.text.is_empty());
    let told = prompt_with(&lab, "claude", "The user rejected your last batch");
    assert!(
        told.contains(
            "no dispatch was sent, the plan was not applied, the shared context did not change.\nThey left no note"
        ),
        "{told}"
    );
    lab.stop();
}

#[test]
fn an_approved_batch_that_no_longer_fits_the_settings_sends_nothing_and_the_orchestrator_is_told() {
    let to_gamma = "<dispatch to=\"gamma\" agent=\"codex\">\nGoal: Write it\nWrite the thing.\n</dispatch>";
    let mut lab = Lab::new(json!([
        on_user("build it", to_gamma),
        { "for": "claude", "match": ["no longer fits"], "reply": "Understood." },
    ]));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let review = lab
        .wait(&ws.id, "the batch held", |s| s.review.is_some())
        .review
        .unwrap();
    assert_eq!(
        (
            review.dispatches[0].to.as_str(),
            review.dispatches[0].effective.agent.as_str()
        ),
        ("gamma", "codex")
    );

    // codex is switched off for the workspace after the card was shown.
    let roster = json!([
        { "name": "alpha", "agent": "agy", "model": "", "effort": "" },
        { "name": "beta", "agent": "agy", "model": "", "effort": "" },
    ]);
    let body = settings(&lab, json!({ "roster": roster, "agents": ["claude", "agy"] }));
    lab.rt().update(&ws.id, &body).unwrap();
    assert!(block_on(lab.rt().review(&ws.id, review.id, true, "")).unwrap());
    let s = lab.settle(&ws.id);

    assert!(s.review.is_none());
    assert_eq!(notes(&s, "note.reviewInvalid").len(), 1);
    assert!(notes(&s, "note.reviewApproved").is_empty());
    assert_eq!(s.sessions.len(), 1, "gamma was not started");
    assert_eq!(launches_with(&lab, "codex", "Goal: Write it"), 0);
    let told = prompt_with(&lab, "claude", "no longer fits");
    assert!(told.contains("none of it happened"), "{told}");
    assert!(
        told.contains("Block to=\"gamma\": this workspace does not allow codex: use claude, agy"),
        "{told}"
    );
    lab.stop();
}

#[test]
fn an_approved_batch_that_would_now_run_differently_comes_back_as_a_new_card() {
    let mut lab = Lab::new(round_trip(json!([])));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let old = lab
        .wait(&ws.id, "the batch held", |s| s.review.is_some())
        .review
        .unwrap();
    assert_eq!(old.dispatches[0].effective.agent, "codex");

    // alpha moves to agy while the card waits: still allowed, but not what the user looked at.
    let roster = json!([
        { "name": "alpha", "agent": "agy", "model": "", "effort": "" },
        { "name": "beta", "agent": "agy", "model": "", "effort": "" },
    ]);
    lab.rt()
        .update(&ws.id, &settings(&lab, json!({ "roster": roster })))
        .unwrap();
    // A card's id is the clock at that moment.
    std::thread::sleep(Duration::from_millis(10));
    assert!(!block_on(lab.rt().review(&ws.id, old.id, true, "")).unwrap());
    let s = lab.state(&ws.id);
    let card = s.review.clone().expect("the card is shown again");
    assert_ne!(card.id, old.id);
    assert_eq!(card.dispatches[0].effective.agent, "agy");
    assert_eq!(notes(&s, "note.reviewChanged").len(), 1);
    assert_eq!(s.sessions.len(), 1, "nothing was sent");
    // The old card is not a decision for the new one.
    assert!(!block_on(lab.rt().review(&ws.id, old.id, true, "")).unwrap());
    assert_eq!(lab.state(&ws.id).review.unwrap().id, card.id);

    assert!(block_on(lab.rt().review(&ws.id, card.id, true, "")).unwrap());
    let s = lab.settle(&ws.id);
    assert_eq!(launches_with(&lab, "agy", "Goal: Write it"), 1);
    assert_eq!(launches_with(&lab, "codex", "Goal: Write it"), 0);
    assert_eq!(
        s.sessions.iter().find(|x| x.name == "alpha").unwrap().agent,
        AgentKind::Agy
    );
    assert_eq!(notes(&s, "note.reviewApproved").len(), 1);
    lab.stop();
}

#[test]
fn a_batch_held_for_review_survives_a_restart_and_keeps_the_orchestrator_waiting() {
    let mut lab = Lab::new(round_trip(json!([])));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let held = lab
        .wait(&ws.id, "the batch held", |s| s.review.is_some())
        .review
        .unwrap();
    lab.stop();
    lab.start();

    assert_eq!(lab.state(&ws.id).review, Some(held.clone()));
    // A message to the orchestrator waits behind the held batch: the CLI is not launched again.
    lab.rt()
        .send(&ws.id, "orchestrator", "wait for me", None, false)
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let s = lab.state(&ws.id);
    assert_eq!((s.sessions[0].status, s.sessions[0].queued), (SessionStatus::Idle, 1));
    assert_eq!(lab.calls_of("claude").len(), 1);

    assert!(block_on(lab.rt().review(&ws.id, held.id, true, "")).unwrap());
    // Deciding twice is a no-op.
    assert!(!block_on(lab.rt().review(&ws.id, held.id, false, "")).unwrap());
    let s = lab.settle(&ws.id);
    assert!(s.review.is_none());
    assert_eq!(notes(&s, "note.reviewApproved").len(), 1);
    assert_eq!(
        launches_with(&lab, "codex", "Goal: Write it"),
        1,
        "{}",
        common::show(&s)
    );
    assert!(prompt_with(&lab, "claude", "[from user]\nwait for me").contains("wait for me"));
    assert!(
        s.log
            .iter()
            .any(|e| e.kind == LogKind::Reply && e.from == "orchestrator" && e.text.contains("All done"))
    );
    lab.stop();
}

#[test]
fn an_approved_message_is_dropped_when_its_worker_moved_to_another_cli_before_it_ran() {
    let mut lab = Lab::new(round_trip(json!([
        { "for": "claude", "match": ["was not sent"], "reply": "Noted." },
    ])));
    lab.start();
    let ws = lab.create(json!({ "review": true }));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let review = lab
        .wait(&ws.id, "the batch held", |s| s.review.is_some())
        .review
        .unwrap();
    // Paused, so the approved message waits in alpha's queue instead of starting at once.
    lab.rt().stop(&ws.id, None).unwrap();
    assert!(block_on(lab.rt().review(&ws.id, review.id, true, "")).unwrap());
    let s = lab.state(&ws.id);
    let alpha = s.sessions.iter().find(|x| x.name == "alpha").expect("alpha exists");
    assert_eq!((alpha.queued, alpha.status), (1, SessionStatus::Idle));

    let roster = json!([
        { "name": "alpha", "agent": "agy", "model": "", "effort": "" },
        { "name": "beta", "agent": "agy", "model": "", "effort": "" },
    ]);
    lab.rt()
        .update(&ws.id, &settings(&lab, json!({ "roster": roster })))
        .unwrap();
    lab.rt().resume(&ws.id).unwrap();
    let s = lab.settle(&ws.id);

    assert_eq!(notes(&s, "note.pinChanged").len(), 1, "{}", common::show(&s));
    assert_eq!(launches_with(&lab, "codex", "Goal: Write it"), 0);
    assert_eq!(launches_with(&lab, "agy", "Goal: Write it"), 0);
    let told = prompt_with(&lab, "claude", "was not sent");
    assert!(
        told.contains("Your approved message to \"alpha\" was not sent: its agent changed from codex to agy"),
        "{told}"
    );
    lab.stop();
}

// What the orchestrator allows

const LEVEL: &str = "[permission, set by the user.";
const ALLOW_IT: &str = "<dispatch to=\"beta\" permission=\"full\">\nnpm test is allowed: run it\n</dispatch>";

fn is_full(call: &Call) -> bool {
    call.args.iter().any(|a| a == "--dangerously-skip-permissions")
}

#[test]
fn at_auto_the_orchestrator_allows_a_refused_worker_one_full_turn() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": "<dispatch to=\"beta\">\nGoal: Test it\nRun it.\n</dispatch>" },
        { "for": "agy", "match": ["Goal: Test it"], "reply": "<report status=\"blocked\">\nneed: npm test, refused\n</report>" },
        { "for": "claude", "match": ["need: npm test, refused"], "reply": ALLOW_IT },
        { "for": "agy", "match": ["npm test is allowed"], "reply": "<report status=\"done\">\ncheck: npm test ok\n</report>" },
        { "for": "claude", "match": ["check: npm test ok"], "reply": "<dispatch to=\"beta\">\nGoal: Tidy up\nGo.\n</dispatch>" },
        { "for": "agy", "match": ["Goal: Tidy up"], "reply": "<report status=\"done\">\nnote: tidy\n</report>" },
        { "for": "claude", "match": ["note: tidy"], "reply": "All done." },
    ]));
    lab.start();
    let ws = lab.create(json!({ "permission": "auto" }));
    tell(&lab, &ws, "build it");
    let s = lab.settle(&ws.id);

    let full: Vec<bool> = lab.calls_of("agy").iter().map(is_full).collect();
    assert_eq!(full, [false, true, false], "{}", show(&s));
    assert_eq!(notes(&s, "note.fullTurn").len(), 1, "{}", show(&s));
    // Told once, at the start: a conversation that goes on has it.
    let told: Vec<bool> = lab
        .calls_of("claude")
        .iter()
        .map(|c| c.prompt.contains(LEVEL))
        .collect();
    assert_eq!(told, [true, false, false, false]);
    lab.stop();
}

#[test]
fn a_level_lowered_while_a_batch_waits_for_review_holds_and_the_orchestrator_is_told() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": ALLOW_IT },
        { "for": "claude", "match": ["only the user can allow more"], "reply": "Then you have to raise it." },
    ]));
    lab.start();
    let ws = lab.create(json!({ "permission": "auto", "review": true }));
    let held = tell(&lab, &ws, "build it").review.expect("the batch waits");
    assert_eq!(held.dispatches[0].permission, Some(fstack_core::Permission::Full));

    lab.rt().update(&ws.id, &settings(&lab, json!({}))).unwrap();
    assert!(block_on(lab.rt().review(&ws.id, held.id, true, "")).unwrap());
    let s = lab.settle(&ws.id);
    assert!(lab.calls_of("agy").is_empty(), "{}", show(&s));
    let last = &lab.calls_of("claude")[1].prompt;
    assert!(last.contains(LEVEL) && last.contains("Edit files."), "{last}");
    lab.stop();
}

#[test]
fn a_level_lowered_while_an_allowed_turn_is_queued_holds_for_it() {
    let start = "<dispatch to=\"beta\">\nGoal: Long job\nGo.\n</dispatch>";
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nstart it"], "reply": start },
        { "for": "agy", "match": ["Goal: Long job"], "reply": "<report status=\"done\">\nnote: long\n</report>", "delay_ms": 3000 },
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": ALLOW_IT },
        { "for": "agy", "match": ["npm test is allowed"], "reply": "<report status=\"done\">\nnote: ran\n</report>" },
    ]));
    lab.start();
    let ws = lab.create(json!({ "permission": "auto" }));
    let say = |text: &str| lab.rt().send(&ws.id, "orchestrator", text, None, false).unwrap();
    let beta = |s: &WorkspaceState| {
        s.sessions
            .iter()
            .find(|x| x.name == "beta")
            .map(|x| (x.status, x.queued))
    };
    say("start it");
    lab.wait(&ws.id, "beta to work", |s| beta(s) == Some((SessionStatus::Running, 0)));
    say("build it");
    lab.wait(&ws.id, "the allowed turn to queue", |s| {
        beta(s) == Some((SessionStatus::Running, 1))
    });
    lab.rt()
        .update(&ws.id, &settings(&lab, json!({ "review": false })))
        .unwrap();
    let s = lab.settle(&ws.id);
    let full: Vec<bool> = lab.calls_of("agy").iter().map(is_full).collect();
    assert_eq!(full, [false, false], "{}", show(&s));
    lab.stop();
}
