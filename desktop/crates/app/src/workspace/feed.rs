//! `components/feed/feed.tsx`: the history as turns of cards, then the cards of the sessions working now.

use super::format;
use super::live::{self, live_card};
use super::markdown::md;
use super::measure::{Face, text_width, widest};
use super::usage::{turn_meta, turn_text};
use crate::fonts;
use crate::thai::breakable;
use crate::ui::{ScrollY, Size, Tw, Ui, icon, ring_shadow};
use fstack_agents::protocol::report_text;
use fstack_core::{AgentKind, LogEntry, LogKind, Param, Report, ReportStatus, Session, SessionStatus, WorkspaceState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;

/// Who a name in the log is: a session on one of the CLIs, the user, or the app itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who {
    User,
    App,
    Agent { agent: AgentKind, lead: bool },
}

impl Who {
    pub fn find(sessions: &[Session], name: &str) -> Option<Who> {
        match name {
            "user" => Some(Who::User),
            "app" => Some(Who::App),
            _ => sessions.iter().find(|s| s.name == name).map(|s| Who::Agent {
                agent: s.agent,
                lead: s.role == fstack_core::Role::Orchestrator,
            }),
        }
    }

    pub fn lead(self) -> bool {
        matches!(self, Who::Agent { lead: true, .. })
    }

    /// `AgentMark`: a CLI's logo, a hollow circle for the user, a bar for the app.
    pub fn mark(self, size: Pixels, color: Hsla) -> Svg {
        match self {
            Who::User => icon("agent-user", size, color),
            Who::App => icon("agent-app", size, color),
            Who::Agent { agent, .. } => crate::ui::agent_mark(agent, size, color),
        }
    }
}

enum Item<'a> {
    Entry { entry: &'a LogEntry, sent_to: Vec<&'a str> },
    Tools { id: u64, entries: Vec<&'a LogEntry> },
}

struct Turn<'a> {
    id: u64,
    at: u64,
    items: Vec<Item<'a>>,
}

/// A turn starts at each message from the user. A worker's reply and its forward to the sender become one item.
fn build_turns<'a>(entries: &[&'a LogEntry]) -> Vec<Turn<'a>> {
    let mut turns: Vec<Turn> = Vec::new();
    let mut answered = false;
    // Replies by sender and text, to match the forward that carries the same words.
    let mut replies: HashMap<String, (usize, usize)> = HashMap::new();
    for &e in entries {
        let from_user = e.kind == LogKind::Message && e.from == "user";
        if turns.is_empty() || (from_user && answered) {
            turns.push(Turn {
                id: e.id,
                at: e.at,
                items: Vec::new(),
            });
            answered = false;
        }
        answered |= !from_user;
        let at = turns.len() - 1;
        let turn = &mut turns[at];
        if e.kind == LogKind::Activity {
            match turn.items.last_mut() {
                Some(Item::Tools { entries, .. }) => entries.push(e),
                _ => turn.items.push(Item::Tools {
                    id: e.id,
                    entries: vec![e],
                }),
            }
            continue;
        }
        // A worker's sessions get its report, not its whole reply, so the forward is matched on the report.
        let said = match (&e.kind, &e.report) {
            (LogKind::Reply, Some(report)) => report_text(report),
            _ => e.text.clone(),
        };
        let key = format!("{}\n{said}", e.from);
        if e.kind == LogKind::Message
            && !from_user
            && let Some(&(t, i)) = replies.get(&key)
        {
            if let Item::Entry { sent_to, .. } = &mut turns[t].items[i] {
                sent_to.push(e.to.as_deref().unwrap_or(""));
            }
            continue;
        }
        if e.kind == LogKind::Reply {
            replies.insert(key, (at, turn.items.len()));
        }
        turn.items.push(Item::Entry {
            entry: e,
            sent_to: Vec::new(),
        });
    }
    turns
}

/// What a `<details>` keeps: whether it is open.
pub fn open_state(window: &mut Window, cx: &mut App, key: String, initial: bool) -> Entity<bool> {
    window.use_keyed_state(SharedString::from(key), cx, move |_, _| initial)
}

pub fn flip(open: &Entity<bool>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let open = open.clone();
    move |_, _, cx| {
        open.update(cx, |o, cx| {
            *o = !*o;
            cx.notify();
        })
    }
}

