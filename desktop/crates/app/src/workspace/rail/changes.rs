//! `components/rail/changes-panel.tsx`: the files `git status` lists, grouped by who changed them, each with its diff.

use super::eid;
use super::files::{letter, tone};
use super::{Loaded, Rail, Target};
use crate::backend;
use crate::ui::{BtnSize, Button, ScrollY, Size, Tip, Tw, Ui, Variant, icon, ring_shadow};
use crate::workspace::markdown::Spread;
use fstack_core::{DiffLayer, FileChange, FileDiff, GitOp, Param, RepoState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A diff longer than this is cut when drawn: every line is an element, and the runtime already cuts at 300 KB.
// shortcut: no virtual list, the rest of a very long diff is not drawn; draw only the lines in view when one needs it.
pub(super) const LINES: usize = 2000;

#[derive(Default)]
pub struct Diffs {
    /// Files whose diff is open, by path.
    pub open: HashSet<String>,
    pub files: HashMap<String, Loaded<FileDiff>>,
}

/// A diff without its file headers. Headers only come before the first hunk: after it, "--- " is a removed "-- " line.
pub fn diff_lines(text: &str) -> Vec<&str> {
    const HEAD: [&str; 8] = [
        "diff --git",
        "index ",
        "--- ",
        "+++ ",
        "new file mode",
        "deleted file mode",
        "similarity index",
        "rename from ",
    ];
    let lines: Vec<&str> = text.split('\n').collect();
    let body = lines.iter().position(|l| l.starts_with("@@"));
    lines
        .into_iter()
        .enumerate()
        .filter(|(i, l)| {
            body.is_some_and(|b| *i >= b) || !(HEAD.iter().any(|h| l.starts_with(h)) || l.starts_with("rename to "))
        })
        .map(|(_, l)| l)
        .collect()
}

/// 11px text under a fractional line height. The browser rounds the space above such a line down and GPUI does not, so the
/// words go a pixel up.
pub(super) fn raised(text: impl Into<SharedString>) -> Div {
    div().relative().top(px(-1.)).child(text.into())
}

impl Rail {
    /// Reads every open diff again: the files changed, so the diffs may have.
    pub(super) fn load_diffs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<String> = self.diffs.open.iter().cloned().collect();
        for path in open {
            self.load_diff(path, window, cx);
        }
    }

    fn load_diff(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let (env, id, key, file) = (self.env.clone(), self.id.clone(), path.clone(), path);
        self.fetch(
            async move { backend::diff(&env, &id, &file).await },
            move |rail| rail.diffs.files.entry(key.clone()).or_default(),
            window,
            cx,
            |_, _, _| {},
        );
    }

    pub(super) fn toggle_diff(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.diffs.open.remove(&path) {
            self.diffs.open.insert(path.clone());
            self.load_diff(path, window, cx);
        }
        cx.notify();
    }

    /// "Mark all as seen": the baseline moves to now, and the files are read again.
    pub(super) fn mark_seen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (env, id) = (self.env.clone(), self.id.clone());
        Self::ask(
            async move { backend::reset_baseline(&env, &id).await },
            window,
            cx,
            |rail, _, window, cx| rail.load_changes(window, cx),
        );
    }

    fn diff_view(&self, ui: &Ui, path: &str) -> Div {
        let tk = ui.tk;
        let Some(diff) = self.diffs.files.get(path).filter(|d| !d.pending()) else {
            return div()
                .border_t_1()
                .border_color(tk.border)
                .px(ui.r(0.75))
                .py(ui.r(0.5))
                .text(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .child(ui.t("files.loading"));
        };
        let Some(data) = &diff.data else {
            return div()
                .border_t_1()
                .border_color(tk.border)
                .px(ui.r(0.75))
                .py(ui.r(0.5))
                .text(ui, Size::Xs)
                .child(diff.error.clone().unwrap_or_default());
        };
        // Staged and unstaged changes are diffed separately, so one cannot hide the other; a single layer needs no heading.
        let headed = data.parts.len() > 1;
        let mut rows: Vec<AnyElement> = Vec::new();
        // `leading-relaxed` at 11px is 17.875px a line, which GPUI rounds: each line's box takes whole pixels that keep the total.
        let mut spread = Spread::default();
        let mut line = |text: SharedString| raised(text).h(px(spread.next(ui.rem * 0.6875 * 1.625)));
        for (n, part) in data.parts.iter().enumerate() {
            if headed {
                let key = match part.layer {
                    DiffLayer::Staged => "files.layer.staged",
                    DiffLayer::Unstaged => "files.layer.unstaged",
                    DiffLayer::New => "files.layer.new",
                };
                rows.push(
                    div()
                        .id(("layer", n))
                        .px(ui.r(0.75))
                        .pt(ui.r(0.375))
                        .pb(ui.r(0.125))
                        .text(ui, Size::Rem(0.6875))
                        .line_height(relative(1.625))
                        .medium()
                        .text_color(tk.muted_foreground)
                        .child(line(ui.t(key)))
                        .into_any_element(),
                );
            }
            if part.binary == Some(true) {
                rows.push(
                    div()
                        .id(("binary", n))
                        .px(ui.r(0.75))
                        .text(ui, Size::Rem(0.6875))
                        .line_height(relative(1.625))
                        .text_color(tk.muted_foreground)
                        .child(line(ui.t("files.binary")))
                        .into_any_element(),
                );
            }
            for (i, l) in diff_lines(&part.text).into_iter().take(LINES).enumerate() {
                let hunk = l.starts_with("@@");
                rows.push(
                    div()
                        .id(("line", n * 1_000_000 + i))
                        .px(ui.r(0.75))
                        .when(l.starts_with('+'), |d| d.bg(tk.ok.opacity(0.15)))
                        .when(l.starts_with('-'), |d| d.bg(tk.bad.opacity(0.15)))
                        .when(hunk, |d| d.pt(ui.r(0.25)).text_color(tk.info))
                        .whitespace_nowrap()
                        .child(line(if l.is_empty() { " ".into() } else { l.to_owned().into() }))
                        .into_any_element(),
                );
            }
        }
        let body = div()
            .py(ui.r(0.25))
            .mono(ui, Size::Rem(0.6875))
            .line_height(relative(1.625))
            .children(rows);
        div()
            .border_t_1()
            .border_color(tk.border)
            .child(
                div()
                    .flex()
                    .max_h(ui.r(20.))
                    .overflow_hidden()
                    .child(ScrollY::new(ui, format!("diff-{path}"), body).both()),
            )
            .when(data.truncated, |d| {
                d.child(
                    div()
                        .px(ui.r(0.75))
                        .py(ui.r(0.375))
                        .text(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .child(ui.t("files.truncated")),
                )
            })
    }

    fn change_row(&self, ui: &Ui, f: &FileChange, pending: bool, cx: &mut Context<Self>) -> AnyElement {
        let tk = ui.tk;
        let open = self.diffs.open.contains(&f.path);
        let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_owned();
        let dir = f.path[..f.path.len() - name.len()].to_owned();
        let can_stage = f.unstaged || f.kind == fstack_core::ChangeKind::Untracked;
        let by = [
            f.by.as_ref().map(|b| b.join(", ")).unwrap_or_default(),
            if f.kind == fstack_core::ChangeKind::Untracked {
                String::new()
            } else if f.staged && f.unstaged {
                ui.t("files.both").to_string()
            } else if f.staged {
                ui.t("files.staged").to_string()
            } else {
                String::new()
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let act = |id: &'static str, icon_name: &'static str, op: GitOp| {
            Button::new(eid(id, f.path.clone()), ui)
                .tip(ui.t(&format!("git.{id}")))
                .variant(Variant::Ghost)
                .size(BtnSize::Icon)
                .dim(1.5)
                .disabled(pending)
                .on_click(cx.listener(move |rail, _, window, cx| rail.act(super::Act::Git(op.clone()), window, cx)))
                .child(icon(icon_name, ui.r(0.875), tk.foreground))
        };
        let path = f.path.clone();
        let (menu_path, key_path) = (f.path.clone(), f.path.clone());
        // Where the header sits, for the menu that the menu key opens: below its lower left corner.
        let at = Rc::new(Cell::new(Point::default()));
        let (seen, keyed) = (at.clone(), at);
        div()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(first) = bounds.first() {
                    seen.set(first.bottom_left());
                }
            })
            .id(eid("change", f.path.clone()))
            // The menu key opens the card's menu from anything inside it, as the page's right-click menu does.
            .on_key_down(cx.listener(move |rail, e: &KeyDownEvent, _, cx| {
                if Rail::is_menu_key(e) {
                    cx.stop_propagation();
                    let target = Target::Path {
                        path: key_path.clone(),
                        dir: false,
                        tree: false,
                    };
                    rail.open_menu(target, keyed.get(), cx);
                }
            }))
            .overflow_hidden()
            .rounded(ui.radius(1.))
            .border_1()
            .border_color(tk.border)
            .bg(tk.background)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |rail, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    rail.open_menu(
                        Target::Path {
                            path: menu_path.clone(),
                            dir: false,
                            tree: false,
                        },
                        e.position,
                        cx,
                    )
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id(eid("change-toggle", f.path.clone()))
                            .tip(match &f.from {
                                Some(from) => format!("{from} → {}", f.path),
                                None => f.path.clone(),
                            })
                            // A button: Tab reaches it, Enter and Space click it.
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(|s| s.shadow(vec![ring_shadow(2., tk.ring.opacity(0.5))]))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(ui.r(0.5))
                            .px(ui.r(0.625))
                            .py(ui.r(0.375))
                            .text(ui, Size::Xs)
                            .cursor_pointer()
                            .hover(move |s| s.bg(tk.accent))
                            .on_click(
                                cx.listener(move |rail, _, window, cx| rail.toggle_diff(path.clone(), window, cx)),
                            )
                            .child(div().flex_none().size(ui.r(0.75)).child(icon(
                                if open { "chevron-down" } else { "chevron-right" },
                                ui.r(0.75),
                                tk.foreground,
                            )))
                            .child(
                                div()
                                    .flex_none()
                                    .w(ui.r(0.75))
                                    .mono(ui, Size::Xs)
                                    .semibold()
                                    .text_color(if f.conflict == Some(true) {
                                        tk.bad
                                    } else {
                                        tone(&tk, f.kind)
                                    })
                                    .child(if f.conflict == Some(true) { "!" } else { letter(f.kind) }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(div().flex_none().medium().child(name))
                                    .when(!dir.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .ml(ui.r(0.375))
                                                .min_w_0()
                                                .truncate()
                                                .text_color(tk.muted_foreground)
                                                .child(dir),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text(ui, Size::Rem(0.6875))
                                    // Inside the row's `text-xs`, whose line height this inherits.
                                    .line_height(relative(4. / 3.))
                                    .text_color(tk.muted_foreground)
                                    .child(by),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .pr(ui.r(0.25))
                            .when(can_stage, |d| {
                                d.child(act(
                                    "stage",
                                    "plus",
                                    GitOp::Stage {
                                        paths: vec![f.path.clone()],
                                    },
                                ))
                            })
                            .when(f.staged, |d| {
                                d.child(act(
                                    "unstage",
                                    "minus",
                                    GitOp::Unstage {
                                        paths: vec![f.path.clone()],
                                    },
                                ))
                            })
                            .child(
                                Button::new(eid("discard", f.path.clone()), ui)
                                    .tip(ui.t("git.discard"))
                                    .variant(Variant::Ghost)
                                    .size(BtnSize::Icon)
                                    .dim(1.5)
                                    .disabled(pending)
                                    .on_click({
                                        let path = f.path.clone();
                                        cx.listener(move |rail, _, window, cx| {
                                            rail.act(super::Act::Discard(path.clone()), window, cx)
                                        })
                                    })
                                    .child(icon("undo-2", ui.r(0.875), tk.foreground)),
                            ),
                    ),
            )
            .children(open.then(|| self.diff_view(ui, &f.path)))
            .into_any_element()
    }

    /// The Git tab's list of changed files: grouped by who changed them, each row opening its diff. `spread` is the tab's.
    pub(super) fn changes_panel(
        &self,
        ui: &Ui,
        pending: bool,
        spread: &mut Spread,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tk = ui.tk;
        let data = self.changes.data.as_ref();
        let team: Vec<&FileChange> = data.map_or(vec![], |d| {
            d.files
                .iter()
                .filter(|f| f.by.as_ref().is_some_and(|b| !b.is_empty()))
                .collect()
        });
        let outside: Vec<&FileChange> = data.map_or(vec![], |d| {
            d.files
                .iter()
                .filter(|f| f.by.as_ref().is_some_and(Vec::is_empty))
                .collect()
        });
        let before: Vec<&FileChange> = data.map_or(vec![], |d| d.files.iter().filter(|f| f.by.is_none()).collect());
        let mut group =
            |title: SharedString, files: &[&FileChange], hint: Option<SharedString>, cx: &mut Context<Self>| {
                (!files.is_empty()).then(|| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui.r(0.375))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(ui.r(0.375))
                                .px(ui.r(0.25))
                                .text(ui, Size::Xs)
                                .medium()
                                .text_color(tk.muted_foreground)
                                .child(title)
                                .child(
                                    div()
                                        .font_features(crate::fonts::tabular())
                                        .child(files.len().to_string()),
                                ),
                        )
                        .children(hint.map(|hint| {
                            // How many lines the hint wraps to shows once it is drawn: until then it takes the height GPUI gives it.
                            let lines =
                                window.use_keyed_state(SharedString::from(format!("{hint}-lines")), cx, |_, _| 0f32);
                            let line = ui.rem * 0.6875 * 1.625;
                            let height = spread.next(line * *lines.read(cx));
                            div()
                                .when(height > 0., |d| d.h(px(height)))
                                .on_children_prepainted(move |bounds, _, cx| {
                                    let Some(text) = bounds.first() else { return };
                                    let now = (f32::from(text.size.height) / line).round();
                                    lines.update(cx, |l, cx| {
                                        if *l != now {
                                            *l = now;
                                            cx.notify();
                                        }
                                    });
                                })
                                .px(ui.r(0.25))
                                .text(ui, Size::Rem(0.6875))
                                .line_height(relative(1.625))
                                .text_color(tk.muted_foreground)
                                .child(raised(hint))
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(ui.r(0.375))
                                .children(files.iter().map(|f| self.change_row(ui, f, pending, cx))),
                        )
                })
            };
        let any = data.is_some_and(|d| !d.files.is_empty());
        let staged = data.is_some_and(|d| d.files.iter().any(|f| f.staged));
        let toolbar =
            div()
                .flex()
                .items_center()
                .gap(ui.r(0.5))
                .px(ui.r(0.25))
                .text(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .child(div().min_w_0().truncate().child(match data {
                    Some(d) => ui.tp(
                        "files.checked",
                        &[("time", Param::from(super::format::time(ui.locale, d.at)))],
                    ),
                    None => ui.t("files.loading"),
                }))
                .when(any, |d| {
                    d.child(
                        div().ml_auto().child(
                            Button::new("git-stage-all", ui)
                                .variant(Variant::Ghost)
                                .size(BtnSize::Xs)
                                .pill()
                                .disabled(pending)
                                .on_click(cx.listener(|rail, _, window, cx| {
                                    rail.act(super::Act::Git(GitOp::StageAll), window, cx)
                                }))
                                .text_color(tk.muted_foreground)
                                .child(icon("plus", ui.r(0.75), tk.muted_foreground))
                                .child(ui.t("git.stageAll")),
                        ),
                    )
                    .when(staged, |d| {
                        d.child(
                            Button::new("git-unstage-all", ui)
                                .variant(Variant::Ghost)
                                .size(BtnSize::Xs)
                                .pill()
                                .disabled(pending)
                                .on_click(cx.listener(|rail, _, window, cx| {
                                    rail.act(super::Act::Git(GitOp::UnstageAll), window, cx)
                                }))
                                .text_color(tk.muted_foreground)
                                .child(icon("minus", ui.r(0.75), tk.muted_foreground))
                                .child(ui.t("git.unstageAll")),
                        )
                    })
                })
                .child(
                    div().when(!any, |d| d.ml_auto()).child(
                        Button::new("git-changes-refresh", ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Icon)
                            .dim(1.75)
                            .pill()
                            .disabled(self.changes.busy)
                            .on_click(cx.listener(|rail, _, window, cx| rail.load_changes(window, cx)))
                            .tip(ui.t("files.refresh"))
                            .text_color(tk.muted_foreground)
                            .child(icon("refresh-cw", ui.r(0.875), tk.muted_foreground)),
                    ),
                );
        let note = |key: &str| {
            div()
                .px(ui.r(0.25))
                .text(ui, Size::Sm)
                .text_color(tk.muted_foreground)
                .child(ui.t(key))
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(ui.r(1.))
            .px(ui.r(0.75))
            .pb(ui.r(1.))
            .child(toolbar);
        if let Some(error) = &self.changes.error {
            panel = panel.child(div().px(ui.r(0.25)).text(ui, Size::Xs).child(error.clone()));
        }
        match data.map(|d| d.state) {
            Some(RepoState::Nogit) => panel = panel.child(note("files.nogit")),
            Some(RepoState::Norepo) => panel = panel.child(note("files.norepo")),
            Some(RepoState::Ok) if !any => panel = panel.child(note("files.clean")),
            _ => {}
        }
        if let Some(d) = data.filter(|d| d.state == RepoState::Ok) {
            if d.baselined {
                panel = panel
                    .children(group(ui.t("files.byTeam"), &team, None, cx))
                    .children(group(
                        ui.t("files.outside"),
                        &outside,
                        Some(ui.t("files.outsideHint")),
                        cx,
                    ))
                    .children((team.len() + outside.len() > 0).then(|| {
                        div().flex().child(
                            Button::new("git-mark-seen", ui)
                                .variant(Variant::Outline)
                                .size(BtnSize::Xs)
                                .pill()
                                .on_click(cx.listener(|rail, _, window, cx| rail.mark_seen(window, cx)))
                                .child(ui.t("files.markSeen")),
                        )
                    }))
                    .children(group(ui.t("files.before"), &before, Some(ui.t("files.beforeHint")), cx));
            } else {
                let all: Vec<&FileChange> = d.files.iter().collect();
                panel = panel.children(group(ui.t("files.all"), &all, Some(ui.t("files.notStarted")), cx));
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::diff_lines;

    #[test]
    fn headers_go_before_the_first_hunk_only() {
        let text = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n--- not a header\n+b";
        assert_eq!(diff_lines(text), ["@@ -1 +1 @@", "-a", "--- not a header", "+b"]);
        assert_eq!(diff_lines("new file mode 100644\nplain"), ["plain"]);
    }
}
