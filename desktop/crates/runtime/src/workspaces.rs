//! What the user does to a workspace: messages, stop and resume, shared context, settings (server/runtime/workspaces.ts).

use crate::board::reopen_tasks;
use crate::checks::{check_budget, over_budget};
use crate::retry::FOREVER;
use crate::routing::{enqueue, is_slash, pump_all};
use crate::state::{Rt, Turn, Ws, switch_config};
use crate::turn::kill_tree;
use fstack_agents::cli::AGY_ARG_LIMIT;
use fstack_agents::learn::{HistoryWorkspace, gather_history, learn_prompt, write_history};
use fstack_agents::protocol::stopped_message;
use fstack_core::{AgentKind, Msg, Role, SessionStatus, StreamEvent, Workspace, WorkspaceConfig};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    Ok,
    NoSession,
    SlashTooLong,
    AgentChanged,
}

/// `agent`: the CLI the sender saw the session on; a slash command is for that one, so another one refuses it.
/// `bound`: the text names a skill or plugin in `agent`'s own syntax, so it is for that CLI like a slash command.
pub fn send_user_message(rt: &mut Rt, to: &str, text: &str, agent: Option<AgentKind>, bound: bool) -> Sent {
    let Some(s) = rt.session(to) else {
        return Sent::NoSession;
    };
    // A command for the CLI the sender saw, judged as that CLI would: codex reads none, so a switch to it must not
    // hide one.
    let probe = Msg {
        id: 0,
        from: "user".into(),
        text: text.into(),
        model: None,
        effort: None,
        permission: None,
        pin: None,
        for_agent: None,
        handoff: None,
    };
    let slash = is_slash(agent.unwrap_or(s.agent), &probe);
    let tied = slash || (bound && agent.is_some());
    if tied && agent.is_some_and(|a| a != s.agent) {
        return Sent::AgentChanged;
    }
    if s.agent == AgentKind::Agy && text.encode_utf16().count() > AGY_ARG_LIMIT && slash {
        return Sent::SlashTooLong;
    }
    let for_agent = tied.then_some(s.agent);
    rt.saved.auto_turns = 0;
    if rt.saved.paused {
        rt.set_paused(false);
    }
    // Every CLI failing for good leaves the orchestrator in error: a new message from the user is the cue to try again.
    if let Some(s) = rt.session_mut(to)
        && s.rests
            .as_ref()
            .is_some_and(|r| !r.is_empty() && r.iter().all(|r| r.until >= FOREVER))
    {
        s.rests = Some(vec![]);
    }
    // Bound to this CLI: a fallback switch before the turn starts drops it instead of sending it to another as text.
    enqueue(
        rt,
        to,
        "user",
        text,
        Turn {
            for_agent,
            ..Turn::default()
        },
    );
    pump_all(rt);
    Sent::Ok
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NoSession,
    ReadOnly,
    Outside,
}

/// /learn-my-flow: gathers what the user typed to agents into the folder and asks session `to` to draft skills from it.
pub async fn learn_my_flow(ws: &Arc<Ws>, to: &str, focus: &str) -> Result<(), Refused> {
    let cwd = {
        let rt = ws.lock();
        if rt.session(to).is_none() {
            return Err(Refused::NoSession);
        }
        // The session writes the skills into the folder.
        if rt.saved.workspace.config.permission == fstack_core::Permission::Read {
            return Err(Refused::ReadOnly);
        }
        rt.cwd().to_string()
    };
    // One workspace's lock at a time, never nested, so two workspaces asking together cannot wait on each other.
    let all: Vec<Arc<Ws>> = ws
        .shared
        .workspaces
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .values()
        .cloned()
        .collect();
    let all: Vec<_> = all
        .iter()
        .map(|w| {
            let r = w.lock();
            (
                r.saved.workspace.config.name.clone(),
                r.cwd().to_string(),
                r.saved.log.clone(),
            )
        })
        .collect();
    let home = ws.shared.home();
    let history = tokio::task::spawn_blocking(move || {
        let list: Vec<HistoryWorkspace> = all
            .iter()
            .map(|(name, cwd, log)| HistoryWorkspace { name, cwd, log })
            .collect();
        gather_history(&home, &list)
    })
    .await
    .unwrap_or_default();
    if !write_history(Path::new(&cwd), &history).unwrap_or(false) {
        return Err(Refused::Outside);
    }
    let mut rt = ws.lock();
    rt.saved.auto_turns = 0;
    if rt.saved.paused {
        rt.set_paused(false);
    }
    enqueue(&mut rt, to, "app", &learn_prompt(focus), Turn::default());
    pump_all(&mut rt);
    Ok(())
}