/// `ChevronRight` that turns a quarter when its `<details>` is open (`group-open:rotate-90`).
pub fn chevron(ui: &Ui, open: bool, color: Hsla) -> Svg {
    icon("chevron-right", ui.r(0.875), color).with_transformation(Transformation::rotate(percentage(if open {
        0.25
    } else {
        0.
    })))
}

/// `shadow-sm`.
pub fn shadow_sm() -> Vec<BoxShadow> {
    let soft = |blur: f32, spread: f32| BoxShadow {
        color: hsla(0., 0., 0., 0.1),
        offset: point(px(0.), px(1.)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    vec![soft(3., 0.), soft(2., -1.)]
}

/// The text with its Thai words made breakable, as `Ui::t` gives it.
fn text(s: &str) -> SharedString {
    breakable(s).into_owned().into()
}

fn display_name(ui: &Ui, name: &str) -> SharedString {
    match name {
        "user" => ui.t("common.you"),
        "app" => ui.t("common.app"),
        _ => text(name),
    }
}

/// Caps tall content with a fade; the full text is one click away.
pub fn collapsible(
    ui: &Ui,
    key: &str,
    fade: Hsla,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let tk = ui.tk;
    let open = open_state(window, cx, format!("{key}-open"), false);
    let tall = open_state(window, cx, format!("{key}-tall"), false);
    let (is_open, is_tall) = (*open.read(cx), *tall.read(cx));
    let limit = 26. * ui.rem;
    let clip = div()
        .relative()
        .when(!is_open, |d| d.max_h(px(limit)).overflow_hidden())
        .on_children_prepainted({
            let tall = tall.clone();
            move |bounds, window, cx| {
                if is_open {
                    return;
                }
                let Some(inner) = bounds.first() else { return };
                let height: f32 = inner.size.height.into();
                let now = height > limit + 8.;
                if tall.update(cx, |t, _| std::mem::replace(t, now)) != now {
                    window.refresh();
                }
            }
        })
        .child(div().child(content))
        .when(!is_open && is_tall, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(relative(0.25))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(fade.opacity(0.), 0.),
                        linear_color_stop(fade, 1.),
                    )),
            )
        });
    div().child(clip).when(is_tall, |d| {
        // In a row, so the button is as wide as its words.
        d.child(
            div().flex().mt(ui.r(0.5)).child(
                div()
                    .id(SharedString::from(format!("{key}-toggle")))
                    .flex()
                    .rounded_full()
                    .border_1()
                    .border_color(tk.border)
                    .bg(tk.background)
                    .px(ui.r(0.75))
                    .py(ui.r(0.25))
                    .text(ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(tk.foreground))
                    .on_click(flip(&open))
                    .child(ui.t(if is_open { "feed.collapse" } else { "feed.showAll" })),
            ),
        )
    })
}

/// The card of one session's words: its avatar and name above, what it used on the right, then the body.
pub fn reply_card(
    ui: &Ui,
    name: &str,
    who: Option<Who>,
    live: bool,
    meta: impl IntoElement,
    body: impl IntoElement,
) -> Div {
    let tk = ui.tk;
    let lead = who.is_some_and(Who::lead);
    let avatar = who.map(|who| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ui.r(1.75))
            .rounded_full()
            .bg(tk.muted)
            // `ring-[1.5px] ring-foreground ring-offset-2 ring-offset-background`: as in CSS, the first shadow is on top.
            .when(lead, |d| {
                d.shadow(vec![ring_shadow(2., tk.background), ring_shadow(3.5, tk.foreground)])
            })
            .child(who.mark(ui.r(1.), tk.foreground))
    });
    let cli = match who {
        Some(Who::Agent { agent, .. }) => Some(crate::ui::agent_name(agent)),
        _ => None,
    };
    div()
        .relative()
        .overflow_hidden()
        .rounded(ui.radius(1.8))
        .border_1()
        .border_color(tk.border)
        .px(ui.r(1.25))
        .pt(ui.r(1.))
        .pb(ui.r(1.25))
        .bg(if lead { tk.background } else { tk.surface })
        .when(lead, |d| d.shadow(shadow_sm()))
        .when(live, |d| d.child(live::run_line(ui)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui.r(0.625))
                .mb(ui.r(0.75))
                .children(avatar)
                .child(div().text(ui, Size::Sm).semibold().child(text(name)))
                .children(cli.map(|c| div().text(ui, Size::Xs).text_color(tk.muted_foreground).child(c)))
                .child(
                    div()
                        .ml_auto()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(ui.r(0.5))
                        .text(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .font_features(fonts::tabular())
                        .child(meta),
                ),
        )
        .child(body)
}

