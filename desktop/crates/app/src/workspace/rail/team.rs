//! The Team tab of `session-rail.tsx`: the orchestrator and its workers as cards, and the roster's workers not started yet.

use super::super::live::looping;
use super::board::{task_icon, tone};
use super::eid;
use super::{Rail, format};
use crate::ui::{BtnSize, Button, ScrollY, Size, Tip, Tw, Ui, Variant, agent_mark, agent_name, icon, ring_shadow};
use fstack_core::{Board, Health, HealthState, Param, Role, RosterEntry, Session, SessionStatus, TaskStatus};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use indexmap::IndexMap;

/// `AgentAvatar`: a CLI's mark in a muted circle, the orchestrator's with a ring around it.
fn avatar(ui: &Ui, agent: fstack_core::AgentKind, ringed: bool) -> Div {
    crate::ui::avatar::avatar(ui, ui.r(2.), ringed, agent_mark(agent, ui.r(1.), ui.tk.foreground))
}

/// `Chips`: small mono pills.
fn chips(ui: &Ui, items: &[String]) -> Div {
    let tk = ui.tk;
    div()
        .flex()
        .flex_wrap()
        .gap(ui.r(0.25))
        .children(items.iter().filter(|x| !x.is_empty()).enumerate().map(|(i, x)| {
            div()
                .id(("chip", i))
                .rounded_full()
                .bg(tk.muted)
                .px(ui.r(0.5))
                .py(ui.r(0.125))
                .mono(ui, Size::Rem(0.6875))
                .text_color(tk.muted_foreground)
                .child(x.clone())
        }))
}

/// `statusText`.
fn status_key(s: &Session) -> (&'static str, bool) {
    match (s.status, s.queued) {
        (SessionStatus::Running, 0) => ("rail.running", false),
        (SessionStatus::Running, _) => ("rail.runningQueued", true),
        (SessionStatus::Error, _) => ("rail.error", false),
        (_, 0) => ("rail.idle", false),
        _ => ("rail.queued", true),
    }
}

fn group(ui: &Ui, title: SharedString, count: usize, cards: Vec<AnyElement>) -> Div {
    let tk = ui.tk;
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui.r(0.375))
                .px(ui.r(0.5))
                .pt(ui.r(0.5))
                .pb(ui.r(0.375))
                .text(ui, Size::Xs)
                .medium()
                .text_color(tk.muted_foreground)
                .child(title)
                .child(div().font_features(crate::fonts::tabular()).child(count.to_string())),
        )
        .child(div().flex().flex_col().gap(ui.r(0.5)).children(cards))
}