pub fn set_shared(rt: &mut Rt, text: &str, by: &str) {
    let rev = rt.saved.shared.rev + 1;
    rt.saved.shared = fstack_core::SharedContext {
        text: text.trim().into(),
        rev,
        by: by.into(),
        at: crate::state::now_ms(),
    };
    let shared = rt.saved.shared.clone();
    rt.emit(StreamEvent::Shared { shared });
    let cleared = rt.saved.shared.text.is_empty();
    if by == "user" {
        rt.note(
            if cleared {
                "note.sharedClearedByUser"
            } else {
                "note.sharedByUser"
            },
            Some(params!("rev" => rev)),
            None,
        );
    } else {
        let key = if cleared {
            "note.sharedClearedByAgent"
        } else {
            "note.sharedByAgent"
        };
        rt.note(key, Some(params!("name" => by, "rev" => rev)), None);
    }
    rt.save();
}

/// Moves the orchestrator back to the primary config and forgets every rest.
pub fn use_primary(rt: &mut Rt) {
    let primary = rt.saved.workspace.config.orchestrator.clone();
    let Some(s) = rt.saved.sessions.iter_mut().find(|s| s.role == Role::Orchestrator) else {
        return;
    };
    if s.status == SessionStatus::Running {
        return;
    }
    s.rests = Some(vec![]);
    s.retry = None;
    let (name, moved) = (s.name.clone(), s.fallback != 0);
    if moved {
        s.fallback = 0;
        switch_config(s, &primary);
        let agent = fstack_agents::protocol::agent_name(s.agent);
        rt.note("note.primary", Some(params!("agent" => agent)), None);
    }
    rt.touch_session(&name);
    pump_all(rt);
}

pub fn resume(rt: &mut Rt) {
    rt.saved.auto_turns = 0;
    // Over budget, resuming allows exactly one more turn: the user raises the budget for more.
    if over_budget(rt) {
        rt.saved.grace = 1;
    }
    rt.set_paused(false);
    pump_all(rt);
}

/// Stops one session, or every session (and pauses the workspace) when name is omitted.
pub fn stop(rt: &mut Rt, name: Option<&str>, by_orchestrator: bool) {
    if name.is_none() {
        rt.set_paused(true);
    }
    let mut dropped: Vec<(String, Vec<String>)> = vec![];
    for n in rt.names() {
        if name.is_some_and(|only| only != n) {
            continue;
        }
        let Some(s) = rt.session_mut(&n) else { continue };
        // Canceled, never sent: kept out of the history a fresh orchestrator reads, like a dropped message.
        let queued: HashSet<u64> = s.inbox.iter().map(|m| m.id).collect();
        dropped.push((n.clone(), s.inbox.iter().map(|m| m.from.clone()).collect()));
        s.inbox.clear();
        s.retry = None;
        let worker = s.role == Role::Worker;
        rt.mark_unsent(&queued);
        if let Some(proc) = rt.procs.get_mut(&n) {
            proc.stopped = true;
            proc.quiet = by_orchestrator;
            kill_tree(&rt.shared, proc.pid);
        }
        if let Some(start) = rt.starting.get_mut(&n) {
            (start.stopped, start.quiet) = (true, by_orchestrator);
        }
        if worker {
            reopen_tasks(rt, &n);
        }
        rt.touch_session(&n);
    }
    // After the loop: a stop of every session must not clear the notices it just queued.
    if !by_orchestrator {
        for (n, from) in dropped {
            tell_stopped(rt, &n, &from);
        }
    }
}

/// Tells the sessions that messaged a worker the user stopped it: they would wait for its report forever.
pub fn tell_stopped(rt: &mut Rt, name: &str, from: &[String]) {
    if !rt.session(name).is_some_and(|s| s.role == Role::Worker) {
        return;
    }
    let text = stopped_message(name);
    let mut told = HashSet::new();
    for n in from {
        // Once: the running turn and the queue it drops often come from the same session.
        let waiting = rt
            .session(n)
            .is_some_and(|to| to.name != name && !to.inbox.iter().any(|m| m.text == text));
        if waiting && told.insert(n) {
            enqueue(rt, n, "app", &text, Turn::default());
        }
    }
}

/// Settings the user changed: a new budget or folder starts afresh, and live sessions follow the new CLIs.
pub fn update_workspace(rt: &mut Rt, cfg: WorkspaceConfig) -> Workspace {
    let old = &rt.saved.workspace.config;
    if cfg.budget != old.budget {
        rt.saved.budget_warned = false;
        // A resume granted under the old budget does not carry over.
        rt.saved.grace = 0;
        rt.budget_rev += 1;
    }
    if cfg.cwd != old.cwd {
        // Another folder: what the old one looked like says nothing about it.
        rt.saved.baseline = None;
        rt.saved.owners = None;
    }
    rt.saved.workspace.config = cfg;
    check_budget(rt);
    let workspace = Box::new(rt.saved.workspace.clone());
    rt.emit(StreamEvent::Workspace { workspace });
    rt.sync_sessions();
    rt.save();
    rt.saved.workspace.clone()
}

/// Nothing more happens in this workspace: it was deleted, or the app is closing.
pub fn close(rt: &mut Rt) {
    rt.closed = true;
    for (_, timer) in rt.timers.drain() {
        timer.abort();
    }
}
