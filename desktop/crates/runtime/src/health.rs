//! The hang watch: a CLI that has been silent for a while is measured, not killed (server/runtime/health.ts).

use crate::routing::{enqueue, pump_all};
use crate::state::{Shared, Turn, Ws, tail_chars};
use crate::watch::{QUIET_MS, Reading, classify, cpu_share, prompt_hint, tree};
use fstack_agents::protocol::stuck_message;
use fstack_core::{Health, HealthState, Proc, Role};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// Looks at every running CLI that has been silent for a while: is its process tree using CPU (working, such as a long
/// test run), showing a prompt nobody can answer, or idle? It stops nothing: it tells the user and, for a worker, the
/// orchestrator, which can stop or reset it. `now` is the clock the silence is measured against.
pub async fn check_health(shared: &Arc<Shared>, now: u64) {
    if shared.checking.swap(true, Ordering::SeqCst) {
        return;
    }
    let all: Vec<Arc<Ws>> = shared
        .workspaces
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .values()
        .cloned()
        .collect();
    let quiet: Vec<(Arc<Ws>, String, u64)> = all
        .into_iter()
        .flat_map(|ws| {
            let rt = ws.lock();
            let quiet: Vec<_> = rt
                .procs
                .iter()
                .filter(|(_, p)| !p.stopped && now.saturating_sub(p.last_output_at) >= QUIET_MS)
                .map(|(name, p)| (name.clone(), p.launch))
                .collect();
            drop(rt);
            quiet.into_iter().map(move |(name, launch)| (ws.clone(), name, launch))
        })
        .collect();
    // One call covers every session.
    let procs = if quiet.is_empty() {
        None
    } else {
        let shared = shared.clone();
        tokio::task::spawn_blocking(move || shared.sampler.lock().unwrap_or_else(|p| p.into_inner()).list())
            .await
            .ok()
    };
    shared.checking.store(false, Ordering::SeqCst);
    let Some(procs) = procs else { return };
    for (ws, name, launch) in quiet {
        let mut rt = ws.lock();
        let Some(p) = rt.procs.get_mut(&name).filter(|p| p.launch == launch && !p.stopped) else {
            continue;
        };
        let mine = tree(&procs, p.pid);
        let mut share = None;
        if !mine.is_empty() {
            if let Some((then, before)) = &p.cpu {
                share = Some(cpu_share(before, &mine, now.saturating_sub(*then)));
            }
            p.cpu = Some((now, mine.iter().map(|x| (x.pid, x.cpu)).collect::<HashMap<_, _>>()));
        }
        let reading = Reading {
            now,
            last_output_at: p.last_output_at,
            cpu_share: share,
            text: &p.output,
        };
        let Some(state) = classify(&reading) else { continue };
        let hint = prompt_hint(&p.output);
        let health = Health {
            state,
            last_output_at: p.last_output_at,
            // The first reading has nothing to compare with; keep the last known share rather than show none.
            cpu: share.or(p.health.as_ref().and_then(|h| h.cpu)),
            procs: mine
                .iter()
                .map(|x| Proc {
                    pid: x.pid,
                    name: x.name.clone(),
                    cmd: x.cmd.clone(),
                })
                .collect(),
            output: tail_chars(&p.output, 2000),
            hint: hint.clone(),
            checked_at: now,
        };
        let (last_output_at, output) = (p.last_output_at, p.output.clone());
        let key = if state == HealthState::Waiting {
            "waiting"
        } else {
            "stalled"
        };
        let warn = matches!(state, HealthState::Waiting | HealthState::Stalled) && !p.warned.contains(key);
        let first = warn && !p.warned.contains("waiting") && !p.warned.contains("stalled");
        if warn {
            p.warned.insert(key);
        }
        rt.set_health(&name, Some(health));
        if !warn {
            continue;
        }
        let min = (now.saturating_sub(last_output_at) as f64 / 60_000.0).round() as u64;
        let note = if state == HealthState::Waiting {
            "note.waiting"
        } else {
            "note.stalled"
        };
        rt.note(
            note,
            Some(params!("name" => name.as_str(), "min" => min, "hint" => hint.unwrap_or_default())),
            None,
        );
        // Nothing else wakes the orchestrator while it waits for this worker's report, so the team would sit silent.
        let lead = rt.lead().map(|l| l.name.clone());
        let worker = rt.session(&name).is_some_and(|s| s.role == Role::Worker);
        if let (true, Some(lead), true) = (first, lead, worker) {
            let last: Vec<String> = mine[mine.len().saturating_sub(3)..]
                .iter()
                .map(|x| {
                    x.cmd
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(160)
                        .collect()
                })
                .collect();
            let text = stuck_message(&name, state == HealthState::Waiting, min as i64, &last, &output);
            enqueue(&mut rt, &lead, "app", &text, Turn::default());
            pump_all(&mut rt);
        }
    }
}