/// A worker's terse report, in the reader's language: agents write it for each other, the app labels it for people.
fn report_view(ui: &Ui, report: &Report, window: &Window) -> Div {
    let tk = ui.tk;
    let loud = matches!(report.status, ReportStatus::Blocked | ReportStatus::Failed);
    let (key, border, bg, color) = match report.status {
        ReportStatus::Done => ("report.done", tk.ok.opacity(0.4), tk.ok.opacity(0.1), tk.ok),
        ReportStatus::Partial => ("report.partial", tk.warn.opacity(0.4), tk.warn.opacity(0.1), tk.warn),
        ReportStatus::Blocked => ("report.blocked", tk.warn, tk.warn.opacity(0.1), tk.warn),
        ReportStatus::Failed => ("report.failed", tk.bad, tk.bad.opacity(0.1), tk.bad),
    };
    // `key: value` lines of a known field are labelled; any other line is free text across both columns.
    let lines: Vec<(Option<&str>, &str)> = report
        .body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let field = l.split_once(':').and_then(|(k, v)| {
                let k = k.trim_end().to_ascii_lowercase();
                ReportStatus::FIELDS
                    .iter()
                    .find(|f| **f == k)
                    .map(|f| (*f, v.trim_start()))
            });
            match field {
                Some((k, v)) => (Some(k), v),
                None => (None, l),
            }
        })
        .collect();
    let label = |field: &str| ui.t(&format!("report.field.{field}"));
    // The label column is as wide as its widest label (`grid-cols-[auto_1fr]`).
    let wide = widest(
        window,
        lines
            .iter()
            .filter_map(|(k, _)| *k)
            .map(|k| plain(ui, &format!("report.field.{k}"))),
        Face::Sans,
        0.875 * ui.rem,
    );
    div()
        .flex()
        .flex_col()
        .gap(ui.r(0.625))
        .child(
            div().flex().child(
                div()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .text_color(color)
                    .px(ui.r(0.625))
                    .py(ui.r(0.125))
                    .text(ui, Size::Xs)
                    .when(loud, |d| d.semibold())
                    .child(ui.t(key)),
            ),
        )
        .when(!lines.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.375))
                    .text(ui, Size::Sm)
                    .children(lines.into_iter().map(|(field, value)| {
                        match field {
                            Some(field) => div()
                                .flex()
                                .gap(ui.r(1.))
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(wide))
                                        .text_color(tk.muted_foreground)
                                        .child(label(field)),
                                )
                                .child(div().flex_1().min_w_0().child(text(value))),
                            None => div().min_w_0().child(text(value)),
                        }
                    })),
            )
        })
}

/// A locale text as it is measured: without the break marks `Ui::t` adds in Thai.
pub fn plain(ui: &Ui, key: &str) -> String {
    fstack_core::translate(ui.locale, key, None)
}

/// A run of tool calls, folded to one line.
fn tools(ui: &Ui, id: u64, entries: &[&LogEntry], window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let open = open_state(window, cx, format!("tools-{id}"), false);
    let is_open = *open.read(cx);
    let mut names: Vec<&str> = Vec::new();
    for e in entries {
        if !names.contains(&e.from.as_str()) {
            names.push(&e.from);
        }
    }
    let said = ui.tp(
        "feed.tools",
        &[
            ("names", Param::from(names.join(", "))),
            ("count", Param::from(entries.len() as u64)),
        ],
    );
    let last = entries.last().map(|e| e.text.clone()).unwrap_or_default();
    div()
        .text(ui, Size::Xs)
        .text_color(tk.muted_foreground)
        .child(
            div()
                .id(SharedString::from(format!("tools-{id}-summary")))
                .flex()
                .items_center()
                .gap(ui.r(0.5))
                .rounded(ui.radius(1.))
                .px(ui.r(0.5))
                .py(ui.r(0.375))
                .cursor_pointer()
                .hover(move |s| s.bg(tk.accent).text_color(tk.foreground))
                .on_click(flip(&open))
                .child(chevron(ui, is_open, tk.muted_foreground))
                .child(icon("wrench", ui.r(0.875), tk.muted_foreground))
                .child(div().flex_none().child(said))
                .when(!is_open, |d| {
                    d.child(div().min_w_0().truncate().mono(ui, Size::Rem(0.6875)).child(last))
                }),
        )
        .when(is_open, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.375))
                    .mt(ui.r(0.25))
                    .ml(ui.r(1.15))
                    .py(ui.r(0.25))
                    .pl(ui.r(1.))
                    .border_l_1()
                    .border_color(tk.border)
                    .children(entries.iter().map(|e| {
                        div()
                            .flex()
                            .gap(ui.r(0.5))
                            .child(div().flex_none().child(text(&e.from)))
                            .child(div().min_w_0().mono(ui, Size::Rem(0.6875)).child(e.text.clone()))
                    })),
            )
        })
}

