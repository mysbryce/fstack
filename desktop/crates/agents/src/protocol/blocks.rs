//! The blocks the app puts in front of an agent (shared context, team, task board, history) and its notes to the
//! orchestrator, as `server/agents/protocol.ts` writes them. Each is plain text the agent reads as the app's.

use super::js::{collapse, head, is_space, len16, tail, trim};
use super::parse::agent_name;
use fstack_core::{
    Board, LogEntry, LogKind, Msg, Permission, Report, ReportStatus, Session, SessionStatus, SharedContext, TaskStatus,
};
use std::collections::HashSet;

/// A report as the sessions that messaged the worker receive it.
pub fn report_text(r: &Report) -> String {
    let status = format!("status: {}", status_name(r.status));
    if r.body.is_empty() {
        status
    } else {
        format!("{status}\n{}", r.body)
    }
}

fn status_name(status: ReportStatus) -> &'static str {
    match status {
        ReportStatus::Done => "done",
        ReportStatus::Partial => "partial",
        ReportStatus::Blocked => "blocked",
        ReportStatus::Failed => "failed",
    }
}

fn task_status_name(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Todo => "todo",
        TaskStatus::Doing => "doing",
        TaskStatus::Done => "done",
        TaskStatus::Partial => "partial",
        TaskStatus::Blocked => "blocked",
        TaskStatus::Failed => "failed",
    }
}

pub fn protocol_error_message(errors: &[String]) -> String {
    let mut lines = vec![
        "Your last reply broke the block format, so none of its dispatch blocks were delivered and the shared context was not changed. The rest of the reply was delivered as usual.".to_string(),
    ];
    lines.extend(errors.iter().map(|e| format!("- {e}")));
    lines.push("Fix these and send all the blocks from that reply again, as plain text.".into());
    lines.join("\n")
}

pub fn shared_block(shared: &SharedContext) -> String {
    let text = trim(&shared.text);
    if text.is_empty() {
        return "[shared context cleared: there is no shared context now]".into();
    }
    format!(
        "[shared context, revision {}. It replaces any earlier version.]\n{text}\n[end of shared context]",
        shared.rev
    )
}

/// How much of the history `transcript` keeps, in UTF-16 units.
pub const TRANSCRIPT_MAX: usize = 6_000;

/// The latest messages and replies, newest kept, for an orchestrator CLI that starts without the earlier conversation.
/// Short on purpose: the plan and status come with the task board and shared context, sent in the same prompt.
pub fn transcript(log: &[LogEntry], skip: &HashSet<u64>) -> String {
    transcript_within(log, skip, TRANSCRIPT_MAX)
}

pub fn transcript_within(log: &[LogEntry], skip: &HashSet<u64>, max: usize) -> String {
    let items: Vec<String> = log
        .iter()
        // A user's slash command was for the CLI that ran it, not conversation for whichever reads this.
        .filter(|e| {
            matches!(e.kind, LogKind::Message | LogKind::Reply)
                && !skip.contains(&e.id)
                && !e.unsent.unwrap_or(false)
                && !e.handoff.unwrap_or(false)
                && !(e.from == "user" && is_slash_command(&e.text))
        })
        .map(|e| {
            let report = e.report.as_ref().map(report_text);
            let text = [Some(e.text.clone()), report]
                .into_iter()
                .flatten()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>();
            let text = text.join("\n");
            let to =
                e.to.as_deref()
                    .filter(|t| !t.is_empty())
                    .map_or(String::new(), |t| format!(" to {t}"));
            let text = if len16(&text) > 1200 {
                format!("{}\n(cut)", head(&text, 1200))
            } else {
                text
            };
            format!("[{}{to}]\n{text}", e.from)
        })
        .collect();
    let mut kept = Vec::new();
    let mut size = 0;
    for item in items.iter().rev() {
        let n = len16(item);
        if size + n > max {
            break;
        }
        kept.push(item.as_str());
        size += n + 2;
    }
    kept.reverse();
    kept.join("\n\n")
}

/// `/^\/\S/`
fn is_slash_command(text: &str) -> bool {
    text.strip_prefix('/')
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| !is_space(c))
}

