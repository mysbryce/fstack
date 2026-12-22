//! `components/rail/task-board.tsx`: the workspace goal and its tasks, which the user can edit and agents move along.

use super::Mend as _;
use super::Rail;
use crate::backend;
use crate::theme::Tokens;
use crate::ui::menu::{self, Item, Pick};
use crate::ui::{BtnSize, Button, ScrollY, Size, TextField, Tip, Tw, Ui, Variant, agent_mark, icon};
use fstack_agents::protocol::parse_task_line;
use fstack_core::{Board as Tasks, BoardEdit, Param, Session, TaskStatus};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

pub const STATUSES: [TaskStatus; 6] = [
    TaskStatus::Todo,
    TaskStatus::Doing,
    TaskStatus::Done,
    TaskStatus::Partial,
    TaskStatus::Blocked,
    TaskStatus::Failed,
];

/// `TASK_ICON`.
pub fn task_icon(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Todo => "circle",
        TaskStatus::Doing => "circle-dot",
        TaskStatus::Done => "circle-check",
        TaskStatus::Partial => "circle-dashed",
        TaskStatus::Blocked => "circle-exclamation-point",
        TaskStatus::Failed => "circle-x",
    }
}

/// `OUTCOME_TONE`, with the muted gray of a task nobody has started.
pub fn tone(tk: &Tokens, status: TaskStatus) -> Hsla {
    match status {
        TaskStatus::Todo => tk.muted_foreground,
        TaskStatus::Doing => tk.info,
        TaskStatus::Done => tk.ok,
        TaskStatus::Partial | TaskStatus::Blocked => tk.warn,
        TaskStatus::Failed => tk.bad,
    }
}

fn status_key(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Todo => "task.todo",
        TaskStatus::Doing => "task.doing",
        TaskStatus::Done => "task.done",
        TaskStatus::Partial => "task.partial",
        TaskStatus::Blocked => "task.blocked",
        TaskStatus::Failed => "task.failed",
    }
}

pub struct Board {
    /// The goal's text box, while it is being edited.
    pub goal: Option<Entity<InputState>>,
    /// The box a new task is typed in.
    pub add: Entity<InputState>,
    /// What the runtime said to the last edit it refused.
    pub error: Option<String>,
    /// The task whose status list is open.
    pub status_open: Option<u64>,
    _goal_sub: Option<Subscription>,
    _add_sub: Subscription,
}