/// The notices that need the user's eye: red when something failed, amber when work waits or slows down.
fn notice_tone(ui: &Ui, key: &str) -> Option<Hsla> {
    let tk = ui.tk;
    match key {
        "note.failed" | "note.disabled" | "note.protocolError" => Some(tk.bad),
        "note.retry" | "note.fallback" | "note.toFallback" | "note.limited" | "note.allLimited" | "note.budgetWarn"
        | "note.budgetPause" | "note.autoPause" | "note.protocolPause" | "note.waiting" | "note.stalled" => {
            Some(tk.warn)
        }
        "note.reviewWaiting" => Some(tk.info),
        "note.reviewApproved" | "note.primary" => Some(tk.ok),
        _ => None,
    }
}

fn notice(ui: &Ui, e: &LogEntry) -> Div {
    let tk = ui.tk;
    let tone = e.key.as_deref().and_then(|k| notice_tone(ui, k));
    let said = match &e.key {
        Some(key) => breakable(&fstack_core::translate(ui.locale, key, e.params.as_ref())).into_owned(),
        None => breakable(&e.text).into_owned(),
    };
    div().flex().justify_center().child(
        div()
            .max_w(relative(0.9))
            .rounded(ui.radius(1.8))
            .bg(tone.map_or(tk.muted, |c| c.opacity(0.1)))
            .text_color(tone.unwrap_or(tk.muted_foreground))
            .px(ui.r(0.875))
            .py(ui.r(0.375))
            .text_center()
            .text(ui, Size::Xs)
            .line_height(relative(1.625))
            .child(said)
            .children(
                e.stat
                    .as_ref()
                    .map(|stat| div().child(turn_meta(ui, stat)).font_features(fonts::tabular())),
            ),
    )
}

fn user_message(ui: &Ui, e: &LogEntry, sessions: &[Session], window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let to = e.to.as_deref().unwrap_or("");
    let bubble = collapsible(
        ui,
        &format!("msg-{}", e.id),
        tk.muted,
        div().child(text(&e.text)),
        window,
        cx,
    )
    .rounded(ui.radius(1.8))
    .rounded_br(ui.radius(0.8))
    .bg(tk.muted)
    .px(ui.r(1.))
    .py(ui.r(0.625))
    .text_size(rems(0.9375))
    .line_height(relative(1.625))
    .font_family(fonts::sans(0.9375 * ui.rem));
    div().flex().justify_end().child(
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(ui.r(0.25))
            .max_w(relative(0.8))
            .child(bubble)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.375))
                    .px(ui.r(0.25))
                    .text(ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .when(to != "orchestrator", |d| {
                        d.child(ui.t("feed.to"))
                            .children(Who::find(sessions, to).map(|w| w.mark(ui.r(0.875), tk.muted_foreground)))
                            .child(text(to))
                    })
                    .child(
                        div()
                            .font_features(fonts::tabular())
                            .child(format::time(ui.locale, e.at)),
                    ),
            ),
    )
}