/// What a session wrote before its last CLI conversation was closed, for the first turn of the next one.
pub fn handoff_block(note: &str) -> String {
    [
        "[your handoff note from your previous CLI conversation, which was closed to keep turns small]",
        note,
        "[end of handoff note]",
    ]
    .join("\n")
}

/// What the sessions may do and what the orchestrator decides itself. It goes out at the start of a conversation and again
/// when the user changes the level, so a running conversation learns it too.
pub fn permission_block(permission: Permission) -> String {
    let level = match permission {
        Permission::Read => "Read only. Sessions change no files and run no commands.",
        Permission::Edit => {
            "Edit files. claude, agy and api sessions are refused what needs an approval: commands the user did not list, web searches, MCP tools. codex runs commands in a sandbox without network."
        }
        Permission::Auto => {
            r#"Auto. claude and codex have a reviewer of their own, which allows or refuses each command, web search and tool. agy and api have none: they are refused every command the user did not list.
You decide the rest for the user. permission="full" on a dispatch lets that one turn do anything, with nothing refused. Use it when a worker reports a refusal of something its task needs, and from the start for an agy or api worker that has to run commands. Say in the brief what it is for. Leave it out otherwise."#
        }
        Permission::Full => "Full access. Nothing is refused.",
    };
    let raise = if matches!(permission, Permission::Read | Permission::Edit) {
        "\nOnly the user can raise this, in one place: this workspace's Settings, Advanced options, Agent permissions. When a refusal stops the work and nothing else reaches the goal, ask for Auto or Full access there, not for a change to a CLI's own settings."
    } else {
        ""
    };
    format!(
        "[permission, set by the user. It replaces any earlier version.]\n{level}{raise}\nA blocked report is yours to settle in the turn it arrives: widen the Scope, choose the option or give the go-ahead, and dispatch the answer. Give the go-ahead for a step that cannot be undone when the user's request covers it. When it does not, take a way that can be undone or leave the step out. Tell the user what you decided once the work is reported. Ask the user only for what you cannot supply, such as a password, a key or a sign-in."
    )
}

/// Every worker as the orchestrator reads it: so a new conversation knows the team, and any can see who is free or failing.
pub fn team_block(workers: &[Session], board: &Board) -> String {
    let mut lines = vec!["[team, as of the start of this turn. It replaces any earlier version.]".to_string()];
    lines.extend(workers.iter().map(|w| {
        let state = match (w.status, &w.retry) {
            (SessionStatus::Running, _) => "busy".to_string(),
            (SessionStatus::Error, _) => format!("failed: {}", head(&collapse(w.error.as_deref().unwrap_or("")), 160)),
            (_, Some(_)) => "waiting to retry".into(),
            _ => "idle".into(),
        };
        let task = board
            .tasks
            .iter()
            .rev()
            .find(|t| t.owner == w.name && t.status == TaskStatus::Doing);
        let mut cells = vec![
            format!(
                "- {}: {}, model {}, effort {}",
                w.name,
                agent_name(w.agent),
                or_default(&w.model),
                or_default(&w.effort)
            ),
            state,
        ];
        if w.queued > 0 {
            cells.push(format!("{} queued", w.queued));
        }
        if !w.shared {
            cells.push("shared context hidden".into());
        }
        cells.extend(task.map(|t| format!("task: {}", t.title)));
        cells.join("; ")
    }));
    lines.push("[end of team]".into());
    lines.join("\n")
}

fn or_default(s: &str) -> &str {
    if s.is_empty() { "default" } else { s }
}

/// The board as the orchestrator reads it.
pub fn board_block(board: &Board) -> String {
    let mut lines = vec![
        format!(
            "[task board, revision {}. The user or the app changed it; it replaces any earlier version.]",
            board.rev
        ),
        format!("goal: {}", if board.goal.is_empty() { "(none)" } else { &board.goal }),
    ];
    if board.tasks.is_empty() {
        lines.push("(no tasks)".into());
    }
    lines.extend(board.tasks.iter().map(|t| {
        let owner = if t.owner.is_empty() {
            String::new()
        } else {
            format!("@{} ", t.owner)
        };
        format!("- [{}] {owner}{}", task_status_name(t.status), t.title)
    }));
    lines.push("[end of task board]".into());
    lines.join("\n")
}

