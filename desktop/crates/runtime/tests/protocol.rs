//! The block rules at run time: what a refused reply does, who may start, move or remove a worker, and what the sessions
//! that messaged a worker are sent back.

mod common;

use common::{Call, Lab, notes, said, show};
use fstack_core::{AgentKind, LogKind, Outcome, Role, SessionStatus, TaskStatus, WorkspaceState};
use serde_json::{Value, json};

const WRITE_IT: &str = "<dispatch to=\"alpha\">\nGoal: Write it\nWrite the thing.\n</dispatch>";
/// A dispatch with no closing tag: the cheapest reply the parser refuses.
const UNCLOSED: &str = "Sending.\n<dispatch to=\"alpha\">\nGoal: Write it\nWrite the thing.";

fn dispatch(to: &str, agent: &str, goal: &str) -> String {
    format!("<dispatch to=\"{to}\" agent=\"{agent}\">\nGoal: {goal}\nGo.\n</dispatch>")
}

fn user_says(lab: &Lab, id: &str, text: &str) -> WorkspaceState {
    lab.rt().send(id, "orchestrator", text, None, false).unwrap();
    lab.settle(id)
}

/// The launch of `agent` whose prompt holds `needle`.
fn call_with(lab: &Lab, agent: &str, needle: &str) -> Call {
    let calls = lab.calls_of(agent);
    calls
        .iter()
        .find(|c| c.prompt.contains(needle))
        .unwrap_or_else(|| {
            let prompts: Vec<&str> = calls.iter().map(|c| c.prompt.as_str()).collect();
            panic!("no {agent} call was given {needle:?}; they got {prompts:#?}")
        })
        .clone()
}

fn workers(s: &WorkspaceState) -> Vec<&str> {
    s.sessions
        .iter()
        .filter(|x| x.role == Role::Worker)
        .map(|x| x.name.as_str())
        .collect()
}

fn param(s: &WorkspaceState, key: &str, name: &str) -> String {
    notes(s, key)[0].params.as_ref().expect("a notice with parameters")[name].to_string()
}

// A refused batch

/// The orchestrator's reply holds one good dispatch, a bad block and a shared context change.
fn refused_batch(bad: &str, why: &str) {
    let reply = format!("Starting both.\n{WRITE_IT}\n{bad}\n<shared>\nplan: x\n</shared>");
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": reply },
        { "for": "claude", "match": ["broke the block format"], "reply": "Fixing it." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "build it");

    // None of it ran: not even the dispatch that was fine.
    assert!(lab.calls_of("codex").is_empty(), "alpha ran");
    assert!(lab.calls_of("agy").is_empty());
    assert_eq!(workers(&s), Vec::<&str>::new(), "{}", show(&s));
    assert!(notes(&s, "note.spawn").is_empty());
    assert_eq!(
        (s.shared.text.as_str(), s.shared.rev),
        ("", 0),
        "the shared context changed"
    );
    // The text outside the blocks still reaches the user.
    assert_eq!(said(&s, "orchestrator", LogKind::Reply)[0].text, "Starting both.");
    // One notice for the reply, and the errors go back to the orchestrator as the app's message.
    assert_eq!(notes(&s, "note.protocolError").len(), 1, "{}", show(&s));
    assert!(notes(&s, "note.protocolPause").is_empty());
    let calls = lab.calls_of("claude");
    assert_eq!(calls.len(), 2, "{}", show(&s));
    let told = &calls[1].prompt;
    assert!(
        told.contains("[from app]\nYour last reply broke the block format"),
        "{told}"
    );
    assert!(told.contains(why), "{told}");
    assert!(told.contains("Fix these and send all the blocks from that reply again"));
    lab.stop();
}

#[test]
fn a_batch_with_an_agent_that_is_not_a_cli_is_refused_whole() {
    refused_batch(
        "<dispatch to=\"w9\" agent=\"gpt\">\nGoal: Other\nDo it.\n</dispatch>",
        "agent must be claude, codex, agy, api",
    );
}

#[test]
fn a_dispatch_to_api_is_refused_while_no_provider_is_set_up() {
    refused_batch(
        "<dispatch to=\"w9\" agent=\"api\">\nGoal: Other\nDo it.\n</dispatch>",
        "api has no provider set up in Settings: use another agent",
    );
}

