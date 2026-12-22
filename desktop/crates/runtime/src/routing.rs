//! Who runs next: inboxes, delivering dispatches, the retry timers and the turn queue (server/runtime/routing.ts).

use crate::board::track_dispatch;
use crate::checks::{over_budget, tokens_used};
use crate::retry::{FOREVER, pick_config};
use crate::state::{MAX_AUTO_TURNS, Rt, Turn, Ws, entry, new_session, now_ms, switch_config};
use crate::turn::run_turn;
use fstack_agents::protocol::{Dispatch, RESERVED_NAMES, agent_name, valid_name};
use fstack_core::{
    AgentConfig, AgentKind, Effective, LogKind, Msg, Permission, Pin, Role, SessionRecord, SessionStatus,
    SharedVisibility,
};
use fstack_folder::changes::track;
use regex::Regex;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

pub fn enqueue(rt: &mut Rt, to: &str, from: &str, text: &str, turn: Turn) {
    let meta: Vec<&str> = [&turn.model, &turn.effort]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let id = rt.add_log(fstack_core::LogEntry {
        to: Some(to.into()),
        meta: (!meta.is_empty()).then(|| meta.join(" ")),
        handoff: turn.handoff.then_some(true),
        ..entry(LogKind::Message, from, text)
    });
    if let Some(s) = rt.session_mut(to) {
        s.inbox.push(turn.msg(id, from, text));
    }
    rt.touch_session(to);
}

fn bounce(rt: &mut Rt, sender: &str, why: &str) {
    if rt.session(sender).is_some() {
        enqueue(rt, sender, "app", why, Turn::default());
    }
}

/// `pinned`: what the user approved in a review, held to instead of whatever the settings say when the turn runs.
pub fn deliver(rt: &mut Rt, from: &str, d: &Dispatch, pinned: Option<&Effective>) {
    if d.to == "user" {
        return bounce(
            rt,
            from,
            "Text for the user goes outside dispatch blocks, not to=\"user\".",
        );
    }
    let roster = rt.saved.workspace.config.roster.clone();
    let fixed = roster.iter().find(|r| r.name == d.to);
    let (d_model, d_effort) = (
        d.model.clone().filter(|m| !m.is_empty()),
        d.effort.clone().filter(|m| !m.is_empty()),
    );
    if rt.session(&d.to).is_none() {
        if from != "orchestrator" {
            return bounce(
                rt,
                from,
                &format!(
                    "There is no session named \"{}\". Only the orchestrator can start sessions.",
                    d.to
                ),
            );
        }
        if !valid_name(&d.to) || RESERVED_NAMES.contains(&d.to.as_str()) {
            return bounce(
                rt,
                from,
                &format!(
                    "\"{}\" is not a valid nickname. Use lowercase letters, digits, - or _ (at most 32), and not orchestrator, user or app.",
                    d.to
                ),
            );
        }
        let agent = fixed
            .map(|f| f.agent)
            .or_else(|| d.agent.as_deref().and_then(crate::state::agent_kind));
        let Some(agent) = agent else {
            return bounce(
                rt,
                from,
                &format!(
                    "Session \"{}\" does not exist yet. Add agent=\"claude\", agent=\"codex\" or agent=\"agy\" to start it.",
                    d.to
                ),
            );
        };
        let cfg = AgentConfig {
            agent,
            model: fixed
                .map(|f| f.model.clone())
                .filter(|m| !m.is_empty())
                .or(d_model.clone())
                .unwrap_or_default(),
            effort: fixed
                .map(|f| f.effort.clone())
                .filter(|m| !m.is_empty())
                .or(d_effort.clone())
                .unwrap_or_default(),
        };
        let shared = match fixed.map(|f| f.shared) {
            Some(v) if v != SharedVisibility::Auto => v == SharedVisibility::On,
            _ => d.shared != Some(SharedVisibility::Off),
        };
        rt.saved.sessions.push(new_session(&d.to, Role::Worker, &cfg, shared));
        let key = if shared { "note.spawn" } else { "note.spawnHidden" };
        rt.note(
            key,
            Some(params!("name" => d.to.as_str(), "agent" => agent_name(agent))),
            None,
        );
    } else if from == "orchestrator"
        && let Some(want) = d.shared.filter(|s| *s != SharedVisibility::Auto)
        && let Some(target) = rt.session(&d.to)
        && target.role == Role::Worker
    {
        let shared = want == SharedVisibility::On;
        if fixed.is_none_or(|f| f.shared == SharedVisibility::Auto) && target.shared != shared {
            rt.session_mut(&d.to).expect("found above").shared = shared;
            rt.note(
                if shared {
                    "note.sharedShown"
                } else {
                    "note.sharedHidden"
                },
                Some(params!("name" => d.to.as_str())),
                None,
            );
        }
    }
    let worker = rt.session(&d.to).is_some_and(|t| t.role == Role::Worker);
    // Model and effort on a dispatch are for this one turn; values the user fixed in the roster win.
    let mut turn = Turn::default();
    if let (Some(p), true) = (pinned, worker) {
        turn.model = Some(p.model.clone());
        turn.effort = Some(p.effort.clone());
        turn.pin = Some(Pin {
            agent: p.agent.clone(),
            shared: p.shared,
        });
    } else if from == "orchestrator" && worker {
        turn.model = d_model.filter(|_| fixed.is_none_or(|f| f.model.is_empty()));
        turn.effort = d_effort.filter(|_| fixed.is_none_or(|f| f.effort.is_empty()));
    }
    if from == "orchestrator" && worker {
        turn.permission = d.permission;
        if d.permission.is_some() && rt.saved.workspace.config.permission == Permission::Auto {
            rt.note("note.fullTurn", Some(params!("name" => d.to.as_str())), None);
        }
        track_dispatch(rt, &d.to, &d.body);
    }
    enqueue(rt, &d.to, from, &d.body, turn);
}

