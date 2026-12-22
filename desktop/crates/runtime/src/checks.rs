//! The token budget, and the checks of a reply's blocks that need the workspace: who may message whom, and with which
//! settings (server/runtime/checks.ts).

use crate::state::{Rt, agent_kind};
use fstack_agents::protocol::{Dispatch, MemberTag, agent_name};
use fstack_core::{AgentKind, MemberVerb, Permission, Role, SessionRecord, SharedVisibility};

/// Input tokens (cached ones counted once, as part of input) plus output, across every session.
pub fn tokens_used(rt: &Rt) -> u64 {
    let retired = &rt.saved.retired;
    rt.saved.sessions.iter().fold(retired.input + retired.output, |n, s| {
        n + s.usage.input + s.usage.output
    })
}

pub fn over_budget(rt: &Rt) -> bool {
    let budget = rt.saved.workspace.config.budget;
    budget > 0 && tokens_used(rt) >= budget
}

/// Notes once when usage passes 80% of the budget. Running turns can still go past 100%: the check is per turn.
pub fn check_budget(rt: &mut Rt) {
    let budget = rt.saved.workspace.config.budget;
    if budget == 0 || rt.saved.budget_warned || (tokens_used(rt) as f64) < budget as f64 * 0.8 {
        return;
    }
    rt.saved.budget_warned = true;
    let used = tokens_used(rt);
    rt.note(
        "note.budgetWarn",
        Some(params!("used" => used, "budget" => budget)),
        None,
    );
}

fn allowed(rt: &Rt) -> Vec<&'static str> {
    rt.saved
        .workspace
        .config
        .agents
        .iter()
        .map(|a| agent_name(*a))
        .collect()
}

fn allows(rt: &Rt, agent: &str) -> bool {
    rt.saved.workspace.config.agents.iter().any(|a| agent_name(*a) == agent)
}

/// Checks of a reply's blocks that need the workspace: who may message whom, and with which settings.
pub fn check_members(rt: &Rt, from: Role, members: &[MemberTag], dispatches: &[Dispatch]) -> Vec<String> {
    if members.is_empty() {
        return vec![];
    }
    if from != Role::Orchestrator {
        return vec!["only the orchestrator can stop, reset or remove a worker: ask the orchestrator".into()];
    }
    let (config, mut errors) = (&rt.saved.workspace.config, vec![]);
    for m in members {
        let mut fail = |why: String| errors.push(format!("<member to=\"{}\">: {why}", m.to));
        if !rt
            .saved
            .sessions
            .iter()
            .any(|x| x.name == m.to && x.role == Role::Worker)
        {
            fail(format!("there is no worker named \"{}\"", m.to));
            continue;
        }
        let fixed = config
            .roster
            .iter()
            .find(|r| r.name == m.to)
            .map(|r| agent_name(r.agent));
        let agent = m.agent.as_deref().filter(|a| !a.is_empty());
        match (agent, fixed) {
            (Some(a), Some(f)) if a != f => fail(format!("the user set \"{}\" to run on {f}", m.to)),
            (Some(a), _) if !allows(rt, a) => fail(format!(
                "this workspace does not allow {a}: use {}",
                allowed(rt).join(", ")
            )),
            _ => {}
        }
        if m.action == MemberVerb::Remove && dispatches.iter().any(|d| d.to == m.to) {
            fail("a worker removed in this reply cannot get a dispatch in it: use action=\"reset\" to start it over instead".into());
        }
    }
    errors
}

/// The CLI a worker runs on once a reset waiting for its turn to end is applied.
pub fn next_agent(s: &SessionRecord) -> AgentKind {
    match &s.after {
        Some(a) if a.action == MemberVerb::Reset => a.agent.unwrap_or(s.agent),
        _ => s.agent,
    }
}