#[test]
fn a_batch_with_a_model_the_cli_does_not_list_is_refused_whole() {
    refused_batch(
        "<dispatch to=\"w9\" agent=\"claude\" model=\"nope\">\nGoal: Other\nDo it.\n</dispatch>",
        "\"nope\" is not a claude model in your list",
    );
}

#[test]
fn a_batch_with_an_effort_the_model_does_not_take_is_refused_whole() {
    // The stand-in's `agy models` lists gemini-x with the efforts low and high only.
    refused_batch(
        "<dispatch to=\"w9\" agent=\"agy\" model=\"gemini-x\" effort=\"max\">\nGoal: Other\nDo it.\n</dispatch>",
        "agy model gemini-x effort must be one of low, high",
    );
}

#[test]
fn a_batch_that_allows_more_than_the_users_level_is_refused_whole() {
    refused_batch(
        "<dispatch to=\"w9\" agent=\"agy\" permission=\"full\">\nGoal: Other\nDo it.\n</dispatch>",
        "only the user can allow more than this workspace's permission: leave permission out",
    );
}

#[test]
fn the_same_batch_without_the_mistake_is_delivered_whole() {
    let reply = format!("Starting it.\n{WRITE_IT}\n<shared>\nplan: x\n</shared>");
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": reply },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "build it");
    assert_eq!(workers(&s), ["alpha"], "{}", show(&s));
    assert_eq!(lab.calls_of("codex").len(), 1);
    assert_eq!((s.shared.text.as_str(), s.shared.rev), ("plan: x", 1));
    assert!(notes(&s, "note.protocolError").is_empty());
    lab.stop();
}

// Strikes

#[test]
fn three_malformed_replies_in_a_row_pause_the_workspace_and_resume_runs_what_waited() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "times": 3, "reply": UNCLOSED },
        { "for": "claude", "reply": "Fixed." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    lab.rt().send(&ws.id, "orchestrator", "build it", None, false).unwrap();
    let s = lab.wait(&ws.id, "the pause", |s| {
        s.paused && s.sessions.iter().all(|x| x.status != SessionStatus::Running)
    });
    assert_eq!(notes(&s, "note.protocolError").len(), 3, "{}", show(&s));
    assert_eq!(notes(&s, "note.protocolPause").len(), 1);
    assert_eq!(param(&s, "note.protocolPause", "n"), "3");
    // The third error list waits: the pause is what stops a fourth turn.
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(lab.calls_of("claude").len(), 3);
    assert_eq!(s.sessions[0].queued, 1);
    assert!(lab.calls_of("codex").is_empty());

    lab.rt().resume(&ws.id).unwrap();
    let s = lab.settle(&ws.id);
    assert!(!s.paused);
    assert_eq!(said(&s, "orchestrator", LogKind::Reply).last().unwrap().text, "Fixed.");
    lab.stop();
}

#[test]
fn a_good_reply_between_malformed_ones_starts_the_count_again() {
    // Bad, bad, good; then bad, bad, good: four bad replies, never three in a row.
    let mut lab = Lab::new(json!([
        { "for": "claude", "times": 2, "reply": UNCLOSED },
        { "for": "claude", "times": 1, "reply": "Fixed." },
        { "for": "claude", "times": 2, "reply": UNCLOSED },
        { "for": "claude", "reply": "Done." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "one");
    assert_eq!(notes(&s, "note.protocolError").len(), 2, "{}", show(&s));
    assert!(!s.paused);
    let s = user_says(&lab, &ws.id, "two");
    assert_eq!(notes(&s, "note.protocolError").len(), 4, "{}", show(&s));
    assert!(notes(&s, "note.protocolPause").is_empty());
    assert!(!s.paused);
    assert_eq!(lab.calls_of("claude").len(), 6);
    assert_eq!(said(&s, "orchestrator", LogKind::Reply).last().unwrap().text, "Done.");
    lab.stop();
}

// Who may message whom

#[test]
fn a_worker_cannot_start_a_session_or_set_what_only_the_orchestrator_sets() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": WRITE_IT },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"],
          "reply": "Trying.\n<dispatch to=\"ghost\">\nping-ghost\n</dispatch>" },
        { "for": "codex", "match": ["there is no session named \"ghost\""],
          "reply": "Again.\n<dispatch to=\"orchestrator\" agent=\"claude\">\nping-lead\n</dispatch>" },
        { "for": "codex", "match": ["only the orchestrator sets agent, model, effort, shared or permission"],
          "reply": "<report status=\"done\">\nnote: gave up\n</report>" },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "build it");

    assert_eq!(workers(&s), ["alpha"], "ghost was started:\n{}", show(&s));
    assert_eq!(notes(&s, "note.protocolError").len(), 2, "{}", show(&s));
    let codex = lab.calls_of("codex");
    assert_eq!(codex.len(), 3);
    assert!(
        codex[1]
            .prompt
            .contains("there is no session named \"ghost\" (you can message orchestrator)"),
        "{}",
        codex[1].prompt
    );
    assert!(
        codex[2]
            .prompt
            .contains("only the orchestrator sets agent, model, effort, shared or permission")
    );
    // Neither refused message reached anyone.
    assert!(
        !s.log
            .iter()
            .any(|e| e.kind == LogKind::Message && (e.text.contains("ping-ghost") || e.text.contains("ping-lead")))
    );
    lab.stop();
}

