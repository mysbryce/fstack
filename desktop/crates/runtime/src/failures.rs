//! Retries and fallbacks: what happens to the messages of a turn that failed (server/runtime/failures.ts).

use crate::retry::{FOREVER, classify_failure, clock, pick_config, reset_time, rest_until, retry_delay};
use crate::routing::{balance, bound_to, drop_bound};
use crate::state::{Rt, now_ms};
use fstack_agents::protocol::agent_name;
use fstack_core::{AgentKind, FailureKind, Msg, Rest, Retry, Role, TurnStat};

fn short(error: &str) -> String {
    error.chars().take(300).collect()
}

/// Puts a failed batch back to run again: on the same CLI after a pause, or for the orchestrator on the next config
/// while the failed one rests. False when nothing is left to try, so the failure is reported.
pub fn retry_later(rt: &mut Rt, name: &str, batch: &[Msg], error: &str, stat: TurnStat, moved: bool) -> bool {
    let Some(s) = rt.session(name) else { return false };
    let (now, agent, role) = (now_ms(), agent_name(s.agent), s.role);
    // The user moved the session while this turn ran: the failure is the old config's and says nothing about the new
    // one, so nothing rests or waits. Messages bound to the old CLI cannot go on; the rest run now.
    if moved {
        let (keep, drop): (Vec<&Msg>, Vec<&Msg>) = batch.iter().partition(|m| bound_to(m).is_none_or(|b| b == agent));
        for m in drop {
            drop_bound(rt, name, m, bound_to(m).unwrap_or_default(), None);
        }
        if keep.is_empty() {
            return false;
        }
        let s = rt.session_mut(name).expect("found above");
        s.retry = None;
        s.inbox.splice(0..0, keep.into_iter().cloned());
        let p = params!("name" => name, "n" => 1u64, "time" => clock(now), "error" => short(error));
        rt.note("note.retry", Some(p), Some(stat));
        return true;
    }
    let kind = classify_failure(error);
    let attempt = s.retry.as_ref().map_or(0, |r| r.attempt);
    if let Some(delay) = retry_delay(kind, error, attempt, now) {
        // Jitter keeps sessions that failed together from all retrying in the same second.
        let jitter = 0.8 + rand_unit() * 0.4;
        let at = now + (delay as f64 * jitter).round() as u64;
        let s = rt.session_mut(name).expect("found above");
        s.retry = Some(Retry {
            at,
            attempt: attempt + 1,
            kind,
        });
        s.inbox.splice(0..0, batch.iter().cloned());
        let p = params!("name" => name, "n" => (attempt + 1) as u64, "time" => clock(at), "error" => short(error));
        rt.note("note.retry", Some(p), Some(stat));
        return true;
    }
    if role != Role::Orchestrator {
        return false;
    }
    let configs = rt.orchestrator_configs();
    let s = rt.session_mut(name).expect("found above");
    let rests = s.rests.get_or_insert_with(Vec::new);
    while rests.len() < configs.len() {
        rests.push(Rest { until: 0, strikes: 0 });
    }
    let (fallback, from) = (s.fallback, s.agent);
    let strikes = rests[fallback as usize].strikes;
    let until = rest_until(kind, error, strikes, now);
    rests[fallback as usize] = Rest {
        until,
        strikes: strikes + 1,
    };
    let next = pick_config(rests, configs.len(), now);
    let earliest = rests
        .iter()
        .take(configs.len())
        .map(|r| r.until)
        .min()
        .unwrap_or(FOREVER);
    // Messages bound to a CLI the fallback does not run cannot go along: only the rest is retried. When every one
    // rests, the first to come back (pick_config prefers the lowest index) is the one that will run.
    let first = rests
        .iter()
        .take(configs.len())
        .position(|r| r.until == earliest)
        .unwrap_or(0);
    let next_agent = agent_name(configs[next.unwrap_or(first)].agent);
    let (keep, drop): (Vec<&Msg>, Vec<&Msg>) = batch.iter().partition(|m| bound_to(m).is_none_or(|b| b == next_agent));
    // The turn's numbers go on this notice only when a retry or fallback follows; otherwise the failure notice has them.
    let shown = (!keep.is_empty() && (next.is_some() || earliest < FOREVER)).then_some(stat);
    let p = |time: Option<u64>| {
        let (key, error) = (fallback as u64, short(error));
        match time {
            Some(t) => params!("agent" => agent_name(from), "n" => key, "time" => clock(t), "error" => error),
            None => params!("agent" => agent_name(from), "n" => key, "error" => error),
        }
    };
    if kind == FailureKind::Fatal {
        rt.note("note.disabled", Some(p(None)), shown);
    } else {
        rt.note("note.limited", Some(p(Some(until))), shown);
    }
    if next.is_none() {
        if earliest >= FOREVER || keep.is_empty() {
            return false;
        }
        rt.session_mut(name).expect("found above").retry = Some(Retry {
            at: earliest,
            attempt: 0,
            kind,
        });
        rt.note("note.allLimited", Some(params!("time" => clock(earliest))), None);
    } else {
        rt.session_mut(name).expect("found above").retry = None;
        // Switched now, not at the next pump, so the dropped messages are reported with the CLI that took over.
        balance(rt, name, now);
    }
    for m in drop {
        drop_bound(rt, name, m, bound_to(m).unwrap_or_default(), Some(next_agent));
    }
    if keep.is_empty() {
        return false;
    }
    rt.session_mut(name)
        .expect("found above")
        .inbox
        .splice(0..0, keep.into_iter().cloned());
    true
}

/// A number in [0, 1) from the clock: enough to spread retries, which need no better.
fn rand_unit() -> f64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    f64::from(nanos % 1_000_000) / 1_000_000.0
}

/// What the sessions that messaged a failed session are told, so they can route around it.
pub fn failure_report(name: &str, attempt: u32, error: &str, agent: AgentKind) -> String {
    let agent = agent_name(agent);
    match classify_failure(error) {
        FailureKind::Quota => {
            let at = reset_time(error, now_ms())
                .map(|at| format!(" that resets at {}", clock(at)))
                .unwrap_or_default();
            format!(
                "Session \"{name}\" ({agent}) hit a usage limit{at}. Its task was not done. Give it to a session on another CLI, or send it again after the reset.\n{error}"
            )
        }
        FailureKind::Fatal => format!(
            "Session \"{name}\" ({agent}) failed, and sending the same task again will not help until the cause is fixed:\n{error}"
        ),
        _ => format!(
            "Session \"{name}\" ({agent}) failed after {} attempts:\n{error}",
            attempt + 1
        ),
    }
}
