//! `components/rail/file-explorer.tsx`: the workspace folder as a tree, read one folder at a time.

use super::Mend as _;
use super::{Loaded, Rail, RailEvent, Target};
use crate::backend;
use crate::tabs::file_icon::{dir_icon, file_icon};
use crate::ui::{BtnSize, Button, ScrollY, Size, Tip, Tw, Ui, Variant, icon, ring_shadow};
use fstack_core::{ChangeKind, FileChange, FileEntry};
use fstack_folder::files::Listing;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Default)]
pub struct Files {
    /// Folders the user opened, by path relative to the workspace folder.
    pub open: HashSet<String>,
    /// What each folder listed ("" is the root).
    pub dirs: HashMap<String, Loaded<Listing>>,
}

/// What a row needs to know about the changes.
struct Marks<'a> {
    changed: HashMap<&'a str, &'a FileChange>,
    /// Folders holding a change, at any depth.
    dirty: HashSet<String>,
}

/// The words of a change's letter, which the page gives it as its title.
fn kind_key(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Modified => "files.kind.modified",
        ChangeKind::Added => "files.kind.added",
        ChangeKind::Deleted => "files.kind.deleted",
        ChangeKind::Renamed => "files.kind.renamed",
        ChangeKind::Untracked => "files.kind.untracked",
    }
}

pub fn letter(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Modified => "M",
        ChangeKind::Added => "A",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::Untracked => "U",
    }
}