#[test]
fn a_worker_may_message_an_existing_session_and_its_reply_comes_back() {
    let ask = WRITE_IT.replace("Write it", "Ask");
    let both = format!("Starting both.\n{ask}\n<dispatch to=\"beta\">\nGoal: Idle\nWait for questions.\n</dispatch>");
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": both },
        // After beta's first turn, so that beta is idle when it is asked.
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Ask"], "delay_ms": 400,
          "reply": "Asking beta.\n<dispatch to=\"beta\">\nWhat is the port?\n</dispatch>" },
        { "for": "agy", "match": ["[from orchestrator]\nGoal: Idle"], "reply": "<report status=\"done\">\nnote: ready\n</report>" },
        { "for": "agy", "match": ["[from alpha]\nWhat is the port?"], "reply": "<report status=\"done\">\nanswer: 8080\n</report>" },
        // Every reply goes back to whoever sent the turn, so ending here takes an empty one: that is answered by the app.
        { "for": "codex", "match": ["[from beta]"], "reply": "" },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "build it");

    assert!(notes(&s, "note.protocolError").is_empty(), "{}", show(&s));
    call_with(&lab, "agy", "[from alpha]\nWhat is the port?");
    // beta's report is what alpha is sent, as `[from beta]`.
    call_with(&lab, "codex", "[from beta]\nstatus: done\nanswer: 8080");
    assert!(
        s.log
            .iter()
            .any(|e| e.kind == LogKind::Message && e.from == "alpha" && e.to.as_deref() == Some("beta"))
    );
    lab.stop();
}

// Reports

/// alpha is given "Write it" and answers `reply`.
fn alpha_answers(reply: &str) -> (Lab, WorkspaceState) {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": format!("Sending it.\n{WRITE_IT}") },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"], "reply": reply },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "build it");
    (lab, s)
}

fn alpha_turns(s: &WorkspaceState) -> Vec<Outcome> {
    s.turns
        .iter()
        .filter(|t| t.session == "alpha")
        .map(|t| t.outcome)
        .collect()
}

#[test]
fn a_worker_that_wrote_prose_and_a_report_sends_only_the_report() {
    let (mut lab, s) =
        alpha_answers("I changed the file and ran the tests.\n<report status=\"done\">\nchanged: thing.txt\n</report>");
    let told = call_with(&lab, "claude", "[from alpha]").prompt;
    assert!(
        told.contains("[from alpha]\nstatus: done\nchanged: thing.txt"),
        "{told}"
    );
    assert!(!told.contains("I changed the file"), "{told}");
    // The user is shown the prose and the report card.
    let reply = said(&s, "alpha", LogKind::Reply)[0];
    assert_eq!(reply.text, "I changed the file and ran the tests.");
    assert_eq!(reply.report.as_ref().unwrap().body, "changed: thing.txt");
    assert_eq!(alpha_turns(&s), [Outcome::Done]);
    assert_eq!(s.board.tasks[0].status, TaskStatus::Done);
    lab.stop();
}

