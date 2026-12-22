//! `components/feed/review-card.tsx`: the orchestrator's held batch, with what each dispatch would run.

use crate::backend::{self, Answer, Env};
use crate::thai::breakable;
use crate::ui::{BtnSize, Button, ScrollY, Size, TextArea, Tw, Ui, Variant, icon, on_answer};
use fstack_core::{AgentKind, Param, Review};
use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub struct ReviewCard {
    env: Env,
    workspace: String,
    review: Review,
    /// What the user writes to say why, or what to do instead, when rejecting.
    why: Entity<TextareaState>,
    deciding: bool,
    error: Option<String>,
}

impl ReviewCard {
    pub fn new(env: Env, workspace: String, review: Review, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = SharedString::from(fstack_core::translate(
            crate::prefs::get(cx).locale,
            "review.notePh",
            None,
        ));
        let why = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 2)
                .placeholder(crate::ui::placeholder(&placeholder))
        });
        ReviewCard {
            env,
            workspace,
            review,
            why,
            deciding: false,
            error: None,
        }
    }

    pub fn set_review(&mut self, review: &Review, cx: &mut Context<Self>) {
        if &self.review != review {
            self.review = review.clone();
            cx.notify();
        }
    }

    /// Approves the batch, or rejects it with what is in the note box.
    pub fn decide(&mut self, approve: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.deciding {
            return;
        }
        self.deciding = true;
        self.error = None;
        let note = if approve {
            String::new()
        } else {
            self.why.read(cx).value().to_string()
        };
        let (env, workspace, id) = (self.env.clone(), self.workspace.clone(), self.review.id);
        let locale = crate::prefs::get(cx).locale;
        let answer = Answer::run(async move { backend::review(&env, &workspace, id, approve, &note).await });
        on_answer(answer, window, cx, move |this, done, window, cx| {
            this.deciding = false;
            match done {
                Ok(_) => this.why.update(cx, |why, cx| why.set_value("", window, cx)),
                Err(failure) => this.error = Some(failure.text(locale)),
            }
            cx.notify();
        });
    }
}

/// A `rounded-xl border bg-background p-3` box inside the card.
fn panel(ui: &Ui) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(ui.radius(1.4))
        .border_1()
        .border_color(ui.tk.border)
        .bg(ui.tk.background)
        .p(ui.r(0.75))
}

/// `rounded-full border px-1.5 text-[0.6875rem]`: its line is the parent's 4/3 of 11px (14.67, which GPUI rounds to 15),
/// not the 16px of the line it sits in, so the chip is 17px tall where it would be 18.
fn chip(ui: &Ui, text: SharedString, color: Hsla) -> Div {
    div()
        .rounded_full()
        .border_1()
        .border_color(ui.tk.border)
        .px(ui.r(0.375))
        .text_size(rems(0.6875))
        .line_height(relative(4. / 3.))
        .text_color(color)
        .child(text)
}

