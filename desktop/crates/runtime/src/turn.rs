//! Running one CLI turn and acting on its reply (server/runtime/turn.ts).

use crate::board::board_changed;
use crate::checks::{check_budget, check_dispatches, check_members, over_budget};
use crate::failures::{failure_report, retry_later};
use crate::review::{Changes, apply_changes, hold_for_review};
use crate::routing::{
    drop_bound, drop_handoff, enqueue, is_slash, pump_all, running_names, stale_handoff, team_key, track_files,
    wrong_agent,
};
use crate::spawn::{command, get_catalog};
use crate::state::{
    HANDOFF_ASK, HANDOFF_MAX, MAX_PROTOCOL_STRIKES, Rt, Running, Shared, Turn, Ws, entry, now_ms, public, rotate_at,
    tail_chars,
};
use crate::team::{apply_members, settle_member};
use crate::workspaces::tell_stopped;
use fstack_agents::cli::{AGY_ARG_LIMIT, Parser, TurnEvent, TurnSpec, build_command};
use fstack_agents::commands::remember_commands;
use fstack_agents::protocol::{
    Parsed, board_block, format_messages, handoff_block, no_reply_message, orchestrator_preamble, parse_dispatches,
    permission_block, protocol_error_message, report_text, shared_block, team_block, transcript, worker_preamble,
};
use fstack_core::{
    AgentKind, Catalog, LogEntry, LogKind, MemberAction, Msg, Outcome, Permission, ReportStatus, Role, SessionStatus,
    StreamEvent, TaskStatus, TurnChoice, TurnStat, save_cli_commands,
};
use fstack_folder::changes::take_baseline;
use fstack_folder::graph::load_graph;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdout};
use tokio::task::JoinHandle;

pub use crate::spawn::kill_tree;

const MAX_TURNS: usize = 500;
/// How long a CLI's last output may take to arrive once it has ended.
const LAST_OUTPUT: Duration = Duration::from_secs(3);

/// Everything a started CLI needs until its turn ends.
struct Launch {
    name: String,
    batch: Vec<Msg>,
    child: Child,
    bin: String,
    stdin: Option<String>,
    launch: u64,
    parser: Parser,
    /// The revisions this turn sent: a failed or stopped turn may not have kept them, so they go out again next time.
    seen: (u64, u64, Option<String>, Option<Permission>),
}

/// `granted`: the budget revision a resume's extra turn was granted under. `auto`: the turn counted toward the
/// auto-turn limit.
pub async fn run_turn(ws: Arc<Ws>, name: String, batch: Vec<Msg>, auto: bool, granted: Option<u64>) {
    let Some(lead) = ws.lock().session(&name).map(|s| s.role == Role::Orchestrator) else {
        return;
    };
    let mut catalog = None;
    // Again from the top when the folder changes during any wait: a baseline and attribution of the old folder say
    // nothing about the new one.
    loop {
        let cwd = ws.lock().cwd().to_string();
        loop {
            let at = {
                let rt = ws.lock();
                if rt.saved.baseline.is_some() {
                    break;
                }
                rt.cwd().to_string()
            };
            // Turns that start meanwhile wait for this read, then find the baseline there.
            let _read = ws.baseline_gate.lock().await;
            if ws.lock().saved.baseline.is_some() {
                continue;
            }
            let baseline = take_baseline(Path::new(&at)).await.unwrap_or_default();
            let mut rt = ws.lock();
            if rt.cwd() == at {
                rt.saved.baseline = Some(baseline);
                rt.save();
            }
        }
        // Changes since the last turn boundary belong to whatever ran in between, not to this turn.
        let active = running_names(&ws.lock(), Some(&name));
        track_files(&ws, active).await;
        catalog = if lead {
            Some(get_catalog(&ws.shared).await)
        } else {
            catalog
        };
        let rt = ws.lock();
        if rt.saved.baseline.is_some() && rt.cwd() == cwd {
            break;
        }
    }
    // Past the last wait: from here to spawn nothing yields, so a stop or a roster change can no longer slip in between.
    let launched = begin(&mut ws.lock(), &name, batch, auto, granted, catalog);
    if let Some(l) = launched {
        drive(ws, l).await;
    }
}