#[test]
fn a_report_with_an_unknown_status_is_forwarded_whole_and_the_worker_is_told() {
    let text = "Finished.\n<report status=\"finished\">\nchanged: x\n</report>";
    let (mut lab, s) = alpha_answers(text);
    // Nothing is lost when a model forgets the format: the sender reads all of it.
    let told = call_with(&lab, "claude", "[from alpha]").prompt;
    assert!(told.contains(&format!("[from alpha]\n{text}")), "{told}");
    // It is not a report, so it settles nothing; the worker is asked to write one the app can read.
    assert!(said(&s, "alpha", LogKind::Reply)[0].report.is_none());
    assert_eq!(alpha_turns(&s)[0], Outcome::Ok);
    assert_eq!(s.board.tasks[0].status, TaskStatus::Doing);
    assert_eq!(notes(&s, "note.protocolError").len(), 1, "{}", show(&s));
    let again = &lab.calls_of("codex")[1].prompt;
    assert!(
        again.contains("its status is not one of done, partial, blocked, failed"),
        "{again}"
    );
    lab.stop();
}

#[test]
fn a_report_in_a_refused_reply_settles_nothing() {
    let (mut lab, s) = alpha_answers(
        "Done, and one more thing.\n<report status=\"done\">\nchanged: x\n</report>\n<dispatch to=\"ghost\">\nping-ghost\n</dispatch>",
    );
    assert_eq!(notes(&s, "note.protocolError").len(), 1, "{}", show(&s));
    assert_eq!(s.board.tasks[0].status, TaskStatus::Doing, "the task was settled");
    assert_eq!(alpha_turns(&s)[0], Outcome::Ok);
    let reply = said(&s, "alpha", LogKind::Reply)[0];
    assert!(reply.report.is_none());
    assert_eq!(reply.text, "Done, and one more thing.");
    // The sender gets what the user reads, not a report that did not count.
    let told = call_with(&lab, "claude", "[from alpha]").prompt;
    assert!(told.contains("[from alpha]\nDone, and one more thing."), "{told}");
    assert!(!told.contains("status: done"), "{told}");
    assert_eq!(workers(&s), ["alpha"]);
    lab.stop();
}

#[test]
fn a_report_from_the_orchestrator_is_refused() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nhello"], "reply": "Hi.\n<report status=\"done\">\nchanged: x\n</report>" },
        { "for": "claude", "match": ["only a worker writes a <report>"], "reply": "Plain answer." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "hello");
    assert_eq!(notes(&s, "note.protocolError").len(), 1, "{}", show(&s));
    let replies = said(&s, "orchestrator", LogKind::Reply);
    assert_eq!((replies[0].text.as_str(), replies[0].report.is_none()), ("Hi.", true));
    assert_eq!(replies[1].text, "Plain answer.");
    assert!(
        lab.calls_of("claude")[1]
            .prompt
            .contains("only a worker writes a <report>: write to the user in plain text")
    );
    assert_eq!(s.turns[0].outcome, Outcome::Ok);
    lab.stop();
}

// Member tags

/// An orchestrator that starts w1 (a codex worker that answers without a report, so its task stays `doing`), drops it,
/// moves it to claude, or starts it again.
fn w1_rules() -> Vec<Value> {
    vec![
        json!({ "for": "claude", "match": ["[from user]\nstart w1"], "reply": format!("Starting w1.\n{}", dispatch("w1", "codex", "Job")) }),
        json!({ "for": "codex", "match": ["[from orchestrator]\nGoal: Job"], "reply": "Working on it.", "usage": [100, 0, 20] }),
        json!({ "for": "claude", "match": ["[from user]\ndrop w1"], "reply": "Dropping it.\n<member to=\"w1\" action=\"remove\"/>" }),
        json!({ "for": "claude", "match": ["[from user]\nmove w1"], "reply": "Moving it.\n<member to=\"w1\" action=\"reset\" agent=\"claude\"/>" }),
        json!({ "for": "claude", "match": ["[from user]\nagain"], "reply": format!("Again.\n{}", dispatch("w1", "codex", "Job")) }),
        json!({ "for": "claude", "match": ["[from user]\nonce more"], "reply": "Once more.\n<dispatch to=\"w1\">\nGoal: Job2\nOn claude.\n</dispatch>" }),
        json!({ "for": "claude", "match": ["[from orchestrator]\nGoal: Job2"], "reply": "On claude." }),
    ]
}

fn w1(s: &WorkspaceState) -> &fstack_core::Session {
    s.sessions.iter().find(|x| x.name == "w1").expect("w1 is in the team")
}

