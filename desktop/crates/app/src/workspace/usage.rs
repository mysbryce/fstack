//! `components/feed/usage.tsx`: what a turn used, in one line under its reply, and the table of every turn.

use super::format;
use super::measure::{Face, text_width};
use crate::fonts;
use crate::theme::Tokens;
use crate::ui::{Dialog, HoverIf, ScrollY, Size, Tip, Tw, Ui, agent_mark, dialog_header};
use fstack_core::{Outcome, Param, TurnStat};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn tokens(s: &TurnStat) -> u64 {
    s.input + s.output
}

pub fn tokens_text(ui: &Ui, s: &TurnStat) -> SharedString {
    ui.tp("usage.tokens", &[("n", Param::from(format::count(tokens(s))))])
}

/// The page's `title` over a turn's tokens: its three counts.
pub fn detail_text(ui: &Ui, s: &TurnStat) -> SharedString {
    ui.tp(
        "usage.detail",
        &[
            ("input", Param::from(format::count(s.input))),
            ("cached", Param::from(format::count(s.cached))),
            ("output", Param::from(format::count(s.output))),
        ],
    )
}

pub fn time_text(ui: &Ui, ms: u64) -> SharedString {
    if ms < 60_000 {
        // `Math.round` rounds a half up, so 1500 ms is 2 s.
        ui.tp("usage.secs", &[("n", Param::from((ms + 500) / 1000))])
    } else {
        let s = (ms % 60_000 + 500) / 1000;
        ui.tp("usage.mins", &[("m", Param::from(ms / 60_000)), ("s", Param::from(s))])
    }
}

/// `model · effort`, with the words for "the CLI's own" where none was chosen.
pub fn config_text(ui: &Ui, s: &TurnStat) -> String {
    let or = |value: &str, key: &str| {
        if value.is_empty() {
            ui.t(key).to_string()
        } else {
            value.to_owned()
        }
    };
    format!(
        "{} · {}",
        or(&s.model, "usage.defaultModel"),
        or(&s.effort, "usage.defaultEffort")
    )
}

pub fn outcome_text(ui: &Ui, o: Outcome) -> SharedString {
    ui.t(match o {
        Outcome::Ok => "usage.outcome.ok",
        Outcome::Error => "usage.outcome.error",
        Outcome::Stopped => "usage.outcome.stopped",
        Outcome::Retry => "usage.outcome.retry",
        Outcome::Done => "usage.outcome.done",
        Outcome::Partial => "usage.outcome.partial",
        Outcome::Blocked => "usage.outcome.blocked",
        Outcome::Failed => "usage.outcome.failed",
    })
}

/// `OUTCOME_TONE`: done green, partial, blocked and retrying amber, failed and error red. A plain reply stays uncolored.
pub fn outcome_tone(tk: &Tokens, o: Outcome) -> Option<Hsla> {
    match o {
        Outcome::Done => Some(tk.ok),
        Outcome::Partial | Outcome::Blocked | Outcome::Retry => Some(tk.warn),
        Outcome::Failed | Outcome::Error => Some(tk.bad),
        Outcome::Ok | Outcome::Stopped => None,
    }
}

/// `TurnMeta`: `12 tokens · 3s · model · effort · outcome`.
/// The meta line without its outcome: `tokens · time · model · effort · `.
fn turn_head(ui: &Ui, s: &TurnStat) -> String {
    format!(
        "{} · {} · {} · ",
        tokens_text(ui, s),
        time_text(ui, s.ms),
        config_text(ui, s)
    )
}

/// The meta line as plain text, for measuring.
pub fn turn_text(ui: &Ui, s: &TurnStat) -> String {
    format!("{}{}", turn_head(ui, s), outcome_text(ui, s.outcome))
}

pub fn turn_meta(ui: &Ui, s: &TurnStat) -> StyledText {
    let head = turn_head(ui, s);
    let outcome = outcome_text(ui, s.outcome);
    let tone = outcome_tone(&ui.tk, s.outcome);
    let marks = tone.map(|color| {
        (
            head.len()..head.len() + outcome.len(),
            HighlightStyle {
                color: Some(color),
                ..Default::default()
            },
        )
    });
    StyledText::new(format!("{head}{outcome}")).with_highlights(marks)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Tokens,
    Ms,
    At,
}