/// The turn's start, from the last wait to the CLI's launch. None when the turn does not run: it is queued again,
/// dropped, or failed to start.
fn begin(
    rt: &mut Rt,
    name: &str,
    batch: Vec<Msg>,
    auto: bool,
    granted: Option<u64>,
    catalog: Option<Catalog>,
) -> Option<Launch> {
    let token = rt.starting.remove(name).unwrap_or_default();
    // The app is closing and has stopped every CLI it knew of: one launched now would outlive it.
    if rt.closed && !token.stopped {
        return None;
    }
    // Paused, or out of budget, while this got ready (another turn used the rest): back to the queue, unchanged. Not a
    // resume's extra turn: other queues pause the workspace again at once, and that must not take it back. The extra turn
    // was for the budget it was given under: a changed budget is checked as it stands now.
    let granted = granted.is_some_and(|g| g == rt.budget_rev);
    let idle = |rt: &mut Rt| {
        let s = rt.session_mut(name).expect("a starting turn's session stays");
        (s.status, s.started_at, s.turn) = (SessionStatus::Idle, None, None);
    };
    if !token.stopped && !granted && (rt.saved.paused || over_budget(rt)) {
        let s = rt.session_mut(name)?;
        s.inbox.splice(0..0, batch);
        if auto {
            rt.saved.auto_turns = rt.saved.auto_turns.saturating_sub(1);
        }
        idle(rt);
        rt.touch_session(name);
        pump_all(rt);
        return None;
    }
    if token.stopped {
        // Stopped before any CLI ran: no turn to record, and its messages were never sent.
        rt.mark_unsent(&batch.iter().map(|m| m.id).collect());
        idle(rt);
        rt.note("note.stopped", Some(params!("name" => name)), None);
        if !token.quiet {
            tell_stopped(rt, name, &batch.iter().map(|m| m.from.clone()).collect::<Vec<_>>());
        }
        match rt.session(name).and_then(|s| s.after.clone()) {
            Some(after) => settle_member(rt, &after),
            None => rt.touch_session(name),
        }
        pump_all(rt);
        return None;
    }
    // Checked again: the session may have moved while the turn got ready.
    let s = rt.session(name)?;
    let want = wrong_agent(s, &batch[0]);
    if want.is_some() || stale_handoff(s, &batch[0]) {
        idle(rt);
        match want {
            Some(want) => drop_bound(rt, name, &batch[0], &want, None),
            None => drop_handoff(rt, name, &batch[0]),
        }
        // No CLI ran: the resume's extra turn and the auto-turn it counted are given back.
        if granted {
            rt.saved.grace += 1;
        }
        if auto {
            rt.saved.auto_turns = rt.saved.auto_turns.saturating_sub(1);
        }
        rt.touch_session(name);
        pump_all(rt);
        return None;
    }
    let (config, id) = (rt.saved.workspace.config.clone(), rt.id().to_string());
    let s = rt.session(name)?;
    // An approved model or effort of "" (the CLI's default) counts too.
    let model = batch
        .iter()
        .rev()
        .find_map(|m| m.model.clone())
        .unwrap_or_else(|| s.model.clone());
    let effort = batch
        .iter()
        .rev()
        .find_map(|m| m.effort.clone())
        .unwrap_or_else(|| s.effort.clone());
    let (agent, lead) = (s.agent, s.role == Role::Orchestrator);
    let turn = (model != s.model || effort != s.effort).then(|| TurnChoice {
        model: model.clone(),
        effort: effort.clone(),
    });
    rt.session_mut(name)?.turn = turn;
    rt.touch_session(name);

    let raw = batch.len() == 1 && is_slash(agent, &batch[0]);
    if raw && agent == AgentKind::Agy && batch[0].text.encode_utf16().count() > AGY_ARG_LIMIT {
        // Not a CLI failure: no retry or fallback, which would send it to another CLI as plain text.
        let error = format!(
            "agy takes a slash command only inline, at most {AGY_ARG_LIMIT} characters: shorten it or send it without the leading /"
        );
        let s = rt.session_mut(name)?;
        (s.status, s.error, s.started_at, s.turn) = (SessionStatus::Error, Some(error.clone()), None, None);
        rt.note("note.failed", Some(params!("name" => name, "error" => error)), None);
        rt.touch_session(name);
        pump_all(rt);
        return None;
    }
    let mut parts: Vec<String> = vec![];
    let s = rt.session(name)?;
    let fresh = s.cli_session_id.is_none() || s.briefed == Some(false);
    if fresh && raw {
        rt.session_mut(name)?.briefed = Some(false);
    } else if fresh {
        rt.session_mut(name)?.briefed = Some(true);
        parts.push(if lead {
            // Messages still queued arrive on their own turns, under their own checks: not in this one's history.
            let skip: HashSet<u64> = batch
                .iter()
                .map(|m| m.id)
                .chain(rt.saved.sessions.iter().flat_map(|x| x.inbox.iter().map(|m| m.id)))
                .collect();
            orchestrator_preamble(
                &config,
                catalog.as_ref().expect("the orchestrator waited for the catalog"),
                &transcript(&rt.saved.log, &skip),
            )
        } else {
            let others: Vec<String> = rt
                .saved
                .sessions
                .iter()
                .filter(|x| x.role == Role::Worker && x.name != name)
                .map(|x| x.name.clone())
                .collect();
            worker_preamble(&config, name, &others)
        });
    }
    // A conversation that started over gets the note the previous one wrote; it is cleared once a turn carried it.
    let s = rt.session(name)?;
    let note = s.handoff.clone().filter(|h| !h.is_empty());
    let gave_handoff = fresh && !raw && note.is_some();
    if let (true, Some(note)) = (gave_handoff, &note) {
        parts.push(handoff_block(note));
    }
    let seen = (s.shared_rev, s.board_rev, s.team_seen.clone(), s.permission_seen);
    let sees_shared = batch[0].pin.as_ref().map_or(s.shared, |p| p.shared) || lead;
    if !raw && sees_shared && s.shared_rev != rt.saved.shared.rev {
        // A session that never saw any shared context has nothing to clear.
        if !rt.saved.shared.text.is_empty() || s.shared_rev > 0 {
            parts.push(shared_block(&rt.saved.shared));
        }
        let rev = rt.saved.shared.rev;
        rt.session_mut(name)?.shared_rev = rev;
    }
    if !raw && lead && (fresh || rt.session(name)?.permission_seen != Some(config.permission)) {
        parts.push(permission_block(config.permission));
        rt.session_mut(name)?.permission_seen = Some(config.permission);
    }
    let (board, board_rev) = (rt.saved.board.clone(), rt.session(name)?.board_rev);
    // A new CLI conversation gets the board whenever it has anything; a running one only after someone else changed it.
    if !raw
        && lead
        && (fresh || board_rev != board.rev)
        && (!board.goal.is_empty() || !board.tasks.is_empty() || board_rev > 0)
    {
        parts.push(board_block(&board));
        rt.session_mut(name)?.board_rev = board.rev;
    }
    let workers: Vec<_> = rt.saved.sessions.iter().filter(|x| x.role == Role::Worker).collect();
    let key = team_key(&workers);
    if !raw && lead && !workers.is_empty() && (fresh || rt.session(name)?.team_seen.as_deref() != Some(&key)) {
        let shown: Vec<_> = workers.iter().map(|w| public(w)).collect();
        parts.push(team_block(&shown, &board));
        rt.session_mut(name)?.team_seen = Some(key);
    }
    parts.push(if raw {
        batch[0].text.clone()
    } else {
        format_messages(&batch)
    });
    let prompt = parts.join("\n\n");

    let data = rt.shared.data.clone();
    let cmd = build_command(
        &TurnSpec {
            agent,
            model: model.clone(),
            effort: effort.clone(),
            // Read again here: the user may have lowered the level since the orchestrator allowed this turn more.
            permission: match batch[0].permission {
                Some(allowed) if config.permission == Permission::Auto => allowed,
                _ => config.permission,
            },
            allow: config.allow.clone(),
            resume_id: rt.session(name)?.cli_session_id.clone(),
            prompt,
        },
        |text| {
            let dir = data.join("prompts");
            let file = dir.join(format!("{id}-{name}-{}.md", now_ms()));
            if let Err(err) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, text)) {
                eprintln!("[{name}] could not write the prompt file: {err}");
            }
            file.to_string_lossy().into_owned()
        },
    );
    let spawned = command(&rt.shared, &cmd.bin, Path::new(&config.cwd)).and_then(|mut c| {
        c.args(&cmd.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
    });
    let child = match spawned {
        Ok(child) => child,
        Err(err) => {
            let error = format!("could not start {}: {err}", cmd.bin);
            finish_turn(rt, name, batch, "", Some(error), false);
            return None;
        }
    };
    rt.shared.job.add(&child);
    let (at, launch) = (now_ms(), rt.shared.launches.fetch_add(1, Ordering::Relaxed));
    let usage0 = rt.session(name)?.usage.clone();
    rt.procs.insert(
        name.to_string(),
        Running {
            pid: child.id().unwrap_or(0),
            launch,
            stopped: false,
            quiet: false,
            last_output_at: at,
            output: String::new(),
            cpu: None,
            health: None,
            warned: Default::default(),
            usage0,
            context: 0,
            at,
            cwd: config.cwd.clone(),
            resolved: None,
            gave_handoff,
            agent,
            model,
            effort,
            draft: String::new(),
            draft_timer: None,
            thinking: String::new(),
            thinking_timer: None,
        },
    );
    rt.last_ran.insert(name.to_string(), (at, config.cwd));
    let mut parser = Parser::new(agent);
    if let Some(s) = rt.session(name)
        && let Some((id, total)) = &s.cli_total
        && s.cli_session_id.as_ref() == Some(id)
    {
        parser.total = total.clone();
    }
    Some(Launch {
        name: name.into(),
        batch,
        child,
        bin: cmd.bin,
        stdin: cmd.stdin,
        launch,
        parser,
        seen,
    })
}