#[test]
fn a_removed_worker_leaves_its_task_and_its_tokens_and_its_nickname_is_free() {
    let mut lab = Lab::new(json!(w1_rules()));
    lab.start();
    let ws = lab.create(json!({}));
    let started = user_says(&lab, &ws.id, "start w1");
    assert_eq!(started.board.tasks[0].status, TaskStatus::Doing, "{}", show(&started));
    let spent = w1(&started).usage.clone();
    assert_eq!((spent.input, spent.output), (100, 20));

    let s = user_says(&lab, &ws.id, "drop w1");
    assert_eq!(workers(&s), Vec::<&str>::new(), "{}", show(&s));
    assert_eq!(notes(&s, "note.removed").len(), 1);
    // Its task goes back to the board, and what it cost is still counted.
    assert_eq!(s.board.tasks[0].status, TaskStatus::Todo);
    assert_eq!(s.retired, spent);

    let s = user_says(&lab, &ws.id, "again");
    assert_eq!(notes(&s, "note.spawn").len(), 2, "{}", show(&s));
    // A new session: its usage starts from nothing, and the old one is still in the retired total.
    assert_eq!((w1(&s).usage.input, w1(&s).usage.output), (100, 20));
    assert_eq!(s.retired, spent);
    assert_eq!(
        s.board
            .tasks
            .iter()
            .filter(|t| t.owner == "w1" && t.status == TaskStatus::Doing)
            .count(),
        1
    );
    lab.stop();
}

#[test]
fn a_worker_reset_onto_another_cli_starts_a_new_conversation_there() {
    let mut lab = Lab::new(json!(w1_rules()));
    lab.start();
    let ws = lab.create(json!({}));
    let started = user_says(&lab, &ws.id, "start w1");
    assert_eq!(
        (w1(&started).agent, w1(&started).cli_session_id.is_some()),
        (AgentKind::Codex, true)
    );

    let s = user_says(&lab, &ws.id, "move w1");
    assert_eq!(
        (w1(&s).agent, w1(&s).cli_session_id.clone()),
        (AgentKind::Claude, None),
        "{}",
        show(&s)
    );
    assert_eq!(notes(&s, "note.switched").len(), 1);
    assert_eq!(param(&s, "note.switched", "agent"), "claude");

    let s = user_says(&lab, &ws.id, "once more");
    assert_eq!(
        said(&s, "w1", LogKind::Reply).last().unwrap().text,
        "On claude.",
        "{}",
        show(&s)
    );
    let call = call_with(&lab, "claude", "[from orchestrator]\nGoal: Job2");
    assert!(!call.args.iter().any(|a| a == "--resume"), "{:?}", call.args);
    assert!(call.args.iter().any(|a| a == "--session-id"), "{:?}", call.args);
    // The orchestrator's own conversation was not touched.
    let lead = call_with(&lab, "claude", "[from user]\nmove w1");
    assert!(lead.args.iter().any(|a| a == "--resume"), "{:?}", lead.args);
    lab.stop();
}