/// An agent-to-agent message, folded to one line.
fn handoff(ui: &Ui, e: &LogEntry, sessions: &[Session], window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let open = open_state(window, cx, format!("handoff-{}", e.id), false);
    let is_open = *open.read(cx);
    let to = e.to.as_deref().unwrap_or("");
    let mark = |name: &str| Who::find(sessions, name).map(|w| w.mark(ui.r(0.875), tk.muted_foreground));
    let first = e.text.lines().next().unwrap_or("").to_owned();
    let name = |n: &str| {
        div()
            .flex_none()
            .medium()
            .text_color(tk.foreground)
            .child(display_name(ui, n))
    };
    div()
        .rounded(ui.radius(1.4))
        .border_1()
        .border_color(tk.border)
        .text(ui, Size::Sm)
        .when(is_open, |d| d.bg(tk.surface))
        .child(
            div()
                .id(SharedString::from(format!("handoff-{}-summary", e.id)))
                .flex()
                .items_center()
                .gap(ui.r(0.375))
                .rounded(ui.radius(1.4))
                .px(ui.r(0.75))
                .py(ui.r(0.5))
                .text_color(tk.muted_foreground)
                .cursor_pointer()
                .hover(move |s| s.text_color(tk.foreground))
                .on_click(flip(&open))
                .child(chevron(ui, is_open, tk.muted_foreground))
                .children(mark(&e.from))
                .child(name(&e.from))
                .child(div().flex_none().child(ui.t("feed.handoff")))
                .children(mark(to))
                .child(name(to))
                .children(e.meta.as_ref().map(|meta| {
                    div()
                        .flex_none()
                        .rounded_full()
                        .bg(tk.muted)
                        .px(ui.r(0.5))
                        .py(ui.r(0.125))
                        .mono(ui, Size::Rem(0.6875))
                        // The page's chip takes the row's `text-sm` leading (1.25rem over 0.875rem), not the mono's.
                        .line_height(relative(20. / 14.))
                        .child(meta.clone())
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .pl(ui.r(0.25))
                        .when(is_open, |d| d.invisible())
                        .child(text(&first)),
                )
                .child(
                    div()
                        .flex_none()
                        .text(ui, Size::Xs)
                        .font_features(fonts::tabular())
                        .child(format::time(ui.locale, e.at)),
                ),
        )
        .when(is_open, |d| {
            d.child(
                div()
                    .border_t_1()
                    .border_color(tk.border)
                    .px(ui.r(1.))
                    .py(ui.r(0.75))
                    .child(md(ui, format!("md-{}", e.id), &e.text)),
            )
        })
}

// shortcut: the longest run between spaces, so Thai (no spaces) counts as one word, until a line-break source is wired in.
fn min_content(window: &Window, text: &str, size: f32) -> Pixels {
    let word = text
        .split_whitespace()
        .max_by_key(|w| w.chars().count())
        .unwrap_or_default();
    px(text_width(window, word, Face::Figures, 400., size))
}

fn reply(ui: &Ui, e: &LogEntry, sent_to: &[&str], sessions: &[Session], window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let found = Who::find(sessions, &e.from);
    // The CLI that wrote it, when known: the session may run another one now.
    let who = match (found, e.agent.or(e.stat.as_ref().map(|s| s.agent))) {
        (Some(Who::Agent { lead, .. }), Some(agent)) => Some(Who::Agent { agent, lead }),
        (found, _) => found,
    };
    // The header's pieces wrap when the card is narrow, each down to its longest word, as flex items do in the page.
    let piece = |text: &str| div().min_w(min_content(window, text, 0.75 * ui.rem));
    let meta = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(ui.r(0.5))
        .when(!sent_to.is_empty(), |d| {
            let text = ui.tp("feed.sentTo", &[("names", Param::from(sent_to.join(", ")))]);
            d.child(piece(&text).child(text))
        })
        .children(
            e.stat
                .as_ref()
                .map(|stat| piece(&turn_text(ui, stat)).child(turn_meta(ui, stat))),
        )
        .child({
            let at = format::time(ui.locale, e.at);
            piece(&at).child(at)
        });
    let lead = who.is_some_and(Who::lead);
    let fade = if lead { tk.background } else { tk.surface };
    let md = md(ui, format!("md-{}", e.id), &e.text);
    let words = (!e.text.is_empty()).then(|| {
        if lead {
            md.into_any_element()
        } else {
            // Worker output is capped; the orchestrator's answer is what the user came for.
            collapsible(ui, &format!("reply-{}", e.id), fade, md, window, cx).into_any_element()
        }
    });
    let body = div()
        .flex()
        .flex_col()
        .gap(ui.r(1.))
        .children(e.report.as_ref().map(|r| report_view(ui, r, window)))
        .children(words);
    reply_card(ui, &e.from, who, false, meta, body)
}

fn item(ui: &Ui, item: &Item, sessions: &[Session], window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    match item {
        Item::Tools { id, entries } => Some(tools(ui, *id, entries, window, cx).into_any_element()),
        Item::Entry { entry, sent_to } => match entry.kind {
            LogKind::Notice => Some(notice(ui, entry).into_any_element()),
            LogKind::Activity => None,
            LogKind::Reply => Some(reply(ui, entry, sent_to, sessions, window, cx).into_any_element()),
            LogKind::Message if entry.from == "user" => {
                Some(user_message(ui, entry, sessions, window, cx).into_any_element())
            }
            LogKind::Message => Some(handoff(ui, entry, sessions, window, cx).into_any_element()),
        },
    }
}

/// The entries the feed shows. A focused session keeps its own and what was sent to it, and the notices about it or
/// about the whole workspace (paused, budget).
fn shown<'a>(log: &'a [LogEntry], focus: Option<&str>) -> Vec<&'a LogEntry> {
    let Some(focus) = focus else {
        return log.iter().collect();
    };
    log.iter()
        .filter(|e| {
            let named = e.params.as_ref().and_then(|p| p.get("name"));
            e.from == focus
                || e.to.as_deref() == Some(focus)
                || (e.kind == LogKind::Notice
                    && match (&e.params, named) {
                        (None, _) | (Some(_), None) => true,
                        (Some(_), Some(Param::Str(name))) => name == focus,
                        _ => false,
                    })
        })
        .collect()
}