/// Git's usual colors, so a change reads at a glance: changed amber, new green, gone red, moved blue.
pub fn tone(tk: &crate::theme::Tokens, kind: ChangeKind) -> Hsla {
    match kind {
        ChangeKind::Modified => tk.warn,
        ChangeKind::Added | ChangeKind::Untracked => tk.ok,
        ChangeKind::Deleted => tk.bad,
        ChangeKind::Renamed => tk.info,
    }
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

impl Rail {
    /// Reads the root and every open folder: the ones not read yet, or all of them with `all`.
    pub(super) fn load_tree(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let dirs: Vec<String> = std::iter::once(String::new())
            .chain(self.files.open.iter().cloned())
            .collect();
        for rel in dirs {
            if all || self.files.dirs.get(&rel).is_none_or(Loaded::pending) {
                self.load_dir(rel, window, cx);
            }
        }
    }

    fn load_dir(&mut self, rel: String, window: &mut Window, cx: &mut Context<Self>) {
        let (env, id, key) = (self.env.clone(), self.id.clone(), rel.clone());
        self.fetch(
            async move { backend::tree(&env, &id, &rel).await },
            move |rail| rail.files.dirs.entry(key.clone()).or_default(),
            window,
            cx,
            |_, _, _| {},
        );
    }

    pub(super) fn toggle_dir(&mut self, rel: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.files.open.remove(&rel) {
            self.files.open.insert(rel.clone());
            if self.files.dirs.get(&rel).is_none_or(Loaded::pending) {
                self.load_dir(rel, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn tree(&self, ui: &Ui, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let files = self.changes().map_or(&[][..], |c| &c.files[..]);
        let mut marks = Marks {
            changed: files.iter().map(|f| (f.path.as_str(), f)).collect(),
            dirty: HashSet::new(),
        };
        for f in files {
            let parts: Vec<&str> = f.path.split('/').collect();
            for i in 1..parts.len() {
                marks.dirty.insert(parts[..i].join("/"));
            }
        }
        let mut rows = Vec::new();
        self.dir_rows(ui, &marks, "", 0, &mut rows, cx);
        let bar = div()
            .flex()
            .items_center()
            .gap(ui.r(0.25))
            .px(ui.r(0.25))
            .text(ui, Size::Xs)
            .text_color(tk.muted_foreground)
            .mend(ui, ui.lost(&[1.75, 0.5]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .shift(ui, ui.lost(&[0.25]))
                    .lifted(ui, Size::Xs, 1.)
                    .child(ui.t("tree.hint")),
            )
            .child(
                Button::new("files-graph", ui)
                    .variant(Variant::Ghost)
                    .size(BtnSize::Icon)
                    .dim(1.75)
                    .pill()
                    .text_color(tk.muted_foreground)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(RailEvent::OpenGraph)))
                    .tip(ui.t("graph.open"))
                    .child(icon("network", ui.r(0.875), tk.muted_foreground)),
            )
            .child(
                Button::new("files-refresh", ui)
                    .variant(Variant::Ghost)
                    .size(BtnSize::Icon)
                    .dim(1.75)
                    .pill()
                    .text_color(tk.muted_foreground)
                    .on_click(cx.listener(|rail, _, window, cx| rail.load_tree(true, window, cx)))
                    .tip(ui.t("files.refresh"))
                    .child(icon("refresh-cw", ui.r(0.875), tk.muted_foreground)),
            );
        let tree = div()
            .id("files-tree")
            .min_h(ui.r(6.))
            .mono(ui, Size::Xs)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|rail, e: &MouseDownEvent, _, cx| {
                    rail.open_menu(
                        Target::Path {
                            path: String::new(),
                            dir: true,
                            tree: true,
                        },
                        e.position,
                        cx,
                    )
                }),
            )
            .children(rows);
        let content = div()
            .flex()
            .flex_col()
            .gap(ui.r(0.5))
            .px(ui.r(0.75))
            .shift(ui, ui.lost(&[0.75]))
            .pb(ui.r(1.))
            .child(bar)
            .child(tree);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(ScrollY::new(ui, "rail-files", content).fill())
    }

    /// The rows of one folder and, below each open folder, its own.
    fn dir_rows(
        &self,
        ui: &Ui,
        marks: &Marks,
        rel: &str,
        depth: usize,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let tk = ui.tk;
        let pad = ui.r(depth as f32 * 0.75 + 0.25);
        let note = |id: &str, text: SharedString| {
            div()
                .id(SharedString::from(format!("note-{rel}-{id}")))
                .pl(pad)
                .py(ui.r(0.25))
                .mend(ui, ui.lost(&[0.25, 0.25]))
                .text(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .child(text)
                .into_any_element()
        };
        let listing = self.files.dirs.get(rel);
        let Some(listing) = listing.filter(|l| !l.pending()) else {
            return out.push(note("loading", ui.t("files.loading")));
        };
        let Some(data) = &listing.data else {
            let error = listing.error.clone().unwrap_or_default();
            return out.push(
                div()
                    .id(SharedString::from(format!("error-{rel}")))
                    .pl(pad)
                    .py(ui.r(0.25))
                    .text(ui, Size::Xs)
                    .child(error)
                    .into_any_element(),
            );
        };
        if data.entries.is_empty() {
            return out.push(note("empty", ui.t("tree.empty")));
        }
        for e in &data.entries {
            let path = join(rel, &e.name);
            let open = self.files.open.contains(&path);
            out.push(self.row(ui, marks, e, &path, depth, open, cx));
            if e.dir && open {
                self.dir_rows(ui, marks, &path, depth + 1, out, cx);
            }
        }
        if data.truncated {
            out.push(note("truncated", ui.t("tree.truncated")));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        ui: &Ui,
        marks: &Marks,
        e: &FileEntry,
        path: &str,
        depth: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tk = ui.tk;
        let change = marks.changed.get(path).copied();
        let viewing = !e.dir && self.viewing.as_deref() == Some(path);
        let menu_open = matches!(&self.menu, Some((Target::Path { path: p, .. }, _)) if p == path);
        let (click_path, menu_path, dir) = (path.to_owned(), path.to_owned(), e.dir);
        let muted = e.ignored == Some(true);
        // Where the row sits, for the menu that the menu key opens: the page's row is a button and the browser says where.
        let at = Rc::new(Cell::new(Point::default()));
        let (seen, keyed) = (at.clone(), at);
        div()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(first) = bounds.first() {
                    seen.set(first.bottom_left());
                }
            })
            .id(SharedString::from(format!("row-{path}")))
            .tip(path.to_owned())
            // A button: Tab reaches it, Enter and Space click it, and it shows a ring while the keyboard is on it.
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.shadow(vec![ring_shadow(2., tk.ring)]))
            .on_key_down(cx.listener({
                let path = path.to_owned();
                move |rail, e: &KeyDownEvent, _, cx| {
                    if Rail::is_menu_key(e) {
                        cx.stop_propagation();
                        let target = Target::Path {
                            path: path.clone(),
                            dir,
                            tree: true,
                        };
                        rail.open_menu(target, keyed.get(), cx);
                    }
                }
            }))
            .flex()
            .w_full()
            .items_center()
            .gap(ui.r(0.375))
            .rounded(ui.radius(0.8))
            .py(ui.r(0.25))
            .mend(ui, ui.lost(&[0.25, 0.25]))
            .pr(ui.r(0.375))
            .pl(ui.r(depth as f32 * 0.75 + 0.25))
            .cursor_pointer()
            .when(muted, |d| d.text_color(tk.muted_foreground.opacity(0.7)))
            .when(viewing || menu_open, |d| d.bg(tk.accent))
            .hover(move |s| s.bg(tk.accent))
            .on_click(cx.listener(move |rail, _, window, cx| {
                if dir {
                    rail.toggle_dir(click_path.clone(), window, cx)
                } else {
                    cx.emit(RailEvent::OpenFile(click_path.clone()))
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |rail, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    rail.open_menu(
                        Target::Path {
                            path: menu_path.clone(),
                            dir,
                            tree: true,
                        },
                        e.position,
                        cx,
                    )
                }),
            )
            .child(
                div()
                    .flex_none()
                    .size(ui.r(0.75))
                    .shift(ui, ui.lost(&[depth as f32 * 0.75 + 0.25]))
                    .when(e.dir, |d| {
                        d.child(icon(
                            if open { "chevron-down" } else { "chevron-right" },
                            ui.r(0.75),
                            tk.muted_foreground,
                        ))
                    }),
            )
            .child(div().flex_none().shift(ui, ui.lost(&[0.75, 0.375])).child(if e.dir {
                dir_icon(&tk, open, ui.r(1.)).into_any_element()
            } else {
                file_icon(&tk, &e.name, ui.r(1.)).into_any_element()
            }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .shift(ui, ui.lost(&[0.375]))
                    .lifted_mono(ui, Size::Xs, 1.)
                    .when(e.link == Some(true), |d| d.italic())
                    .child(e.name.clone()),
            )
            .children(match change {
                Some(f) => Some(
                    div()
                        .id(SharedString::from(format!("kind-{path}")))
                        .tip(ui.t(kind_key(f.kind)))
                        .flex_none()
                        .semibold()
                        .text_color(super::files::tone(&tk, f.kind))
                        .child(letter(f.kind))
                        .into_any_element(),
                ),
                None => (e.dir && marks.dirty.contains(path)).then(|| {
                    div()
                        .flex_none()
                        .size(ui.r(0.375))
                        .rounded_full()
                        .bg(tk.warn)
                        .into_any_element()
                }),
            })
            .into_any_element()
    }
}
