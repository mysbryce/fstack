//! The task board: the user's edits, a plan, and the moves a dispatch and a report make (server/runtime/board.ts).

use crate::state::{Rt, now_ms};
use fstack_core::{Board, BoardEdit, PlanBlock, StreamEvent, Task, TaskStatus};
use regex::Regex;
use std::sync::LazyLock;

/// Puts the tasks `owner` was doing back as not started: nobody runs them any more.
pub fn reopen_tasks(rt: &mut Rt, owner: &str) {
    let now = now_ms();
    let mut open = false;
    for t in rt
        .saved
        .board
        .tasks
        .iter_mut()
        .filter(|t| t.owner == owner && t.status == TaskStatus::Doing)
    {
        (t.status, t.at, open) = (TaskStatus::Todo, now, true);
    }
    if open {
        board_changed(rt, false);
    }
}

/// `bump`: the change came from the user or a plan, so the orchestrator is shown the board again.
pub fn board_changed(rt: &mut Rt, bump: bool) {
    if bump {
        rt.saved.board.rev += 1;
    }
    let board = rt.saved.board.clone();
    rt.emit(StreamEvent::Board { board });
    rt.save();
}

fn next_task_id(b: &Board) -> u64 {
    b.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1
}

/// False when the task does not exist.
pub fn edit_board(rt: &mut Rt, e: &BoardEdit) -> bool {
    let (b, now) = (&mut rt.saved.board, now_ms());
    match e {
        BoardEdit::Goal { goal } => b.goal = goal.trim().into(),
        BoardEdit::Add { title, owner } => {
            let id = next_task_id(b);
            b.tasks.push(Task {
                id,
                title: title.trim().into(),
                owner: owner.clone(),
                status: TaskStatus::Todo,
                at: now,
                owner_first: false,
            });
        }
        BoardEdit::Remove { id } => {
            if !b.tasks.iter().any(|t| t.id == *id) {
                return false;
            }
            b.tasks.retain(|t| t.id != *id);
        }
        BoardEdit::Status { id, status } => {
            let Some(t) = b.tasks.iter_mut().find(|t| t.id == *id) else {
                return false;
            };
            (t.status, t.at) = (*status, now);
        }
    }
    board_changed(rt, true);
    true
}

/// A plan replaces the tasks nobody has started; started ones stay, and a plan line naming one is not added twice.
pub fn apply_plan(rt: &mut Rt, by: &str, plan: &PlanBlock) {
    let (b, now) = (&mut rt.saved.board, now_ms());
    if let Some(goal) = &plan.goal {
        b.goal = goal.trim().into();
    }
    let (started, _): (Vec<Task>, Vec<Task>) = b.tasks.iter().cloned().partition(|t| t.status != TaskStatus::Todo);
    let seen: Vec<String> = started.iter().map(|t| t.title.to_lowercase()).collect();
    let mut id = next_task_id(b);
    let todo: Vec<Task> = plan
        .items
        .iter()
        .filter(|i| !seen.contains(&i.title.to_lowercase()))
        .map(|i| {
            id += 1;
            Task {
                id: id - 1,
                title: i.title.clone(),
                owner: i.owner.clone(),
                status: TaskStatus::Todo,
                at: now,
                // `{ id, ...item, status, at }` in the Bun app: the plan line's owner comes before its title.
                owner_first: true,
            }
        })
        .collect();
    let n = todo.len();
    b.tasks = started.into_iter().chain(todo).collect();
    board_changed(rt, true);
    // It wrote the plan, so it need not read it back.
    let rev = rt.saved.board.rev;
    if let Some(s) = rt.session_mut(by) {
        s.board_rev = rev;
    }
    rt.note("note.plan", Some(params!("name" => by, "n" => n as u64)), None);
}

static GOAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*\**Goal\**:\s*(.+)$").expect("a fixed pattern"));