pub fn pump_all(rt: &mut Rt) {
    // Deleted, or the app is closing: no new turn may start.
    if rt.closed {
        return;
    }
    for name in rt.names() {
        pump(rt, &name);
    }
}

/// Pumps again at `at`: a retry's time, or when the first resting CLI is free.
pub fn wake(rt: &mut Rt, name: &str, at: Option<u64>) {
    if let Some(timer) = rt.timers.remove(name) {
        timer.abort();
    }
    let Some(at) = at.filter(|at| *at < FOREVER) else {
        return;
    };
    let wait = Duration::from_millis(at.saturating_sub(now_ms()));
    let key = name.to_string();
    let timer = rt.spawn(move |ws| async move {
        tokio::time::sleep(wait).await;
        let mut rt = ws.lock();
        rt.timers.remove(&key);
        if !rt.closed {
            pump_all(&mut rt);
        }
    });
    if let Some(timer) = timer {
        rt.timers.insert(name.to_string(), timer);
    }
}

/// Runs `pump_all` when the session's retry is due.
pub fn wake_retry(rt: &mut Rt, name: &str) {
    let at = rt.session(name).and_then(|s| s.retry.as_ref()).map(|r| r.at);
    wake(rt, name, at);
}

/// Points the orchestrator at the first config that is not resting. False when every config rests.
pub fn balance(rt: &mut Rt, name: &str, now: u64) -> bool {
    let configs = rt.orchestrator_configs();
    let Some(s) = rt.session(name) else { return false };
    let rests = s.rests.clone().unwrap_or_default();
    let Some(i) = pick_config(&rests, configs.len(), now) else {
        return false;
    };
    // A command bound to the CLI in use runs there first, while that CLI is available: switching now would drop it.
    let held = s
        .inbox
        .first()
        .is_some_and(|m| bound_to(m) == Some(agent_name(s.agent)))
        && rests.get(s.fallback as usize).is_none_or(|r| r.until <= now);
    if i != s.fallback as usize && !held {
        let from = s.agent;
        let s = rt.session_mut(name).expect("found above");
        s.fallback = i as u32;
        switch_config(s, &configs[i]);
        s.retry = None;
        let to = agent_name(s.agent);
        if i == 0 {
            rt.note("note.primary", Some(params!("agent" => to)), None);
        } else {
            rt.note(
                "note.toFallback",
                Some(params!("from" => agent_name(from), "n" => i as u64, "agent" => to)),
                None,
            );
        }
    }
    true
}

/// The CLI an approved message or a CLI's own command is tied to.
pub fn bound_to(m: &Msg) -> Option<&str> {
    m.pin.as_ref().map(|p| p.agent.as_str()).or(m.for_agent.map(agent_name))
}