pub enum UsageEvent {
    Closed,
}

/// The table of every recorded turn, most expensive first until the reader sorts it otherwise.
pub struct UsageDialog {
    turns: Vec<TurnStat>,
    sort: Sort,
}

impl EventEmitter<UsageEvent> for UsageDialog {}

impl UsageDialog {
    pub fn new(turns: Vec<TurnStat>) -> Self {
        UsageDialog {
            turns,
            sort: Sort::Tokens,
        }
    }

    pub fn set_turns(&mut self, turns: &[TurnStat], cx: &mut Context<Self>) {
        if self.turns != turns {
            self.turns = turns.to_vec();
            cx.notify();
        }
    }

    fn rows(&self) -> Vec<&TurnStat> {
        let mut rows: Vec<&TurnStat> = self.turns.iter().collect();
        match self.sort {
            Sort::Tokens => rows.sort_by_key(|s| std::cmp::Reverse(tokens(s))),
            Sort::Ms => rows.sort_by_key(|s| std::cmp::Reverse(s.ms)),
            Sort::At => rows.sort_by_key(|s| std::cmp::Reverse(s.at)),
        }
        rows
    }
}

/// The columns, as `<table className="w-full text-sm">` lays them out: each as wide as its widest cell, and what is left of
/// the table's width shared in proportion to that.
fn widths(natural: &[f32], table: f32) -> Vec<f32> {
    let sum: f32 = natural.iter().sum();
    let extra = (table - sum).max(0.);
    natural.iter().map(|w| w + extra * w / sum).collect()
}

