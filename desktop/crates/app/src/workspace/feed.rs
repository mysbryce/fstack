//! `components/feed/feed.tsx`: the history as turns of cards, then the cards of the sessions working now.
//!
//! The page keeps every card in the document and the browser paints what is on screen. GPUI would measure and lay out
//! every card on every frame (about 33 ms for 100 dense replies), so the feed is a virtual list: each turn's label, each
//! card and the cards of the working sessions are rows, and only the rows in view, and a little around them, are built.

use super::flow::Flow;
use super::format;
use super::live::{self, live_card};
use super::markdown::md;
use super::measure::{Face, text_width, widest};
use super::select::{self, CopySelection, Scope, Selectable, Selection};
use super::usage::{detail_text, turn_meta, turn_text};
use crate::fonts;
use crate::thai::breakable;
use crate::ui::{Bar, Lines, ScrollPresets, Size, Tip, Tw, Ui, icon};
use fstack_agents::protocol::report_text;
use fstack_core::{
    AgentKind, Health, Locale, LogEntry, LogKind, Param, Report, ReportStatus, Session, SessionStatus, WorkspaceState,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::rc::Rc;
use std::time::{Duration, Instant};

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

/// One thing in a turn: a card, or a run of tool calls folded to a line.
#[derive(Clone)]
enum Item {
    Entry { entry: Rc<LogEntry>, sent_to: Vec<String> },
    Tools { id: u64, entries: Vec<Rc<LogEntry>> },
}

struct Turn {
    id: u64,
    at: u64,
    items: Vec<Item>,
}

/// A turn starts at each message from the user. A worker's reply and its forward to the sender become one item.
fn build_turns(entries: &[Rc<LogEntry>]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    let mut answered = false;
    // Replies by sender and text, to match the forward that carries the same words.
    let mut replies: HashMap<String, (usize, usize)> = HashMap::new();
    for e in entries {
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
                Some(Item::Tools { entries, .. }) => entries.push(e.clone()),
                _ => turn.items.push(Item::Tools {
                    id: e.id,
                    entries: vec![e.clone()],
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
                sent_to.push(e.to.clone().unwrap_or_default());
            }
            continue;
        }
        if e.kind == LogKind::Reply {
            replies.insert(key, (at, turn.items.len()));
        }
        turn.items.push(Item::Entry {
            entry: e.clone(),
            sent_to: Vec::new(),
        });
    }
    turns
}

/// The folds of the feed, by name: a `<details>` is open or not.
type Toggles = Rc<RefCell<HashMap<String, Entity<bool>>>>;

/// What a row's builders need besides the window: the page's look, and the folds. The folds belong to the feed and not to
/// a row's element, which GPUI forgets once the row is not drawn for a frame, so a card that scrolled out of view comes
/// back as the reader left it.
#[derive(Clone)]
pub struct Rows {
    ui: Ui,
    toggles: Toggles,
    select: Selection,
}

impl Deref for Rows {
    type Target = Ui;

    fn deref(&self) -> &Ui {
        &self.ui
    }
}

impl Rows {
    /// The fold `key`, closed unless `initial` says it starts open. Opening or closing one draws the feed again.
    pub fn open(&self, window: &Window, cx: &mut App, key: String, initial: bool) -> Entity<bool> {
        if let Some(open) = self.toggles.borrow().get(&key) {
            return open.clone();
        }
        let open = cx.new(|_| initial);
        let view = window.current_view();
        cx.observe(&open, move |_, cx| cx.notify(view)).detach();
        self.toggles.borrow_mut().insert(key, open.clone());
        open
    }

    /// A fold the page sets with a prop (`<details open={...}>`): it takes `want` when that changes, and keeps the reader's
    /// click until then.
    pub fn follow(&self, window: &Window, cx: &mut App, key: String, want: bool) -> Entity<bool> {
        let open = self.open(window, cx, key.clone(), want);
        let was = self.open(window, cx, format!("{key}-want"), want);
        if was.update(cx, |was, _| std::mem::replace(was, want)) != want {
            open.update(cx, |open, _| *open = want);
        }
        open
    }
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
pub fn text(s: &str) -> SharedString {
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
    ui: &Rows,
    key: &str,
    fade: Hsla,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let tk = ui.tk;
    let open = ui.open(window, cx, format!("{key}-open"), false);
    let tall = ui.open(window, cx, format!("{key}-tall"), false);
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
    let mut down = ui.steps();
    let (above, head, under) = (down.next(1.), down.next(1.75), down.next(0.75));
    let lead = who.is_some_and(Who::lead);
    let avatar = who.map(|who| crate::ui::avatar::avatar(ui, ui.r(1.75), lead, who.mark(ui.r(1.), tk.foreground)));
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
        .pt(above)
        .pb(ui.r(1.25))
        .bg(if lead { tk.background } else { tk.surface })
        .when(lead, |d| d.shadow(shadow_sm()))
        .when(live, |d| d.child(live::run_line(ui)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui.r(0.625))
                .min_h(head)
                .mb(under)
                .children(avatar)
                .child(
                    div()
                        .text(ui, Size::Sm)
                        .line_height(ui.whole_line(Size::Sm))
                        .semibold()
                        .child(text(name)),
                )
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
fn tools(ui: &Rows, id: u64, entries: &[Rc<LogEntry>], window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let open = ui.open(window, cx, format!("tools-{id}"), false);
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
    let (above, below) = ui.pad_y(0.375, Size::Xs);
    let mut across = ui.steps();
    let (pad, arrow, gap, wrench, next) = (
        across.next(0.5),
        across.next(0.875),
        across.next(0.5),
        across.next(0.875),
        across.next(0.5),
    );
    div()
        .text(ui, Size::Xs)
        .text_color(tk.muted_foreground)
        .child(
            div()
                .id(SharedString::from(format!("tools-{id}-summary")))
                .flex()
                .items_center()
                .gap(next)
                .rounded(ui.radius(1.))
                .px(pad)
                .pt(above)
                .pb(below)
                .cursor_pointer()
                .hover(move |s| s.bg(tk.accent).text_color(tk.foreground))
                .on_click(flip(&open))
                .child(chevron(ui, is_open, tk.muted_foreground).size(arrow))
                .child(icon("wrench", wrench, tk.muted_foreground).ml(gap - next))
                .child(div().flex_none().child(said))
                .when(!is_open, |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .mono(ui, Size::Rem(0.6875))
                            // The page's mono takes the summary's `text-xs` leading (4/3), not its own 1.6.
                            .line_height(relative(4. / 3.))
                            .child(last),
                    )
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
                            .child(
                                div()
                                    .min_w_0()
                                    .mono(ui, Size::Rem(0.6875))
                                    .line_height(relative(4. / 3.))
                                    .child(e.text.clone()),
                            )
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
    let page = 0.75 * 1.625 * ui.rem;
    let (above, below) = ui.pad_line(0.375, page, px(page.round()));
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
            .pt(above)
            .pb(below)
            .text_center()
            .relaxed(ui)
            .child(Selectable::new(&tk, said).dither(e.id))
            .children(e.stat.as_ref().map(|stat| {
                div()
                    .id(SharedString::from(format!("turn-meta-{}", e.id)))
                    .tip(detail_text(ui, stat))
                    .child(turn_meta(ui, stat))
                    .font_features(fonts::tabular())
            })),
    )
}

fn user_message(ui: &Rows, e: &LogEntry, sessions: &[Session], window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let to = e.to.as_deref().unwrap_or("");
    let bubble = collapsible(
        ui,
        &format!("msg-{}", e.id),
        tk.muted,
        div().child(Selectable::new(&tk, text(&e.text))),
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
fn handoff(ui: &Rows, e: &LogEntry, sessions: &[Session], window: &mut Window, cx: &mut App) -> Div {
    let tk = ui.tk;
    let open = ui.open(window, cx, format!("handoff-{}", e.id), false);
    let is_open = *open.read(cx);
    let to = e.to.as_deref().unwrap_or("");
    let mark = |name: &str| Who::find(sessions, name).map(|w| w.mark(ui.r(0.875), tk.muted_foreground));
    let first = e.text.lines().next().unwrap_or("").to_owned();
    // The chip's own padding makes it the tallest thing on the row when it is there.
    let (above, below) = if e.meta.is_some() {
        (ui.r(0.5), ui.r(0.5))
    } else {
        ui.pad_y(0.5, Size::Sm)
    };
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
                .pt(above)
                .pb(below)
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
                        .id(SharedString::from(format!("handoff-{}-config", e.id)))
                        .flex_none()
                        .rounded_full()
                        .bg(tk.muted)
                        .px(ui.r(0.5))
                        .py(ui.r(0.125))
                        .mono(ui, Size::Rem(0.6875))
                        // The page's chip takes the row's `text-sm` leading (1.25rem over 0.875rem), not the mono's.
                        .line_height(relative(20. / 14.))
                        .tip(ui.t("feed.turnConfig"))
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
    // Whole pixels, and one over, as `widest`: a word laid out a hair under its width breaks inside it.
    px(text_width(window, word, Face::Figures, 400., size).ceil() + 1.)
}

fn reply(ui: &Rows, e: &LogEntry, sent_to: &[String], sessions: &[Session], window: &mut Window, cx: &mut App) -> Div {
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
        .children(e.stat.as_ref().map(|stat| {
            piece(&turn_text(ui, stat))
                .id(SharedString::from(format!("turn-meta-{}", e.id)))
                .tip(detail_text(ui, stat))
                .child(turn_meta(ui, stat))
        }))
        .child({
            let at = format::time(ui.locale, e.at);
            // The turn's numbers wrap first: in the default window the page broke "12:31 PM" in two.
            piece(&at).flex_none().whitespace_nowrap().child(at)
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

fn item(ui: &Rows, item: &Item, sessions: &[Session], window: &mut Window, cx: &mut App) -> Option<AnyElement> {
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
fn shown(log: &[Rc<LogEntry>], focus: Option<&str>) -> Vec<Rc<LogEntry>> {
    let Some(focus) = focus else {
        return log.to_vec();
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
        .cloned()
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

/// A row of the list. A turn opens with its label; its items follow.
enum Row {
    Turn { n: usize, id: u64, at: u64 },
    Item(Item),
}

/// What tells a row from what it was a moment ago: a row with the same one needs no new measure.
type Sig = (u8, u64, usize);

impl Row {
    fn sig(&self) -> Sig {
        match self {
            Row::Turn { n, id, .. } => (0, *id, *n),
            Row::Item(Item::Entry { entry, sent_to }) => (1, entry.id, sent_to.len()),
            Row::Item(Item::Tools { id, entries }) => (2, *id, entries.len()),
        }
    }
}

fn rows_of(turns: Vec<Turn>) -> Vec<Row> {
    let mut rows = Vec::new();
    for (i, turn) in turns.into_iter().enumerate() {
        rows.push(Row::Turn {
            n: i + 1,
            id: turn.id,
            at: turn.at,
        });
        rows.extend(turn.items.into_iter().map(Row::Item));
    }
    rows
}

/// The row after the last turn, when there is one.
#[derive(Clone, Copy, PartialEq)]
enum Tail {
    /// Nothing was said yet.
    Empty,
    /// The cards of the sessions working now.
    Live,
}

impl Tail {
    fn sig(self) -> Sig {
        (3 + self as u8, 0, 0)
    }
}

/// A session at work, with what its card shows.
struct Working {
    session: Session,
    draft: Option<Flow>,
    thinking: Option<Flow>,
    health: Option<Health>,
    tool: Option<String>,
    /// Its turn is over, and the last words of the draft are still to come.
    ended: bool,
}

/// The part of a streamed text that is on its card, once there is some.
fn on_card(flow: &Option<Flow>) -> Option<&str> {
    flow.as_ref().map(Flow::shown).filter(|text| !text.is_empty())
}

/// What the rows are built from. It is shared with the list's closure, which GPUI keeps for a frame.
#[derive(Default)]
struct Data {
    rows: Vec<Row>,
    tail: Option<Tail>,
    sessions: Vec<Session>,
    working: Vec<Working>,
    /// The clock the running cards count from, in ms.
    now: u64,
    focus: Option<String>,
}

impl Data {
    fn count(&self) -> usize {
        self.rows.len() + usize::from(self.tail.is_some())
    }
}

/// The newest tool call of a running session, if it came after the turn began.
fn latest_tool(state: &WorkspaceState, s: &Session) -> Option<String> {
    let last = state.log.iter().rev().find(|e| e.from == s.name)?;
    (last.kind == LogKind::Activity && last.at >= s.started_at.unwrap_or(0)).then(|| last.text.clone())
}

/// The sessions at work. Their texts go on from where they are in `known`, or are whole when it is not given.
fn working(state: &WorkspaceState, focus: Option<&str>, mut known: Option<Vec<Working>>) -> Vec<Working> {
    let going_on = |text: Option<&String>, was: Option<Option<Flow>>| {
        let text = text?;
        let Some(was) = was else { return Some(Flow::whole(text)) };
        let mut flow = was.unwrap_or_default();
        flow.set(text);
        Some(flow)
    };
    live_sessions(state, focus)
        .into_iter()
        .map(|s| {
            let was = known.as_mut().map(|known| {
                let at = known.iter().position(|w| w.session.name == s.name);
                at.map_or((None, None), |at| {
                    let w = known.swap_remove(at);
                    (w.draft, w.thinking)
                })
            });
            let (draft, thinking) = was.map_or((None, None), |(d, t)| (Some(d), Some(t)));
            Working {
                session: s.clone(),
                draft: going_on(state.drafts.get(&s.name), draft),
                thinking: going_on(state.thinking.get(&s.name), thinking),
                health: state.health.get(&s.name).cloned(),
                tool: latest_tool(state, s),
                ended: false,
            }
        })
        .collect()
}

/// `feed.turn`: the rule with the turn's number and time.
fn turn_label(ui: &Ui, n: usize, at: u64) -> Div {
    let tk = ui.tk;
    let label = ui.tp("feed.turn", &[("n", Param::from(n as u64))]);
    let (above, below) = ui.pad_y(0.125, Size::Xs);
    let line = || div().h(px(1.)).flex_1().bg(tk.border);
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
                .pt(above)
                .pb(below)
                .font_features(fonts::tabular())
                .child(format!("{label}, {}", format::time(ui.locale, at))),
        )
        .child(line())
}

fn empty(ui: &Ui, focus: Option<&str>) -> Div {
    let tk = ui.tk;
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
                    .child(Lines::new(ui.t("feed.emptyHint"))),
            )
        })
}

#[cfg(test)]
thread_local! {
    /// How many rows were built, for a test to see that only the rows in view are.
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

/// Row `ix` as the page lays it out: the column's width and side padding, and the gap above it that the page's `gap-3`
/// (within a turn) and `gap-10` (between turns) give, so that the rows together are as tall as the page's column.
fn row(ix: usize, ui: &Rows, data: &Data, window: &mut Window, cx: &mut App) -> AnyElement {
    let (first, last) = (ix == 0, ix + 1 == data.count());
    let (key, above, content) = match (data.rows.get(ix), data.tail) {
        (Some(Row::Turn { n, id, at }), _) => (
            format!("turn-{id}"),
            if first { 2. } else { 2.5 },
            turn_label(ui, *n, *at).into_any_element(),
        ),
        (Some(Row::Item(it)), _) => (
            match it {
                Item::Entry { entry, .. } => format!("entry-{}", entry.id),
                Item::Tools { id, .. } => format!("tools-{id}"),
            },
            0.75,
            item(ui, it, &data.sessions, window, cx).unwrap_or_else(|| div().into_any_element()),
        ),
        // The cards follow the last turn at the turn's own gap: `-mt-7` takes 1.75rem off the feed's 2.5rem.
        (None, Some(Tail::Live)) => (
            "live".to_owned(),
            if first { 0.25 } else { 0.75 },
            div()
                .flex()
                .flex_col()
                .gap(ui.r(0.75))
                .children(data.working.iter().map(|w| {
                    let who = Who::find(&data.sessions, &w.session.name);
                    live_card(
                        ui,
                        &w.session,
                        who,
                        on_card(&w.draft),
                        on_card(&w.thinking),
                        w.health.as_ref(),
                        w.tool.as_deref(),
                        data.now,
                        window,
                        cx,
                    )
                    // Apart, so that the notes and loops of two cards are not taken for one another's.
                    .id(SharedString::from(format!("card-{}", w.session.name)))
                }))
                .into_any_element(),
        ),
        (None, _) => (
            "empty".to_owned(),
            2.,
            empty(ui, data.focus.as_deref()).into_any_element(),
        ),
    };
    // Every row of the feed starts on a whole pixel, so the half of a 0.75rem gap goes to every other one.
    let up = if ix % 2 == 1 { 0.499 } else { 0.501 };
    let gap = (above * ui.rem + up).floor();
    let laid = div()
        .id(SharedString::from(key))
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(ui.r(48.))
                .px(ui.r(1.5))
                .pt(px(gap))
                .pb(ui.r(if last { 2. } else { 0. }))
                .child(content),
        );
    select::Row::new(ui.select.clone(), ix, laid).into_any_element()
}

/// The reader is at the bottom while within this many px of it.
const PINNED: f32 = 80.;
/// A feed of up to this many rows is measured whole when it opens.
const MEASURED_WHOLE: usize = 40;
/// How far past the edge of the view rows are built, in px.
const OVERDRAW: f32 = 300.;
/// What a row is taken to be until it has been built, so the scrollbar has a size from the first frame.
const HINT: f32 = 160.;
/// The scrollbar's track, as `ScrollY` draws it.
const TRACK: f32 = 10.;

/// The feed: turns of cards, then a card for each session working now, in a column that sticks to the bottom.
pub struct Feed {
    list: ListState,
    data: Rc<RefCell<Data>>,
    toggles: Toggles,
    /// The whole log, so that an entry arriving costs one more and not a copy of them all.
    log: Vec<Rc<LogEntry>>,
    /// What each row of the list was when it was last measured.
    sigs: Vec<Sig>,
    /// The track's room is last frame's layout: a change draws one more frame.
    seen: Cell<(Pixels, Pixels)>,
    /// The size and language the rows were measured in: a change measures them again.
    look: Cell<Option<(u32, Locale, bool)>>,
    /// A snapshot's scroll preset, applied once the rows are measured.
    preset: Rc<Cell<Option<f32>>>,
    /// The rows that have been drawn out of sight once, and the width they were drawn at: see `render`.
    probed: Rc<RefCell<HashSet<usize>>>,
    width: Rc<Cell<Pixels>>,
    /// What the reader has selected, and the focus that Ctrl+C is heard on once they have.
    select: Selection,
    focus: FocusHandle,
    /// When the streamed texts were last moved on.
    flowed: Instant,
    /// `set` was put off until a turn's last words are out.
    held: bool,
}

impl Feed {
    pub fn new(cx: &App) -> Self {
        let preset = cx.try_global::<ScrollPresets>().and_then(|p| p.0.get("feed").copied());
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        Feed {
            list,
            data: Rc::default(),
            toggles: Rc::default(),
            log: Vec::new(),
            sigs: Vec::new(),
            seen: Cell::new((px(0.), px(0.))),
            look: Cell::new(None),
            preset: Rc::new(Cell::new(preset)),
            probed: Rc::default(),
            width: Rc::default(),
            select: Selection::default(),
            focus: cx.focus_handle(),
            flowed: cx.background_executor().now(),
            held: false,
        }
    }

    /// Shows the words that are due by now. Whether any were.
    fn flow(&mut self, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let passed = now - std::mem::replace(&mut self.flowed, now);
        self.advance(passed)
    }

    /// Moves the streamed texts on by `passed`. The snapshot tool gives it a minute, to have them whole.
    pub fn advance(&mut self, passed: Duration) -> bool {
        let mut moved = false;
        for w in &mut self.data.borrow_mut().working {
            for text in [&mut w.draft, &mut w.thinking].into_iter().flatten() {
                moved |= text.advance(passed, w.ended);
            }
        }
        moved
    }

    /// Moves the streamed texts on. Whether a `set` that was put off can be done now.
    pub fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let moved = self.flow(cx);
        if moved {
            cx.notify();
        }
        // The words that came just now are drawn before the reply takes their place.
        self.held && !moved
    }

    /// Whether a turn that is over in `state` still has words to show on its card.
    fn hold(&mut self, state: &WorkspaceState) -> bool {
        let mut hold = false;
        for w in &mut self.data.borrow_mut().working {
            let name = &w.session.name;
            if let Some(draft) = w.draft.as_mut().filter(|_| !state.drafts.contains_key(name)) {
                if !std::mem::replace(&mut w.ended, true) {
                    let mut said = state.log.iter().rev().filter(|e| e.from == *name);
                    draft.finish(said.find(|e| e.kind == LogKind::Reply).map(|e| e.text.as_str()));
                }
                hold |= !draft.done();
            }
        }
        hold
    }

    /// Whether the reader is at the bottom, where the feed follows what is added.
    fn pinned(&self) -> bool {
        if self.list.is_following_tail() {
            return true;
        }
        let max = self.list.max_offset_for_scrollbar().y;
        let at = -self.list.scroll_px_offset_for_scrollbar().y;
        max - at < px(PINNED)
    }

    /// Takes in what the log gained since the last time. Whether it changed.
    fn take(&mut self, log: &[LogEntry]) -> bool {
        let kept = self.log.len();
        let same = kept <= log.len()
            && (kept == 0 || (self.log[0].id == log[0].id && self.log[kept - 1].id == log[kept - 1].id));
        if !same {
            self.log.clear();
        }
        let from = self.log.len();
        self.log.extend(log[from..].iter().cloned().map(Rc::new));
        !same || from != log.len()
    }

    /// What the page knows of the workspace now.
    pub fn set(&mut self, state: &WorkspaceState, focus: Option<&str>, now: u64, cx: &mut Context<Self>) {
        let moved = self.data.borrow().focus.as_deref() != focus;
        // The last words come first, then the reply takes the card's place.
        self.held = !moved && self.hold(state);
        if self.held {
            return;
        }
        let pinned = self.pinned();
        let grew = self.take(&state.log);
        let mut data = self.data.borrow_mut();
        data.sessions.clone_from(&state.sessions);
        let known = std::mem::take(&mut data.working);
        data.working = working(state, focus, (!moved && !self.sigs.is_empty()).then_some(known));
        data.now = now;
        if grew || moved {
            data.rows = rows_of(build_turns(&shown(&self.log, focus)));
            data.focus = focus.map(str::to_owned);
        }
        data.tail = if !data.working.is_empty() {
            Some(Tail::Live)
        } else if data.rows.is_empty() {
            Some(Tail::Empty)
        } else {
            None
        };
        let sigs: Vec<Sig> = data.rows.iter().map(Row::sig).chain(data.tail.map(Tail::sig)).collect();
        drop(data);
        let old = std::mem::replace(&mut self.sigs, sigs);
        let fresh = moved || old.is_empty();
        if fresh {
            self.select.clear();
            self.probed.borrow_mut().clear();
            // From the start: a short feed is measured whole, so its scrollbar is exact; a long one gives each row a
            // guess until it is built, so the scrollbar has a size before the reader has been through it.
            let len = self.sigs.len();
            if len <= MEASURED_WHOLE || self.preset.get().is_some() {
                self.list.reset(len);
                self.list.clone().measure_all();
            } else {
                self.list.reset_with_uniform_height(len, px(HINT));
            }
        } else {
            // Only what changed in the middle is measured again, so the rows around it keep their heights.
            let before = old.iter().zip(&self.sigs).take_while(|(a, b)| a == b).count();
            let after = old[before..]
                .iter()
                .rev()
                .zip(self.sigs[before..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            if before + after < old.len() || before + after < self.sigs.len() {
                self.select.forget_from(before);
                self.probed.borrow_mut().retain(|&ix| ix < before);
                // shortcut: a row spliced in has no height until built (the list takes no hint for it), so the thumb runs short.
                self.list
                    .splice(before..old.len() - after, self.sigs.len() - before - after);
            }
        }
        if pinned || fresh {
            self.list.set_follow_mode(FollowMode::Tail);
        }
        cx.notify();
    }

    /// The clock moved: the running cards count on.
    pub fn set_now(&mut self, now: u64, cx: &mut Context<Self>) {
        self.data.borrow_mut().now = now;
        cx.notify();
    }

    /// What the page's tests look at: the list, the streaming text on the cards and the clock they count from.
    #[cfg(test)]
    pub(super) fn list(&self) -> &ListState {
        &self.list
    }

    #[cfg(test)]
    pub(super) fn drafts(&self) -> Vec<String> {
        self.data
            .borrow()
            .working
            .iter()
            .filter_map(|w| on_card(&w.draft).map(str::to_owned))
            .collect()
    }

    #[cfg(test)]
    pub(super) fn clock(&self) -> u64 {
        self.data.borrow().now
    }
}

impl Render for Feed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flow(cx);
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        // Rows measured at another size or in another language are measured again.
        let look = (ui.rem.to_bits(), ui.locale, tk.dark);
        if self.look.replace(Some(look)).is_some_and(|was| was != look) {
            self.probed.borrow_mut().clear();
            self.list.remeasure();
        }
        let max = self.list.max_offset_for_scrollbar().y;
        let viewport = self.list.viewport_bounds().size.height;
        let overflow = max > px(1.);
        if self.seen.replace((max, viewport)) != (max, viewport) {
            window.on_next_frame(|window, _| window.refresh());
        }
        // The page's scrollbar over the list, which the reader can drag.
        let bar = overflow.then(|| Bar::new(&ui, "feed-bar", Rc::new(self.list.clone()), Axis::Vertical));
        let rows = Rows {
            ui,
            toggles: self.toggles.clone(),
            select: self.select.clone(),
        };
        let data = self.data.clone();
        let (probed, width) = (self.probed.clone(), self.width.clone());
        let items = list(self.list.clone(), {
            let rows = rows.clone();
            move |ix, window, cx| {
                let data = data.borrow();
                // A row is taller painted than laid out alone: what painting teaches it (the Show all button, a code block's
                // sideways bar) is in its height only once it has been painted. So before a row is first measured it is laid
                // out and prepainted far out of sight, with a selection of its own that nobody reads, and the measure that
                // follows is the one the page has, not a guess that the first frame corrects.
                if width.get() > px(0.) && probed.borrow_mut().insert(ix) {
                    let quiet = Rows {
                        select: Selection::default(),
                        ..rows.clone()
                    };
                    let space = size(AvailableSpace::Definite(width.get()), AvailableSpace::MinContent);
                    row(ix, &quiet, &data, window, cx).prepaint_as_root(point(px(0.), px(-1e6)), space, window, cx);
                }
                #[cfg(test)]
                BUILT.with(|b| b.set(b.get() + 1));
                row(ix, &rows, &data, window, cx)
            }
        })
        .size_full();
        // The width the list lays its rows out at, which is the room these two cover, read before the list is laid out.
        let measure = {
            let (probed, width) = (self.probed.clone(), self.width.clone());
            canvas(
                move |bounds, _, _| {
                    if width.replace(bounds.size.width) != bounds.size.width {
                        probed.borrow_mut().clear();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        // A snapshot's scroll, from the top once the list has measured every row, which it has by the time this runs after it.
        // shortcut: it waits for the first rows only, so a feed that fills in later is measured as the reader comes to it.
        let land = {
            let (list, preset) = (self.list.clone(), self.preset.clone());
            canvas(
                move |bounds, window, _| {
                    let Some(want) = preset.get() else { return };
                    // The first frames can be of a window with no size yet, in which every row is measured at no width.
                    if list.item_count() == 0 || bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                        return;
                    }
                    preset.set(None);
                    if px(want) < list.max_offset_for_scrollbar().y {
                        list.set_follow_mode(FollowMode::Normal);
                        list.scroll_to(ListOffset {
                            item_ix: 0,
                            offset_in_item: px(0.),
                        });
                        list.scroll_by(px(want));
                    }
                    window.refresh();
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        div()
            .flex()
            .min_h_0()
            .min_w_0()
            .w_full()
            .h_full()
            .key_context(select::CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| {
                let text = this.select.text();
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(measure)
                    .child(Scope::new(self.select.clone(), self.focus.clone(), items))
                    .child(land),
            )
            .when(overflow, |d| {
                d.child(div().relative().flex_none().w(px(TRACK)).h_full().children(bar))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute: the built-in one is named again so it wins.
    use core::prelude::v1::test;
    use gpui_kit::{ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, WindowHandle};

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
        let refs: Vec<Rc<LogEntry>> = log.iter().cloned().map(Rc::new).collect();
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
        let log: Vec<Rc<LogEntry>> = log.into_iter().map(Rc::new).collect();
        let ids: Vec<u64> = shown(&log, Some("alpha")).iter().map(|e| e.id).collect();
        assert_eq!(ids, [1, 3, 5]);
    }

    /// A fixture workspace's state with `n` dense turns in its log, for what a long history costs to draw: each is a
    /// message, and replies from a worker and from the orchestrator, with a tool call before them when `tools` is set.
    fn dense_state(n: u64, tools: bool) -> WorkspaceState {
        let file: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../fixtures/data/workspaces/44444444-0000-4000-8000-000000000004.json"
        ))
        .unwrap();
        let reply = |i: u64, from: &str| {
            let mut e = entry(i, LogKind::Reply, from, None, "");
            e.text = format!(
                "## Step {i}\n\nChanged the **cart** total to round to cents; see `src/cart.ts` and [the notes](https://example.com/{i}). \
                 The change is small, but this paragraph is long enough that it wraps onto several lines at the width of the feed.\n\n\
                 - the first item has a `code` chip in it\n- the second is long enough to need a line of its own at this width, and then a little more\n- the third\n\n\
                 ```rust\nfn total(items: &[Item]) -> f64 {{\n    items.iter().map(|i| i.price).sum()\n}}\n```\n\n\
                 | name | count |\n| --- | --- |\n| apples | {i} |\n| pears | 2 |\n"
            );
            e
        };
        let mut sessions = file["sessions"].clone();
        for s in sessions.as_array_mut().unwrap() {
            s["queued"] = 0.into();
        }
        let mut log = Vec::new();
        let mut id = 0;
        let mut next = || {
            id += 1;
            id
        };
        for _ in 0..n {
            log.push(entry(
                next(),
                LogKind::Message,
                "user",
                Some("orchestrator"),
                "Please round the totals.",
            ));
            if tools {
                log.push(entry(next(), LogKind::Activity, "tester", None, "ls src"));
            }
            log.push(reply(next(), "tester"));
            log.push(reply(next(), "orchestrator"));
        }
        WorkspaceState {
            workspace: serde_json::from_value(file["workspace"].clone()).unwrap(),
            sessions: serde_json::from_value(sessions).unwrap(),
            log,
            paused: false,
            drafts: Default::default(),
            thinking: Default::default(),
            health: Default::default(),
            shared: Default::default(),
            board: Default::default(),
            turns: Vec::new(),
            review: None,
            retired: Default::default(),
        }
    }

    const NOW: u64 = 1_700_000_000_000;

    /// The window's own view, around a feed that fills it.
    struct Probe(Entity<Feed>);

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().flex().child(self.0.clone())
        }
    }

    /// A feed in a window, drawn by the window itself so that a click or a turn of the wheel has a frame to land on.
    struct Rig {
        window: WindowHandle<Probe>,
        feed: Entity<Feed>,
    }

    impl Rig {
        fn new(cx: &mut TestAppContext, state: &WorkspaceState) -> Rig {
            crate::testing::init(cx);
            let window = cx.add_window(|_, cx| Probe(cx.new(|cx| Feed::new(cx))));
            let feed = window.read_with(cx, |p, _| p.0.clone()).unwrap();
            let rig = Rig { window, feed };
            rig.set(cx, state);
            rig.frame(cx);
            rig
        }

        fn set(&self, cx: &mut TestAppContext, state: &WorkspaceState) {
            self.feed.update(cx, |f, cx| f.set(state, None, NOW, cx));
        }

        fn frame(&self, cx: &mut TestAppContext) {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        }

        fn list<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&ListState) -> R) -> R {
            self.feed.read_with(cx, |feed, _| f(&feed.list))
        }

        /// A turn of the wheel by `dy` px, up when it is positive, and the frame that follows.
        fn wheel(&self, cx: &mut TestAppContext, dy: f32) {
            VisualTestContext::from_window(self.window.into(), cx)
                .into_mut()
                .simulate_event(ScrollEvent {
                    position: point(px(500.), px(300.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                    ..Default::default()
                });
            self.frame(cx);
        }

        /// How far the reader is from the bottom, in px.
        fn gap(&self, cx: &mut TestAppContext) -> f32 {
            self.list(cx, |list| {
                let at = -list.scroll_px_offset_for_scrollbar().y;
                f32::from((list.max_offset_for_scrollbar().y - at).max(px(0.)))
            })
        }

        fn following(&self, cx: &mut TestAppContext) -> bool {
            self.list(cx, ListState::is_following_tail)
        }
    }

    impl Rig {
        fn selection(&self, cx: &mut TestAppContext) -> Selection {
            self.feed.read_with(cx, |f, _| f.select.clone())
        }

        /// Where the block that starts with `words` is.
        fn block(&self, cx: &mut TestAppContext, words: &str) -> Bounds<Pixels> {
            let blocks = self.selection(cx).blocks();
            blocks
                .iter()
                .find(|(_, text)| text.starts_with(words))
                .unwrap_or_else(|| panic!("no block starts with {words:?} in {blocks:?}"))
                .0
        }

        /// The first point of the block, going down and to the right, that is at offset `at` of its text.
        fn at(&self, cx: &mut TestAppContext, block: Bounds<Pixels>, at: usize) -> Point<Pixels> {
            let selection = self.selection(cx);
            cx.update_window(self.window.into(), |_, window, _| {
                let mut y = block.top() + px(3.);
                while y < block.bottom() {
                    let mut x = block.left() + px(1.);
                    while x < block.right() {
                        let p = point(x, y);
                        if selection.offset_at(p, window).is_some_and(|found| found >= at) {
                            return p;
                        }
                        x += px(1.);
                    }
                    y += px(6.);
                }
                panic!("offset {at} is not in {block:?}");
            })
            .unwrap()
        }

        fn mouse(&self, cx: &mut TestAppContext) -> &'static mut VisualTestContext {
            VisualTestContext::from_window(self.window.into(), cx).into_mut()
        }

        /// A press, a move and a release: a drag from `from` to `to`.
        fn drag(&self, cx: &mut TestAppContext, from: Point<Pixels>, to: Point<Pixels>) {
            let mouse = self.mouse(cx);
            mouse.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            mouse.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            mouse.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            self.frame(cx);
        }

        fn click(&self, cx: &mut TestAppContext, at: Point<Pixels>, clicks: usize) {
            self.mouse(cx).simulate_event(MouseDownEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: clicks,
                first_mouse: false,
            });
            self.mouse(cx).simulate_event(MouseUpEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: clicks,
            });
            self.frame(cx);
        }

        /// What Ctrl+C puts on the clipboard.
        fn copy(&self, cx: &mut TestAppContext) -> String {
            cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
            self.mouse(cx)
                .simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .unwrap_or_default()
        }
    }

    fn talk(log: &[(LogKind, &str, Option<&str>, &str)]) -> WorkspaceState {
        let mut state = dense_state(0, false);
        for (n, (kind, from, to, text)) in log.iter().enumerate() {
            state.log.push(entry(n as u64 + 1, *kind, from, *to, text));
        }
        state
    }

    const WORDS: &str = "Alpha beta gamma\n\nSecond paragraph here.\n\n```rust\nfn main() {\n    run();\n}\n```";

    #[gpui_kit::test]
    fn a_drag_over_the_feed_selects_text_and_ctrl_c_copies_it(cx: &mut TestAppContext) {
        let state = talk(&[
            (
                LogKind::Message,
                "user",
                Some("orchestrator"),
                "Please round the totals.",
            ),
            (LogKind::Reply, "orchestrator", None, WORDS),
        ]);
        let rig = Rig::new(cx, &state);
        let alpha = rig.block(cx, "Alpha");
        let second = rig.block(cx, "Second");
        let line = alpha.top() + px(5.);

        // Along one line.
        rig.drag(
            cx,
            point(alpha.left() + px(1.), line),
            point(alpha.right() - px(1.), line),
        );
        assert_eq!(rig.copy(cx), "Alpha beta gamma");

        // Down into the next paragraph: each block is a line of the copy, and the last is cut where the pointer is.
        let end = rig.at(cx, second, 6);
        rig.drag(cx, point(alpha.left() + px(1.), line), end);
        assert_eq!(rig.copy(cx), "Alpha beta gamma\nSecond");
        // The other way round reads the same.
        rig.drag(cx, end, point(alpha.left() + px(1.), line));
        assert_eq!(rig.copy(cx), "Alpha beta gamma\nSecond");

        // A double click takes a word, a triple click the block.
        let beta = rig.at(cx, alpha, 7);
        rig.click(cx, beta, 2);
        assert_eq!(rig.copy(cx), "beta");
        rig.click(cx, beta, 3);
        assert_eq!(rig.copy(cx), "Alpha beta gamma");

        // A click that goes nowhere ends it.
        rig.click(cx, point(px(5.), line), 1);
        assert_eq!(rig.selection(cx).text(), "");
        rig.drag(cx, point(alpha.left() + px(1.), line), end);
        rig.click(cx, alpha.center(), 1);
        assert_eq!(rig.selection(cx).text(), "", "a click without a drag selects nothing");
    }

    #[gpui_kit::test]
    fn the_user_s_words_and_code_can_be_selected_too(cx: &mut TestAppContext) {
        let thai = "ช่วยปัดเศษยอดรวมให้หน่อยครับ";
        let state = talk(&[
            (LogKind::Message, "user", Some("orchestrator"), thai),
            (LogKind::Reply, "orchestrator", None, WORDS),
        ]);
        let rig = Rig::new(cx, &state);
        let said = rig.block(cx, "ช่วย");
        let line = said.top() + px(5.);
        rig.drag(
            cx,
            point(said.left() + px(1.), line),
            point(said.right() - px(1.), line),
        );
        assert_eq!(rig.copy(cx), thai, "the breaks the feed adds to Thai do not come along");

        // Code: from the third column of a line to the seventh of the next.
        let code = rig.block(cx, "fn main");
        let (from, to) = (rig.at(cx, code, 3), rig.at(cx, code, 12 + 7));
        rig.drag(cx, from, to);
        assert_eq!(rig.copy(cx), "main() {\n    run");
        let inside = rig.at(cx, code, 4);
        rig.click(cx, inside, 3);
        assert_eq!(rig.copy(cx), "fn main() {\n    run();\n}");
    }

    #[gpui_kit::test]
    fn a_notice_can_be_selected_as_on_the_page(cx: &mut TestAppContext) {
        let state = talk(&[
            (LogKind::Notice, "app", None, "The budget is spent: paused."),
            (LogKind::Reply, "orchestrator", None, WORDS),
        ]);
        let rig = Rig::new(cx, &state);
        let said = rig.block(cx, "The budget");
        let line = said.top() + px(5.);
        rig.drag(
            cx,
            point(said.left() + px(1.), line),
            point(said.right() - px(1.), line),
        );
        assert_eq!(rig.copy(cx), "The budget is spent: paused.");
        let word = rig.at(cx, said, 5);
        rig.click(cx, word, 2);
        assert_eq!(rig.copy(cx), "budget");
    }

    #[gpui_kit::test]
    fn selecting_takes_the_focus_and_a_change_of_rows_forgets_it(cx: &mut TestAppContext) {
        let mut state = talk(&[
            (
                LogKind::Message,
                "user",
                Some("orchestrator"),
                "Please round the totals.",
            ),
            (LogKind::Reply, "orchestrator", None, WORDS),
        ]);
        let rig = Rig::new(cx, &state);
        let alpha = rig.block(cx, "Alpha");
        rig.drag(
            cx,
            point(alpha.left() + px(1.), alpha.top() + px(5.)),
            point(alpha.right() - px(1.), alpha.top() + px(5.)),
        );
        let focused = rig
            .window
            .update(cx, |p, window, cx| p.0.read(cx).focus.is_focused(window))
            .unwrap();
        assert!(focused, "Ctrl+C is the feed's now");

        // What arrives below leaves the selection be; other rows end it.
        state
            .log
            .push(entry(3, LogKind::Reply, "orchestrator", None, "and more"));
        rig.set(cx, &state);
        rig.frame(cx);
        assert_eq!(rig.selection(cx).text(), "Alpha beta gamma");
        // Another session's view is other rows.
        rig.feed.update(cx, |f, cx| f.set(&state, Some("tester"), NOW, cx));
        rig.frame(cx);
        assert_eq!(rig.selection(cx).text(), "");
    }

    fn built() -> usize {
        BUILT.with(Cell::get)
    }

    #[gpui_kit::test]
    fn only_the_rows_in_view_are_built(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        // The first frame is the rig's: count what it builds.
        BUILT.with(|b| b.set(0));
        let rig = Rig::new(cx, &dense_state(50, false));
        let rows = rig.list(cx, ListState::item_count);
        assert_eq!(rows, 200, "a label and three cards for each of 50 turns");
        assert!(
            built() < 40,
            "{} of {rows} rows were built in the first frames",
            built()
        );
        assert!(rig.following(cx), "it starts at the bottom");

        // And it keeps to that when the reader goes up: a frame builds what is in view, not what was passed.
        rig.wheel(cx, 3000.);
        BUILT.with(|b| b.set(0));
        rig.frame(cx);
        assert!(
            built() < 40,
            "{} rows were built in a frame after scrolling up",
            built()
        );
    }

    #[gpui_kit::test]
    fn a_frame_of_a_long_feed(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, &dense_state(50, false));
        let start = std::time::Instant::now();
        for _ in 0..10 {
            rig.frame(cx);
        }
        eprintln!("BENCH one frame of 50 turns, 100 replies: {:?}", start.elapsed() / 10);
    }

    /// The heights of the rows of a feed, each with the gap the page puts above it, as the page makes them.
    fn heights(cx: &mut TestAppContext, log: &[(LogKind, &str, Option<&str>, &str)]) -> Vec<f32> {
        let rig = Rig::new(cx, &talk(log));
        rig.frame(cx);
        let rows = rig.list(cx, ListState::item_count);
        (0..rows)
            .map(|ix| f32::from(rig.list(cx, |list| list.bounds_for_item(ix)).unwrap().size.height))
            .collect()
    }

    #[gpui_kit::test]
    fn a_fold_of_tool_calls_is_as_tall_as_the_page_s(cx: &mut TestAppContext) {
        let log = [
            (LogKind::Message, "user", Some("orchestrator"), "Run it."),
            (LogKind::Activity, "tester", None, "ran npm test"),
            (LogKind::Reply, "orchestrator", None, "Done."),
        ];
        // The page: a 28px summary under a 12px gap.
        assert_eq!(heights(cx, &log)[2], 40.);
    }

    #[gpui_kit::test]
    fn a_message_of_sixteen_lines_is_as_tall_as_the_page_s(cx: &mut TestAppContext) {
        let lines: Vec<String> = (1..=16).map(|n| format!("Line {n}")).collect();
        let text = lines.join("\n");
        // The last row has the feed's bottom padding in it, so a notice follows.
        let log = [
            (LogKind::Message, "user", Some("orchestrator"), text.as_str()),
            (LogKind::Notice, "app", None, "Paused."),
        ];
        // The page: 16 lines of 15px at 1.625 (390) in 20px of padding, a 4px gap and a 16px time, under a 12px gap.
        assert_eq!(heights(cx, &log)[1], 442.);
    }

    #[gpui_kit::test]
    fn the_feed_follows_what_is_added_until_the_reader_leaves_the_bottom(cx: &mut TestAppContext) {
        let mut state = dense_state(10, false);
        let rig = Rig::new(cx, &state);
        assert!(rig.gap(cx) < 1., "it starts at the bottom");

        let more = |state: &mut WorkspaceState, text: &str| {
            let id = state.log.last().map_or(1, |e| e.id + 1);
            state.log.push(entry(id, LogKind::Reply, "orchestrator", None, text));
        };
        more(&mut state, "one more\n\nwith two paragraphs\n\nand a third");
        rig.set(cx, &state);
        rig.frame(cx);
        assert!(rig.gap(cx) < 1., "an entry that arrives is followed");

        // The wheel up leaves it; what arrives then does not pull the reader back.
        rig.wheel(cx, 400.);
        let left = rig.gap(cx);
        assert!((left - 400.).abs() < 2., "{left}");
        assert!(!rig.following(cx));
        more(&mut state, "and another");
        rig.set(cx, &state);
        rig.frame(cx);
        assert!(rig.gap(cx) > 380., "{}", rig.gap(cx));
        assert!(!rig.following(cx));

        // Back to within 80px of the bottom: the reader is at the bottom again, as the page counts it.
        // (The rows added since count only once they are built, so the way down is found in two steps.)
        for _ in 0..2 {
            let away = rig.gap(cx);
            rig.wheel(cx, -(away - 60.));
        }
        assert!((rig.gap(cx) - 60.).abs() < 2., "{}", rig.gap(cx));
        more(&mut state, "a last one");
        rig.set(cx, &state);
        rig.frame(cx);
        assert!(rig.gap(cx) < 1., "{}", rig.gap(cx));
        assert!(rig.following(cx));
    }

    #[gpui_kit::test]
    fn the_scrollbar_can_be_dragged_up_from_the_bottom_and_back(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, &dense_state(10, false));
        assert!(rig.following(cx), "it starts at the bottom");
        let thumb = rig
            .mouse(cx)
            .debug_bounds("feed-bar-thumb")
            .expect("the feed overflows");
        let (x, y) = (thumb.center().x, thumb.center().y);

        // Up by 120px of the track: the reader has left the bottom.
        let mouse = rig.mouse(cx);
        mouse.simulate_mouse_down(point(x, y), MouseButton::Left, Modifiers::none());
        mouse.simulate_mouse_move(point(x, y - px(120.)), MouseButton::Left, Modifiers::none());
        mouse.simulate_mouse_up(point(x, y - px(120.)), MouseButton::Left, Modifiers::none());
        rig.frame(cx);
        assert!(rig.gap(cx) > 100., "{}", rig.gap(cx));
        assert!(!rig.following(cx));

        // And down past the end of the track: back at the bottom, following again.
        let thumb = rig
            .mouse(cx)
            .debug_bounds("feed-bar-thumb")
            .expect("the thumb moved with it");
        let (x, y) = (thumb.center().x, thumb.center().y);
        let mouse = rig.mouse(cx);
        mouse.simulate_mouse_down(point(x, y), MouseButton::Left, Modifiers::none());
        mouse.simulate_mouse_move(point(x, y + px(2000.)), MouseButton::Left, Modifiers::none());
        mouse.simulate_mouse_up(point(x, y + px(2000.)), MouseButton::Left, Modifiers::none());
        rig.frame(cx);
        assert!(rig.gap(cx) < 1., "{}", rig.gap(cx));
    }

    /// `dense_state` with a worker's long reply (a Show all button under it) and a worker's reply with a code line too wide
    /// for the column (a sideways bar under it) in each turn: rows that are taller painted than laid out alone.
    fn learned_state(n: u64) -> WorkspaceState {
        let mut state = dense_state(n, false);
        let long = (0..40)
            .map(|i| format!("Line {i} of a long reply from a worker."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let wide = format!("```text\n{}\n```", "wide ".repeat(120));
        for (k, e) in state
            .log
            .iter_mut()
            .filter(|e| e.kind == LogKind::Reply && e.from == "tester")
            .enumerate()
        {
            e.text = if k % 2 == 0 { long.clone() } else { wide.clone() };
        }
        state
    }

    /// Every row once, from the top, with a frame to paint it and another for what painting taught: the heights the page
    /// has for the rows without having to estimate any.
    fn walk(rig: &Rig, cx: &mut TestAppContext) {
        let top = ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        };
        rig.list(cx, |list| list.scroll_to(top));
        rig.frame(cx);
        for _ in 0..200 {
            let before = rig.list(cx, |list| list.logical_scroll_top());
            rig.list(cx, |list| list.scroll_by(px(300.)));
            rig.frame(cx);
            rig.frame(cx);
            if rig.list(cx, |list| list.logical_scroll_top()) == before {
                break;
            }
        }
        rig.list(cx, |list| list.scroll_to(top));
        rig.frame(cx);
        rig.frame(cx);
    }

    #[gpui_kit::test]
    fn a_row_is_as_tall_when_it_is_first_measured_as_once_it_is_painted(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, &learned_state(30));
        let rows = rig.list(cx, ListState::item_count);
        // A worker's reply, every third turn: rows that have never been in view, measured as the reader comes to them.
        let mut checked = 0;
        for ix in (6..rows - 6).step_by(12) {
            rig.list(cx, |list| {
                list.scroll_to(ListOffset {
                    item_ix: ix,
                    offset_in_item: px(0.),
                })
            });
            rig.frame(cx);
            let first = rig.list(cx, |list| list.bounds_for_item(ix)).map(|b| b.size.height);
            // What painting teaches a row (a button, a bar) is in by the next frames.
            rig.frame(cx);
            rig.frame(cx);
            let then = rig.list(cx, |list| list.bounds_for_item(ix)).map(|b| b.size.height);
            assert_eq!(first, then, "row {ix} grew after it was painted");
            checked += 1;
        }
        assert!(checked >= 8);
    }

    #[gpui_kit::test]
    fn a_pixel_offset_lands_on_the_row_the_page_scrolled_to_whatever_is_above_it(cx: &mut TestAppContext) {
        let state = learned_state(12);
        // The page's own heights: every row has been painted, so nothing in them is a guess.
        let reference = Rig::new(cx, &state);
        walk(&reference, cx);
        let total = reference.list(cx, |list| f32::from(list.max_offset_for_scrollbar().y));
        for want in [700., 1400., 2100., 2800., 3500., total / 2.] {
            reference.list(cx, |list| {
                list.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                list.scroll_by(px(want));
            });
            reference.frame(cx);
            let wanted = reference.list(cx, |list| list.logical_scroll_top());

            // A feed opened at that offset, which has painted nothing above it.
            let landed = {
                let rig = {
                    cx.update(|cx| crate::scroll_to("feed", want, cx));
                    Rig::new(cx, &state)
                };
                for _ in 0..4 {
                    rig.frame(cx);
                }
                rig.list(cx, |list| list.logical_scroll_top())
            };
            assert_eq!(landed.item_ix, wanted.item_ix, "at {want}px");
            assert!(
                (landed.offset_in_item - wanted.offset_in_item).abs() < px(1.),
                "at {want}px: {landed:?} for {wanted:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn a_pixel_offset_waits_for_the_window_to_have_a_size(cx: &mut TestAppContext) {
        let state = learned_state(12);
        let top_after = |cx: &mut TestAppContext, empty_frame: bool| {
            cx.update(|cx| crate::scroll_to("feed", 2100., cx));
            crate::testing::init(cx);
            let window = cx.add_window(|_, cx| Probe(cx.new(|cx| Feed::new(cx))));
            let feed = window.read_with(cx, |p, _| p.0.clone()).unwrap();
            let rig = Rig { window, feed };
            let resize = |cx: &mut TestAppContext, to| {
                VisualTestContext::from_window(window.into(), cx).simulate_resize(to);
            };
            let normal = rig.window.update(cx, |_, window, _| window.viewport_size()).unwrap();
            if empty_frame {
                // The snapshot tool's first frame: rows to measure and nowhere to put them.
                resize(cx, size(px(0.), px(0.)));
                rig.set(cx, &state);
                rig.frame(cx);
                resize(cx, normal);
            } else {
                rig.set(cx, &state);
            }
            for _ in 0..4 {
                rig.frame(cx);
            }
            rig.list(cx, |list| list.logical_scroll_top())
        };
        let sized = top_after(cx, false);
        let after_empty = top_after(cx, true);
        assert_eq!(after_empty.item_ix, sized.item_ix);
        assert!((after_empty.offset_in_item - sized.offset_in_item).abs() < px(1.));
        assert!(sized.item_ix > 0, "it was not left at the top");
    }

    #[gpui_kit::test]
    fn a_change_of_the_text_size_keeps_the_row_at_the_top(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, &learned_state(12));
        walk(&rig, cx);
        rig.list(cx, |list| {
            list.scroll_to(ListOffset {
                item_ix: 30,
                offset_in_item: px(0.),
            })
        });
        rig.frame(cx);
        let was = rig.list(cx, |list| list.logical_scroll_top());
        cx.update_window(rig.window.into(), |_, window, _| window.set_rem_size(px(20.)))
            .unwrap();
        for _ in 0..3 {
            rig.frame(cx);
        }
        let now = rig.list(cx, |list| list.logical_scroll_top());
        assert_eq!(now.item_ix, was.item_ix, "{now:?} for {was:?}");
    }

    #[gpui_kit::test]
    fn each_of_two_quiet_workers_explains_its_state_under_the_pointer(cx: &mut TestAppContext) {
        use fstack_core::HealthState::{Busy, Stalled};
        let mut state = dense_state(0, false);
        for (name, health) in [("tester", Busy), ("designer", Stalled)] {
            let worker = state.sessions.iter_mut().find(|s| s.name == name).unwrap();
            worker.status = SessionStatus::Running;
            worker.started_at = Some(NOW - 5_000);
            state.health.insert(
                name.into(),
                Health {
                    state: health,
                    last_output_at: NOW - 60_000,
                    cpu: None,
                    procs: Vec::new(),
                    output: String::new(),
                    hint: None,
                    checked_at: NOW,
                },
            );
        }
        let rig = Rig::new(cx, &state);
        cx.update(|cx| crate::prefs::update(cx, |p| p.locale = fstack_core::Locale::En));
        rig.frame(cx);
        for (chip, title) in [
            ("Busy-chip", "health.busyTitle"),
            ("Stalled-chip", "health.stalledTitle"),
        ] {
            let mouse = rig.mouse(cx);
            let at = mouse.debug_bounds(chip).unwrap().center();
            mouse.simulate_mouse_move(at, None, Modifiers::none());
            mouse.executor().advance_clock(Duration::from_millis(600));
            mouse.run_until_parked();
            let tip = format!("tip:{}", fstack_core::translate(fstack_core::Locale::En, title, None));
            assert!(mouse.debug_bounds(tip.leak()).is_some(), "{title}");
            mouse.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::none());
            mouse.executor().advance_clock(Duration::from_millis(600));
            mouse.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn the_folds_of_a_working_card_follow_their_prop_when_it_changes_as_details_open_does(cx: &mut TestAppContext) {
        let mut state = dense_state(2, false);
        let worker = state.sessions.iter_mut().find(|s| s.name == "tester").unwrap();
        worker.status = SessionStatus::Running;
        worker.started_at = Some(NOW - 5_000);
        state.thinking.insert("tester".into(), "Reading the tests.".into());
        let health = |state: fstack_core::HealthState| Health {
            state,
            last_output_at: NOW - 60_000,
            cpu: Some(0.),
            procs: Vec::new(),
            output: String::new(),
            hint: None,
            checked_at: NOW,
        };
        state
            .health
            .insert("tester".into(), health(fstack_core::HealthState::Quiet));
        let rig = Rig::new(cx, &state);
        let fold = |cx: &mut TestAppContext, key: &str| {
            rig.feed
                .read_with(cx, |f, cx| *f.toggles.borrow().get(key).expect("a fold").read(cx))
        };
        let shut = |cx: &mut TestAppContext, open: bool| {
            rig.feed.update(cx, |f, cx| {
                let fold = f.toggles.borrow().get("thoughts-tester").unwrap().clone();
                fold.update(cx, |o, _| *o = open);
            })
        };
        // Thinking and no answer yet: its thoughts are open; quiet: its process details are shut.
        rig.frame(cx);
        assert!(fold(cx, "thoughts-tester"));
        assert!(!fold(cx, "health-tester"));

        // The reader shuts the thoughts: it stays so while nothing changes.
        shut(cx, false);
        rig.frame(cx);
        assert!(!fold(cx, "thoughts-tester"));

        // An answer begins: the thoughts fold themselves away. It goes quiet to stalled: the details open.
        state.drafts.insert("tester".into(), "Done, with".into());
        state
            .health
            .insert("tester".into(), health(fstack_core::HealthState::Stalled));
        rig.set(cx, &state);
        cx.executor().advance_clock(Duration::from_secs(1));
        rig.frame(cx);
        assert!(!fold(cx, "thoughts-tester"));
        assert!(fold(cx, "health-tester"));

        // The thoughts were open by the reader's hand, and the answer goes on: they stay as they are.
        shut(cx, true);
        state.drafts.insert("tester".into(), "Done, with more".into());
        rig.set(cx, &state);
        rig.frame(cx);
        assert!(fold(cx, "thoughts-tester"));
        // And with no answer again (a new turn) they open on their own.
        state.drafts.shift_remove("tester");
        shut(cx, false);
        rig.set(cx, &state);
        rig.frame(cx);
        assert!(!fold(cx, "thoughts-tester"), "the last words are still to come");
        cx.executor().advance_clock(Duration::from_secs(1));
        rig.frame(cx);
        rig.set(cx, &state);
        rig.frame(cx);
        assert!(fold(cx, "thoughts-tester"));
    }

    #[gpui_kit::test]
    fn a_fold_opened_stays_open_when_its_row_goes_out_of_view_and_comes_back(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, &dense_state(10, true));
        // Up to the first turn: its label, the user's message, then the tool calls, the row at 2.
        let top = ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        };
        rig.list(cx, |list| list.scroll_to(top));
        rig.frame(cx);
        let tools_at = 2;
        let at = rig
            .list(cx, |list| list.bounds_for_item(tools_at))
            .expect("the row is in view");
        // Into the summary line: the column's left edge, the row's padding, then the summary's own.
        let click = point(
            at.left() + (at.size.width - px(768.)) / 2. + px(24. + 24.),
            at.top() + px(12. + 10.),
        );
        let closed = at.size.height;
        let mouse = VisualTestContext::from_window(rig.window.into(), cx).into_mut();
        mouse.simulate_click(click, Modifiers::none());
        rig.frame(cx);
        let open = rig
            .feed
            .read_with(cx, |f, cx| *f.toggles.borrow().get("tools-2").expect("a fold").read(cx));
        assert!(open, "the click opened it");
        let height = rig.list(cx, |list| list.bounds_for_item(tools_at)).unwrap().size.height;
        assert!(height > closed, "{height:?} over {closed:?}");

        // Away, far enough that the row is not built, and back.
        rig.list(cx, ListState::scroll_to_end);
        rig.frame(cx);
        assert!(
            rig.list(cx, |list| list.bounds_for_item(tools_at)).is_none(),
            "the row is not in view"
        );
        rig.list(cx, |list| list.scroll_to(top));
        rig.frame(cx);
        let back = rig.list(cx, |list| list.bounds_for_item(tools_at)).unwrap().size.height;
        assert_eq!(back, height, "it comes back open");
    }
}
