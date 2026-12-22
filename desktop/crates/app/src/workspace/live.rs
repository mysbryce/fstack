//! The cards of the sessions working now: `LiveCard`, `Brewing`, `Typing`, `HealthChip` and `HealthDetails` of feed.tsx.

use super::feed::{Rows, Who, chevron, flip, plain, reply_card};
use super::format;
use super::markdown::md;
use super::measure::{Face, widest};
use crate::fonts;
use crate::ui::{ScrollY, Size, Tip, Tw, Ui, icon};
use fstack_core::{Health, HealthState, Param, Session};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;

/// `m:ss` since a turn began.
fn elapsed(now: u64, since: u64) -> String {
    let s = now.saturating_sub(since) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The last `n` characters, with an ellipsis where the text was cut.
fn tail(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count > n {
        format!("…{}", s.chars().skip(count - n).collect::<String>())
    } else {
        s.to_owned()
    }
}

/// A looping CSS animation: `f` draws the element at a point `0..1` of the cycle. The test scheduler would never go
/// idle with a frame always requested, so a test sees the first point.
pub(super) fn looping<E: IntoElement + 'static>(
    el: E,
    id: &'static str,
    ms: u64,
    f: impl Fn(E, f32) -> E + 'static,
) -> AnyElement {
    #[cfg(not(test))]
    return el
        .with_animation(id, Animation::new(Duration::from_millis(ms)).repeat(), f)
        .into_any_element();
    #[cfg(test)]
    {
        let _ = (id, ms, Duration::ZERO);
        f(el, 0.).into_any_element()
    }
}

/// `run-line`: a hairline across the top of a card, with a bar sweeping along it.
pub fn run_line(ui: &Ui) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top_0()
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
            "run-line",
            1600,
            |bar, t| bar.left(relative(-0.25 + 1.25 * t)),
        ))
}

fn elapsed_text(ui: &Ui, now: u64, since: u64) -> Div {
    div()
        .font_features(fonts::tabular())
        .child(elapsed(now, since))
        .text(ui, Size::Xs)
}

/// Three dots that rise in turn while an agent thinks before it writes.
fn dots(ui: &Ui) -> Div {
    let size = 0.32 * ui.rem * 0.75;
    div()
        .flex()
        .items_center()
        .gap(ui.r(0.2 * 0.75))
        .children((0..3).map(|i| {
            looping(
                div()
                    .size(px(size))
                    .rounded_full()
                    .bg(ui.tk.muted_foreground)
                    .opacity(0.35),
                ["dot-0", "dot-1", "dot-2"][i],
                1100,
                move |dot, t| {
                    let t = (t + 1. - 0.15 * i as f32 / 1.1).fract();
                    // Up to full at 30% of the cycle, back by 60%.
                    let lift = if t < 0.3 {
                        t / 0.3
                    } else if t < 0.6 {
                        1. - (t - 0.3) / 0.3
                    } else {
                        0.
                    };
                    dot.opacity(0.35 + 0.65 * lift)
                },
            )
        }))
}

/// Shown while an agent works but has not written its answer yet.
fn brewing(ui: &Ui, since: u64, now: u64) -> Div {
    let words = plain(ui, "feed.brewing");
    let words: Vec<&str> = words.split('|').collect();
    let word = words[(now.saturating_sub(since) / 2800) as usize % words.len()].to_owned();
    div()
        .flex()
        .items_center()
        .gap(ui.r(0.5))
        .child(dots(ui))
        .child(div().text_color(ui.tk.foreground).child(word))
        .child(elapsed_text(ui, now, since))
}

fn typing(ui: &Ui, since: u64, now: u64) -> Div {
    div()
        .flex()
        .items_center()
        .gap(ui.r(0.5))
        .child(looping(
            div().size(ui.r(0.375)).rounded_full().bg(ui.tk.muted_foreground),
            "typing",
            1200,
            |dot, t| dot.opacity(1. - 0.75 * (std::f32::consts::PI * t).sin()),
        ))
        .child(ui.t("feed.typing"))
        .child(elapsed_text(ui, now, since))
}

fn health_icon(state: HealthState) -> &'static str {
    match state {
        HealthState::Quiet => "hourglass",
        HealthState::Busy => "cpu",
        HealthState::Waiting => "circle-question-mark",
        HealthState::Stalled => "triangle-exclamation-point",
    }
}

fn health_word(state: HealthState) -> &'static str {
    match state {
        HealthState::Quiet => "health.quiet",
        HealthState::Busy => "health.busy",
        HealthState::Waiting => "health.waiting",
        HealthState::Stalled => "health.stalled",
    }
}

