//! `components/rail/git-panel.tsx`: the Git tab. Branch and sync on top, then the commit box, the changed files, stashes and
//! history. Every change to the repository goes through `run_op`.

use super::Mend as _;
use super::eid;
use super::{Act, Loaded, Rail, Target, backend};
use crate::ui::{BtnSize, Button, ScrollY, Size, TextArea, Tip, Tw, Ui, Variant, checkbox, icon, ring_shadow};
use fstack_core::{GitCommit, GitOp, GitOverview, Locale, Param, RepoState};
use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

pub struct Git {
    pub overview: Loaded<GitOverview>,
    pub message: Entity<TextareaState>,
    pub amend: bool,
    /// The change being made: its buttons wait until it is done.
    pub pending: Option<GitOp>,
    /// What git said to the last change it refused.
    pub error: Option<String>,
    pub stashes_open: bool,
    pub history_open: bool,
    _sub: Subscription,
}

impl Git {
    pub fn new(window: &mut Window, cx: &mut Context<Rail>) -> Self {
        let placeholder = SharedString::from(fstack_core::translate(
            crate::prefs::get(cx).locale,
            "git.messagePh",
            None,
        ));
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(crate::ui::placeholder(&placeholder))
        });
        let sub = cx.observe(&message, |_, _, cx| cx.notify());
        Git {
            overview: Loaded::default(),
            message,
            amend: false,
            pending: None,
            error: None,
            stashes_open: false,
            history_open: true,
            _sub: sub,
        }
    }
}

const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_TH: [&str; 12] = [
    "ม.ค.",
    "ก.พ.",
    "มี.ค.",
    "เม.ย.",
    "พ.ค.",
    "มิ.ย.",
    "ก.ค.",
    "ส.ค.",
    "ก.ย.",
    "ต.ค.",
    "พ.ย.",
    "ธ.ค.",
];

/// `Intl.DateTimeFormat(tag, { dateStyle: "medium", timeStyle: "short" })`: "Dec 21, 2026, 5:13 PM", "21 ธ.ค. 2569 17:13".
pub fn date(locale: Locale, ms: u64) -> String {
    use jiff::{Timestamp, tz::TimeZone};
    let Ok(at) = Timestamp::from_millisecond(i64::try_from(ms).unwrap_or(i64::MAX)) else {
        return String::new();
    };
    let at = at.to_zoned(TimeZone::system());
    let (year, month, day, hour, minute) = (at.year(), at.month() as usize, at.day(), at.hour(), at.minute());
    match locale {
        Locale::En => format!(
            "{} {day}, {year}, {}:{minute:02} {}",
            MONTHS_EN[month - 1],
            (hour + 11) % 12 + 1,
            if hour < 12 { "AM" } else { "PM" }
        ),
        Locale::Th => format!("{day} {} {} {hour:02}:{minute:02}", MONTHS_TH[month - 1], year + 543),
    }
}

/// `{behind > 0 && "↓n"} {ahead > 0 && "↑n"}`.
pub fn drift(ahead: u32, behind: u32) -> String {
    let down = if behind > 0 {
        format!("↓{behind}")
    } else {
        String::new()
    };
    let up = if ahead > 0 {
        format!("↑{ahead}")
    } else {
        String::new()
    };
    format!("{down} {up}").trim().to_owned()
}

