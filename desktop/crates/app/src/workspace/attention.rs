//! `hooks/use-attention.ts`: what needs the user while the window is in the background (the team finished, a worker is
//! blocked or failed, a CLI waits for input or stalled, a session errored, the workspace paused, a batch waits for review),
//! counted for the window title and the taskbar and told in a notification. Alerts carry names and statuses only, never
//! prompts, code or CLI output.
//!
//! shortcut: only the open workspace is watched, as the page watches one tab; one stream per workspace in the shell
//! would also count a workspace the user left, when that matters.

use fstack_core::{
    HealthState, Locale, LogKind, Param, Params, ReportStatus, SessionStatus, WorkspaceState, translate,
};
use std::collections::HashSet;

/// "name:state:startedAt" of a health alert: it fires when it appears, and again only after it went away.
type HealthKey = (String, &'static str, Option<u64>);

struct Seen {
    log_id: u64,
    review: u64,
    busy: bool,
    paused: bool,
    /// Something was raised and not yet seen while the team was busy: its finishing is then no news of its own.
    raised: bool,
    keys: HashSet<HealthKey>,
}

#[derive(Default)]
pub struct Attention {
    seen: Option<Seen>,
    unseen: usize,
}

fn busy(state: &WorkspaceState) -> bool {
    state
        .sessions
        .iter()
        .any(|s| s.status == SessionStatus::Running || s.queued > 0 || s.retry.is_some())
}

fn say(locale: Locale, key: &str, params: &[(&str, String)]) -> String {
    let params: Params = params
        .iter()
        .map(|(k, v)| ((*k).to_owned(), Param::from(v.as_str())))
        .collect();
    translate(locale, key, Some(&params))
}

/// `useTitle`: the unseen count first, so a window in the background stands out.
pub fn title(name: Option<&str>, unseen: usize) -> String {
    let count = if unseen > 0 {
        format!("({unseen}) ")
    } else {
        String::new()
    };
    match name {
        Some(name) => format!("{count}{name} · fstack"),
        None => format!("{count}fstack"),
    }
}

impl Attention {
    /// Alerts raised since the user last looked.
    pub fn unseen(&self) -> usize {
        self.unseen
    }

    /// The user looks at the window: nothing is waiting for them any more, and the team finishing is news again.
    pub fn see(&mut self) {
        self.unseen = 0;
        if let Some(seen) = &mut self.seen {
            seen.raised = false;
        }
    }

    /// Looks at the workspace after it changed. `looking`: the window is in front, so what happened is seen. Returns the
    /// alerts to tell, newest first, and counts them; none when the user is looking.
    pub fn observe(&mut self, state: &WorkspaceState, looking: bool, locale: Locale) -> Vec<String> {
        let busy = busy(state);
        let keys: HashSet<HealthKey> = state
            .health
            .iter()
            .filter_map(|(name, h)| {
                let kind = match h.state {
                    HealthState::Waiting => "waiting",
                    HealthState::Stalled => "stalled",
                    _ => return None,
                };
                let started = state
                    .sessions
                    .iter()
                    .find(|s| &s.name == name)
                    .and_then(|s| s.started_at);
                Some((name.clone(), kind, started))
            })
            .collect();
        let log_id = state.log.last().map_or(0, |e| e.id);
        let review = state.review.as_ref().map_or(0, |r| r.id);
        // The first snapshot, and the one after a reconnect for anything already alerted, raises nothing.
        let Some(prev) = self.seen.take() else {
            self.seen = Some(Seen {
                log_id,
                review,
                busy,
                paused: state.paused,
                raised: false,
                keys,
            });
            return Vec::new();
        };

        let mut alerts = Vec::new();
        for e in state.log.iter().rev().take_while(|e| e.id > prev.log_id) {
            if let (LogKind::Reply, Some(r)) = (e.kind, &e.report) {
                let status = match r.status {
                    ReportStatus::Blocked => "task.blocked",
                    ReportStatus::Failed => "task.failed",
                    _ => continue,
                };
                let status = translate(locale, status, None);
                alerts.push(say(
                    locale,
                    "alert.report",
                    &[("name", e.from.clone()), ("status", status)],
                ));
            }
            // From the log, not session state: each failure is its own entry, also ones that happened while disconnected.
            if e.key.as_deref() == Some("note.failed") {
                let name = e.params.as_ref().and_then(|p| p.get("name")).map(Param::to_string);
                alerts.push(say(locale, "alert.error", &[("name", name.unwrap_or_default())]));
            }
        }
        for (name, kind, started) in &keys {
            if !prev.keys.contains(&(name.clone(), *kind, *started)) {
                alerts.push(say(locale, &format!("alert.{kind}"), &[("name", name.clone())]));
            }
        }
        if state.review.as_ref().is_some_and(|r| r.id != prev.review) {
            alerts.push(translate(locale, "alert.review", None));
        }
        if state.paused && !prev.paused {
            alerts.push(translate(locale, "alert.paused", None));
        // "Finished" only when nothing else waits on the user: no review, and nothing raised while the team was busy.
        } else if prev.busy && !busy && !state.paused && state.review.is_none() && alerts.is_empty() && !prev.raised {
            alerts.push(translate(locale, "alert.done", None));
        }
        // Only what holds now: a health state that cleared and comes back alerts again. Alerts on a window in view are seen.
        self.seen = Some(Seen {
            log_id,
            review,
            busy,
            paused: state.paused,
            raised: busy && (prev.raised || (!alerts.is_empty() && !looking)),
            keys,
        });
        if looking {
            alerts.clear();
        }
        self.unseen += alerts.len();
        alerts
    }
}

#[cfg(test)]
mod tests {
    use super::{Attention, title};
    use fstack_core::{Health, HealthState, Locale, LogEntry, LogKind, Report, ReportStatus, Review, Session};
    use fstack_core::{SessionStatus, StreamEvent, WorkspaceState};
    use serde_json::Value;

    fn wire() -> Value {
        serde_json::from_str(include_str!("../../../../fixtures/wire.json")).unwrap()
    }

    /// The wire fixtures' first workspace state, emptied: no sessions, log, health or review.
    fn quiet() -> WorkspaceState {
        let mut state: WorkspaceState = serde_json::from_value(wire()["WorkspaceState"][0].clone()).unwrap();
        state.sessions.clear();
        state.log.clear();
        state.health.clear();
        state.review = None;
        state.paused = false;
        state
    }

    /// One session, `alpha`, in `status`.
    fn session(state: &mut WorkspaceState, status: SessionStatus) {
        let mut s: Session = serde_json::from_value(wire()["Session"][0].clone()).unwrap();
        s.name = "alpha".into();
        (s.status, s.queued, s.retry, s.started_at) = (status, 0, None, Some(1));
        state.sessions = vec![s];
    }

    fn entry(id: u64, kind: LogKind, from: &str) -> LogEntry {
        LogEntry {
            id,
            at: id,
            kind,
            from: from.into(),
            to: None,
            agent: None,
            text: String::new(),
            meta: None,
            key: None,
            params: None,
            stat: None,
            report: None,
            handoff: None,
            unsent: None,
        }
    }

    fn report(id: u64, from: &str, status: ReportStatus) -> LogEntry {
        LogEntry {
            report: Some(Report {
                status,
                body: "secret text".into(),
            }),
            ..entry(id, LogKind::Reply, from)
        }
    }

    fn health(state: HealthState) -> Health {
        let mut h: Health = serde_json::from_value(wire()["Health"][0].clone()).unwrap();
        h.state = state;
        h
    }

    /// Feeds the page's own reducer, so the states are the ones the page would hold.
    fn apply(state: &mut WorkspaceState, event: StreamEvent) {
        let mut held = Some(state.clone());
        crate::workspace::state::reduce(&mut held, event);
        *state = held.unwrap();
    }

    const AWAY: bool = false;

    /// A first look at a state that is already running: it raises nothing.
    fn watching(state: &WorkspaceState) -> Attention {
        let mut a = Attention::default();
        assert!(
            a.observe(state, AWAY, Locale::En).is_empty(),
            "the first snapshot raises nothing"
        );
        a
    }

    #[test]
    fn the_title_counts_first() {
        assert_eq!(title(Some("shop"), 0), "shop · fstack");
        assert_eq!(title(Some("shop"), 2), "(2) shop · fstack");
        assert_eq!(title(None, 0), "fstack");
    }

    #[test]
    fn the_team_finishing_is_one_alert_and_the_count_is_cleared_by_looking() {
        let mut state = quiet();
        session(&mut state, SessionStatus::Running);
        let mut a = watching(&state);
        session(&mut state, SessionStatus::Idle);
        assert_eq!(a.observe(&state, AWAY, Locale::En), ["The team has finished"]);
        assert_eq!(a.unseen(), 1);
        assert!(
            a.observe(&state, AWAY, Locale::En).is_empty(),
            "the same state again says nothing"
        );
        a.see();
        assert_eq!(a.unseen(), 0);
    }

    #[test]
    fn finishing_in_view_is_seen() {
        let mut state = quiet();
        session(&mut state, SessionStatus::Running);
        let mut a = watching(&state);
        session(&mut state, SessionStatus::Idle);
        assert!(a.observe(&state, true, Locale::En).is_empty());
        assert_eq!(a.unseen(), 0);
    }

    #[test]
    fn a_blocked_or_failed_report_alerts_and_a_done_one_does_not() {
        let mut state = quiet();
        session(&mut state, SessionStatus::Idle);
        let mut a = watching(&state);
        state.log.push(report(1, "alpha", ReportStatus::Done));
        assert!(a.observe(&state, AWAY, Locale::En).is_empty());
        state.log.push(report(2, "alpha", ReportStatus::Blocked));
        state.log.push(report(3, "beta", ReportStatus::Failed));
        // Newest first, and only names and statuses.
        assert_eq!(
            a.observe(&state, AWAY, Locale::En),
            ["beta reported: Failed", "alpha reported: Blocked"]
        );
        assert_eq!(a.unseen(), 2);
    }

    #[test]
    fn each_failure_alerts_once_also_when_the_stream_was_away() {
        let mut state = quiet();
        let mut a = watching(&state);
        for id in [1, 2] {
            let mut failed = entry(id, LogKind::Notice, "app");
            failed.key = Some("note.failed".into());
            failed.params = Some([("name".to_owned(), "alpha".into())].into_iter().collect());
            state.log.push(failed);
        }
        assert_eq!(
            a.observe(&state, AWAY, Locale::En),
            ["alpha hit an error", "alpha hit an error"]
        );
        assert!(a.observe(&state, AWAY, Locale::En).is_empty());
    }

    #[test]
    fn a_waiting_or_quiet_cli_alerts_when_it_appears_and_again_after_it_went_away() {
        let mut state = quiet();
        session(&mut state, SessionStatus::Running);
        let mut a = watching(&state);
        apply(
            &mut state,
            StreamEvent::Health {
                name: "alpha".into(),
                health: Some(health(HealthState::Waiting)),
            },
        );
        assert_eq!(a.observe(&state, AWAY, Locale::En), ["alpha may be waiting for input"]);
        assert!(
            a.observe(&state, AWAY, Locale::En).is_empty(),
            "still waiting is not news"
        );
        apply(
            &mut state,
            StreamEvent::Health {
                name: "alpha".into(),
                health: Some(health(HealthState::Stalled)),
            },
        );
        assert_eq!(
            a.observe(&state, AWAY, Locale::En),
            ["alpha has been quiet for too long"]
        );
        apply(
            &mut state,
            StreamEvent::Health {
                name: "alpha".into(),
                health: None,
            },
        );
        assert!(a.observe(&state, AWAY, Locale::En).is_empty());
        apply(
            &mut state,
            StreamEvent::Health {
                name: "alpha".into(),
                health: Some(health(HealthState::Stalled)),
            },
        );
        assert_eq!(
            a.observe(&state, AWAY, Locale::En),
            ["alpha has been quiet for too long"]
        );
    }

    #[test]
    fn a_batch_to_review_and_a_pause_alert_and_finishing_then_is_no_news() {
        let mut state = quiet();
        session(&mut state, SessionStatus::Running);
        let mut a = watching(&state);
        let mut held: Review = serde_json::from_value(wire()["Review"][0].clone()).unwrap();
        held.id = 7;
        apply(&mut state, StreamEvent::Review { review: Some(held) });
        session(&mut state, SessionStatus::Idle);
        // The batch waits, and the team stopping is not "finished" on top of it.
        assert_eq!(
            a.observe(&state, AWAY, Locale::En),
            ["The orchestrator is waiting for your review"]
        );
        assert!(a.observe(&state, AWAY, Locale::En).is_empty());

        let mut state = quiet();
        session(&mut state, SessionStatus::Running);
        let mut a = watching(&state);
        apply(&mut state, StreamEvent::Paused { paused: true });
        session(&mut state, SessionStatus::Idle);
        assert_eq!(a.observe(&state, AWAY, Locale::En), ["The workspace paused"]);
    }

    #[test]
    fn finishing_after_something_unseen_was_raised_is_left_out_until_it_is_seen() {
        let mut state = quiet();
        session(&mut state, SessionStatus::Running);
        let mut a = watching(&state);
        state.log.push(report(1, "alpha", ReportStatus::Blocked));
        assert_eq!(a.observe(&state, AWAY, Locale::En).len(), 1);
        session(&mut state, SessionStatus::Idle);
        assert!(
            a.observe(&state, AWAY, Locale::En).is_empty(),
            "the blocked report was the news of that stretch"
        );

        // Seen, the next stretch's finish is news again.
        a.see();
        session(&mut state, SessionStatus::Running);
        assert!(a.observe(&state, AWAY, Locale::En).is_empty());
        session(&mut state, SessionStatus::Idle);
        assert_eq!(a.observe(&state, AWAY, Locale::En), ["The team has finished"]);
    }

    #[test]
    fn the_alerts_speak_the_language_asked_for() {
        let mut state = quiet();
        session(&mut state, SessionStatus::Running);
        let mut a = watching(&state);
        session(&mut state, SessionStatus::Idle);
        assert_eq!(a.observe(&state, AWAY, Locale::Th), ["ทีมทำงานเสร็จแล้ว"]);
    }
}

/// The page on a team of stand-in CLIs, with the window away: each alert of the guide, told once, and gone when seen.
#[cfg(test)]
mod alerts {
    use crate::testing::{self, Lab, meeting, pump};
    use crate::workspace::WorkspacePage;
    use crate::{backend, prefs};
    use fstack_core::{Health, HealthState, Session, SessionStatus, StreamEvent};
    use gpui_kit::{SystemNotification, TestAppContext, VisualTestContext, WeakEntity, WindowHandle};
    use serde_json::{Value, json};

    struct Rig {
        lab: Lab,
        window: WindowHandle<WorkspacePage>,
        id: String,
    }

    impl Rig {
        /// The page open on the workspace "team", the user in another window, notifications on.
        fn new(cx: &mut TestAppContext, rules: Value, extra: Value) -> Rig {
            testing::init(cx);
            cx.update(|cx| prefs::update(cx, |p| p.notify = true));
            let lab = Lab::new(rules);
            let ws = lab.create(extra);
            let (env, id) = (lab.env.clone(), ws.id.clone());
            let window = cx.add_window(|window, cx| WorkspacePage::new(WeakEntity::new_invalid(), env, id, window, cx));
            cx.run_until_parked();
            let rig = Rig { lab, window, id: ws.id };
            VisualTestContext::from_window(rig.window.into(), cx).deactivate_window();
            assert!(!rig.active(cx), "the user is away");
            rig
        }

        fn active(&self, cx: &mut TestAppContext) -> bool {
            self.window
                .update(cx, |_, window, _| window.is_window_active())
                .unwrap()
        }

        /// The user comes back to the window.
        fn look(&self, cx: &mut TestAppContext) {
            self.window.update(cx, |_, window, _| window.activate_window()).unwrap();
            cx.run_until_parked();
            assert!(self.active(cx));
        }

        fn unseen(&self, cx: &mut TestAppContext) -> usize {
            self.window.read_with(cx, |page, _| page.unseen()).unwrap()
        }

        /// What was told so far, as (title, body): the notification is the workspace's, named by its id.
        fn told(&self, cx: &mut TestAppContext) -> Vec<(String, String)> {
            cx.shown_system_notifications()
                .into_iter()
                .map(|n: SystemNotification| {
                    assert_eq!(n.tag.as_ref(), self.id, "one notification per workspace");
                    (n.title.to_string(), n.body.to_string())
                })
                .collect()
        }

        fn send(&self, text: &str) {
            backend::send(&self.lab.env, &self.id, "orchestrator", text, None, false).unwrap();
        }

        /// Until the first notification, then until the team has settled and the page has read all of it: whatever else the
        /// team did after that is what "told once" is checked against.
        fn until_told(&self, cx: &mut TestAppContext, what: &str) {
            pump(cx, what, |cx| !cx.shown_system_notifications().is_empty());
            self.lab.settle(&self.id);
            for _ in 0..10 {
                pump(cx, "the page to read the rest", |_| true);
            }
        }

        /// What the window is left with once seen: nothing counted, and the notification taken down.
        fn seen(&self, cx: &mut TestAppContext) {
            assert!(self.unseen(cx) > 0);
            assert!(cx.dismissed_system_notifications().is_empty());
            self.look(cx);
            assert_eq!(self.unseen(cx), 0);
            assert_eq!(cx.dismissed_system_notifications(), [self.id.as_str()]);
        }
    }

    const WORK: &str = "On it.\n<dispatch to=\"alpha\">\nGoal: Work\nDo it.\n</dispatch>";

    fn work(worker: Value) -> Value {
        json!([{ "for": "claude", "match": ["[from user]\nwork"], "reply": WORK }, worker])
    }

    fn team() -> String {
        "team".into()
    }

    #[gpui_kit::test]
    fn the_team_finishing_is_told_once_and_gone_when_seen(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, meeting(json!([])), json!({}));
        rig.send("meet the team");
        rig.until_told(cx, "the team to finish");
        assert_eq!(rig.told(cx), [(team(), "The team has finished".to_owned())]);
        assert_eq!(rig.unseen(cx), 1);
        rig.seen(cx);

        // In view, the next one is seen as it happens: nothing is counted and nothing is told.
        rig.send("meet the team");
        rig.lab.settle(&rig.id);
        for _ in 0..10 {
            pump(cx, "the page to read the rest", |_| true);
        }
        assert_eq!(rig.unseen(cx), 0);
        assert_eq!(rig.told(cx).len(), 1);
    }

    #[gpui_kit::test]
    fn a_blocked_worker_is_told_and_the_team_finishing_after_it_is_not(cx: &mut TestAppContext) {
        let report = "Stuck.\n<report status=\"blocked\">\nneed: a decision.\n</report>";
        let rules = work(json!({ "for": "codex", "match": ["Goal: Work"], "reply": report }));
        let rig = Rig::new(cx, rules, json!({}));
        rig.send("work");
        rig.until_told(cx, "the report");
        assert_eq!(rig.told(cx), [(team(), "alpha reported: Blocked".to_owned())]);
        assert_eq!(rig.unseen(cx), 1);
        rig.seen(cx);
    }

    #[gpui_kit::test]
    fn a_failed_worker_is_told(cx: &mut TestAppContext) {
        let report = "Broke.\n<report status=\"failed\">\nwhy: it broke.\n</report>";
        let rules = work(json!({ "for": "codex", "match": ["Goal: Work"], "reply": report }));
        let rig = Rig::new(cx, rules, json!({}));
        rig.send("work");
        rig.until_told(cx, "the report");
        assert_eq!(rig.told(cx), [(team(), "alpha reported: Failed".to_owned())]);
        rig.seen(cx);
    }

    #[gpui_kit::test]
    fn a_session_that_errored_is_told(cx: &mut TestAppContext) {
        // A model that does not exist fails at once and is not retried.
        let rules = work(json!({ "for": "codex", "match": ["Goal: Work"], "error": "unknown model \"gpt-9\"" }));
        let rig = Rig::new(cx, rules, json!({}));
        rig.send("work");
        rig.until_told(cx, "the failure");
        assert_eq!(rig.told(cx), [(team(), "alpha hit an error".to_owned())]);
        rig.seen(cx);
    }

    #[gpui_kit::test]
    fn a_pause_is_told(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nwork"], "hang": true }]),
            json!({}),
        );
        rig.send("work");
        rig.lab.started(0);
        pump(cx, "the orchestrator to run", |cx| {
            rig.window
                .read_with(cx, |p, _| {
                    p.state()
                        .is_some_and(|s| s.sessions.iter().any(|x| x.status == SessionStatus::Running))
                })
                .unwrap()
        });
        assert_eq!(rig.unseen(cx), 0, "starting work is not news");
        backend::stop(&rig.lab.env, &rig.id, None).unwrap();
        rig.until_told(cx, "the pause");
        assert_eq!(rig.told(cx), [(team(), "The workspace paused".to_owned())]);
        rig.seen(cx);
    }

    #[gpui_kit::test]
    fn a_batch_waiting_for_review_is_told(cx: &mut TestAppContext) {
        let rules = work(json!({ "for": "codex", "match": ["Goal: Work"], "reply": "Done." }));
        let rig = Rig::new(cx, rules, json!({ "review": true }));
        rig.send("work");
        rig.until_told(cx, "the review");
        assert_eq!(
            rig.told(cx),
            [(team(), "The orchestrator is waiting for your review".to_owned())]
        );
        rig.seen(cx);
    }

    #[gpui_kit::test]
    fn a_cli_that_waits_or_goes_quiet_is_told_each_time_it_appears(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, meeting(json!([])), json!({}));
        rig.lab.meet(&rig.id);
        // The watch needs minutes of quiet, so the page's stream is fed by hand from here: the snapshot, then the events.
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        rig.window
            .update(cx, |page, _, _| (page.events, page.state) = (Some(rx), None))
            .unwrap();
        let mut alpha: Session = rig
            .lab
            .state(&rig.id)
            .sessions
            .into_iter()
            .find(|s| s.name == "alpha")
            .unwrap();
        let state = Box::new(rig.lab.state(&rig.id));
        tx.send(StreamEvent::Snapshot { state }).unwrap();
        alpha.status = SessionStatus::Running;
        alpha.started_at = Some(1);
        tx.send(StreamEvent::Session { session: alpha }).unwrap();
        let health = |state| Health {
            state,
            last_output_at: 1,
            cpu: Some(0.),
            procs: Vec::new(),
            output: String::new(),
            hint: None,
            checked_at: 2,
        };
        let say = |health: Option<Health>| {
            tx.send(StreamEvent::Health {
                name: "alpha".into(),
                health,
            })
            .unwrap()
        };
        say(Some(health(HealthState::Waiting)));
        pump(cx, "the snapshot and the health", |cx| rig.unseen(cx) == 1);
        assert_eq!(rig.told(cx), [(team(), "alpha may be waiting for input".to_owned())]);
        // Waiting still is not news, and quiet is a new reason.
        say(Some(health(HealthState::Waiting)));
        say(Some(health(HealthState::Stalled)));
        pump(cx, "the second alert", |cx| rig.unseen(cx) == 2);
        let told = rig.told(cx);
        assert_eq!(told.len(), 2);
        assert_eq!(told[1].1, "alpha has been quiet for too long");
        rig.seen(cx);
    }

    #[gpui_kit::test]
    fn without_notifications_the_count_still_grows(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, meeting(json!([])), json!({}));
        cx.update(|cx| prefs::update(cx, |p| p.notify = false));
        rig.send("meet the team");
        pump(cx, "the team to finish", |cx| rig.unseen(cx) == 1);
        assert!(cx.shown_system_notifications().is_empty(), "off until turned on");
        rig.look(cx);
        assert_eq!(rig.unseen(cx), 0);
        assert!(cx.dismissed_system_notifications().is_empty(), "nothing was up");
    }

    /// The window's title is where a window that is away shows the count, and what the taskbar button is told to show.
    #[gpui_kit::test]
    fn the_title_counts_what_is_unseen_and_goes_back_when_it_is_seen(cx: &mut TestAppContext) {
        use crate::shell::{Route, Shell};
        use gpui_kit::prelude::*;
        use gpui_kit::{AvailableSpace, div, point, px, size};
        testing::init(cx);
        let lab = Lab::new(meeting(json!([])));
        let ws = lab.create(json!({}));
        let (env, route) = (lab.env.clone(), Route::Workspace(ws.id.clone()));
        let window = cx.add_window(|window, cx| Shell::new(env, route, window, cx));
        let title = |cx: &mut TestAppContext| VisualTestContext::from_window(window.into(), cx).window_title();
        // The page is made when the shell first draws.
        let shell = window.root(cx).unwrap();
        let drawn = VisualTestContext::from_window(window.into(), cx).into_mut();
        drawn.draw(
            point(px(0.), px(0.)),
            size(AvailableSpace::Definite(px(1280.)), AvailableSpace::Definite(px(800.))),
            |_, _| div().size_full().child(shell),
        );
        pump(cx, "the workspace's name", |cx| {
            title(cx).as_deref() == Some("team · fstack")
        });
        VisualTestContext::from_window(window.into(), cx).deactivate_window();

        backend::send(&lab.env, &ws.id, "orchestrator", "meet the team", None, false).unwrap();
        pump(cx, "the count in the title", |cx| {
            title(cx).as_deref() == Some("(1) team · fstack")
        });
        window.update(cx, |_, window, _| window.activate_window()).unwrap();
        pump(cx, "the count to clear", |cx| {
            title(cx).as_deref() == Some("team · fstack")
        });
    }
}
