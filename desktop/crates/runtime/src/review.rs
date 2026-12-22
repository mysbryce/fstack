//! Changed files and the review of an orchestrator's batch before it happens (server/runtime/review.ts).

use crate::board::apply_plan;
use crate::checks::{check_dispatches, next_agent};
use crate::routing::{deliver, enqueue, pump_all, running_names};
use crate::state::{Rt, Turn, Ws, now_ms};
use crate::workspaces::{Refused, set_shared};
use fstack_agents::protocol::{Dispatch, INTERROGATE_DIR, agent_name, interrogate_prompt, protocol_error_message};
use fstack_core::{
    Effective, FileDiff, Permission, PlanBlock, Review, ReviewDispatch, SharedVisibility, StreamEvent, WorkspaceChanges,
};
use fstack_folder::changes::{Attribution, file_diff, list_changes, take_baseline, write_ignored};
use std::io;
use std::path::Path;
use std::sync::Arc;

pub async fn changes(ws: &Arc<Ws>) -> io::Result<WorkspaceChanges> {
    // A turn that just ended is attributed first, or its files would show as changed while nobody ran.
    drop(ws.track_gate.lock().await);
    let (id, cwd) = {
        let rt = ws.lock();
        (rt.id().to_string(), rt.cwd().to_string())
    };
    list_changes(&id, Path::new(&cwd), || {
        let rt = ws.lock();
        Attribution {
            baseline: rt.saved.baseline.clone(),
            owners: rt.saved.owners.clone().unwrap_or_default(),
            running: running_names(&rt, None),
        }
    })
    .await
}

pub async fn diff_of(ws: &Arc<Ws>, file: &str) -> io::Result<Option<FileDiff>> {
    let cwd = ws.lock().cwd().to_string();
    file_diff(Path::new(&cwd), file).await
}

/// /interrogate: the orchestrator has workers on other CLIs try to break the change, and keeps what a run proves.
pub async fn interrogate(ws: &Arc<Ws>, focus: &str) -> Result<(), Refused> {
    let cwd = {
        let rt = ws.lock();
        if rt.lead().is_none() {
            return Err(Refused::NoSession);
        }
        // Adversaries prove each finding with a run, and keep their repros in the folder.
        if rt.saved.workspace.config.permission == Permission::Read {
            return Err(Refused::ReadOnly);
        }
        rt.cwd().to_string()
    };
    if !write_ignored(Path::new(&cwd), INTERROGATE_DIR, &[]).unwrap_or(false) {
        return Err(Refused::Outside);
    }
    let files: Vec<String> = if focus.is_empty() {
        changes(ws)
            .await
            .map(|c| c.files.into_iter().map(|f| f.path).collect())
            .unwrap_or_default()
    } else {
        vec![]
    };
    let mut rt = ws.lock();
    let Some(lead) = rt.lead().map(|l| l.name.clone()) else {
        return Err(Refused::NoSession);
    };
    rt.saved.auto_turns = 0;
    if rt.saved.paused {
        rt.set_paused(false);
    }
    enqueue(
        &mut rt,
        &lead,
        "app",
        &interrogate_prompt(focus, &files),
        Turn::default(),
    );
    pump_all(&mut rt);
    Ok(())
}

/// Counts every current change as seen: from now on only newer ones show as the team's.
pub async fn reset_baseline(ws: &Arc<Ws>) -> io::Result<()> {
    let cwd = ws.lock().cwd().to_string();
    let baseline = take_baseline(Path::new(&cwd)).await?;
    let mut rt = ws.lock();
    // The folder changed while this was read: it describes the old one.
    if rt.cwd() == cwd {
        rt.saved.baseline = Some(baseline);
        rt.saved.owners = Some(Default::default());
        rt.save();
    }
    Ok(())
}

/// A reply's blocks that start work. Approved dispatches carry what the card showed, and run with exactly that.
#[derive(Debug, Default)]
pub struct Changes {
    pub dispatches: Vec<(Dispatch, Option<Effective>)>,
    pub shared: Option<String>,
    pub plan: Option<PlanBlock>,
}

pub fn apply_changes(rt: &mut Rt, by: &str, c: Changes) {
    if let Some(text) = &c.shared {
        set_shared(rt, text, by);
        let rev = rt.saved.shared.rev;
        if let Some(s) = rt.session_mut(by) {
            s.shared_rev = rev;
        }
    }
    if let Some(plan) = &c.plan {
        apply_plan(rt, by, plan);
    }
    for (d, effective) in &c.dispatches {
        deliver(rt, by, d, effective.as_ref());
    }
}

/// What a dispatch would run, the way `deliver` resolves it.
fn effective(rt: &Rt, d: &Dispatch) -> Effective {
    let target = rt.session(&d.to);
    let fixed = rt.saved.workspace.config.roster.iter().find(|r| r.name == d.to);
    let next = target.map(next_agent);
    // A reset to another CLI that waits for the worker's turn to end leaves it on that CLI's defaults.
    let switching = target.is_some_and(|t| Some(t.agent) != next);
    let first = |fixed: Option<&str>, asked: &Option<String>, now: Option<&str>| {
        fixed
            .filter(|s| !s.is_empty())
            .or(asked.as_deref().filter(|s| !s.is_empty()))
            .or(now.filter(|s| !switching && !s.is_empty()))
            .unwrap_or_default()
            .to_string()
    };
    let asked = d.shared.filter(|s| *s != SharedVisibility::Auto);
    let fixed_shared = fixed.map(|f| f.shared).filter(|s| *s != SharedVisibility::Auto);
    let shared = match (target, fixed_shared) {
        // As `deliver` decides it: the roster's fixed choice, else the dispatch's, else what the worker has now.
        (Some(t), None) if t.role == fstack_core::Role::Worker && asked.is_some() => {
            asked == Some(SharedVisibility::On)
        }
        (Some(t), _) => t.shared,
        (None, Some(f)) => f == SharedVisibility::On,
        (None, None) => d.shared != Some(SharedVisibility::Off),
    };
    Effective {
        agent: next
            .map(agent_name)
            .or(fixed.map(|f| agent_name(f.agent)))
            .or(d.agent.as_deref())
            .unwrap_or_default()
            .to_string(),
        model: first(
            fixed.map(|f| f.model.as_str()),
            &d.model,
            target.map(|t| t.model.as_str()),
        ),
        effort: first(
            fixed.map(|f| f.effort.as_str()),
            &d.effort,
            target.map(|t| t.effort.as_str()),
        ),
        is_new: target.is_none(),
        shared,
    }
}