fn health_title(state: HealthState) -> &'static str {
    match state {
        HealthState::Quiet => "health.quietTitle",
        HealthState::Busy => "health.busyTitle",
        HealthState::Waiting => "health.waitingTitle",
        HealthState::Stalled => "health.stalledTitle",
    }
}

fn loud(state: HealthState) -> bool {
    matches!(state, HealthState::Waiting | HealthState::Stalled)
}

/// How a CLI that has gone quiet looks from outside. Waiting and stalled stand out: they may need the user.
fn health_chip(ui: &Ui, health: &Health) -> Stateful<Div> {
    let tk = ui.tk;
    let color = if loud(health.state) {
        tk.warn
    } else {
        tk.muted_foreground
    };
    div()
        .id("health-chip")
        .debug_selector({
            let state = health.state;
            move || format!("{state:?}-chip")
        })
        .tip(ui.t(health_title(health.state)))
        .flex()
        .items_center()
        .gap(ui.r(0.25))
        .rounded_full()
        .border_1()
        .border_color(if loud(health.state) { tk.warn } else { tk.border })
        .when(loud(health.state), |d| d.bg(tk.warn.opacity(0.1)).semibold())
        .text_color(color)
        .px(ui.r(0.5))
        .py(ui.r(0.125))
        .text_size(rems(0.6875))
        .child(icon(health_icon(health.state), ui.r(0.75), color))
        .child(ui.t(health_word(health.state)))
}

/// The line that opens a `<details>`: an arrow and a label, as wide as its words.
fn fold(ui: &Ui, id: String, open: &Entity<bool>, is_open: bool, label: SharedString) -> Div {
    let tk = ui.tk;
    div().flex().child(
        div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .gap(ui.r(0.375))
            .text(ui, Size::Xs)
            .text_color(tk.muted_foreground)
            .cursor_pointer()
            .hover(move |s| s.text_color(tk.foreground))
            .on_click(flip(open))
            .child(chevron(ui, is_open, tk.muted_foreground))
            .child(label),
    )
}

/// A `max-h-* overflow-auto` box: its content scrolls past `max` rem.
fn capped(ui: &Ui, id: &str, max: f32, content: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .max_h(ui.r(max))
        .overflow_hidden()
        .child(ScrollY::new(ui, SharedString::from(id.to_owned()), content))
}

fn health_details(ui: &Rows, name: &str, health: &Health, now: u64, window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let open = ui.follow(window, cx, format!("health-{name}"), loud(health.state));
    let is_open = *open.read(cx);
    let labels = ["health.lastOutput", "health.cpu", "health.checked"];
    let wide = widest(window, labels.iter().map(|k| plain(ui, k)), Face::Sans, 0.75 * ui.rem);
    let cpu = match health.cpu {
        Some(cpu) => format!("{}%", (cpu * 100.).round()),
        None => plain(ui, "health.cpuUnknown"),
    };
    let row = |key: &str, value: Div| {
        div()
            .flex()
            .gap(ui.r(1.))
            .child(
                div()
                    .flex_none()
                    .w(px(wide))
                    .text_color(tk.muted_foreground)
                    .child(ui.t(key)),
            )
            .child(value)
    };
    let output = health.output.trim();
    div()
        .text(ui, Size::Sm)
        .child(fold(
            ui,
            format!("health-{name}-summary"),
            &open,
            is_open,
            ui.t("health.details"),
        ))
        .when(is_open, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.75))
                    .mt(ui.r(0.5))
                    .border_l_2()
                    .border_color(tk.border)
                    .pl(ui.r(0.75))
                    .text(ui, Size::Xs)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(ui.r(0.25))
                            .child(row("health.lastOutput", elapsed_text(ui, now, health.last_output_at)))
                            .child(row("health.cpu", div().font_features(fonts::tabular()).child(cpu)))
                            .child(row(
                                "health.checked",
                                div()
                                    .font_features(fonts::tabular())
                                    .child(format::time(ui.locale, health.checked_at)),
                            )),
                    )
                    .when(!health.procs.is_empty(), |d| {
                        d.child(
                            div()
                                .child(
                                    div()
                                        .mb(ui.r(0.25))
                                        .text_color(tk.muted_foreground)
                                        .child(ui.tp("health.procs", &[("n", Param::from(health.procs.len() as u64))])),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(ui.r(0.125))
                                        .children(health.procs.iter().map(|p| {
                                            div()
                                                .id(("health-proc", p.pid as usize))
                                                .tip(p.cmd.clone())
                                                .flex()
                                                .gap(ui.r(0.25))
                                                .truncate()
                                                .mono(ui, Size::Rem(0.6875))
                                                // The page's mono takes the `text-xs` leading (4/3) around it, not its own 1.6.
                                                .line_height(relative(4. / 3.))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_color(tk.muted_foreground)
                                                        .font_features(fonts::tabular())
                                                        .child(p.pid.to_string()),
                                                )
                                                .child(if p.cmd.is_empty() {
                                                    p.name.clone()
                                                } else {
                                                    p.cmd.clone()
                                                })
                                        })),
                                ),
                        )
                    })
                    .when(!output.is_empty(), |d| {
                        d.child(
                            div()
                                .child(
                                    div()
                                        .mb(ui.r(0.25))
                                        .text_color(tk.muted_foreground)
                                        .child(ui.t("health.output")),
                                )
                                .child(capped(
                                    ui,
                                    &format!("health-{name}-output"),
                                    10.,
                                    div()
                                        .rounded(ui.radius(1.))
                                        .bg(tk.muted)
                                        .p(ui.r(0.5))
                                        .mono(ui, Size::Rem(0.6875))
                                        // The page's mono takes the `text-xs` leading (4/3) around it, not its own 1.6.
                                        .line_height(relative(4. / 3.))
                                        .child(output.to_owned()),
                                )),
                        )
                    }),
            )
        })
}

