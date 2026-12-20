//! What `server/agents/protocol.ts` gives, recorded in `fixtures/protocol` by `desktop/tools/protocol.ts`: each file is
//! the cases of one function, and ours must answer every input with the recorded text, byte for byte.

use super::*;
use fstack_core::{Board, Catalog, LogEntry, Msg, Report, Session, SharedContext, Workspace};
use serde::{Deserialize, de::DeserializeOwned};
use std::{collections::HashSet, fmt::Debug, path::Path};

#[derive(Deserialize)]
struct Case<I, O> {
    input: I,
    output: O,
}

/// Every case in a file: `run` on the input must give the recorded output. Returns how many there were.
fn check<I, O>(file: &str, run: impl Fn(&I) -> O) -> usize
where
    I: DeserializeOwned + Debug,
    O: DeserializeOwned + PartialEq + Debug,
{
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/protocol")
        .join(file);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let all: Vec<Case<I, O>> = serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{file}: {e}"));
    assert!(!all.is_empty(), "{file} has no cases");
    let wrong: Vec<_> = all.iter().filter(|c| run(&c.input) != c.output).collect();
    if let Some(c) = wrong.first() {
        assert_eq!(
            run(&c.input),
            c.output,
            "{file}: {} of {} cases differ, the first on {:?}",
            wrong.len(),
            all.len(),
            c.input
        );
    }
    all.len()
}

#[test]
fn parse_dispatches_as_typescript() {
    assert!(check("parse-dispatches.json", |t: &String| parse_dispatches(t)) > 500);
}

#[test]
fn parse_task_line_as_typescript() {
    check("parse-task-line.json", |t: &String| parse_task_line(t));
}

#[test]
fn report_text_as_typescript() {
    check("report-text.json", |r: &Report| report_text(r));
}

#[test]
fn protocol_error_message_as_typescript() {
    check("protocol-error-message.json", |e: &Vec<String>| {
        protocol_error_message(e)
    });
}

#[test]
fn shared_block_as_typescript() {
    check("shared-block.json", |s: &SharedContext| shared_block(s));
}

#[derive(Debug, Deserialize)]
struct Transcript {
    log: Vec<LogEntry>,
    skip: HashSet<u64>,
    max: Option<usize>,
}

#[test]
fn transcript_as_typescript() {
    check("transcript.json", |t: &Transcript| {
        transcript_within(&t.log, &t.skip, t.max.unwrap_or(TRANSCRIPT_MAX))
    });
}

#[test]
fn handoff_block_as_typescript() {
    check("handoff-block.json", |n: &String| handoff_block(n));
}

#[derive(Debug, Deserialize)]
struct Team {
    workers: Vec<Session>,
    board: Board,
}

#[test]
fn team_block_as_typescript() {
    check("team-block.json", |t: &Team| team_block(&t.workers, &t.board));
}

#[test]
fn board_block_as_typescript() {
    check("board-block.json", |b: &Board| board_block(b));
}

#[test]
fn format_messages_as_typescript() {
    check("format-messages.json", |m: &Vec<Msg>| format_messages(m));
}

#[derive(Debug, Deserialize)]
struct Orchestrator {
    ws: Workspace,
    catalog: Catalog,
    earlier: String,
}

#[test]
fn orchestrator_preamble_as_typescript() {
    check("orchestrator-preamble.json", |p: &Orchestrator| {
        orchestrator_preamble(&p.ws.config, &p.catalog, &p.earlier)
    });
}

#[derive(Debug, Deserialize)]
struct Worker {
    ws: Workspace,
    name: String,
    others: Vec<String>,
}

#[test]
fn worker_preamble_as_typescript() {
    check("worker-preamble.json", |p: &Worker| {
        worker_preamble(&p.ws.config, &p.name, &p.others)
    });
}

#[derive(Debug, Deserialize)]
struct Interrogate {
    focus: String,
    changed: Vec<String>,
}

#[test]
fn interrogate_prompt_as_typescript() {
    check("interrogate-prompt.json", |i: &Interrogate| {
        interrogate_prompt(&i.focus, &i.changed)
    });
}

#[derive(Debug, Deserialize)]
struct Stuck {
    name: String,
    waiting: bool,
    min: i64,
    procs: Vec<String>,
    output: String,
}

#[test]
fn stuck_message_as_typescript() {
    check("stuck-message.json", |s: &Stuck| {
        stuck_message(&s.name, s.waiting, s.min, &s.procs, &s.output)
    });
}

#[test]
fn the_short_notes_as_typescript() {
    check("no-reply-message.json", |n: &String| no_reply_message(n));
    check("stopped-message.json", |n: &String| stopped_message(n));
}

#[test]
fn nicknames_as_typescript() {
    check("name-re.json", |n: &String| valid_name(n));
}

#[test]
fn constants_as_typescript() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Constants {
        reserved_names: Vec<String>,
        member_actions: Vec<String>,
        interrogate_dir: String,
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/protocol/constants.json");
    let c: Constants = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(c.reserved_names, RESERVED_NAMES);
    assert_eq!(c.interrogate_dir, INTERROGATE_DIR);
    assert_eq!(c.member_actions, MEMBER_ACTIONS);
}