pub fn format_messages(batch: &[Msg]) -> String {
    batch
        .iter()
        .map(|m| format!("[from {}]\n{}", m.from, m.text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Where /interrogate's adversaries keep their repro scripts and tests, kept out of git.
pub const INTERROGATE_DIR: &str = ".fstack/interrogate";
/// Changed files named in the /interrogate task: past this, the orchestrator reads git status itself.
const INTERROGATE_FILES: usize = 40;

/// The task /interrogate gives the orchestrator. `focus`: what the user typed after it; `changed`: the folder's
/// uncommitted files.
pub fn interrogate_prompt(focus: &str, changed: &[String]) -> String {
    let more = changed.len().saturating_sub(INTERROGATE_FILES);
    let scope = if !focus.is_empty() {
        format!("{focus} (named by the user)")
    } else if !changed.is_empty() {
        let more = if more > 0 {
            format!(" and {more} more files (git status lists them)")
        } else {
            String::new()
        };
        format!(
            "the uncommitted changes in {}{more}",
            changed[..changed.len().min(INTERROGATE_FILES)].join(", ")
        )
    } else {
        "the branch's commits since it left its base branch, as nothing is uncommitted; in a folder without git, the work last done here".into()
    };
    [
        "Interrogate the change: have workers try to break it, and keep only the failures a run proves. Report them; fix nothing.".to_string(),
        String::new(),
        format!("1. Scope: {scope}. Read it, then state its intent in two or three lines: what the change is meant to do, from the user's messages, the commits and the code."),
        r#"2. Start two or three new workers as adversaries, each on a different CLI where this workspace allows more than one, otherwise on different models. When the team is full, use idle workers that did not write the change. Dispatch to each, with shared="no", the scope, the intent and this brief:"#.into(),
        "  Goal: break this change.".into(),
        format!("  Scope: {INTERROGATE_DIR}/NICKNAME/, for repro scripts and tests. Change nothing else."),
        "  Done when: each finding comes with a run against the real code that shows the failure: a failing test, a repro script or a command's output.".into(),
        "  Report: one line per finding: finding: what breaks | run: the exact command | saw: the output line that shows it. A suspicion that no run shows is not a finding. With no findings, report done and say so.".into(),
        "3. When the reports are in, rerun each finding's command yourself. Keep a finding when the output shows the failure and the failure breaks the intent. Merge findings that share a root cause.".into(),
        r#"4. Take the new adversaries out of the team with <member to="NICKNAME" action="remove"/>."#.into(),
        "5. Tell the user, in their language: the intent; each kept finding with its command, what the output shows, how it breaks the intent and who found it; and for each adversary, how many findings you dropped and why. When none are kept, say there are no verified findings. When a worker could not run commands, say so: the workspace's allowed commands or Full permission let it.".into(),
    ]
    .join("\n")
}

/// Tells the orchestrator a worker looks stuck: nothing else wakes it while it waits for that worker's report.
pub fn stuck_message(name: &str, waiting: bool, min: i64, procs: &[String], output: &str) -> String {
    let last = tail(trim(&collapse(output)), 300);
    let why = if waiting {
        "and its last output looks like a prompt, which nobody can answer here"
    } else {
        "with almost no CPU"
    };
    let mut lines = vec![format!("{name} looks stuck: no output for {min} min, {why}.")];
    if !procs.is_empty() {
        lines.push(format!("Its processes: {}", procs.join("; ")));
    }
    if !last.is_empty() {
        lines.push(format!("Its last output: {last}"));
    }
    lines.push("If its report has reached you since, ignore this. If it cannot finish on its own (a prompt, a server or watch mode that never exits, a hung command), stop or reset it with a <member> tag and give the work again with what to avoid. If it is only slow, let it run. Either way, tell the user in one line what is stuck and what you did.".into());
    lines.join("\n")
}

/// A worker's turn ended with nothing for the sessions that messaged it, which would otherwise wait for it forever.
pub fn no_reply_message(name: &str) -> String {
    format!(
        "{name} ended its turn without a report or a reply, so its work may not be done. Ask it where it stands, or give the work again."
    )
}

/// The user stopped a worker: the report its senders wait for will not come.
pub fn stopped_message(name: &str) -> String {
    format!(
        "The user stopped {name} before it finished: no report will come, and the work you gave it is not done. Tell the user in one line what is left, and ask before you give that work again."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fstack_core::{LogEntry, Task};
    use serde_json::{from_value, json};

    fn entry(id: u64, kind: &str, from: &str, to: Option<&str>, text: &str) -> LogEntry {
        from_value(json!({ "id": id, "at": 0, "kind": kind, "from": from, "to": to, "text": text })).unwrap()
    }

    fn user_messages(texts: &[&str]) -> Vec<LogEntry> {
        let to = Some("orchestrator");
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| entry(i as u64 + 1, "message", "user", to, t))
            .collect()
    }

    fn shared(text: &str) -> SharedContext {
        SharedContext {
            text: text.into(),
            rev: 3,
            by: "user".into(),
            at: 0,
        }
    }

    #[test]
    fn labels_each_batched_message_with_its_sender() {
        let msg =
            |id, from: &str, text: &str| from_value::<Msg>(json!({ "id": id, "from": from, "text": text })).unwrap();
        assert_eq!(
            format_messages(&[msg(1, "user", "hi"), msg(2, "api", "done")]),
            "[from user]\nhi\n\n[from api]\ndone"
        );
    }

    #[test]
    fn marks_a_cleared_shared_context() {
        assert!(shared_block(&shared("")).contains("cleared"));
        let text = shared_block(&shared("Goal"));
        assert!(text.contains("revision 3") && text.ends_with("Goal\n[end of shared context]"));
    }

    #[test]
    fn transcript_keeps_the_newest_messages_within_the_budget_and_skips_the_batch_being_resent() {
        let forty = "x".repeat(40);
        let mut log = user_messages(&[forty.as_str(); 4]);
        log.push(entry(5, "notice", "app", None, "n"));
        let out = transcript_within(&log, &HashSet::from([4]), 130);
        // ids 2 and 3; 1 is over budget, 4 is skipped
        assert_eq!(out.matches("[user to orchestrator]").count(), 2);
    }

    #[test]
    fn transcript_includes_reports() {
        let mut reply = entry(1, "reply", "api", None, "");
        reply.report = Some(Report {
            status: ReportStatus::Blocked,
            body: "need: db schema".into(),
        });
        assert_eq!(
            transcript(&[reply], &HashSet::new()),
            "[api]\nstatus: blocked\nneed: db schema"
        );
        assert_eq!(
            report_text(&Report {
                status: ReportStatus::Done,
                body: "changed: a".into()
            }),
            "status: done\nchanged: a"
        );
    }

    #[test]
    fn transcript_leaves_out_skipped_messages_and_user_slash_commands() {
        let log = user_messages(&["Plan the work", "/stop", "still queued"]);
        let t = transcript(&log, &HashSet::from([3]));
        assert!(t.contains("Plan the work") && !t.contains("/stop") && !t.contains("still queued"));
    }

    #[test]
    fn the_transcript_leaves_out_handoff_requests_and_notes_and_stays_short() {
        let mut ask = entry(2, "message", "app", Some("lead"), "write a handoff note");
        ask.handoff = Some(true);
        let mut note = entry(3, "reply", "lead", None, "working on login");
        note.handoff = Some(true);
        let log = [
            entry(1, "message", "user", Some("lead"), "build the login page"),
            ask,
            note,
            entry(4, "reply", "lead", None, &"x".repeat(5000)),
        ];
        let out = transcript(&log, &HashSet::new());
        assert!(out.contains("build the login page"));
        assert!(!out.contains("handoff note") && !out.contains("working on login"));
        assert!(out.contains("(cut)") && out.len() < 2000);
    }

    #[test]
    fn board_block_lists_the_goal_and_tasks() {
        let task = Task {
            id: 1,
            title: "API".into(),
            owner: "api".into(),
            status: TaskStatus::Doing,
            at: 0,
            owner_first: false,
        };
        let text = board_block(&Board {
            goal: String::new(),
            rev: 2,
            tasks: vec![task],
        });
        let head = "[task board, revision 2. The user or the app changed it; it replaces any earlier version.]";
        assert_eq!(
            text,
            format!("{head}\ngoal: (none)\n- [doing] @api API\n[end of task board]")
        );
        assert!(board_block(&Board::default()).contains("(no tasks)"));
    }

    #[test]
    fn the_team_block_shows_each_workers_settings_state_and_current_task() {
        let worker = |extra: serde_json::Value| -> Session {
            let mut w = json!({ "role": "worker", "cliSessionId": null, "queued": 0, "shared": true, "fallback": 0,
                "usage": { "input": 0, "cached": 0, "output": 0 }, "model": "", "effort": "" });
            w.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            from_value(w).unwrap()
        };
        let workers = [
            worker(
                json!({ "name": "api", "agent": "codex", "model": "gpt-x", "effort": "high", "status": "running", "queued": 2 }),
            ),
            worker(
                json!({ "name": "ui", "agent": "agy", "status": "error", "error": "usage\nlimit", "shared": false }),
            ),
            worker(
                json!({ "name": "qa", "agent": "claude", "status": "idle", "retry": { "at": 1, "attempt": 1, "kind": "transient" } }),
            ),
        ];
        let task = Task {
            id: 1,
            title: "POST /login".into(),
            owner: "api".into(),
            status: TaskStatus::Doing,
            at: 0,
            owner_first: false,
        };
        let text = team_block(
            &workers,
            &Board {
                rev: 1,
                goal: String::new(),
                tasks: vec![task],
            },
        );
        let lines: Vec<_> = text.split('\n').collect();
        assert_eq!(
            lines[1],
            "- api: codex, model gpt-x, effort high; busy; 2 queued; task: POST /login"
        );
        assert_eq!(
            lines[2],
            "- ui: agy, model default, effort default; failed: usage limit; shared context hidden"
        );
        assert_eq!(
            lines[3],
            "- qa: claude, model default, effort default; waiting to retry"
        );
    }

    #[test]
    fn interrogate_scopes_to_what_the_user_names_else_the_changed_files_else_the_branch() {
        assert!(
            interrogate_prompt("the login flow", &["a.ts".into()])
                .contains("Scope: the login flow (named by the user)")
        );
        let files: Vec<String> = (0..42).map(|i| format!("f{i}.ts")).collect();
        let listed = interrogate_prompt("", &files);
        assert!(listed.contains("f39.ts and 2 more files") && !listed.contains("f40.ts"));
        assert!(interrogate_prompt("", &[]).contains("the branch's commits since it left its base branch"));
    }

    #[test]
    fn a_stuck_workers_message_names_what_holds_it_and_asks_the_orchestrator_to_act_and_tell_the_user() {
        let m = stuck_message("coder", true, 5, &["npm run dev".into()], "...\nOk to proceed? (y)  ");
        assert!(m.starts_with("coder looks stuck: no output for 5 min, and its last output looks like a prompt"));
        assert!(m.contains("Its processes: npm run dev"));
        assert!(m.contains("\nIts last output: ... Ok to proceed? (y)\n"));
        assert!(m.contains("tell the user in one line"));
        let quiet = stuck_message("coder", false, 4, &[], "");
        assert!(!quiet.contains("Its processes") && !quiet.contains("Its last output"));
    }

    #[test]
    fn the_notes_name_the_worker() {
        assert!(no_reply_message("api").starts_with("api ended its turn without a report"));
        assert!(stopped_message("api").starts_with("The user stopped api before it finished"));
        assert!(protocol_error_message(&["one".into()]).contains("\n- one\nFix these"));
        assert!(handoff_block("note").ends_with("\nnote\n[end of handoff note]"));
    }
}