impl Board {
    pub fn new(window: &mut Window, cx: &mut Context<Rail>) -> Self {
        let placeholder = SharedString::from(fstack_core::translate(
            crate::prefs::get(cx).locale,
            "board.addPlaceholder",
            None,
        ));
        let add = cx.new(|cx| InputState::new(window, cx).placeholder(crate::ui::placeholder(&placeholder)));
        let sub = cx.subscribe_in(&add, window, |rail, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => rail.add_task(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        Board {
            goal: None,
            add,
            error: None,
            status_open: None,
            _goal_sub: None,
            _add_sub: sub,
        }
    }
}

impl Rail {
    pub(super) fn edit_board(&mut self, edit: BoardEdit, cx: &mut Context<Self>) {
        self.board.error = backend::edit_board(&self.env, &self.id, &edit)
            .err()
            .map(|f| f.text(crate::prefs::get(cx).locale));
        cx.notify();
    }

    pub(super) fn edit_goal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self
            .page_do(cx, |p| p.state().map(|s| s.board.goal.clone()))
            .flatten()
            .unwrap_or_default();
        let placeholder = SharedString::from(fstack_core::translate(
            crate::prefs::get(cx).locale,
            "board.goalPlaceholder",
            None,
        ));
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(crate::ui::placeholder(&placeholder));
            input.set_value(goal, window, cx);
            input
        });
        let focus = input.clone();
        window.defer(cx, move |window, cx| window.focus(&focus.read(cx).focus_handle(cx), cx));
        self.board._goal_sub = Some(
            cx.subscribe_in(&input, window, |rail, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    rail.save_goal(window, cx);
                }
            }),
        );
        self.board.goal = Some(input);
        cx.notify();
    }

    /// Enter or leaving the box keeps the goal when it changed.
    pub(super) fn save_goal(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.board.goal.take() else { return };
        self.board._goal_sub = None;
        let text = input.read(cx).value().trim().to_owned();
        let current = self
            .page_do(cx, |p| p.state().map(|s| s.board.goal.clone()))
            .flatten()
            .unwrap_or_default();
        if text != current {
            self.edit_board(BoardEdit::Goal { goal: text }, cx);
        }
        cx.notify();
    }

    fn cancel_goal(&mut self, cx: &mut Context<Self>) {
        self.board.goal = None;
        self.board._goal_sub = None;
        cx.notify();
    }

    pub(super) fn add_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.board.add.read(cx).value().to_string();
        let Some(item) = parse_task_line(&line) else { return };
        self.edit_board(
            BoardEdit::Add {
                title: item.title,
                owner: item.owner,
            },
            cx,
        );
        self.board.add.update(cx, |input, cx| input.set_value("", window, cx));
    }

    pub(super) fn tasks(
        &self,
        ui: &Ui,
        board: &Tasks,
        sessions: &[Session],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tk = ui.tk;
        let (done, total) = (
            board.tasks.iter().filter(|t| t.status == TaskStatus::Done).count(),
            board.tasks.len(),
        );
        let editing = self.board.goal.clone();
        let goal = div()
            .flex()
            .flex_col()
            .gap(ui.r(0.375))
            .mend(ui, ui.lost(&[1.25]))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.5))
                    .mend(ui, ui.lost(&[if editing.is_none() { 1.75 } else { 1. }, 0.375]))
                    .child(
                        div()
                            .text(ui, Size::Xs)
                            .lifted(ui, Size::Xs, 1.)
                            .medium()
                            .text_color(tk.muted_foreground)
                            .child(ui.t("board.goal")),
                    )
                    .when(editing.is_none(), |d| {
                        d.child(
                            div().ml_auto().child(
                                Button::new("board-goal-edit", ui)
                                    .variant(Variant::Ghost)
                                    .size(BtnSize::IconSm)
                                    .pill()
                                    .on_click(cx.listener(|rail, _, window, cx| rail.edit_goal(window, cx)))
                                    .tip(ui.t("board.goalEdit"))
                                    .child(icon("pencil", ui.r(1.), tk.foreground)),
                            ),
                        )
                    }),
            )
            .child(match editing {
                None => {
                    let line = 0.875 * 1.625;
                    let words = div()
                        .text(ui, Size::Sm)
                        .line_height(ui.line(line))
                        .lifted(ui, Size::Sm, line)
                        .when(board.goal.is_empty(), |d| d.text_color(tk.muted_foreground))
                        .child(if board.goal.is_empty() {
                            ui.t("board.goalEmpty")
                        } else {
                            crate::thai::breakable(&board.goal).into_owned().into()
                        });
                    super::wrapped(ui, "board-goal", line, words, window, cx).into_any_element()
                }
                Some(input) => div()
                    .capture_action(cx.listener(|rail, _: &Escape, _, cx| rail.cancel_goal(cx)))
                    .child(TextField::new(ui, "board-goal", &input))
                    .into_any_element(),
            });
        let progress = (total > 0).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(ui.r(0.375))
                .mend(ui, ui.lost(&[0.25, 0.5]))
                .child(
                    div()
                        .text(ui, Size::Xs)
                        .mend(ui, ui.lost(&[0.375]))
                        .lifted(ui, Size::Xs, 1.)
                        .text_color(tk.muted_foreground)
                        .font_features(crate::fonts::tabular())
                        .child(ui.tp(
                            "board.progress",
                            &[("done", Param::from(done as u64)), ("total", Param::from(total as u64))],
                        )),
                )
                .child(
                    div().h(ui.r(0.25)).overflow_hidden().rounded_full().bg(tk.muted).child(
                        div()
                            .h_full()
                            .w(relative(done as f32 / total as f32))
                            .rounded_full()
                            .bg(tk.foreground),
                    ),
                )
        });
        let list = if total == 0 {
            div()
                .text(ui, Size::Xs)
                .line_height(relative(1.625))
                .text_color(tk.muted_foreground)
                .child(ui.t("board.empty"))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(ui.r(0.25))
                .mend(ui, ui.lost(&[0.5]) - ui.lost(&[0.25]))
                .children(
                    board
                        .tasks
                        .iter()
                        .map(|task| self.task_row(ui, task, sessions, window, cx)),
                )
        };
        let draft_empty = self.board.add.read(cx).value().trim().is_empty();
        let form = div()
            .flex()
            .gap(ui.r(0.375))
            .mend(ui, ui.lost(&[0.5]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextField::new(ui, "board-add", &self.board.add)),
            )
            .child(
                Button::new("board-add-button", ui)
                    .variant(Variant::Outline)
                    .size(BtnSize::Icon)
                    .disabled(draft_empty)
                    .on_click(cx.listener(|rail, _, window, cx| rail.add_task(window, cx)))
                    .child(icon("plus", ui.r(1.), tk.foreground)),
            );
        let tasks = div()
            .flex()
            .flex_col()
            .gap(ui.r(0.5))
            .children(progress)
            .child(list)
            .child(form)
            .children(self.board.error.clone().map(|error| {
                div()
                    .rounded(ui.radius(1.))
                    .bg(tk.muted)
                    .px(ui.r(0.625))
                    .py(ui.r(0.375))
                    .text(ui, Size::Xs)
                    .child(error)
            }))
            .child(
                div()
                    .text(ui, Size::Xs)
                    .line_height(ui.line(0.75 * 1.625))
                    .lifted(ui, Size::Xs, 0.75 * 1.625)
                    .text_color(tk.muted_foreground)
                    .child(ui.t("board.hint")),
            );
        let content = div()
            .flex()
            .flex_col()
            .gap(ui.r(1.25))
            .px(ui.r(1.25))
            .shift(ui, ui.lost(&[1.25]))
            .pb(ui.r(1.))
            .child(goal)
            .child(tasks);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(ScrollY::new(ui, "rail-tasks", content).fill())
    }

    fn task_row(
        &self,
        ui: &Ui,
        task: &fstack_core::Task,
        sessions: &[Session],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tk = ui.tk;
        let id = task.id;
        let group = SharedString::from(format!("task-{id}"));
        let owner = sessions.iter().find(|s| s.name == task.owner);
        let open = self.board.status_open == Some(id);
        let rail = cx.entity();
        let close: Pick = {
            let rail = rail.clone();
            Rc::new(move |_, cx| {
                rail.update(cx, |rail, cx| {
                    rail.board.status_open = None;
                    cx.notify();
                })
            })
        };
        let entries = open.then(|| {
            STATUSES
                .iter()
                .map(|&status| {
                    let rail = rail.clone();
                    Item {
                        text: ui.t(status_key(status)),
                        icon: task_icon(status),
                        color: tk.foreground,
                        checked: status == task.status,
                        pick: Rc::new(move |_, cx| {
                            rail.update(cx, |rail, cx| rail.edit_board(BoardEdit::Status { id, status }, cx))
                        }),
                    }
                })
                .collect::<Vec<_>>()
        });
        let trigger = div()
            .relative()
            .flex_none()
            .mend(ui, ui.lost(&[1.75]))
            .drop(ui, ui.lost(&[0.25]))
            .child(
                div()
                    .id(("task-status", id))
                    .tip(ui.t(status_key(task.status)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(ui.r(1.75))
                    .w(ui.r(1.75))
                    .rounded(ui.radius(0.8).min(px(10.)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |rail, _, _, cx| {
                        rail.board.status_open = if rail.board.status_open == Some(id) {
                            None
                        } else {
                            Some(id)
                        };
                        cx.notify();
                    }))
                    .child(icon(task_icon(task.status), ui.r(1.), tone(&tk, task.status))),
            )
            .child(menu::Dropdown::new(ui, format!("task-status-{id}"), entries, close));
        let meta = (!task.owner.is_empty() || task.status != TaskStatus::Todo).then(|| {
            div()
                .flex()
                .items_center()
                .gap(ui.r(0.25))
                .text(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .children(owner.map(|o| agent_mark(o.agent, ui.r(0.75), tk.muted_foreground)))
                .children((!task.owner.is_empty()).then(|| super::xs(ui, task.owner.clone())))
                .children((!task.owner.is_empty() && task.status != TaskStatus::Todo).then(|| super::xs(ui, "·")))
                .children((task.status != TaskStatus::Todo).then(|| super::xs(ui, ui.t(status_key(task.status)))))
        });
        let line = 0.875 * 1.375;
        let title = div()
            .text(ui, Size::Sm)
            .line_height(ui.line(line))
            .lifted(ui, Size::Sm, line)
            .when(task.status == TaskStatus::Done, |d| {
                d.text_color(tk.muted_foreground).line_through()
            })
            .child(crate::thai::breakable(&task.title).into_owned());
        let title = super::wrapped(ui, format!("task-{id}"), line, title, window, cx);
        div()
            .id(("task", id))
            .group(group.clone())
            .flex()
            .items_start()
            .gap(ui.r(0.375))
            .rounded(ui.radius(1.))
            .py(ui.r(0.25))
            .mend(ui, ui.lost(&[0.25, 0.25]))
            .pr(ui.r(0.25))
            .hover(move |s| s.bg(tk.background))
            .child(trigger)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.125))
                    .min_w_0()
                    .flex_1()
                    .pt(ui.r(0.25))
                    .drop(ui, ui.lost(&[0.25, 0.25]))
                    .shift(ui, ui.lost(&[1.75, 0.375]))
                    .mend(ui, if meta.is_some() { ui.lost(&[0.125]) } else { 0. })
                    .child(title)
                    .children(meta),
            )
            .child(
                div()
                    .flex_none()
                    .mend(ui, ui.lost(&[1.75]))
                    .drop(ui, ui.lost(&[0.25]))
                    .opacity(0.)
                    .group_hover(group, |s| s.opacity(1.))
                    .child(
                        Button::new(("task-remove", id), ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::IconSm)
                            .pill()
                            .on_click(cx.listener(move |rail, _, _, cx| rail.edit_board(BoardEdit::Remove { id }, cx)))
                            .tip(ui.tp("board.remove", &[("title", Param::from(task.title.as_str()))]))
                            .child(icon("x", ui.r(1.), tk.foreground)),
                    ),
            )
    }
}