impl Render for UsageDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let rows = self.rows();
        let this = cx.entity();
        let on_close = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| this.update(cx, |_, cx| cx.emit(UsageEvent::Closed))
        };
        let head = dialog_header(
            &ui,
            ui.t("usage.title"),
            ui.tp("usage.desc", &[("n", Param::from(self.turns.len() as u64))]),
            Some(Size::Lg),
        );
        let dialog = Dialog::new(&ui, "usage", on_close).max_w(48.).child(head);
        if rows.is_empty() {
            return dialog.child(
                div()
                    .py(ui.r(1.5))
                    .text_center()
                    .text(&ui, Size::Sm)
                    .text_color(tk.muted_foreground)
                    .child(ui.t("usage.empty")),
            );
        }

        // Natural widths: the widest of each column's cells, with `px-2` on each side.
        let size = 0.875 * ui.rem;
        let small = 0.75 * ui.rem;
        let pad = 2. * 0.5 * ui.rem;
        let labels = [
            ui.t("usage.session"),
            ui.t("usage.config"),
            ui.t("usage.colTokens"),
            ui.t("usage.colTime"),
            ui.t("usage.colOutcome"),
            ui.t("usage.colAt"),
        ];
        let mut natural: Vec<f32> = labels
            .iter()
            .map(|l| text_width(window, l, Face::Sans, 500., small) + pad)
            .collect();
        let mark = 0.875 * ui.rem + 0.375 * ui.rem;
        for s in &rows {
            let cells = [
                text_width(window, &s.session, Face::Sans, 400., size) + mark,
                text_width(window, &config_text(&ui, s), Face::Mono, 400., small),
                text_width(window, &tokens_text(&ui, s), Face::Figures, 400., size),
                text_width(window, &time_text(&ui, s.ms), Face::Figures, 400., size),
                text_width(window, &outcome_text(&ui, s.outcome), Face::Sans, 400., size),
                text_width(window, &format::time(ui.locale, s.at), Face::Figures, 400., size),
            ];
            for (n, w) in natural.iter_mut().zip(cells) {
                *n = n.max(w + pad);
            }
        }
        let box_w = if ui.sm() {
            (48. * ui.rem).min(ui.width - ui.rem * 2.)
        } else {
            ui.width - ui.rem * 2.
        };
        // The table scrolls past 60% of the window, and its scrollbar then takes a track's width from it.
        let max_h = window.viewport_size().height * 0.6;
        // An inline-flex in a table cell makes its line taller than the text's, by what the text size's rounding leaves. A row is
        // a fraction of a pixel tall on the page, so each one here ends where the page's does.
        let extra = match ui.rem as u32 {
            14 => 2.875,
            18 => 3.125,
            20 => 3.25,
            _ => 2.,
        };
        let pitch = 2.25 * ui.rem + extra + 1.;
        let row_end = move |n: usize| (n as f32 * pitch + 0.501).floor();
        let scrolls = ui.r(2.) + px(row_end(rows.len())) > max_h;
        let table = box_w - 2. * ui.rem - if scrolls { 10. } else { 0. };
        let cols = widths(&natural, table);
        let cell = |i: usize, right: bool| {
            div()
                .flex()
                .items_center()
                .flex_none()
                .w(px(cols[i]))
                .px(ui.r(0.5))
                .py(ui.r(0.5))
                .when(right, |d| d.justify_end())
        };

        let sort = self.sort;
        let heading = |i: usize, key: Option<Sort>, right: bool, cx: &mut Context<Self>| {
            let label = div().child(labels[i].clone());
            let label = match key {
                Some(k) => label
                    .id(SharedString::from(format!("usage-sort-{i}")))
                    .cursor_pointer()
                    .when(sort == k, |d| d.text_color(tk.foreground).underline())
                    .hover_if(sort != k, move |s| s.text_color(tk.foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sort = k;
                        cx.notify();
                    }))
                    .into_any_element(),
                None => label.into_any_element(),
            };
            cell(i, right).child(label)
        };
        let header = div()
            .flex()
            .border_b_1()
            .border_color(tk.border)
            .text(&ui, Size::Xs)
            .medium()
            .text_color(tk.muted_foreground)
            .child(heading(0, None, false, cx))
            .child(heading(1, None, false, cx))
            .child(heading(2, Some(Sort::Tokens), true, cx))
            .child(heading(3, Some(Sort::Ms), true, cx))
            .child(heading(4, None, false, cx))
            .child(heading(5, Some(Sort::At), true, cx));
        let count = rows.len();
        let body = rows.into_iter().enumerate().map(|(n, s)| {
            div()
                .id(SharedString::from(format!("usage-row-{n}")))
                .flex()
                .h(px(row_end(n + 1) - row_end(n) - if n + 1 < count { 0. } else { 1. }))
                .when(n + 1 < count, |d| d.border_b_1().border_color(tk.border))
                .child(
                    cell(0, false).child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui.r(0.375))
                            .child(agent_mark(s.agent, ui.r(0.875), tk.foreground))
                            .child(s.session.clone()),
                    ),
                )
                .child(
                    cell(1, false).child(
                        div()
                            .mono(&ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .child(config_text(&ui, s)),
                    ),
                )
                .child(
                    cell(2, true)
                        .id(("usage-tokens", n))
                        .tip(detail_text(&ui, s))
                        .child(tokens_text(&ui, s))
                        .font_features(fonts::tabular()),
                )
                .child(
                    cell(3, true)
                        .child(time_text(&ui, s.ms))
                        .font_features(fonts::tabular()),
                )
                .child(
                    cell(4, false).child(
                        div()
                            .when_some(outcome_tone(&tk, s.outcome), |d, c| d.text_color(c))
                            .child(outcome_text(&ui, s.outcome)),
                    ),
                )
                .child(
                    cell(5, true)
                        .text_color(tk.muted_foreground)
                        .font_features(fonts::tabular())
                        .child(format::time(ui.locale, s.at)),
                )
        });
        dialog.child(
            div()
                .flex()
                .flex_col()
                .max_h(max_h)
                .overflow_hidden()
                .text(&ui, Size::Sm)
                .child(ScrollY::new(&ui, "usage-table", div().child(header).children(body))),
        )
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::widths;

    #[test]
    fn spare_width_is_shared_by_each_column_s_own_width() {
        let w = widths(&[100., 300.], 800.);
        assert_eq!(w, [200., 600.]);
        // A table wider than its box keeps each column's own width.
        assert_eq!(widths(&[100., 300.], 300.), [100., 300.]);
    }
}