impl Rail {
    pub(super) fn load_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (env, id) = (self.env.clone(), self.id.clone());
        self.fetch(
            async move { backend::git(&env, &id).await },
            |rail| &mut rail.git.overview,
            window,
            cx,
            |rail, _, cx| rail.show_overview(cx),
        );
    }

    /// Hands the branch list to its dialog when it is open.
    pub(super) fn show_overview(&mut self, cx: &mut Context<Self>) {
        if let Some(branches) = &self.dialogs.branches {
            branches.update(cx, |dialog, cx| {
                let o = self.git.overview.data.clone();
                dialog.set(o, self.git.pending.is_some(), self.git.error.clone(), cx)
            });
        }
    }

    /// Makes one change to the repository, then reads everything it may have moved, even when git refused: a merge or pull
    /// that failed half way still changed the folder.
    pub(super) fn run_op(&mut self, op: GitOp, window: &mut Window, cx: &mut Context<Self>) {
        if self.git.pending.is_some() {
            return;
        }
        self.git.pending = Some(op.clone());
        self.git.error = None;
        self.show_overview(cx);
        let (env, id, sent) = (self.env.clone(), self.id.clone(), op.clone());
        Self::ask(
            async move { backend::git_op(&env, &id, &sent).await },
            window,
            cx,
            move |rail, result, window, cx| {
                rail.git.pending = None;
                match result {
                    Ok(()) => {
                        if matches!(op, GitOp::Commit { .. }) {
                            rail.git.message.update(cx, |m, cx| m.set_value("", window, cx));
                            rail.git.amend = false;
                        }
                    }
                    Err(error) => {
                        // Git refuses a branch with unmerged work and names -D; deleting it anyway is a second, explicit choice.
                        if let GitOp::DeleteBranch { branch, force: None } = &op
                            && error.contains("branch -D")
                        {
                            let text =
                                super::translate_with(cx, "git.deleteForce", &[("name", Param::from(branch.clone()))]);
                            let branch = branch.clone();
                            rail.confirm(
                                text,
                                "git.deleteBranch",
                                move |rail, window, cx| {
                                    rail.run_op(
                                        GitOp::DeleteBranch {
                                            branch,
                                            force: Some(true),
                                        },
                                        window,
                                        cx,
                                    )
                                },
                                window,
                                cx,
                            );
                        }
                        rail.git.error = Some(error);
                    }
                }
                rail.reload(window, cx);
                rail.show_overview(cx);
            },
        );
        cx.notify();
    }

    pub(super) fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.changes.data.as_ref().map_or(&[][..], |c| &c.files[..]);
        let staged = files.iter().any(|f| f.staged);
        let message = self.git.message.read(cx).value().to_string();
        let amend = self.git.amend;
        if self.git.pending.is_some() || (!amend && (message.trim().is_empty() || files.is_empty())) {
            return;
        }
        self.run_op(
            GitOp::Commit {
                message,
                amend: Some(amend),
                all: Some(!staged && !amend),
            },
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_button(
        &self,
        ui: &Ui,
        id: &'static str,
        icon_name: &'static str,
        label: SharedString,
        disabled: bool,
        op: GitOp,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id, ui)
            .tip(label)
            .variant(Variant::Ghost)
            .size(BtnSize::Icon)
            .pill()
            .disabled(disabled || self.git.pending.is_some())
            .on_click(cx.listener(move |rail, _, window, cx| rail.act(Act::Git(op.clone()), window, cx)))
            .child(icon(icon_name, ui.r(1.), ui.tk.foreground))
    }

    fn section(
        ui: &Ui,
        id: &'static str,
        title: SharedString,
        count: usize,
        open: bool,
        body: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        let tk = ui.tk;
        div()
            .flex()
            .flex_col()
            .gap(ui.r(0.375))
            .mend(ui, ui.lost(&[0.75]))
            .child(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .mend(ui, ui.lost(&[0.375]))
                    .gap(ui.r(0.375))
                    .px(ui.r(1.))
                    .text(ui, Size::Xs)
                    .medium()
                    .text_color(tk.muted_foreground)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(tk.foreground))
                    .on_click(cx.listener(move |rail, _, _, cx| {
                        let flag = if id == "git-stashes" {
                            &mut rail.git.stashes_open
                        } else {
                            &mut rail.git.history_open
                        };
                        *flag = !*flag;
                        cx.notify();
                    }))
                    .child(icon(
                        if open { "chevron-down" } else { "chevron-right" },
                        ui.r(0.75),
                        tk.muted_foreground,
                    ))
                    .child(super::xs(ui, title))
                    .child(super::xs(ui, count.to_string()).font_features(crate::fonts::tabular())),
            )
            .children(open.then(|| {
                div()
                    .pt(ui.r(0.375))
                    .child(div().drop(ui, ui.lost(&[0.375])).child(body))
            }))
    }

    fn commit_row(&self, ui: &Ui, c: &GitCommit, cx: &mut Context<Self>) -> AnyElement {
        let tk = ui.tk;
        let (sha, subject) = (c.sha.clone(), c.subject.clone());
        let target = Target::Commit {
            sha: c.sha.clone(),
            short: c.short.clone(),
            subject: c.subject.clone(),
        };
        let menu_open = matches!(&self.menu, Some((Target::Commit { sha: s, .. }, _)) if *s == c.sha);
        let refs = c.refs.strip_prefix("HEAD -> ").unwrap_or(&c.refs).to_owned();
        // Where the row ends, for the menu that the menu key opens: its last line is the row less its padding.
        let at = Rc::new(Cell::new(Point::default()));
        let (seen, keyed) = (at.clone(), at);
        let key_target = target.clone();
        // The second line: 11px in the button's `text-xs` line height.
        let (small, line) = (Size::Rem(0.6875), 0.6875 * 4. / 3.);
        div()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(last) = bounds.last() {
                    seen.set(last.bottom_left());
                }
            })
            .id(eid("commit", c.sha.clone()))
            // A button on the page: Tab reaches it, Enter and Space click it, the menu key opens its menu.
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.shadow(vec![ring_shadow(2., tk.ring)]))
            .on_key_down(cx.listener(move |rail, e: &KeyDownEvent, _, cx| {
                if Rail::is_menu_key(e) {
                    cx.stop_propagation();
                    rail.open_menu(key_target.clone(), keyed.get(), cx);
                }
            }))
            .flex()
            .flex_col()
            .gap(ui.r(0.125))
            .w_full()
            .rounded(ui.radius(0.8))
            .px(ui.r(0.5))
            .py(ui.r(0.375))
            .mend(ui, ui.lost(&[0.375, 0.125]) + ui.lost_line(line))
            .text(ui, Size::Xs)
            .cursor_pointer()
            .when(menu_open, |d| d.bg(tk.accent))
            .hover(move |s| s.bg(tk.accent))
            .on_click(cx.listener(move |rail, _, window, cx| rail.open_show(sha.clone(), subject.clone(), window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |rail, e: &MouseDownEvent, _, cx| rail.open_menu(target.clone(), e.position, cx)),
            )
            .child(
                div()
                    .truncate()
                    .medium()
                    .drop(ui, ui.lost(&[0.375]))
                    .lifted(ui, Size::Xs, 1.)
                    .child(c.subject.clone()),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .gap(ui.r(0.375))
                    .drop(ui, ui.lost(&[0.125]))
                    .text(ui, Size::Rem(0.6875))
                    // The button's `text-xs` line height is what the spans inherit.
                    .line_height(ui.line(0.6875 * 4. / 3.))
                    .text_color(tk.muted_foreground)
                    .child(
                        div()
                            .flex_none()
                            .mono(ui, Size::Rem(0.6875))
                            .line_height(ui.line(0.6875 * 4. / 3.))
                            .lifted_mono(ui, small, line)
                            .child(c.short.clone()),
                    )
                    .child(div().min_w_0().truncate().lifted(ui, small, line).child(format!(
                        "{} · {}",
                        c.author,
                        date(ui.locale, c.at)
                    )))
                    .when(!refs.is_empty(), |d| {
                        d.child(
                            div()
                                .ml_auto()
                                .flex_none()
                                .max_w_full()
                                .truncate()
                                .mono(ui, Size::Rem(0.6875))
                                .line_height(ui.line(0.6875 * 4. / 3.))
                                .lifted_mono(ui, small, line)
                                .child(refs),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn git_tab(&self, ui: &Ui, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let note = |text: SharedString, size: Size| {
            div()
                .px(ui.r(1.))
                .text(ui, size)
                .text_color(tk.muted_foreground)
                .child(text)
        };
        let body = match &self.git.overview.data {
            None => note(
                self.git
                    .overview
                    .error
                    .clone()
                    .map_or_else(|| ui.t("files.loading"), Into::into),
                Size::Xs,
            )
            .into_any_element(),
            Some(o) if o.state == RepoState::Nogit => note(ui.t("files.nogit"), Size::Sm).into_any_element(),
            Some(o) if o.state == RepoState::Norepo => div()
                .flex()
                .flex_col()
                .gap(ui.r(0.75))
                .px(ui.r(1.))
                .child(
                    div()
                        .text(ui, Size::Sm)
                        .text_color(tk.muted_foreground)
                        .child(ui.t("files.norepo")),
                )
                .child(
                    div().child(
                        Button::new("git-init", ui)
                            .size(BtnSize::Sm)
                            .pill()
                            .disabled(self.git.pending.is_some())
                            .on_click(cx.listener(|rail, _, window, cx| rail.act(Act::Git(GitOp::Init), window, cx)))
                            .child(ui.t("git.init")),
                    ),
                )
                .children(self.git.error.clone().map(|e| div().text(ui, Size::Xs).child(e)))
                .into_any_element(),
            Some(o) => self.repo(ui, o, window, cx).into_any_element(),
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(ScrollY::new(ui, "rail-git", body).fill())
    }

    fn repo(&self, ui: &Ui, o: &GitOverview, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let tk = ui.tk;
        let pending = self.git.pending.is_some();
        let files = self.changes.data.as_ref().map_or(&[][..], |c| &c.files[..]);
        let staged = files.iter().any(|f| f.staged);
        let conflicts = files.iter().filter(|f| f.conflict == Some(true)).count();
        let amend = self.git.amend;
        let empty_message = self.git.message.read(cx).value().trim().is_empty();
        let drift_text = drift(o.ahead, o.behind);
        let top = div()
            .flex()
            .items_center()
            .gap(ui.r(0.25))
            .mend(ui, ui.lost(&[0.75]))
            .shift(ui, ui.lost(&[0.75]))
            .px(ui.r(0.75))
            .child(
                div().flex_1().min_w_0().child(
                    Button::new("git-branches", ui)
                        .tip(ui.t("git.branches"))
                        .variant(Variant::Outline)
                        .size(BtnSize::Sm)
                        .pill()
                        .block_start()
                        .on_click(cx.listener(|rail, _, window, cx| rail.open_branches(window, cx)))
                        .child(icon("git-branch", ui.r(0.875), tk.foreground))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .lifted(ui, Size::Rem(0.8), 1.28)
                                .child(match &o.branch {
                                    Some(b) => b.clone(),
                                    None => ui
                                        .tp("git.detached", &[("head", Param::from(o.head.clone()))])
                                        .to_string(),
                                }),
                        )
                        .when(!drift_text.is_empty(), |d| {
                            d.child(
                                div()
                                    .ml_auto()
                                    .text(ui, Size::Xs)
                                    .lifted(ui, Size::Xs, 1.)
                                    .text_color(tk.muted_foreground)
                                    .font_features(crate::fonts::tabular())
                                    .child(drift_text.clone()),
                            )
                        }),
                ),
            )
            .child(self.sync_button(
                ui,
                "git-fetch",
                "refresh-cw",
                ui.t("git.fetch"),
                o.remotes.is_empty(),
                GitOp::Fetch,
                cx,
            ))
            .child(self.sync_button(
                ui,
                "git-pull",
                "arrow-down",
                ui.t("git.pull"),
                o.upstream.is_none(),
                GitOp::Pull,
                cx,
            ))
            .child(self.sync_button(
                ui,
                "git-push",
                "arrow-up",
                // A branch with no upstream yet is sent for the first time.
                ui.t(if o.upstream.is_some() {
                    "git.push"
                } else {
                    "git.publish"
                }),
                o.remotes.is_empty() || o.branch.is_none(),
                GitOp::Push,
                cx,
            ));
        let error = self.git.error.clone().map(|error| {
            div()
                .mx(ui.r(0.75))
                .rounded(ui.radius(1.))
                .bg(tk.muted)
                .px(ui.r(0.75))
                .py(ui.r(0.5))
                .mend(ui, ui.lost(&[0.5, 0.5, 0.75]))
                .text(ui, Size::Xs)
                .child(error)
        });
        let merging = o.merging.then(|| {
            let tone = if conflicts > 0 { tk.bad } else { tk.warn };
            div()
                .mx(ui.r(0.75))
                .flex()
                .items_center()
                .gap(ui.r(0.5))
                .rounded(ui.radius(1.))
                .border_1()
                .border_color(tone.opacity(0.4))
                .bg(tone.opacity(0.1))
                .px(ui.r(0.75))
                .py(ui.r(0.5))
                .mend(ui, ui.lost(&[0.5, 0.5, 1.5, 0.75]))
                .text(ui, Size::Xs)
                .text_color(tone)
                .child(icon("git-merge", ui.r(1.), tone))
                .child(div().flex_1().child(if conflicts > 0 {
                    ui.tp("git.mergingConflicts", &[("n", Param::from(conflicts as u64))])
                } else {
                    ui.t("git.merging")
                }))
                .child(
                    Button::new("git-abort", ui)
                        .variant(Variant::Outline)
                        .size(BtnSize::Xs)
                        .pill()
                        .disabled(pending)
                        .on_click(cx.listener(|rail, _, window, cx| {
                            let text = super::translate_with(cx, "git.abortConfirm", &[]);
                            rail.confirm(
                                text,
                                "git.abortMerge",
                                |rail, window, cx| rail.run_op(GitOp::AbortMerge, window, cx),
                                window,
                                cx,
                            );
                        }))
                        .child(div().text_color(tk.foreground).child(ui.t("git.abortMerge"))),
                )
        });
        let can_commit = !pending && (amend || (!empty_message && !files.is_empty()));
        let form = div()
            .px(ui.r(0.75))
            .shift(ui, ui.lost(&[0.75]))
            .flex()
            .flex_col()
            .gap(ui.r(0.5))
            .mend(ui, ui.lost(&[0.5, 1.75, 0.75]))
            .capture_key_down(cx.listener(|rail, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" && (e.keystroke.modifiers.control || e.keystroke.modifiers.platform) {
                    cx.stop_propagation();
                    rail.commit(window, cx);
                }
            }))
            .child(TextArea::new(ui, "git-message", &self.git.message).min_h(3.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.5))
                    .child(
                        div()
                            .id("git-amend")
                            .flex()
                            .items_center()
                            .gap(ui.r(0.375))
                            .text(ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .when(!o.head.is_empty(), |d| {
                                d.cursor_pointer().on_click(cx.listener(|rail, _, _, cx| {
                                    rail.git.amend = !rail.git.amend;
                                    cx.notify();
                                }))
                            })
                            .child(checkbox(ui, amend, o.head.is_empty()))
                            .child(super::xs(ui, ui.t("git.amend"))),
                    )
                    .child(
                        div().ml_auto().child(
                            Button::new("git-commit", ui)
                                .size(BtnSize::Sm)
                                .pill()
                                .disabled(!can_commit)
                                .on_click(cx.listener(|rail, _, window, cx| rail.commit(window, cx)))
                                .tip(if staged || amend {
                                    SharedString::default()
                                } else {
                                    ui.t("git.commitAllHint")
                                })
                                .child(ui.t(if staged || amend { "git.commit" } else { "git.commitAll" })),
                        ),
                    ),
            );
        let stashes = div()
            .flex()
            .flex_col()
            .gap(ui.r(0.375))
            .px(ui.r(0.75))
            .mend(ui, -ui.lost(&[0.375]))
            .shift(ui, ui.lost(&[0.75]))
            .child(
                div().flex().mend(ui, ui.lost(&[1.5, 0.375])).child(
                    Button::new("git-stash", ui)
                        .variant(Variant::Outline)
                        .size(BtnSize::Xs)
                        .pill()
                        .disabled(pending || files.is_empty())
                        .on_click(cx.listener(|rail, _, window, cx| {
                            let text = super::translate_with(cx, "git.stashPrompt", &[]);
                            rail.prompt(
                                text,
                                String::new(),
                                "git.stash",
                                |rail, message, window, cx| {
                                    rail.run_op(GitOp::Stash { message: Some(message) }, window, cx)
                                },
                                window,
                                cx,
                            );
                        }))
                        .child(icon("archive", ui.r(0.75), tk.foreground))
                        .child(ui.t("git.stash")),
                ),
            )
            .children(o.stashes.iter().map(|s| {
                let (view, pop, apply, drop) = (s.clone(), s.clone(), s.clone(), s.clone());
                div()
                    .id(eid("stash", s.r#ref.clone()))
                    .flex()
                    .items_center()
                    .gap(ui.r(0.25))
                    .rounded(ui.radius(1.))
                    .border_1()
                    .border_color(tk.border)
                    .bg(tk.background)
                    .px(ui.r(0.5))
                    .py(ui.r(0.25))
                    .mend(ui, ui.lost(&[0.25, 0.25, 1.5, 0.375]))
                    .text(ui, Size::Xs)
                    .child(
                        div()
                            .id(eid("stash-view", s.r#ref.clone()))
                            .tip(s.subject.clone())
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(cx.listener(move |rail, _, window, cx| {
                                rail.open_show(view.r#ref.clone(), view.subject.clone(), window, cx)
                            }))
                            .child(s.subject.clone()),
                    )
                    .child(
                        Button::new(eid("stash-pop", s.r#ref.clone()), ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Xs)
                            .disabled(pending)
                            .on_click(cx.listener(move |rail, _, window, cx| {
                                rail.run_op(
                                    GitOp::StashPop {
                                        r#ref: pop.r#ref.clone(),
                                    },
                                    window,
                                    cx,
                                )
                            }))
                            .child(ui.t("git.stashPop")),
                    )
                    .child(
                        Button::new(eid("stash-apply", s.r#ref.clone()), ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Xs)
                            .disabled(pending)
                            .on_click(cx.listener(move |rail, _, window, cx| {
                                rail.run_op(
                                    GitOp::StashApply {
                                        r#ref: apply.r#ref.clone(),
                                    },
                                    window,
                                    cx,
                                )
                            }))
                            .child(ui.t("git.stashApply")),
                    )
                    .child(
                        Button::new(eid("stash-drop", s.r#ref.clone()), ui)
                            .tip(ui.t("git.stashDrop"))
                            .variant(Variant::Ghost)
                            .size(BtnSize::Icon)
                            .dim(1.5)
                            .disabled(pending)
                            .on_click(cx.listener(move |rail, _, window, cx| {
                                let text = super::translate_with(cx, "git.stashDropConfirm", &[]);
                                let r#ref = drop.r#ref.clone();
                                rail.confirm(
                                    text,
                                    "git.stashDrop",
                                    move |rail, window, cx| rail.run_op(GitOp::StashDrop { r#ref }, window, cx),
                                    window,
                                    cx,
                                );
                            }))
                            .child(icon("trash", ui.r(0.875), tk.foreground)),
                    )
            }));
        let changes = self.changes_panel(ui, pending, window, cx).mend(ui, ui.lost(&[0.75]));
        let history = div()
            .flex()
            .flex_col()
            .gap(ui.r(0.125))
            .mend(ui, -ui.lost(&[0.125]))
            .shift(ui, ui.lost(&[0.75]))
            .px(ui.r(0.75))
            .children(o.log.iter().map(|c| self.commit_row(ui, c, cx)))
            .when(o.log.is_empty(), |d| {
                d.child(
                    div()
                        .px(ui.r(0.5))
                        .text(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .child(ui.t("git.noCommits")),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(ui.r(0.75))
            .pb(ui.r(1.))
            .child(top)
            .children(error)
            .children(merging)
            .child(form)
            .child(changes)
            .child(Self::section(
                ui,
                "git-stashes",
                ui.t("git.stashes"),
                o.stashes.len(),
                self.git.stashes_open,
                stashes,
                cx,
            ))
            .child(Self::section(
                ui,
                "git-history",
                ui.t("git.history"),
                o.log.len(),
                self.git.history_open,
                history,
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{date, drift};
    use fstack_core::Locale;

    #[test]
    fn the_drift_of_a_branch_reads_as_the_page_writes_it() {
        assert_eq!(drift(0, 0), "");
        assert_eq!(drift(1, 0), "↑1");
        assert_eq!(drift(0, 2), "↓2");
        assert_eq!(drift(1, 2), "↓2 ↑1");
    }

    #[test]
    fn a_commit_date_is_medium_date_and_short_time() {
        let en = date(Locale::En, 1_700_000_000_000);
        assert!(en.contains("2023") && en.contains(", "), "{en}");
        assert!(date(Locale::Th, 1_700_000_000_000).contains("2566"));
    }
}