pub fn check_dispatches(
    rt: &Rt,
    from: &str,
    from_role: Role,
    dispatches: &[Dispatch],
    members: &[MemberTag],
) -> Vec<String> {
    let (config, mut errors) = (&rt.saved.workspace.config, vec![]);
    let catalog = rt.shared.catalog_now();
    let agents = allowed(rt);
    for d in dispatches {
        let mut fail = |why: String| errors.push(format!("Block to=\"{}\": {why}", d.to));
        if d.to == from {
            fail("a session cannot message itself".into());
            continue;
        }
        let target = rt.session(&d.to);
        let (d_agent, d_model, d_effort) = (
            d.agent.as_deref().filter(|a| !a.is_empty()),
            d.model.as_deref().filter(|a| !a.is_empty()),
            d.effort.as_deref().filter(|a| !a.is_empty()),
        );
        let d_shared = d.shared.is_some_and(|s| s != SharedVisibility::Auto);
        if from_role == Role::Worker {
            if target.is_none() {
                let others: Vec<&str> = rt
                    .saved
                    .sessions
                    .iter()
                    .filter(|x| x.name != from)
                    .map(|x| x.name.as_str())
                    .collect();
                fail(format!(
                    "there is no session named \"{}\" (you can message {})",
                    d.to,
                    others.join(", ")
                ));
            }
            if d_agent.is_some() || d_model.is_some() || d_effort.is_some() || d_shared || d.permission.is_some() {
                fail("only the orchestrator sets agent, model, effort, shared or permission".into());
            }
            continue;
        }
        if d.permission.is_some() && matches!(config.permission, Permission::Read | Permission::Edit) {
            fail("only the user can allow more than this workspace's permission: leave permission out".into());
        }
        let fixed = config.roster.iter().find(|r| r.name == d.to);
        // A reset in the same reply moves the worker first.
        let reset = members.iter().find(|m| m.to == d.to && m.action == MemberVerb::Reset);
        let existing: Option<String> = match target {
            Some(t) => Some(
                reset
                    .and_then(|m| m.agent.clone())
                    .unwrap_or_else(|| agent_name(next_agent(t)).into()),
            ),
            None => fixed.map(|f| agent_name(f.agent).into()),
        };
        if existing.is_none() && d_agent.is_none() {
            let list: Vec<String> = agents.iter().map(|a| format!("agent=\"{a}\"")).collect();
            fail(format!("a new session needs one of {}", list.join(", ")));
        }
        if let (Some(e), Some(a)) = (&existing, d_agent)
            && a != e
        {
            fail(format!(
                "\"{}\" runs on {e}: leave agent out, or start a {a} session under a new nickname",
                d.to
            ));
        }
        let Some(agent) = existing.as_deref().or(d_agent) else {
            continue;
        };
        let is_lead = target.is_some_and(|t| t.role == Role::Orchestrator);
        if !allows(rt, agent) && !is_lead {
            fail(if target.is_some() {
                format!(
                    "\"{}\" runs on {agent}, which this workspace no longer allows: reset it onto {}, or remove it",
                    d.to,
                    agents.join(" or ")
                )
            } else {
                format!("this workspace does not allow {agent}: use {}", agents.join(", "))
            });
            continue;
        }
        let Some(c) = catalog.as_ref().zip(agent_kind(agent)).and_then(|(c, k)| c.get(&k)) else {
            continue;
        };
        if is_lead {
            continue;
        }
        if agent == "api" && c.models.is_empty() {
            fail("api has no provider set up in Settings: use another agent".into());
            continue;
        }
        // With no list for this CLI (its cache missing), only its default can be named, by leaving the attribute out.
        // Checked even when the roster fixes it: a reply that names a wrong value is wrong, whatever runs.
        if let Some(m) = d_model
            && !c.models.iter().any(|x| x.id == m)
        {
            fail(if c.models.is_empty() {
                format!("there is no {agent} model list: leave model out to use its default")
            } else {
                format!("\"{m}\" is not a {agent} model in your list")
            });
        }
        // A model that names its own efforts takes only those.
        let own = d_model.and_then(|m| c.models.iter().find(|x| x.id == m)?.efforts.as_ref());
        let efforts = own.unwrap_or(&c.efforts);
        let who = match (own, d_model) {
            (Some(_), Some(m)) => format!("{agent} model {m}"),
            _ => agent.to_string(),
        };
        if let Some(e) = d_effort
            && !efforts.iter().any(|x| x == e)
        {
            fail(if efforts.is_empty() {
                format!("{who} has no effort levels to choose: leave effort out")
            } else {
                format!("{who} effort must be one of {}", efforts.join(", "))
            });
        }
    }
    let max = config.max_workers as usize;
    if from_role == Role::Orchestrator && max > 0 {
        let leaving: Vec<&str> = members
            .iter()
            .filter(|m| m.action == MemberVerb::Remove)
            .map(|m| m.to.as_str())
            .collect();
        let kept = rt
            .saved
            .sessions
            .iter()
            .filter(|x| {
                x.role == Role::Worker
                    && !leaving.contains(&x.name.as_str())
                    && x.after.as_ref().is_none_or(|a| a.action != MemberVerb::Remove)
            })
            .count();
        let added: Vec<String> = dispatches
            .iter()
            .filter(|d| !rt.saved.sessions.iter().any(|x| x.name == d.to))
            .map(|d| format!("\"{}\"", d.to))
            .collect();
        if !added.is_empty() && kept + added.len() > max {
            errors.push(format!(
                "the team holds at most {max} workers and has {kept}, so {} cannot start: give that work to a worker you have, or remove one with <member to=\"NICKNAME\" action=\"remove\"/>",
                added.join(", ")
            ));
        }
    }
    errors
}