/// The orchestrator's batch waits for the user. The caller saves at once when its turn is recorded, so the held batch
/// and that turn reach disk together.
pub fn hold_for_review(rt: &mut Rt, c: Changes) {
    let held: Vec<ReviewDispatch> = c
        .dispatches
        .into_iter()
        .map(|(d, _)| ReviewDispatch {
            effective: effective(rt, &d),
            to: d.to,
            agent: d.agent,
            model: d.model,
            effort: d.effort,
            shared: d.shared,
            permission: d.permission,
            body: d.body,
        })
        .collect();
    // The orchestrator is held while a batch waits, so this merge is only a safety net.
    let prev = rt.saved.review.take();
    let now = now_ms();
    let review = Review {
        id: now,
        at: now,
        dispatches: prev.iter().flat_map(|p| p.dispatches.clone()).chain(held).collect(),
        plan: c.plan.or(prev.as_ref().and_then(|p| p.plan.clone())),
        shared: c.shared.or(prev.and_then(|p| p.shared)),
    };
    let n = review.dispatches.len() as u64;
    rt.saved.review = Some(review.clone());
    rt.emit(StreamEvent::Review { review: Some(review) });
    rt.note("note.reviewWaiting", Some(params!("n" => n)), None);
}

fn as_dispatch(d: &ReviewDispatch) -> Dispatch {
    Dispatch {
        to: d.to.clone(),
        agent: d.agent.clone(),
        model: d.model.clone(),
        effort: d.effort.clone(),
        shared: d.shared,
        permission: d.permission,
        body: d.body.clone(),
    }
}

/// Approves or rejects the waiting batch. False when it was already decided (or never existed): nothing happens twice.
pub fn decide_review(rt: &mut Rt, id: u64, approve: bool, why: &str) -> bool {
    let Some(r) = rt.saved.review.clone().filter(|r| r.id == id) else {
        return false;
    };
    let Some((lead, role)) = rt.lead().map(|l| (l.name.clone(), l.role)) else {
        return false;
    };
    if approve {
        // Settings changed since the card was shown can make a dispatch invalid (another CLI, a model it lacks).
        let sent: Vec<Dispatch> = r.dispatches.iter().map(as_dispatch).collect();
        let errors = check_dispatches(rt, &lead, role, &sent, &[]);
        if !errors.is_empty() {
            rt.saved.review = None;
            rt.emit(StreamEvent::Review { review: None });
            rt.note("note.reviewInvalid", Some(params!("n" => errors.len() as u64)), None);
            let text = format!(
                "The user approved your last batch, but settings changed since then and it no longer fits, so none of it happened.\n\n{}",
                protocol_error_message(&errors)
            );
            enqueue(rt, &lead, "app", &text, Turn::default());
            rt.save_now();
            pump_all(rt);
            return true;
        }
        // Settings changed since the card was shown: what would run now differs, so it has to be shown again.
        let now: Vec<Effective> = sent.iter().map(|d| effective(rt, d)).collect();
        if now.iter().zip(&r.dispatches).any(|(e, d)| *e != d.effective) {
            let review = Review {
                id: now_ms(),
                dispatches: r
                    .dispatches
                    .iter()
                    .zip(now)
                    .map(|(d, effective)| ReviewDispatch { effective, ..d.clone() })
                    .collect(),
                ..r
            };
            rt.saved.review = Some(review.clone());
            rt.emit(StreamEvent::Review { review: Some(review) });
            rt.note("note.reviewChanged", None, None);
            rt.save_now();
            return false;
        }
    }
    rt.saved.review = None;
    rt.emit(StreamEvent::Review { review: None });
    if approve {
        rt.note(
            "note.reviewApproved",
            Some(params!("n" => r.dispatches.len() as u64)),
            None,
        );
        let dispatches = r
            .dispatches
            .iter()
            .map(|d| (as_dispatch(d), Some(d.effective.clone())))
            .collect();
        apply_changes(
            rt,
            &lead,
            Changes {
                dispatches,
                shared: r.shared,
                plan: r.plan,
            },
        );
    } else {
        rt.note("note.reviewRejected", None, None);
        rt.saved.auto_turns = 0;
        let (plan, shared) = (r.plan.is_some(), r.shared.is_some());
        let note = if why.is_empty() {
            "\nThey left no note: ask what they want instead.".into()
        } else {
            format!("\nTheir note: {why}")
        };
        let text = format!(
            "The user rejected your last batch. None of it happened: no dispatch was sent{}{}.{note}",
            if plan { ", the plan was not applied" } else { "" },
            if shared {
                ", the shared context did not change"
            } else {
                ""
            },
        );
        enqueue(rt, &lead, "user", &text, Turn::default());
    }
    rt.save_now();
    pump_all(rt);
    true
}