/// A brief starts the worker's first planned task, or a new one named after its Goal line. A follow-up revives a stuck
/// task.
pub fn track_dispatch(rt: &mut Rt, owner: &str, body: &str) {
    let (b, now) = (&mut rt.saved.board, now_ms());
    if let Some(goal) = GOAL.captures(body).map(|c| c[1].trim().to_string()) {
        let low = goal.to_lowercase();
        let pos = b
            .tasks
            .iter()
            .position(|x| x.status == TaskStatus::Todo && x.owner == owner)
            .or_else(|| {
                b.tasks.iter().position(|x| {
                    let title = x.title.to_lowercase();
                    x.status == TaskStatus::Todo && x.owner.is_empty() && (low.contains(&title) || title.contains(&low))
                })
            });
        match pos {
            Some(i) => {
                let t = &mut b.tasks[i];
                (t.owner, t.status, t.at) = (owner.into(), TaskStatus::Doing, now);
            }
            None => {
                let id = next_task_id(b);
                b.tasks.push(Task {
                    id,
                    title: fstack_agents::protocol::js::head(&goal, 300),
                    owner: owner.into(),
                    status: TaskStatus::Doing,
                    at: now,
                    owner_first: false,
                });
            }
        }
    } else {
        let Some(t) = b
            .tasks
            .iter_mut()
            .rfind(|x| x.owner == owner && x.status != TaskStatus::Todo)
        else {
            return;
        };
        if !matches!(t.status, TaskStatus::Blocked | TaskStatus::Partial | TaskStatus::Failed) {
            return;
        }
        (t.status, t.at) = (TaskStatus::Doing, now);
    }
    board_changed(rt, false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::rt;
    use fstack_core::PlanItem;

    fn titles(rt: &Rt) -> Vec<(&str, &str, TaskStatus)> {
        rt.saved
            .board
            .tasks
            .iter()
            .map(|t| (t.title.as_str(), t.owner.as_str(), t.status))
            .collect()
    }

    #[test]
    fn a_plan_keeps_started_tasks_and_never_adds_one_twice() {
        let mut rt = rt();
        for (title, owner) in [("Login", "api"), ("Docs", "")] {
            edit_board(
                &mut rt,
                &BoardEdit::Add {
                    title: title.into(),
                    owner: owner.into(),
                },
            );
        }
        edit_board(
            &mut rt,
            &BoardEdit::Status {
                id: 1,
                status: TaskStatus::Doing,
            },
        );
        let item = |title: &str| PlanItem {
            owner: "web".into(),
            title: title.into(),
        };
        let plan = PlanBlock {
            goal: Some(" Ship ".into()),
            items: vec![item("login"), item("Tests")],
        };
        apply_plan(&mut rt, "orchestrator", &plan);
        assert_eq!(rt.saved.board.goal, "Ship");
        assert_eq!(
            titles(&rt),
            [("Login", "api", TaskStatus::Doing), ("Tests", "web", TaskStatus::Todo)]
        );
        // A task id is never reused while a higher one is kept.
        assert_eq!(rt.saved.board.tasks[1].id, 3);
        // The file writes a plan's task with its owner first, as `{ id, ...item, status, at }` does in the Bun app.
        let file = |i: usize| serde_json::to_string(&rt.saved.board.tasks[i]).unwrap();
        assert_eq!(
            file(1),
            r#"{"id":3,"owner":"web","title":"Tests","status":"todo","at":NOW}"#
                .replace("NOW", &rt.saved.board.tasks[1].at.to_string())
        );
        assert!(file(0).starts_with(r#"{"id":1,"title":"Login","owner":"api""#));
    }

    #[test]
    fn a_brief_starts_a_planned_task_and_a_follow_up_revives_a_stuck_one() {
        let mut rt = rt();
        edit_board(
            &mut rt,
            &BoardEdit::Add {
                title: "Fix login".into(),
                owner: "".into(),
            },
        );
        track_dispatch(&mut rt, "api", "Goal: fix login page\nScope: x");
        assert_eq!(titles(&rt), [("Fix login", "api", TaskStatus::Doing)]);
        // Another brief with no match is a new task.
        track_dispatch(&mut rt, "api", "**Goal**: Write docs");
        assert_eq!(rt.saved.board.tasks[1].title, "Write docs");
        rt.saved.board.tasks[1].status = TaskStatus::Blocked;
        track_dispatch(&mut rt, "api", "Try again with the key.");
        assert_eq!(rt.saved.board.tasks[1].status, TaskStatus::Doing);
        // A task that is done stays done.
        rt.saved.board.tasks[1].status = TaskStatus::Done;
        track_dispatch(&mut rt, "api", "More");
        assert_eq!(rt.saved.board.tasks[1].status, TaskStatus::Done);
    }

    #[test]
    fn removing_a_workers_tasks_puts_the_open_ones_back() {
        let mut rt = rt();
        track_dispatch(&mut rt, "api", "Goal: one");
        reopen_tasks(&mut rt, "api");
        assert_eq!(titles(&rt), [("one", "api", TaskStatus::Todo)]);
        assert!(!edit_board(&mut rt, &BoardEdit::Remove { id: 9 }));
    }
}