/// Reads the CLI's output until it has ended, then finishes the turn.
async fn drive(ws: Arc<Ws>, l: Launch) {
    let Launch {
        name,
        batch,
        mut child,
        bin,
        stdin,
        launch,
        mut parser,
        seen,
    } = l;
    let (out, err, input) = (child.stdout.take(), child.stderr.take(), child.stdin.take());
    if let Some(mut input) = input {
        let who = name.clone();
        tokio::spawn(async move {
            let sent = async {
                if let Some(text) = stdin {
                    input.write_all(text.as_bytes()).await?;
                }
                input.shutdown().await
            };
            // A CLI that quit before reading its prompt has said why on its own streams.
            if let Err(err) = sent.await {
                eprintln!("[{who}] stdin: {err}");
            }
        });
    }
    let mut result = None;
    let status = {
        let read_out = read_lines(&ws, &name, launch, out, &mut parser, &mut result);
        let read_err = read_err(&ws, &name, launch, err);
        let mut reads = std::pin::pin!(async { tokio::join!(read_out, read_err) });
        tokio::select! {
            _ = &mut reads => child.wait().await,
            status = child.wait() => {
                // A process the CLI left behind (a dev server) holds its pipes open: the turn does not wait for that one.
                let _ = tokio::time::timeout(LAST_OUTPUT, reads).await;
                status
            }
        }
    };
    let mut rt = ws.lock();
    let Some(p) = rt.procs.get_mut(&name).filter(|p| p.launch == launch) else {
        return;
    };
    p.context = parser.context;
    let (stopped, draft) = (p.stopped, p.draft.trim().to_string());
    let output = p.output.trim().to_string();
    for timer in [p.draft_timer.take(), p.thinking_timer.take()].into_iter().flatten() {
        timer.abort();
    }
    let error = match status {
        Ok(status) if !status.success() && !stopped => {
            let code = status.code().map_or("none".to_string(), |c| c.to_string());
            Some(format!("{bin} exited with code {code}\n{output}").trim().to_string())
        }
        Ok(_) => None,
        Err(err) => Some(format!("{bin} failed: {err}")),
    };
    let (text, result_error) = match result {
        Some((text, error)) => (Some(text).filter(|t| !t.is_empty()).unwrap_or(draft), error),
        None => (draft, None),
    };
    let error = error.or(result_error);
    if let Some(s) = rt.session_mut(&name)
        && let Some(id) = &s.cli_session_id
        && parser.total.input > 0
    {
        s.cli_total = Some((id.clone(), parser.total));
    }
    // The CLI may not have kept a turn that failed or was stopped, so resend the shared context next time.
    if (error.is_some() || stopped)
        && let Some(s) = rt.session_mut(&name)
    {
        (s.shared_rev, s.board_rev, s.team_seen, s.permission_seen) = seen;
    }
    finish_turn(&mut rt, &name, batch, &text, error, stopped);
}