fn pump(rt: &mut Rt, name: &str) {
    let Some(s) = rt.session(name) else { return };
    // status, not procs: run_turn waits before its process exists, and a second turn must not start meanwhile.
    if s.status == SessionStatus::Running || s.inbox.is_empty() || rt.saved.paused {
        return;
    }
    let (now, role) = (now_ms(), s.role);
    if s.retry.as_ref().is_some_and(|r| r.at > now) {
        return wake_retry(rt, name);
    }
    // Checked before every turn, retries and fallbacks included. Queued messages stay queued; a user message alone
    // does not get past it.
    let over = over_budget(rt);
    // A resume's extra turn is for the budget that ran out, not for one reached later.
    if !over && rt.saved.grace > 0 {
        rt.saved.grace = 0;
    }
    if over && rt.saved.grace == 0 {
        rt.set_paused(true);
        let budget = rt.saved.workspace.config.budget;
        let used = tokens_used(rt);
        return rt.note(
            "note.budgetPause",
            Some(params!("used" => used, "budget" => budget)),
            None,
        );
    }
    // A batch waiting for review holds the orchestrator, so a later turn cannot pile another batch on top of it.
    if role == Role::Orchestrator && rt.saved.review.is_some() {
        return;
    }
    if role == Role::Orchestrator && !balance(rt, name, now) {
        // Every CLI rests: queued messages wait for the first one back, with or without a retry pending.
        let n = rt.orchestrator_configs().len();
        let rests = rt.session(name).and_then(|s| s.rests.clone()).unwrap_or_default();
        let first = rests.iter().take(n).map(|r| r.until).min();
        return wake(rt, name, first);
    }
    let s = rt.session(name).expect("found above");
    let from_user = s.inbox.iter().any(|m| m.from == "user");
    if !from_user && rt.saved.auto_turns >= MAX_AUTO_TURNS {
        rt.set_paused(true);
        return rt.note("note.autoPause", Some(params!("n" => MAX_AUTO_TURNS as u64)), None);
    }
    let want = wrong_agent(s, &s.inbox[0]);
    // Dropped before a resume's extra turn is used or the session shows as running.
    if want.is_some() || stale_handoff(s, &s.inbox[0]) {
        let m = rt.session_mut(name).expect("found above").inbox.remove(0);
        match want {
            Some(want) => drop_bound(rt, name, &m, &want, None),
            None => drop_handoff(rt, name, &m),
        }
        return pump_all(rt);
    }
    if !from_user {
        rt.saved.auto_turns += 1;
    }
    if over {
        rt.saved.grace -= 1;
        // Written before the turn starts, so a restart cannot hand the same extra turn out twice.
        rt.save_now();
    }
    let s = rt.session_mut(name).expect("found above");
    s.status = SessionStatus::Running;
    s.error = None;
    s.started_at = Some(now_ms());
    // Shown as running with its message still queued; the batch is taken right after, as the page has always seen it.
    rt.touch_session(name);
    // A slash command runs alone so it can be the whole prompt. Messages before it go together, as long as they ask for
    // the same model, effort, permission and approved settings: one turn cannot run under two. A command bound to a CLI also runs
    // alone, so it is checked against the agent on its own and never sent along as text.
    let s = rt.session_mut(name).expect("found above");
    let alone = |m: &Msg| is_slash(s.agent, m) || m.for_agent.is_some() || m.handoff == Some(true);
    let key = |m: &Msg| (m.model.clone(), m.effort.clone(), m.permission, m.pin.clone());
    let mut n = 1;
    if !alone(&s.inbox[0]) {
        while n < s.inbox.len() && !alone(&s.inbox[n]) && key(&s.inbox[n]) == key(&s.inbox[0]) {
            n += 1;
        }
    }
    let batch: Vec<Msg> = s.inbox.drain(..n).collect();
    let granted = over.then_some(rt.budget_rev);
    rt.starting.insert(name.to_string(), Default::default());
    let name = name.to_string();
    rt.spawn(move |ws| run_turn(ws, name, batch, !from_user, granted));
}

static SLASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/[A-Za-z0-9_][A-Za-z0-9_:.\-]*(?:[\s\x{feff}]|$)").expect("a fixed pattern"));

/// A user message that starts with /name, for a CLI that expands slash commands in headless mode (claude, agy; codex
/// exec does not). It goes to the CLI exactly as typed, also as a conversation's first turn: the role preamble then
/// goes with the next turn.
pub fn is_slash(agent: AgentKind, m: &Msg) -> bool {
    m.from == "user" && agent != AgentKind::Codex && agent != AgentKind::Api && SLASH.is_match(&m.text)
}