#[test]
fn a_cli_the_user_fixed_in_the_team_list_cannot_be_changed_by_a_reset() {
    let mut lab = Lab::new(json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": WRITE_IT },
        { "for": "claude", "match": ["[from user]\nmove alpha"], "reply": "Moving it.\n<member to=\"alpha\" action=\"reset\" agent=\"claude\"/>" },
        { "for": "claude", "match": ["the user set"], "reply": "Understood." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    user_says(&lab, &ws.id, "build it");
    let s = user_says(&lab, &ws.id, "move alpha");
    assert_eq!(notes(&s, "note.protocolError").len(), 1, "{}", show(&s));
    assert!(notes(&s, "note.switched").is_empty());
    let alpha = s.sessions.iter().find(|x| x.name == "alpha").unwrap();
    assert_eq!(alpha.agent, AgentKind::Codex);
    let told = lab.calls_of("claude").last().unwrap().prompt.clone();
    assert!(
        told.contains("<member to=\"alpha\">: the user set \"alpha\" to run on codex"),
        "{told}"
    );
    lab.stop();
}

#[test]
fn a_reply_with_a_broken_member_tag_delivers_nothing() {
    let mut lab = Lab::new(json!([
        // A tag that does not parse, then one that parses but names nobody, each with a dispatch that is fine.
        { "for": "claude", "match": ["[from user]\ngo"], "reply": format!("{WRITE_IT}\n<member to=\"w1\" action=\"explode\"/>") },
        { "for": "claude", "match": ["action must be stop, reset, remove"], "reply": format!("{WRITE_IT}\n<member to=\"w1\" action=\"remove\"/>") },
        { "for": "claude", "match": ["there is no worker named \"w1\""], "reply": "Understood." },
    ]));
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "go");
    assert_eq!(notes(&s, "note.protocolError").len(), 2, "{}", show(&s));
    assert!(lab.calls_of("codex").is_empty(), "alpha ran");
    assert_eq!(workers(&s), Vec::<&str>::new());
    assert!(notes(&s, "note.removed").is_empty());
    assert_eq!(lab.calls_of("claude").len(), 3);
    assert_eq!(
        said(&s, "orchestrator", LogKind::Reply).last().unwrap().text,
        "Understood."
    );
    lab.stop();
}

// The cap

fn cap_rules() -> Value {
    let three = ["w1", "w2", "w3"].map(|w| dispatch(w, "codex", w)).join("\n");
    json!([
        { "for": "claude", "match": ["[from user]\none"], "reply": dispatch("w1", "codex", "One") },
        { "for": "claude", "match": ["[from user]\ntwo"], "reply": dispatch("w2", "codex", "Two") },
        { "for": "claude", "match": ["[from user]\nswap"],
          "reply": format!("<member to=\"w1\" action=\"remove\"/>\n{}", dispatch("w3", "codex", "Three")) },
        { "for": "claude", "match": ["[from user]\nthree at once"],
          "reply": three },
        { "for": "claude", "match": ["at most"], "reply": "Understood." },
    ])
}

#[test]
fn a_reply_that_would_start_a_worker_past_the_cap_is_refused_and_a_removal_counts_first() {
    let mut lab = Lab::new(cap_rules());
    lab.start();
    let ws = lab.create(json!({ "maxWorkers": 1 }));
    assert_eq!(workers(&user_says(&lab, &ws.id, "one")), ["w1"]);

    let s = user_says(&lab, &ws.id, "two");
    assert_eq!(workers(&s), ["w1"], "{}", show(&s));
    assert_eq!(notes(&s, "note.protocolError").len(), 1);
    let told = call_with(&lab, "claude", "[from app]\nYour last reply broke the block format").prompt;
    assert!(
        told.contains("the team holds at most 1 workers and has 1, so \"w2\" cannot start"),
        "{told}"
    );
    assert!(told.contains("<member to=\"NICKNAME\" action=\"remove\"/>"));
    assert_eq!(lab.calls_of("codex").len(), 1, "w2 ran");

    // The same size with one leaving and one coming passes.
    let s = user_says(&lab, &ws.id, "swap");
    assert_eq!(workers(&s), ["w3"], "{}", show(&s));
    assert_eq!(notes(&s, "note.protocolError").len(), 1);
    assert_eq!(notes(&s, "note.removed").len(), 1);
    lab.stop();
}

#[test]
fn a_cap_of_zero_means_no_limit() {
    let mut lab = Lab::new(cap_rules());
    lab.start();
    let ws = lab.create(json!({ "maxWorkers": 0 }));
    let s = user_says(&lab, &ws.id, "three at once");
    assert_eq!(workers(&s), ["w1", "w2", "w3"], "{}", show(&s));
    assert!(notes(&s, "note.protocolError").is_empty());
    lab.stop();
}

// Allowed CLIs

#[test]
fn a_cli_the_workspace_does_not_allow_is_refused_and_left_out_of_the_preamble() {
    let rules = json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": dispatch("w1", "agy", "Job") },
        { "for": "claude", "match": ["does not allow agy"], "reply": "Using codex." },
    ]);
    let mut lab = Lab::new(rules.clone());
    lab.start();
    let alpha = json!([{ "name": "alpha", "agent": "codex", "model": "", "effort": "" }]);
    let ws = lab.create(json!({ "agents": ["claude", "codex"], "roster": alpha }));
    let s = user_says(&lab, &ws.id, "build it");
    assert_eq!(notes(&s, "note.protocolError").len(), 1, "{}", show(&s));
    assert!(lab.calls_of("agy").is_empty(), "agy ran");
    assert_eq!(workers(&s), Vec::<&str>::new());
    let calls = lab.calls_of("claude");
    assert!(
        calls[1]
            .prompt
            .contains("this workspace does not allow agy: use claude, codex"),
        "{}",
        calls[1].prompt
    );
    let lists = |prompt: &str, cli: &str| prompt.lines().any(|l| l.starts_with(&format!("- {cli}:")));
    assert!(lists(&calls[0].prompt, "claude") && lists(&calls[0].prompt, "codex"));
    assert!(!lists(&calls[0].prompt, "agy"), "{}", calls[0].prompt);
    lab.stop();

    // With every CLI allowed, agy is listed, and the dispatch is delivered.
    let mut lab = Lab::new(rules);
    lab.start();
    let ws = lab.create(json!({}));
    let s = user_says(&lab, &ws.id, "build it");
    assert!(lists(&lab.calls_of("claude")[0].prompt, "agy"));
    assert_eq!(workers(&s), ["w1"], "{}", show(&s));
    assert!(notes(&s, "note.protocolError").is_empty());
    lab.stop();
}