impl Render for ReviewCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let review = &self.review;
        let height = ui.height;
        let dispatches = review.dispatches.iter().map(|d| {
            let e = &d.effective;
            let agent = AgentKind::ALL
                .into_iter()
                .find(|a| crate::ui::agent_name(*a) == e.agent);
            let config = [
                e.agent.clone(),
                if e.model.is_empty() {
                    ui.t("usage.defaultModel").to_string()
                } else {
                    e.model.clone()
                },
                if e.effort.is_empty() {
                    ui.t("usage.defaultEffort").to_string()
                } else {
                    e.effort.clone()
                },
            ]
            .join(" · ");
            panel(&ui)
                .gap(ui.r(0.375))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(ui.r(0.375))
                        .text(&ui, Size::Xs)
                        .children(agent.map(|a| crate::ui::agent_mark(a, ui.r(0.875), tk.foreground)))
                        .child(
                            div()
                                .medium()
                                .child(ui.tp("review.to", &[("name", Param::from(d.to.as_str()))])),
                        )
                        .child(div().mono(&ui, Size::Xs).text_color(tk.muted_foreground).child(config))
                        .when(e.is_new, |d| d.child(chip(&ui, ui.t("review.new"), tk.foreground)))
                        .when(d.permission.is_some(), |d| {
                            d.child(chip(&ui, ui.t("perm.full"), tk.bad))
                        })
                        .child(chip(
                            &ui,
                            ui.t(if e.shared { "review.sees" } else { "review.noShared" }),
                            tk.muted_foreground,
                        )),
                )
                .child(div().text(&ui, Size::Sm).child(breakable(&d.body).into_owned()))
        });
        let plan = review.plan.as_ref().map(|plan| {
            panel(&ui)
                .gap(ui.r(0.25))
                .text(&ui, Size::Sm)
                .child(div().text(&ui, Size::Xs).medium().child(ui.t("review.plan")))
                .children(
                    plan.goal
                        .as_ref()
                        .map(|goal| div().child(ui.tp("review.planGoal", &[("goal", Param::from(goal.as_str()))]))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .pl(ui.r(1.25))
                        .children(plan.items.iter().map(|it| {
                            div()
                                .relative()
                                .flex()
                                .items_baseline()
                                // `list-disc`: the marker hangs outside the text.
                                .child(
                                    div()
                                        .absolute()
                                        .left(-ui.r(0.875))
                                        .top(ui.r(0.5))
                                        .size(ui.r(0.3125))
                                        .rounded_full()
                                        .bg(tk.foreground),
                                )
                                .when(!it.owner.is_empty(), |d| {
                                    d.child(div().flex_none().mono(&ui, Size::Xs).child(format!("@{} ", it.owner)))
                                })
                                .child(div().flex_1().min_w_0().child(breakable(&it.title).into_owned()))
                        })),
                )
        });
        let shared = review.shared.as_ref().map(|text| {
            panel(&ui)
                .gap(ui.r(0.25))
                .text(&ui, Size::Sm)
                .child(div().text(&ui, Size::Xs).medium().child(ui.t(if text.is_empty() {
                    "review.sharedCleared"
                } else {
                    "review.shared"
                })))
                .when(!text.is_empty(), |d| d.child(breakable(text).into_owned()))
        });
        let content = div()
            .flex()
            .flex_col()
            .gap(ui.r(0.75))
            .p(ui.r(1.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(ui.r(0.625))
                    .child(
                        div()
                            .mt(ui.r(0.125))
                            .child(icon("shield-check", ui.r(1.), tk.foreground)),
                    )
                    // GPUI measures text as max-content: without `min_w_0` the description never wraps.
                    .child(
                        div()
                            .min_w_0()
                            .debug_selector(|| "review-head".into())
                            .child(div().text(&ui, Size::Sm).semibold().child(ui.t("review.title")))
                            .child(
                                div()
                                    .text(&ui, Size::Xs)
                                    .text_color(tk.muted_foreground)
                                    .child(ui.t("review.desc")),
                            ),
                    ),
            )
            .children(dispatches)
            .children(plan)
            .children(shared)
            .child(TextArea::new(&ui, "review-note", &self.why).opaque().min_h(3.5))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(ui.r(0.5))
                    .child(
                        Button::new("review-reject", &ui)
                            .variant(Variant::Outline)
                            .size(BtnSize::Sm)
                            .pill()
                            .disabled(self.deciding)
                            .on_click(cx.listener(|this, _, window, cx| this.decide(false, window, cx)))
                            .child(ui.t("review.reject")),
                    )
                    .child(
                        Button::new("review-approve", &ui)
                            .size(BtnSize::Sm)
                            .pill()
                            .disabled(self.deciding)
                            .on_click(cx.listener(|this, _, window, cx| this.decide(true, window, cx)))
                            .child(ui.t("review.approve")),
                    ),
            )
            .children(
                self.error
                    .as_ref()
                    .map(|error| div().text(&ui, Size::Xs).child(error.clone())),
            );
        div().px(ui.r(1.5)).pt(ui.r(0.75)).child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(ui.r(48.))
                .mx_auto()
                .max_h(px(height * 0.45))
                .overflow_hidden()
                .rounded(ui.radius(1.8))
                .border_1()
                .border_color(tk.foreground.opacity(0.4))
                .bg(tk.surface)
                .child(ScrollY::new(&ui, "review", content)),
        )
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{ReviewCard, backend};
    use crate::testing::{self, Lab, meeting, pump};
    use fstack_core::{LogEntry, LogKind, WorkspaceState};
    use gpui_kit::{TestAppContext, VisualTestContext, WindowHandle, px, size};
    use serde_json::json;

    fn notes<'a>(s: &'a WorkspaceState, key: &str) -> Vec<&'a LogEntry> {
        s.log.iter().filter(|e| e.key.as_deref() == Some(key)).collect()
    }

    /// A card over a team whose orchestrator has called both workers and waits for the user's say.
    struct Held {
        lab: Lab,
        window: WindowHandle<ReviewCard>,
        id: String,
    }

    fn held(cx: &mut TestAppContext) -> Held {
        testing::init(cx);
        let rejected =
            json!({ "for": "claude", "match": ["The user rejected your last batch"], "reply": "Understood." });
        let lab = Lab::new(meeting(json!([rejected])));
        let ws = lab.create(json!({ "review": true }));
        backend::send(&lab.env, &ws.id, "orchestrator", "meet the team", None, false).unwrap();
        let review = lab
            .wait(&ws.id, "a batch held for review", |s| s.review.is_some())
            .review
            .unwrap();
        assert_eq!(review.dispatches.len(), 2);
        let (env, id) = (lab.env.clone(), ws.id.clone());
        let window = cx.add_window(|window, cx| ReviewCard::new(env, id, review, window, cx));
        Held { lab, window, id: ws.id }
    }

    impl Held {
        fn decide(&self, cx: &mut TestAppContext, approve: bool) {
            self.window
                .update(cx, |card, window, cx| card.decide(approve, window, cx))
                .unwrap();
            pump(cx, "the decision to be answered", |cx| {
                self.window.read_with(cx, |card, _| !card.deciding).unwrap()
            });
        }
    }

    #[gpui_kit::test]
    fn the_cards_description_wraps_when_the_column_is_narrow(cx: &mut TestAppContext) {
        let held = held(cx);
        let view = VisualTestContext::from_window(held.window.into(), cx).into_mut();
        view.simulate_resize(size(px(480.), px(800.)));
        view.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let head = view.debug_bounds("review-head").expect("the card is drawn");
        // The card's side padding is 1.5rem, and its own 1rem.
        assert!(
            head.right() <= px(480. - 24. - 16.),
            "the description runs out of the card: {head:?}"
        );
        assert!(head.size.height > px(48.), "the description is on one line: {head:?}");
    }

    #[gpui_kit::test]
    fn approving_sends_the_batch_to_its_workers(cx: &mut TestAppContext) {
        let held = held(cx);
        held.decide(cx, true);
        let s = held.lab.settle(&held.id);
        assert!(s.review.is_none());
        assert_eq!(notes(&s, "note.reviewApproved").len(), 1);
        let names: Vec<&str> = s.sessions.iter().map(|x| x.name.as_str()).collect();
        assert!(names.contains(&"alpha") && names.contains(&"beta"), "{names:?}");
    }

    #[gpui_kit::test]
    fn rejecting_tells_the_orchestrator_with_the_note_and_starts_nothing(cx: &mut TestAppContext) {
        let held = held(cx);
        held.window
            .update(cx, |card, window, cx| {
                card.why.update(cx, |why, cx| why.set_value("do it later", window, cx))
            })
            .unwrap();
        held.decide(cx, false);
        let s = held.lab.settle(&held.id);
        assert!(s.review.is_none());
        assert_eq!(notes(&s, "note.reviewRejected").len(), 1);
        assert!(s.log.iter().any(|e| e.text.contains("Their note: do it later")));
        assert_eq!(s.sessions.len(), 1, "no worker was started");
        assert_eq!(
            s.log.iter().rfind(|e| e.kind == LogKind::Reply).unwrap().text,
            "Understood."
        );
        let note = held
            .window
            .read_with(cx, |card, cx| card.why.read(cx).value().to_string())
            .unwrap();
        assert_eq!(note, "", "the note box is cleared once the decision is taken");
    }

    #[gpui_kit::test]
    fn deciding_a_batch_already_decided_is_no_error(cx: &mut TestAppContext) {
        let held = held(cx);
        held.decide(cx, true);
        held.lab.settle(&held.id);
        // A second click, or another window, came after: the runtime says it was decided, and the card takes it as done.
        held.decide(cx, true);
        assert!(held.window.read_with(cx, |card, _| card.error.is_none()).unwrap());
    }
}