/// The CLI's own events, line by line; a line that is not one is plain output. `result`: what the CLI said it ended with.
async fn read_lines(
    ws: &Arc<Ws>,
    name: &str,
    launch: u64,
    out: Option<ChildStdout>,
    parser: &mut Parser,
    result: &mut Option<(String, Option<String>)>,
) {
    let Some(out) = out else { return };
    let (mut lines, mut buf) = (BufReader::new(out), vec![]);
    while lines.read_until(b'\n', &mut buf).await.is_ok_and(|n| n > 0) {
        let text = String::from_utf8_lossy(&buf);
        let line = text.strip_suffix('\n').unwrap_or(&text);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut rt = ws.lock();
        // Only text, thinking and tool calls count as progress: heartbeats such as claude's tool_progress do not.
        if !line.starts_with('{') {
            heard(&mut rt, name, launch, Some(&format!("{line}\n")));
        } else {
            match serde_json::from_str::<Value>(line) {
                Ok(event) => {
                    for e in parser.parse(&event) {
                        apply(&mut rt, name, launch, e, result);
                    }
                }
                Err(err) => eprintln!("[{name}] unreadable stream line: {err}"),
            }
        }
        drop(rt);
        buf.clear();
    }
}

async fn read_err(ws: &Arc<Ws>, name: &str, launch: u64, err: Option<ChildStderr>) {
    let Some(mut err) = err else { return };
    let (mut chunk, mut held) = (vec![0; 8192], vec![]);
    while let Ok(n) = err.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        held.extend_from_slice(&chunk[..n]);
        // A letter the read cut in two waits for its other half.
        let cut = held.utf8_chunks().last().map_or(0, |c| {
            let half = std::str::from_utf8(c.invalid()).is_err_and(|e| e.error_len().is_none());
            if half { c.invalid().len() } else { 0 }
        });
        let rest = held.split_off(held.len() - cut);
        let text = String::from_utf8_lossy(&held);
        heard(&mut ws.lock(), name, launch, Some(&text));
        held = rest;
    }
}

