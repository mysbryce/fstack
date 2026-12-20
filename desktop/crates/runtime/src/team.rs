//! Changes to the team of workers: stop, reset and remove (server/runtime/team.ts).

use crate::board::reopen_tasks;
use crate::routing::pump_all;
use crate::state::{Rt, switch_config};
use crate::workspaces::stop;
use fstack_core::{AgentConfig, MemberAction, MemberVerb, Role, SessionStatus, StreamEvent};
use std::collections::HashSet;

fn busy(rt: &Rt, name: &str) -> bool {
    rt.procs.contains_key(name) || rt.starting.contains_key(name)
}

pub fn apply_members(rt: &mut Rt, actions: &[MemberAction]) {
    for a in actions {
        if !rt
            .saved
            .sessions
            .iter()
            .any(|x| x.name == a.to && x.role == Role::Worker)
        {
            continue;
        }
        if a.action == MemberVerb::Stop {
            stop(rt, Some(&a.to), true);
        } else {
            change_member(rt, a, true);
        }
    }
}

/// Resets or removes a worker. A busy one is stopped, and changed once its turn has ended.
fn change_member(rt: &mut Rt, a: &MemberAction, by_orchestrator: bool) {
    if !busy(rt, &a.to) {
        return settle_member(rt, a);
    }
    if let Some(s) = rt.session_mut(&a.to) {
        s.after = Some(a.clone());
    }
    stop(rt, Some(&a.to), by_orchestrator);
}

pub fn settle_member(rt: &mut Rt, a: &MemberAction) {
    let name = a.to.as_str();
    let Some(i) = rt.saved.sessions.iter().position(|x| x.name == name) else {
        return;
    };
    rt.saved.sessions[i].after = None;
    if a.action == MemberVerb::Remove {
        let s = rt.saved.sessions.remove(i);
        if let Some(timer) = rt.timers.remove(name) {
            timer.abort();
        }
        // Its tokens were spent: the budget and the totals keep them.
        let retired = &mut rt.saved.retired;
        (retired.input, retired.cached, retired.output) = (
            retired.input + s.usage.input,
            retired.cached + s.usage.cached,
            retired.output + s.usage.output,
        );
        rt.mark_unsent(&s.inbox.iter().map(|m| m.id).collect::<HashSet<_>>());
        // Its unfinished task goes back to the board for someone else.
        reopen_tasks(rt, name);
        rt.note("note.removed", Some(params!("name" => name)), None);
        let retired = rt.saved.retired.clone();
        rt.emit(StreamEvent::Removed {
            name: name.into(),
            retired,
        });
        return rt.save();
    }
    let fixed = rt
        .saved
        .workspace
        .config
        .roster
        .iter()
        .find(|r| r.name == name)
        .cloned();
    let s = &mut rt.saved.sessions[i];
    let agent = a.agent.unwrap_or(s.agent);
    let moved = agent != s.agent;
    let pick = |fixed: Option<&String>, own: &String| match fixed {
        Some(f) if !f.is_empty() => f.clone(),
        _ if moved => String::new(),
        _ => own.clone(),
    };
    let cfg = AgentConfig {
        agent,
        model: pick(fixed.as_ref().map(|f| &f.model), &s.model),
        effort: pick(fixed.as_ref().map(|f| &f.effort), &s.effort),
    };
    switch_config(s, &cfg);
    s.handoff = None;
    s.protocol_strikes = 0;
    s.retry = None;
    s.error = None;
    if s.status == SessionStatus::Error {
        s.status = SessionStatus::Idle;
    }
    let agent = fstack_agents::protocol::agent_name(agent);
    rt.note(
        if moved { "note.switched" } else { "note.reset" },
        Some(params!("name" => name, "agent" => agent)),
        None,
    );
    rt.touch_session(name);
}

/// The user's remove button. False when there is no such worker.
pub fn remove_worker(rt: &mut Rt, name: &str) -> bool {
    if !rt
        .saved
        .sessions
        .iter()
        .any(|x| x.name == name && x.role == Role::Worker)
    {
        return false;
    }
    change_member(
        rt,
        &MemberAction {
            to: name.into(),
            action: MemberVerb::Remove,
            agent: None,
        },
        false,
    );
    pump_all(rt);
    true
}