impl Rail {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn team(
        &self,
        ui: &Ui,
        sessions: &[Session],
        board: &Board,
        health: &IndexMap<String, Health>,
        roster: &[RosterEntry],
        focus: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tk = ui.tk;
        let lead: Vec<AnyElement> = sessions
            .iter()
            .filter(|s| s.role == Role::Orchestrator)
            .map(|s| self.card(ui, s, board, health, focus, cx))
            .collect();
        let workers: Vec<&Session> = sessions.iter().filter(|s| s.role == Role::Worker).collect();
        let waiting: Vec<&RosterEntry> = roster
            .iter()
            .filter(|r| !sessions.iter().any(|s| s.name == r.name))
            .collect();
        let (lead_count, worker_count) = (lead.len(), workers.len() + waiting.len());
        let worker_cards: Vec<AnyElement> = workers
            .iter()
            .map(|s| self.card(ui, s, board, health, focus, cx))
            .chain(waiting.iter().map(|r| {
                div()
                    .id(eid("rail-waiting", r.name.clone()))
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.625))
                    .rounded(ui.radius(1.4))
                    .border_1()
                    .border_dashed()
                    .border_color(tk.border)
                    .p(ui.r(0.75))
                    .text_color(tk.muted_foreground)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui.r(0.625))
                            .child(avatar(ui, r.agent, false).opacity(0.6))
                            .child(
                                div().min_w_0().child(name_line(ui, &r.name)).child(sub_line(
                                    ui,
                                    ui.tp("rail.notStarted", &[("agent", Param::from(agent_name(r.agent)))])
                                        .to_string(),
                                )),
                            ),
                    )
                    .child(chips(
                        ui,
                        &[
                            if r.model.is_empty() {
                                ui.t("common.auto").to_string()
                            } else {
                                r.model.clone()
                            },
                            r.effort.clone(),
                        ],
                    ))
                    .into_any_element()
            }))
            .collect();
        let list = div()
            .flex()
            .flex_col()
            .gap(ui.r(0.5))
            .px(ui.r(0.75))
            .pb(ui.r(0.75))
            .child(group(ui, ui.t("rail.groupLead"), lead_count, lead))
            .when(worker_count > 0, |d| {
                d.child(group(ui, ui.t("rail.groupWorkers"), worker_count, worker_cards))
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .px(ui.r(1.25))
                    .pb(ui.r(0.25))
                    .text(ui, Size::Xs)
                    // The page's `leading-relaxed` is 19.5px, which GPUI keeps whole: 20 puts the cards that follow in its pixel rows.
                    .line_height(px(20.))
                    .text_color(tk.muted_foreground)
                    .child(ui.t("rail.hint")),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(ScrollY::new(ui, "rail-team", list).fill()),
            )
    }

    fn card(
        &self,
        ui: &Ui,
        s: &Session,
        board: &Board,
        health: &IndexMap<String, Health>,
        focus: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = ui.tk;
        let selected = focus == Some(s.name.as_str());
        let running = s.status == SessionStatus::Running;
        let (model, effort) = s.turn.as_ref().map_or((&s.model, &s.effort), |t| (&t.model, &t.effort));
        let alarm = health
            .get(&s.name)
            .filter(|h| running && matches!(h.state, HealthState::Waiting | HealthState::Stalled))
            .map(|h| {
                if h.state == HealthState::Waiting {
                    "health.waiting"
                } else {
                    "health.stalled"
                }
            });
        let retry_at = s.retry.as_ref().filter(|_| !running).map(|r| r.at);
        let current = board
            .tasks
            .iter()
            .rev()
            .find(|t| t.owner == s.name && !matches!(t.status, TaskStatus::Todo | TaskStatus::Done));
        let used = s.usage.input + s.usage.output;
        let (key, queued) = status_key(s);
        let status = if queued {
            ui.tp(key, &[("n", Param::from(s.queued as u64))])
        } else {
            ui.t(key)
        };
        let name = s.name.clone();
        let lead = s.role == Role::Orchestrator;
        let card = div()
            .id(eid("rail-session", s.name.clone()))
            .flex()
            .flex_col()
            .gap(ui.r(0.625))
            .w_full()
            .overflow_hidden()
            .relative()
            .rounded(ui.radius(1.4))
            .border_1()
            .border_color(if selected { tk.foreground } else { tk.border })
            .bg(tk.background)
            .p(ui.r(0.75))
            .cursor_pointer()
            // A button on the page: Tab reaches it, Enter and Space click it, and it shows a ring while the keyboard is on it.
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.shadow(vec![ring_shadow(2., tk.ring)]))
            .when(!selected, |d| {
                d.hover(move |s| s.border_color(tk.foreground.opacity(0.25)))
            })
            .on_click(cx.listener({
                let name = name.clone();
                move |rail, _, _, cx| rail.focus_session(if selected { None } else { Some(name.clone()) }, cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.625))
                    .pr(ui.r(2.))
                    .child(avatar(ui, s.agent, lead))
                    .child(div().min_w_0().child(name_line(ui, &s.name)).child(sub_line(
                        ui,
                        format!(
                            "{}{}",
                            agent_name(s.agent),
                            if lead {
                                format!(
                                    ", {}",
                                    if s.fallback > 0 {
                                        ui.tp("rail.leadFallback", &[("n", Param::from(s.fallback as u64))])
                                    } else {
                                        ui.t("rail.lead")
                                    }
                                )
                            } else {
                                String::new()
                            }
                        ),
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.5))
                    .text(ui, Size::Xs)
                    .child(div().flex_none().size(ui.r(0.5)).rounded_full().bg(if running {
                        tk.foreground
                    } else if s.status == SessionStatus::Error {
                        tk.bad
                    } else {
                        tk.muted_foreground.opacity(0.4)
                    }))
                    .child(status)
                    .children(alarm.map(|key| div().semibold().text_color(tk.warn).child(format!(", {}", ui.t(key)))))
                    .when(used > 0, |d| {
                        d.child(
                            div()
                                .id(eid("rail-usage", s.name.clone()))
                                .tip(format!("{} / {}", s.usage.input, s.usage.output))
                                .ml_auto()
                                .text_color(tk.muted_foreground)
                                .font_features(crate::fonts::tabular())
                                .child(ui.tp(
                                    "rail.tokens",
                                    &[
                                        ("input", Param::from(format::count(s.usage.input))),
                                        ("output", Param::from(format::count(s.usage.output))),
                                    ],
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .id(eid("rail-config", s.name.clone()))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ui.r(0.375))
                    .tip(if s.turn.is_some() {
                        ui.t("rail.thisTurnTitle")
                    } else {
                        SharedString::default()
                    })
                    .when(s.turn.is_some(), |d| {
                        d.child(
                            div()
                                .text(ui, Size::Rem(0.6875))
                                .text_color(tk.muted_foreground)
                                .child(ui.t("rail.thisTurn")),
                        )
                    })
                    .child(chips(
                        ui,
                        &[
                            if model.is_empty() {
                                ui.t("rail.defaultModel").to_string()
                            } else {
                                model.clone()
                            },
                            effort.clone(),
                        ],
                    )),
            )
            .children(current.map(|t| {
                div()
                    .id(eid("rail-current", s.name.clone()))
                    .flex()
                    .items_center()
                    .gap(ui.r(0.375))
                    .tip(ui.tp("rail.current", &[("title", Param::from(t.title.as_str()))]))
                    .text(ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .child(icon(task_icon(t.status), ui.r(0.875), tone(&tk, t.status)))
                    .child(div().min_w_0().truncate().child(t.title.clone()))
            }))
            .when(!s.shared && !lead, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui.r(0.375))
                        .text(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .child(icon("eye-off", ui.r(0.875), tk.muted_foreground))
                        .child(ui.t("rail.noShared")),
                )
            })
            .children(retry_at.map(|at| {
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.375))
                    .text(ui, Size::Xs)
                    .text_color(tk.warn)
                    .child(icon("rotate-cw", ui.r(0.875), tk.warn))
                    .child(ui.tp("rail.retryAt", &[("time", Param::from(format::time(ui.locale, at)))]))
            }))
            .children(
                s.error
                    .as_ref()
                    .filter(|_| s.status == SessionStatus::Error)
                    .map(|error| {
                        div()
                            .id(eid("rail-error", s.name.clone()))
                            .tip(error.clone())
                            .line_clamp(2)
                            .rounded(ui.radius(1.))
                            .bg(tk.bad.opacity(0.1))
                            .px(ui.r(0.5))
                            .py(ui.r(0.375))
                            .text(ui, Size::Xs)
                            .text_color(tk.bad)
                            .child(error.clone())
                    }),
            )
            .children(running.then(|| run_line(ui)));
        let stop = running.then(|| {
            Button::new(eid("rail-stop", s.name.clone()), ui)
                .variant(Variant::Ghost)
                .size(BtnSize::IconSm)
                .pill()
                .on_click(cx.listener({
                    let name = name.clone();
                    move |rail, _, _, cx| {
                        rail.page_do(cx, |page| page.stop(Some(&name)));
                    }
                }))
                .tip(ui.tp("rail.stop", &[("name", Param::from(s.name.as_str()))]))
                .child(icon("square", ui.r(1.), tk.foreground))
        });
        let remove = (!running && !lead).then(|| {
            Button::new(eid("rail-remove", s.name.clone()), ui)
                .variant(Variant::Ghost)
                .size(BtnSize::IconSm)
                .pill()
                .on_click(cx.listener({
                    let name = name.clone();
                    move |rail, _, window, cx| rail.ask_remove(name.clone(), window, cx)
                }))
                .tip(ui.tp("rail.remove", &[("name", Param::from(s.name.as_str()))]))
                .child(icon("user-minus", ui.r(1.), tk.muted_foreground))
        });
        let primary = (lead && !running && (s.fallback > 0 || retry_at.is_some())).then(|| {
            let fallback = s.fallback > 0;
            // The button is inline-flex on a line, whose strut is taller than the button: 2.59px in the page, and 2 here,
            // where the hint above is 19px and not 19.5, so the column already starts half a pixel high.
            div().flex().mt(ui.r(0.25)).pb(ui.strut(2.)).child(
                Button::new("rail-primary", ui)
                    .variant(Variant::Ghost)
                    .size(BtnSize::Xs)
                    .pill()
                    .on_click(cx.listener(|rail, _, _, cx| {
                        rail.page_do(cx, |page| page.use_primary());
                    }))
                    .child(icon(
                        if fallback { "undo-2" } else { "rotate-cw" },
                        ui.r(0.75),
                        tk.muted_foreground,
                    ))
                    .child(div().text_color(tk.muted_foreground).child(ui.t(if fallback {
                        "rail.usePrimary"
                    } else {
                        "rail.retryNow"
                    }))),
            )
        });
        div()
            .relative()
            .child(card)
            .children(stop.map(|b| div().absolute().top(ui.r(0.75)).right(ui.r(0.75)).child(b)))
            .children(remove.map(|b| div().absolute().top(ui.r(0.75)).right(ui.r(0.75)).child(b)))
            .children(primary)
            .into_any_element()
    }

    /// `confirm(rail.removeConfirm)` and then the removal.
    pub(super) fn ask_remove(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let text = super::translate_with(cx, "rail.removeConfirm", &[("name", Param::from(name.clone()))]);
        self.confirm(
            text,
            "rail.remove",
            move |rail, _, cx| {
                rail.page_do(cx, |page| page.remove_worker(&name));
            },
            window,
            cx,
        );
    }
}

/// The session's name: `block truncate text-[0.9375rem] leading-tight font-semibold`. Its line is 18.75px in the page and
/// the line under it 25.6px, and GPUI snaps lengths to whole pixels before it lays out (19 and 26, 45 together, where the
/// page has 44.34), so the name's box is 18 and the pair 44: every row below then keeps within a pixel of the page's.
fn name_line(ui: &Ui, name: &str) -> Div {
    div().h(ui.r(1.125)).child(
        div()
            .truncate()
            .text(ui, Size::Rem(0.9375))
            .line_height(relative(1.25))
            .semibold()
            .child(crate::thai::breakable(name).into_owned()),
    )
}

/// The line under the name: an inline `text-xs` span in a block of the page's own 1.6 line height, so the line is as tall
/// as that strut.
fn sub_line(ui: &Ui, text: String) -> Div {
    div()
        .text(ui, Size::Xs)
        .line_height(ui.r(1.6))
        .text_color(ui.tk.muted_foreground)
        .child(text)
}

/// `.run-line` along a card's lower edge: `absolute inset-x-3 bottom-0 h-px overflow-hidden`.
fn run_line(ui: &Ui) -> Div {
    div()
        .absolute()
        .left(ui.r(0.75))
        .right(ui.r(0.75))
        .bottom_0()
        .h(px(1.))
        .overflow_hidden()
        .child(looping(
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(0.25))
                .bg(ui.tk.foreground)
                .left(relative(-0.25)),
            "rail-run-line",
            1600,
            |bar, t| bar.left(relative(-0.25 + 1.25 * t)),
        ))
}