/// Records file changes up to now as made by `active`; reads run in turn order. `active`: who ran up to now. Sessions
/// that started while this waited its turn in the queue are added when it reads.
pub async fn track_files(ws: &Arc<Ws>, active: Vec<String>) {
    let _turn = ws.track_gate.lock().await;
    let (cwd, baseline, owners) = {
        let rt = ws.lock();
        match &rt.saved.baseline {
            Some(b) => (
                rt.cwd().to_string(),
                b.clone(),
                rt.saved.owners.clone().unwrap_or_default(),
            ),
            None => return,
        }
    };
    // Who ran at any point of the read: sessions that launch (and maybe end) while git runs could write what it sees.
    let t0 = now_ms();
    let start = running_names(&ws.lock(), None);
    let who = || {
        let rt = ws.lock();
        let since = rt
            .last_ran
            .iter()
            .filter(|(_, (at, dir))| *at >= t0 && *dir == cwd)
            .map(|(name, _)| name.clone());
        let all: Vec<String> = active
            .iter()
            .cloned()
            .chain(start)
            .chain(running_names(&rt, None))
            .chain(since)
            .collect();
        let mut seen = HashSet::new();
        all.into_iter().filter(|n| seen.insert(n.clone())).collect()
    };
    let Ok(owners) = track(Path::new(&cwd), &baseline, &owners, who).await else {
        return;
    };
    let mut rt = ws.lock();
    if rt.cwd() == cwd {
        rt.saved.owners = Some(owners);
        rt.save();
    }
}

/// The agent a message is bound to, when the session now runs another: an approved one, or a CLI's own command.
pub fn wrong_agent(s: &SessionRecord, m: &Msg) -> Option<String> {
    bound_to(m)
        .filter(|want| *want != agent_name(s.agent))
        .map(String::from)
}

/// What makes the team worth telling the orchestrator about again. Busy and idle change every turn, so they do not
/// count.
pub fn team_key(workers: &[&SessionRecord]) -> String {
    let list: Vec<_> = workers
        .iter()
        .map(|w| {
            serde_json::json!([
                w.name,
                agent_name(w.agent),
                w.model,
                w.effort,
                w.shared,
                w.status == SessionStatus::Error,
                w.retry.is_some()
            ])
        })
        .collect();
    serde_json::Value::from(list).to_string()
}

/// A handoff request whose conversation was closed meanwhile (the session moved to another config) hands off nothing.
pub fn stale_handoff(s: &SessionRecord, m: &Msg) -> bool {
    m.handoff == Some(true) && s.cli_session_id.is_none()
}

/// Drops a stale handoff request, like `drop_bound`: never sent, and the session shows it is no longer queued.
pub fn drop_handoff(rt: &mut Rt, name: &str, m: &Msg) {
    rt.mark_unsent(&HashSet::from([m.id]));
    // A retry pending for the dropped request has nothing left to retry.
    if let Some(s) = rt.session_mut(name).filter(|s| s.inbox.is_empty()) {
        s.retry = None;
    }
    rt.touch_session(name);
}

/// Running a bound message on another CLI would not be what the user approved or typed: it is dropped, and said so.
/// `now`: the CLI that takes over, when it is not the one the session runs.
pub fn drop_bound(rt: &mut Rt, name: &str, m: &Msg, want: &str, now: Option<&str>) {
    // Never sent: kept out of the history a fresh orchestrator reads, where another CLI would get it as text.
    rt.mark_unsent(&HashSet::from([m.id]));
    let now = now
        .map(String::from)
        .or_else(|| rt.session(name).map(|s| agent_name(s.agent).to_string()))
        .unwrap_or_default();
    if m.pin.is_some() {
        rt.note(
            "note.pinChanged",
            Some(params!("name" => name, "from" => want, "to" => now.as_str())),
            None,
        );
        let lead = rt.lead().map(|l| l.name.clone()).filter(|l| l != name);
        if let Some(lead) = lead {
            let text = format!(
                "Your approved message to \"{name}\" was not sent: its agent changed from {want} to {now} after the user approved it. Send it again if it still applies."
            );
            enqueue(rt, &lead, "app", &text, Turn::default());
        }
    } else {
        let command = m.text.split(char::is_whitespace).next().unwrap_or("");
        rt.note(
            "note.cmdAgentChanged",
            Some(params!("name" => name, "command" => command, "from" => want, "to" => now.as_str())),
            None,
        );
    }
    // A retry pending for the dropped message has nothing left to retry.
    if let Some(s) = rt.session_mut(name).filter(|s| s.inbox.is_empty()) {
        s.retry = None;
    }
    rt.touch_session(name);
}

/// Sessions whose CLI runs in the current folder: one still running in a previous folder writes there, not here.
pub fn running_names(rt: &Rt, but: Option<&str>) -> Vec<String> {
    rt.saved
        .sessions
        .iter()
        .filter(|x| Some(x.name.as_str()) != but && rt.procs.get(&x.name).is_some_and(|p| p.cwd == rt.cwd()))
        .map(|x| x.name.clone())
        .collect()
}