/// A session that is working right now: what it is thinking, its latest tool, then its answer as it streams.
#[allow(clippy::too_many_arguments)]
pub fn live_card(
    ui: &Rows,
    session: &Session,
    who: Option<Who>,
    draft: Option<&str>,
    thinking: Option<&str>,
    health: Option<&Health>,
    tool: Option<&str>,
    now: u64,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let tk = ui.tk;
    let since = session.started_at.unwrap_or(now);
    let name = &session.name;
    let meta = div()
        .flex()
        .items_center()
        .gap(ui.r(0.75))
        .child(if draft.is_some() {
            typing(ui, since, now)
        } else {
            brewing(ui, since, now)
        })
        .children(health.map(|h| health_chip(ui, h)));
    let thoughts = thinking.map(|text| {
        let open = ui.follow(window, cx, format!("thoughts-{name}"), draft.is_none());
        let is_open = *open.read(cx);
        div()
            .text(ui, Size::Sm)
            .child(fold(
                ui,
                format!("thoughts-{name}-summary"),
                &open,
                is_open,
                ui.t("feed.thoughts"),
            ))
            .when(is_open, |d| {
                d.child(
                    div().mt(ui.r(0.5)).child(capped(
                        ui,
                        &format!("thoughts-{name}-text"),
                        10.,
                        div()
                            .border_l_2()
                            .border_color(tk.border)
                            .pl(ui.r(0.75))
                            .line_height(relative(1.625))
                            .text_color(tk.muted_foreground)
                            .italic()
                            .child(tail(text, 1200)),
                    )),
                )
            })
    });
    let latest = tool.filter(|_| draft.is_none()).map(|tool| {
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(ui.r(0.5))
            .text(ui, Size::Xs)
            .text_color(tk.muted_foreground)
            .child(icon("wrench", ui.r(0.875), tk.muted_foreground))
            .child(div().flex_none().child(ui.t("feed.latest")))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .mono(ui, Size::Rem(0.6875))
                    // The page's mono takes the `text-xs` leading (4/3) around it, not its own 1.6.
                    .line_height(relative(4. / 3.))
                    .child(tool.to_owned()),
            )
    });
    let answer = draft.map(|d| {
        div()
            .text_color(tk.muted_foreground)
            .child(md(ui, format!("live-{name}"), &tail(d, 1500)))
    });
    let details = health.map(|h| health_details(ui, name, h, now, window, cx));
    let body = div()
        .flex()
        .flex_col()
        .gap(ui.r(0.75))
        .children(thoughts)
        .children(latest)
        .children(answer)
        .children(details);
    reply_card(ui, name, who, true, meta, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute: the built-in one is named again so it wins.
    use core::prelude::v1::test;

    #[test]
    fn elapsed_reads_minutes_and_padded_seconds() {
        assert_eq!(elapsed(5_000, 0), "0:05");
        assert_eq!(elapsed(125_000, 0), "2:05");
        // A clock that ran behind the server's shows zero, not a wrapped number.
        assert_eq!(elapsed(0, 9_000), "0:00");
    }

    #[test]
    fn a_long_text_keeps_its_tail() {
        assert_eq!(tail("abc", 5), "abc");
        assert_eq!(tail("abcdef", 3), "…def");
        assert_eq!(tail("สวัสดี", 2), "…ดี");
    }

    #[test]
    fn each_health_state_has_a_title_for_the_chip() {
        for state in [
            HealthState::Quiet,
            HealthState::Busy,
            HealthState::Waiting,
            HealthState::Stalled,
        ] {
            let key = health_title(state);
            assert_ne!(fstack_core::translate(fstack_core::Locale::En, key, None), key);
        }
    }
}