/// The CLI printed something: the hang watch starts counting its silence again.
fn heard(rt: &mut Rt, name: &str, launch: u64, plain: Option<&str>) {
    let Some(p) = rt.procs.get_mut(name).filter(|p| p.launch == launch) else {
        return;
    };
    p.last_output_at = now_ms();
    p.cpu = None;
    if let Some(plain) = plain {
        p.output = tail_chars(&format!("{}{plain}", p.output), 4000);
    }
    if p.health.is_some() {
        rt.set_health(name, None);
    }
}

fn apply(rt: &mut Rt, name: &str, launch: u64, e: TurnEvent, result: &mut Option<(String, Option<String>)>) {
    match e {
        TurnEvent::Model(id) => {
            if let Some(p) = rt.procs.get_mut(name) {
                p.resolved = Some(id);
            }
        }
        TurnEvent::Commands { cwd, names } => {
            let shared = rt.shared.clone();
            let mut reported = shared.commands.lock().unwrap_or_else(|p| p.into_inner());
            if remember_commands(&mut reported, AgentKind::Claude, &cwd, &names)
                && let Err(err) = save_cli_commands(&shared.data, &reported)
            {
                eprintln!("could not save the command names: {err}");
            }
        }
        TurnEvent::SessionId(id) => {
            // A CLI the user moved the session away from while it started: its conversation is not the session's now.
            let current = rt
                .procs
                .get(name)
                .is_some_and(|p| p.launch == launch && Some(p.agent) == rt.session(name).map(|s| s.agent));
            if current
                && let Some(s) = rt
                    .session_mut(name)
                    .filter(|s| s.cli_session_id.as_deref() != Some(&id))
            {
                s.cli_session_id = Some(id);
                rt.touch_session(name);
            }
        }
        TurnEvent::Append(text) => {
            heard(rt, name, launch, None);
            let Some(p) = rt.procs.get_mut(name) else { return };
            p.draft.push_str(&text);
            if p.draft_timer.is_none() {
                p.draft_timer = timer(&rt.me, &rt.shared, name, launch, false);
            }
        }
        TurnEvent::Thinking(text) => {
            heard(rt, name, launch, None);
            let Some(p) = rt.procs.get_mut(name) else { return };
            p.thinking.push_str(&text);
            if p.thinking_timer.is_none() {
                p.thinking_timer = timer(&rt.me, &rt.shared, name, launch, true);
            }
        }
        TurnEvent::Activity(text) => {
            heard(rt, name, launch, None);
            rt.add_log(entry(LogKind::Activity, name, text));
        }
        TurnEvent::Usage(u) => {
            if let Some(s) = rt.session_mut(name) {
                s.usage.input += u.input;
                s.usage.cached += u.cached;
                s.usage.output += u.output;
            }
            // At once, not when the process ends: the meter, the 80% note and the pause must agree with what is enforced.
            rt.touch_session(name);
            check_budget(rt);
        }
        // claude sends a second result when a background subagent ends: keep the text of each, or the first one's
        // blocks are lost.
        TurnEvent::Done { text, error } => {
            let first = result.take().map(|r| r.0).unwrap_or_default();
            let joined: Vec<&str> = [first.as_str(), text.as_str()]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect();
            *result = Some((joined.join("\n\n"), error));
        }
    }
}

/// The timer that shows a draft (120 ms) or the reasoning (200 ms) of a running turn.
fn timer(me: &Weak<Ws>, shared: &Shared, name: &str, launch: u64, thinking: bool) -> Option<JoinHandle<()>> {
    let (wait, name) = (
        Duration::from_millis(if thinking { 200 } else { 120 }),
        name.to_string(),
    );
    let ws = me.upgrade()?;
    Some(shared.handle.spawn(async move {
        tokio::time::sleep(wait).await;
        let mut rt = ws.lock();
        let Some(p) = rt.procs.get_mut(&name).filter(|p| p.launch == launch) else {
            return;
        };
        let event = if thinking {
            p.thinking_timer = None;
            // The UI shows only the tail; a long chain of thought need not cross the wire each time.
            let text = tail_chars(&p.thinking, 4000);
            rt.thinking.insert(name.clone(), text.clone());
            StreamEvent::Thinking { name, text }
        } else {
            p.draft_timer = None;
            let text = p.draft.clone();
            rt.drafts.insert(name.clone(), text.clone());
            StreamEvent::Draft { name, text }
        };
        rt.emit(event);
    }))
}

