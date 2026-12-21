//! `hooks/use-workspace-stream.ts`: what the page keeps of a workspace, moved on by the runtime's events.

use fstack_core::{StreamEvent, WorkspaceState};
use indexmap::IndexMap;

/// Turns kept for the usage table: the latest 500, as the page keeps.
const TURNS: usize = 500;

/// Applies one event as the page's `reduce` does: a snapshot replaces the state, and until the first one there is none
/// for the other events to change.
pub fn reduce(state: &mut Option<WorkspaceState>, event: StreamEvent) {
    if let StreamEvent::Snapshot { state: fresh } = event {
        *state = Some(*fresh);
        return;
    }
    let Some(state) = state else { return };
    match event {
        StreamEvent::Snapshot { .. } => {}
        StreamEvent::Log { entry } => {
            if state.log.last().map(|e| e.id) != Some(entry.id) {
                state.log.push(entry);
            }
        }
        StreamEvent::Session { session } => match state.sessions.iter_mut().find(|s| s.name == session.name) {
            Some(known) => *known = session,
            None => state.sessions.push(session),
        },
        StreamEvent::Removed { name, retired } => {
            state.sessions.retain(|s| s.name != name);
            state.retired = retired;
        }
        StreamEvent::Draft { name, text } => keep(&mut state.drafts, name, text),
        StreamEvent::Thinking { name, text } => keep(&mut state.thinking, name, text),
        StreamEvent::Health { name, health } => match health {
            Some(h) => {
                state.health.insert(name, h);
            }
            None => {
                state.health.shift_remove(&name);
            }
        },
        StreamEvent::Paused { paused } => state.paused = paused,
        StreamEvent::Shared { shared } => state.shared = shared,
        StreamEvent::Board { board } => state.board = board,
        StreamEvent::Turn { stat } => {
            state.turns.push(stat);
            let extra = state.turns.len().saturating_sub(TURNS);
            state.turns.drain(..extra);
        }
        StreamEvent::Review { review } => state.review = review,
        StreamEvent::Workspace { workspace } => state.workspace = *workspace,
    }
}

/// An empty text takes the name off, as the page does.
fn keep(map: &mut IndexMap<String, String>, name: String, text: String) {
    if text.is_empty() {
        map.shift_remove(&name);
    } else {
        map.insert(name, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fstack_core::{LogEntry, LogKind, Outcome, TurnStat, Usage};

    fn blank() -> Option<WorkspaceState> {
        let workspace: fstack_core::Workspace = serde_json::from_value(serde_json::json!({
            "id": "w", "createdAt": 1, "name": "w", "cwd": ".", "permission": "edit", "instructions": "",
            "orchestrator": { "agent": "claude", "model": "", "effort": "" }, "roster": []
        }))
        .unwrap();
        Some(WorkspaceState {
            workspace,
            sessions: Vec::new(),
            log: Vec::new(),
            paused: false,
            drafts: Default::default(),
            thinking: Default::default(),
            health: Default::default(),
            shared: Default::default(),
            board: Default::default(),
            turns: Vec::new(),
            review: None,
            retired: Usage::default(),
        })
    }

    fn entry(id: u64) -> LogEntry {
        LogEntry {
            id,
            at: id,
            kind: LogKind::Notice,
            from: "app".into(),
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

    #[test]
    fn events_before_the_snapshot_change_nothing() {
        let mut s = None;
        reduce(&mut s, StreamEvent::Paused { paused: true });
        assert!(s.is_none());
        reduce(
            &mut s,
            StreamEvent::Snapshot {
                state: Box::new(blank().unwrap()),
            },
        );
        reduce(&mut s, StreamEvent::Paused { paused: true });
        assert!(s.unwrap().paused);
    }

    #[test]
    fn a_log_entry_seen_twice_is_kept_once() {
        let mut s = blank();
        reduce(&mut s, StreamEvent::Log { entry: entry(1) });
        reduce(&mut s, StreamEvent::Log { entry: entry(1) });
        reduce(&mut s, StreamEvent::Log { entry: entry(2) });
        assert_eq!(s.unwrap().log.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn an_empty_draft_clears_the_name() {
        let mut s = blank();
        let say = |s: &mut Option<WorkspaceState>, text: &str| {
            reduce(
                s,
                StreamEvent::Draft {
                    name: "a".into(),
                    text: text.into(),
                },
            );
        };
        say(&mut s, "hi");
        assert_eq!(s.as_ref().unwrap().drafts.get("a").map(String::as_str), Some("hi"));
        say(&mut s, "");
        assert!(s.unwrap().drafts.is_empty());
    }

    #[test]
    fn only_the_latest_turns_are_kept() {
        let mut s = blank();
        for at in 0..(TURNS as u64 + 3) {
            let stat = TurnStat {
                at,
                session: "a".into(),
                agent: fstack_core::AgentKind::Claude,
                model: String::new(),
                effort: String::new(),
                ms: 0,
                input: 0,
                cached: 0,
                output: 0,
                outcome: Outcome::Ok,
            };
            reduce(&mut s, StreamEvent::Turn { stat });
        }
        let turns = s.unwrap().turns;
        assert_eq!((turns.len(), turns[0].at), (TURNS, 3));
    }
}