/// The sessions with a card of their own: the ones working, or with an answer streaming in.
pub fn live_sessions<'a>(state: &'a WorkspaceState, focus: Option<&str>) -> Vec<&'a Session> {
    state
        .sessions
        .iter()
        .filter(|s| {
            (s.status == SessionStatus::Running || state.drafts.contains_key(&s.name))
                && focus.is_none_or(|f| f == s.name)
        })
        .collect()
}

/// The feed: turns of cards, then a card for each session working now, in a column that sticks to the bottom.
pub fn feed(
    ui: &Ui,
    state: &WorkspaceState,
    focus: Option<&str>,
    now: u64,
    window: &mut Window,
    cx: &mut App,
) -> ScrollY {
    let tk = ui.tk;
    let entries = shown(&state.log, focus);
    let turns = build_turns(&entries);
    let live = live_sessions(state, focus);
    let sessions = &state.sessions;
    let empty = turns.is_empty() && live.is_empty();
    let tool = |s: &Session| -> Option<String> {
        let last = state.log.iter().rev().find(|e| e.from == s.name)?;
        (last.kind == LogKind::Activity && last.at >= s.started_at.unwrap_or(0)).then(|| last.text.clone())
    };
    let sections: Vec<AnyElement> = turns
        .iter()
        .enumerate()
        .map(|(i, turn)| {
            let items: Vec<AnyElement> = turn
                .items
                .iter()
                .filter_map(|it| item(ui, it, sessions, window, cx))
                .collect();
            let label = ui.tp("feed.turn", &[("n", Param::from(i as u64 + 1))]);
            let line = || div().h(px(1.)).flex_1().bg(tk.border);
            div()
                .flex()
                .flex_col()
                .gap(ui.r(0.75))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui.r(0.75))
                        .text(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .child(line())
                        .child(
                            div()
                                .rounded_full()
                                .border_1()
                                .border_color(tk.border)
                                .px(ui.r(0.625))
                                .py(ui.r(0.125))
                                .font_features(fonts::tabular())
                                .child(format!("{label}, {}", format::time(ui.locale, turn.at))),
                        )
                        .child(line()),
                )
                .children(items)
                .id(SharedString::from(format!("turn-{}", turn.id)))
                .into_any_element()
        })
        .collect();
    let cards: Vec<AnyElement> = live
        .iter()
        .map(|s| {
            let who = Who::find(sessions, &s.name);
            live_card(
                ui,
                s,
                who,
                state.drafts.get(&s.name).map(String::as_str),
                state.thinking.get(&s.name).map(String::as_str),
                state.health.get(&s.name),
                tool(s).as_deref(),
                now,
                window,
                cx,
            )
            .into_any_element()
        })
        .collect();
    let column = div()
        .flex()
        .flex_col()
        .gap(ui.r(2.5))
        .w_full()
        .max_w(ui.r(48.))
        .mx_auto()
        .px(ui.r(1.5))
        .py(ui.r(2.))
        .when(empty, |d| {
            d.child(
                div()
                    .py(ui.r(6.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .child(div().text(ui, Size::Lg).medium().child(match focus {
                        Some(name) => ui.tp("feed.emptyFocus", &[("name", Param::from(name))]),
                        None => ui.t("feed.empty"),
                    }))
                    .when(focus.is_none(), |d| {
                        d.child(
                            div()
                                .mt(ui.r(0.5))
                                .max_w(ui.r(28.))
                                .text(ui, Size::Sm)
                                .line_height(relative(1.625))
                                .text_color(tk.muted_foreground)
                                .child(ui.t("feed.emptyHint")),
                        )
                    }),
            )
        })
        .children(sections)
        .when(!cards.is_empty(), |d| {
            // A card follows the last turn at the turn's own gap, not the feed's.
            d.child(div().flex().flex_col().gap(ui.r(0.75)).mt(-ui.r(1.75)).children(cards))
        });
    ScrollY::new(ui, "feed", column).fill().pin_bottom()
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute: the built-in one is named again so it wins.
    use core::prelude::v1::test;

    fn entry(id: u64, kind: LogKind, from: &str, to: Option<&str>, text: &str) -> LogEntry {
        LogEntry {
            id,
            at: id * 1000,
            kind,
            from: from.into(),
            to: to.map(Into::into),
            agent: None,
            text: text.into(),
            meta: None,
            key: None,
            params: None,
            stat: None,
            report: None,
            handoff: None,
            unsent: None,
        }
    }

    fn turns_of(log: &[LogEntry]) -> Vec<Vec<String>> {
        let refs: Vec<&LogEntry> = log.iter().collect();
        build_turns(&refs)
            .iter()
            .map(|t| {
                t.items
                    .iter()
                    .map(|i| match i {
                        Item::Tools { entries, .. } => format!("tools{}", entries.len()),
                        Item::Entry { entry, sent_to } => format!("{}>{}", entry.id, sent_to.join("+")),
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_turn_starts_at_each_user_message_once_something_answered() {
        let log = [
            entry(1, LogKind::Message, "user", Some("orchestrator"), "a"),
            // Two messages in a row from the user stay in one turn: nobody answered the first.
            entry(2, LogKind::Message, "user", Some("orchestrator"), "b"),
            entry(3, LogKind::Reply, "orchestrator", None, "ok"),
            entry(4, LogKind::Message, "user", Some("orchestrator"), "c"),
        ];
        assert_eq!(turns_of(&log), [vec!["1>", "2>", "3>"], vec!["4>"]]);
    }

    #[test]
    fn a_reply_and_its_forward_are_one_item_and_tool_calls_group() {
        let log = [
            entry(1, LogKind::Message, "user", Some("alpha"), "go"),
            entry(2, LogKind::Activity, "alpha", None, "ls"),
            entry(3, LogKind::Activity, "alpha", None, "cat"),
            entry(4, LogKind::Reply, "alpha", None, "done"),
            entry(5, LogKind::Message, "alpha", Some("orchestrator"), "done"),
            entry(6, LogKind::Message, "alpha", Some("beta"), "done"),
        ];
        assert_eq!(turns_of(&log), [vec!["1>", "tools2", "4>orchestrator+beta"]]);
    }

    #[test]
    fn a_focus_keeps_its_own_notices_and_the_workspace_wide_ones() {
        let mut named = entry(3, LogKind::Notice, "app", None, "n");
        named.params = Some([("name".to_owned(), Param::from("alpha"))].into_iter().collect());
        let mut other = entry(4, LogKind::Notice, "app", None, "n");
        other.params = Some([("name".to_owned(), Param::from("beta"))].into_iter().collect());
        let log = [
            entry(1, LogKind::Reply, "alpha", None, "x"),
            entry(2, LogKind::Reply, "beta", None, "y"),
            named,
            other,
            entry(5, LogKind::Notice, "app", None, "all"),
        ];
        let ids: Vec<u64> = shown(&log, Some("alpha")).iter().map(|e| e.id).collect();
        assert_eq!(ids, [1, 3, 5]);
    }
}