fn record_turn(rt: &mut Rt, stat: TurnStat) {
    rt.saved.turns.push(stat.clone());
    let extra = rt.saved.turns.len().saturating_sub(MAX_TURNS);
    rt.saved.turns.drain(..extra);
    rt.emit(StreamEvent::Turn { stat });
}

fn task_status(status: ReportStatus) -> TaskStatus {
    match status {
        ReportStatus::Done => TaskStatus::Done,
        ReportStatus::Partial => TaskStatus::Partial,
        ReportStatus::Blocked => TaskStatus::Blocked,
        ReportStatus::Failed => TaskStatus::Failed,
    }
}

fn outcome_of(status: ReportStatus) -> Outcome {
    match status {
        ReportStatus::Done => Outcome::Done,
        ReportStatus::Partial => Outcome::Partial,
        ReportStatus::Blocked => Outcome::Blocked,
        ReportStatus::Failed => Outcome::Failed,
    }
}

fn finish_turn(rt: &mut Rt, name: &str, batch: Vec<Msg>, text: &str, error: Option<String>, stopped: bool) {
    let Some(s) = rt.session(name) else { return };
    let proc = rt.procs.get(name);
    // Taken before the turn's state is cleared. A turn whose process never started used nothing.
    let u0 = proc.map_or_else(|| s.usage.clone(), |p| p.usage0.clone());
    let (agent, context, quiet, gave_handoff) = (
        proc.map_or(s.agent, |p| p.agent),
        proc.map_or(0, |p| p.context),
        proc.is_some_and(|p| p.quiet),
        proc.is_some_and(|p| p.gave_handoff),
    );
    let mut stat = TurnStat {
        at: now_ms(),
        session: name.into(),
        agent,
        model: proc
            .and_then(|p| p.resolved.clone().filter(|r| !r.is_empty()))
            .unwrap_or_else(|| {
                proc.map(|p| p.model.clone())
                    .or(s.turn.as_ref().map(|t| t.model.clone()))
                    .unwrap_or_else(|| s.model.clone())
            }),
        effort: proc
            .map(|p| p.effort.clone())
            .or(s.turn.as_ref().map(|t| t.effort.clone()))
            .unwrap_or_else(|| s.effort.clone()),
        // From launch: time spent reading git before it is preparation, not the CLI's turn.
        ms: proc.map_or(0, |p| now_ms().saturating_sub(p.at)),
        input: s.usage.input.saturating_sub(u0.input),
        cached: s.usage.cached.saturating_sub(u0.cached),
        output: s.usage.output.saturating_sub(u0.output),
        outcome: if stopped {
            Outcome::Stopped
        } else if error.is_some() {
            Outcome::Error
        } else {
            Outcome::Ok
        },
    };
    // The outcome is settled and the turn recorded before anything of it is cleared. A handoff note is plain text for
    // the next conversation: no blocks are read from it.
    let handoff = batch.first().is_some_and(|m| m.handoff == Some(true));
    let role = s.role;
    let mut parsed: Option<Parsed> = (!stopped && !text.is_empty() && !handoff).then(|| parse_dispatches(text));
    if let Some(p) = &mut parsed {
        let mut errors = check_members(rt, role, &p.members, &p.dispatches);
        errors.extend(check_dispatches(rt, name, role, &p.dispatches, &p.members));
        if p.shared.is_some() && role != Role::Orchestrator {
            errors.push(
                "only the orchestrator can change the shared context: send the change you want to the orchestrator"
                    .into(),
            );
        }
        if p.plan.is_some() && role != Role::Orchestrator {
            errors
                .push("only the orchestrator can write a <plan>: send the change you want to the orchestrator".into());
        }
        if p.report.is_some() && role != Role::Worker {
            errors.push("only a worker writes a <report>: write to the user in plain text".into());
        }
        p.errors.extend(errors);
        // A refused reply settles nothing: its report sets no outcome, task status or alert.
        if !p.errors.is_empty() {
            p.report = None;
        }
    }
    // A process that failed after writing a report still failed: its record and its task say so.
    if let (Some(report), None) = (parsed.as_ref().and_then(|p| p.report.as_ref()), &error) {
        stat.outcome = outcome_of(report.status);
    }
    // The user moved the session while this turn ran: to another CLI, or the orchestrator to another model or effort
    // (a worker's may change per turn).
    let moved = proc.is_some_and(|p| {
        p.agent != s.agent || (role == Role::Orchestrator && (p.model != s.model || p.effort != s.effort))
    });
    let retrying = error.as_deref().filter(|_| !stopped).is_some_and(|e| {
        let retry = TurnStat {
            outcome: Outcome::Retry,
            ..stat.clone()
        };
        retry_later(rt, name, &batch, e, retry, moved)
    });
    if retrying {
        stat.outcome = Outcome::Retry;
    }
    record_turn(rt, stat.clone());
    if rt.procs.get(name).is_some_and(|p| p.health.is_some()) {
        rt.set_health(name, None);
    }
    if let Some(p) = rt.procs.get(name) {
        let cwd = p.cwd.clone();
        // The code graph follows lines the turn moved, before git reads the folder.
        rt.spawn(move |ws| async move {
            let dir = cwd.clone();
            // A folder that is gone or cannot be written keeps its graph as it was.
            let _ = tokio::task::spawn_blocking(move || load_graph(Path::new(&dir), true)).await;
            let active = running_names(&ws.lock(), None);
            track_files(&ws, active).await;
        });
        let cwd = p.cwd.clone();
        rt.last_ran.insert(name.to_string(), (now_ms(), cwd));
    }
    rt.procs.shift_remove(name);
    rt.drafts.shift_remove(name);
    rt.emit(StreamEvent::Draft {
        name: name.into(),
        text: String::new(),
    });
    if rt.thinking.shift_remove(name).is_some() {
        rt.emit(StreamEvent::Thinking {
            name: name.into(),
            text: String::new(),
        });
    }
    if let Some(s) = rt.session_mut(name) {
        (s.turn, s.started_at) = (None, None);
    }
    check_budget(rt);

    if retrying {
        if let Some(s) = rt.session_mut(name) {
            (s.status, s.error) = (SessionStatus::Idle, None);
        }
        rt.touch_session(name);
        return pump_all(rt);
    }

    let mut senders: Vec<String> = vec![];
    for m in &batch {
        if m.from != name && rt.session(&m.from).is_some() && !senders.contains(&m.from) {
            senders.push(m.from.clone());
        }
    }

    // Every turn shows its numbers once: on its reply, or on the notice that stands for it.
    let mut shown = false;
    if stopped {
        rt.session_mut(name).expect("checked above").status = SessionStatus::Idle;
        rt.note("note.stopped", Some(params!("name" => name)), Some(stat.clone()));
        shown = true;
        if !quiet {
            tell_stopped(rt, name, &batch.iter().map(|m| m.from.clone()).collect::<Vec<_>>());
        }
    } else if let Some(error) = &error {
        let attempt = rt.session(name).and_then(|s| s.retry.as_ref()).map_or(0, |r| r.attempt);
        let s = rt.session_mut(name).expect("checked above");
        (s.status, s.error) = (SessionStatus::Error, Some(error.clone()));
        rt.note(
            "note.failed",
            Some(params!("name" => name, "error" => error.as_str())),
            Some(stat.clone()),
        );
        shown = true;
        // Named after the CLI that ran the turn, which the user may have changed since.
        let report = failure_report(name, attempt, error, stat.agent);
        for to in &senders {
            enqueue(rt, to, "app", &report, Turn::default());
        }
    } else {
        rt.session_mut(name).expect("checked above").status = SessionStatus::Idle;
    }
    let s = rt.session_mut(name).expect("checked above");
    s.retry = None;
    let fallback = s.fallback as usize;
    if error.is_none() && !stopped {
        if let Some(r) = s.rests.as_mut().and_then(|r| r.get_mut(fallback)) {
            *r = fstack_core::Rest { until: 0, strikes: 0 };
        }
        if gave_handoff {
            s.handoff = None;
        }
    }
    // Moved meanwhile: the session already runs a new conversation, which gets no note from the old one.
    if handoff && error.is_none() && !stopped && !moved && !text.trim().is_empty() {
        let note = fstack_agents::protocol::js::head(text.trim(), HANDOFF_MAX);
        s.handoff = Some(note.clone());
        s.cli_session_id = None;
        s.shared_rev = 0;
        s.board_rev = 0;
        rt.add_log(LogEntry {
            agent: Some(stat.agent),
            stat: Some(stat.clone()),
            handoff: Some(true),
            ..entry(LogKind::Reply, name, note)
        });
        shown = true;
        rt.note("note.rotated", Some(params!("name" => name)), None);
    }

    let mut back = String::new();
    if let Some(p) = parsed {
        let Parsed {
            rest,
            dispatches,
            members,
            shared,
            plan,
            report,
            errors,
        } = p;
        if !rest.is_empty() || report.is_some() {
            rt.add_log(LogEntry {
                agent: Some(agent),
                stat: (!shown).then(|| stat.clone()),
                report: report.clone(),
                ..entry(LogKind::Reply, name, rest.clone())
            });
            shown = true;
        }
        if !errors.is_empty() {
            // All or nothing: half a plan delivered is harder to recover from than none.
            let strikes = {
                let s = rt.session_mut(name).expect("checked above");
                s.protocol_strikes += 1;
                s.protocol_strikes
            };
            rt.note(
                "note.protocolError",
                Some(params!("name" => name, "n" => errors.len() as u64)),
                None,
            );
            enqueue(rt, name, "app", &protocol_error_message(&errors), Turn::default());
            if strikes >= MAX_PROTOCOL_STRIKES {
                rt.set_paused(true);
                rt.note(
                    "note.protocolPause",
                    Some(params!("name" => name, "n" => strikes as u64)),
                    None,
                );
                rt.session_mut(name).expect("checked above").protocol_strikes = 0;
            }
        } else {
            rt.session_mut(name).expect("checked above").protocol_strikes = 0;
            // Not held for review: they start no work, and a dispatch held with them shows the worker as they leave it.
            let actions: Vec<MemberAction> = members
                .iter()
                .map(|m| MemberAction {
                    to: m.to.clone(),
                    action: m.action,
                    agent: m.agent.as_deref().and_then(crate::state::agent_kind),
                })
                .collect();
            apply_members(rt, &actions);
            let changes = Changes {
                dispatches: dispatches.into_iter().map(|d| (d, None)).collect(),
                shared,
                plan,
            };
            if rt.saved.workspace.config.review
                && role == Role::Orchestrator
                && (!changes.dispatches.is_empty() || changes.plan.is_some() || changes.shared.is_some())
            {
                hold_for_review(rt, changes);
            } else {
                apply_changes(rt, name, changes);
            }
        }
        // The orchestrator speaks to the user; a worker's reply goes back to whoever messaged it. The sessions that
        // messaged a worker get only its report when it wrote one: the user sees the rest.
        back = report.as_ref().map_or(rest, report_text);
        // Only a task it is doing: work given without a Goal line has none, and must not change one it finished before.
        if let (Some(report), true, None) = (&report, role == Role::Worker, &error) {
            let task = rt
                .saved
                .board
                .tasks
                .iter_mut()
                .rfind(|t| t.owner == name && t.status == TaskStatus::Doing);
            if let Some(t) = task {
                (t.status, t.at) = (task_status(report.status), now_ms());
                board_changed(rt, false);
            }
        }
    }
    // Its senders wait for an answer: a turn that ends without one still tells them, or the team would wait forever.
    if role == Role::Worker && error.is_none() && !stopped && !handoff {
        for to in &senders {
            let (from, text) = if back.is_empty() {
                ("app", no_reply_message(name))
            } else {
                (name, back.clone())
            };
            enqueue(rt, to, from, &text, Turn::default());
        }
    }
    if !shown {
        rt.note("note.turn", Some(params!("name" => name)), Some(stat.clone()));
    }
    // Every turn re-reads the whole CLI conversation: past this size the session writes a handoff note, then starts
    // over. It goes first, so messages already queued reach the new conversation instead of the old one.
    let has_handoff = rt
        .session(name)
        .is_some_and(|s| s.inbox.iter().any(|m| m.handoff == Some(true)));
    let open = rt.session(name).is_some_and(|s| s.cli_session_id.is_some());
    if error.is_none() && !stopped && !handoff && !moved && open && context as f64 >= rotate_at() && !has_handoff {
        enqueue(
            rt,
            name,
            "app",
            HANDOFF_ASK,
            Turn {
                handoff: true,
                ..Turn::default()
            },
        );
        if let Some(s) = rt.session_mut(name)
            && let Some(m) = s.inbox.pop()
        {
            s.inbox.insert(0, m);
        }
    }
    // A held batch is written at once (a restart must not lose it), together with the turn that produced it.
    if rt.saved.review.is_some() {
        rt.save_now();
    }
    match rt.session(name).and_then(|s| s.after.clone()) {
        Some(after) => settle_member(rt, &after),
        None => rt.touch_session(name),
    }
    pump_all(rt);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Options;
    use crate::testing::rt;

    #[test]
    fn a_turn_still_getting_ready_when_the_app_closes_launches_nothing() {
        let mut rt = rt();
        let options = Options {
            isolated: true,
            ..Default::default()
        };
        rt.shared = Shared::new(rt.shared.data.clone(), options, rt.shared.handle.clone());
        enqueue(&mut rt, "orchestrator", "user", "hello", Turn::default());
        let batch = std::mem::take(&mut rt.session_mut("orchestrator").unwrap().inbox);
        rt.starting.insert("orchestrator".into(), Default::default());
        crate::workspaces::close(&mut rt);
        assert!(begin(&mut rt, "orchestrator", batch, false, None, Some(Catalog::default())).is_none());
        // Not even tried: a CLI that was not found would have failed the turn.
        assert_eq!(rt.session("orchestrator").unwrap().error, None);
        assert!(rt.saved.log.iter().all(|e| e.key.is_none()));
    }
}