// Stopping

/// alpha hangs on a question nobody can answer; the orchestrator is told when the user stops it.
fn hanging_alpha() -> Value {
    json!([
        { "for": "claude", "match": ["[from user]\nbuild it"], "reply": WRITE_IT },
        { "for": "codex", "match": ["[from orchestrator]\nGoal: Write it"], "stdout": "Overwrite file? (y/n)\n", "hang": true },
        { "for": "claude", "match": ["The user stopped alpha"], "reply": "Noted." },
    ])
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
    // Running means taken up: a stop before the CLI starts ends a turn that never began (rule 1 is alpha's).
    let started = lab.bin.join("standin-1.used");
    let start = std::time::Instant::now();
    while !started.exists() {
        assert!(start.elapsed().as_secs() < 10, "alpha's CLI did not start");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    ws
}

fn stopped_notices(s: &WorkspaceState) -> usize {
    s.log
        .iter()
        .filter(|e| {
            e.from == "app" && e.to.as_deref() == Some("orchestrator") && e.text.contains("The user stopped alpha")
        })
        .count()
}

#[test]
fn removing_a_busy_worker_tells_the_orchestrator_the_user_stopped_it() {
    let mut lab = Lab::new(hanging_alpha());
    let ws = start_hanging(&mut lab);
    lab.rt().remove_worker(&ws.id, "alpha").unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(workers(&s), Vec::<&str>::new(), "{}", show(&s));
    assert_eq!(notes(&s, "note.removed").len(), 1);
    assert!(
        s.turns
            .iter()
            .any(|t| t.session == "alpha" && t.outcome == Outcome::Stopped)
    );
    assert_eq!(stopped_notices(&s), 1, "{}", show(&s));
    call_with(&lab, "claude", "The user stopped alpha before it finished");
    assert_eq!(said(&s, "orchestrator", LogKind::Reply).last().unwrap().text, "Noted.");
    // Its task went back to the board.
    assert_eq!(s.board.tasks[0].status, TaskStatus::Todo);
    lab.stop();
}

#[test]
fn stopping_all_tells_the_orchestrator_once_and_the_pause_holds_the_message_until_resume() {
    let mut lab = Lab::new(hanging_alpha());
    let ws = start_hanging(&mut lab);
    lab.rt().stop(&ws.id, None).unwrap();
    let s = lab.wait(&ws.id, "alpha's turn to end", |s| {
        s.turns
            .iter()
            .any(|t| t.session == "alpha" && t.outcome == Outcome::Stopped)
    });
    assert!(s.paused);
    assert_eq!(stopped_notices(&s), 1, "{}", show(&s));
    // Paused: the message waits in the orchestrator's inbox and no turn takes it.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let s = lab.state(&ws.id);
    assert_eq!(s.sessions[0].queued, 1, "{}", show(&s));
    assert_eq!(lab.calls_of("claude").len(), 1);

    lab.rt().resume(&ws.id).unwrap();
    let s = lab.settle(&ws.id);
    assert_eq!(stopped_notices(&s), 1);
    call_with(&lab, "claude", "The user stopped alpha before it finished");
    assert_eq!(said(&s, "orchestrator", LogKind::Reply).last().unwrap().text, "Noted.");
    lab.stop();
}
