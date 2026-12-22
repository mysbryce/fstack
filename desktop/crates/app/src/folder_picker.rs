//! `components/settings/folder-picker.tsx`: a folder browser on this computer, for people who would rather click than
//! paste a path.

use crate::backend::{self, Env, Failure};
use crate::ui::{
    BtnSize, Button, Dialog, ScrollY, Select, SelectOption, Size, TextField, Tip as _, Tw, Ui, Variant, dialog_footer,
    dialog_header, icon,
};
use fstack_core::FolderList;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

/// What the picker tells whoever opened it.
pub enum Picked {
    Folder(String),
    Closed,
}

impl EventEmitter<Picked> for FolderPicker {}

pub struct FolderPicker {
    env: Env,
    list: Option<FolderList>,
    /// The last path that did not open, with why: the list on screen stays.
    failed: Option<Failure>,
    path: Entity<InputState>,
}

/// `join` of the page: the folder's path with a name added, in the separator the path already uses.
pub fn join(dir: &str, name: &str) -> String {
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    if dir.ends_with(sep) {
        format!("{dir}{name}")
    } else {
        format!("{dir}{sep}{name}")
    }
}

/// A pasted path as the page cleans it: Explorer's "Copy as path" wraps it in quotes.
pub fn unquote(path: &str) -> String {
    let path = path.trim();
    path.strip_prefix('"')
        .and_then(|p| p.strip_suffix('"'))
        .unwrap_or(path)
        .to_owned()
}

impl FolderPicker {
    /// Opens at `start`; a start that no longer opens (a typo, a deleted folder) falls back to the home folder.
    pub fn new(env: Env, start: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&path, window, |this, state, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let typed = unquote(&state.read(cx).value());
                this.go(&typed, window, cx);
            }
        })
        .detach();
        let mut picker = FolderPicker {
            env,
            list: None,
            failed: None,
            path,
        };
        if !picker.open(start, window, cx) {
            picker.open("", window, cx);
        }
        picker
    }

    /// Shows `dir`'s folders, or keeps what is on screen and says why not.
    fn open(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match backend::folders(&self.env, dir) {
            Ok(list) => {
                self.path.update(cx, |s, cx| s.set_value(list.path.clone(), window, cx));
                self.list = Some(list);
                self.failed = None;
                cx.notify();
                true
            }
            Err(err) => {
                self.failed = Some(err);
                cx.notify();
                false
            }
        }
    }

    fn go(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open(dir, window, cx);
    }
}

impl Render for FolderPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = &Ui::new(window, cx);
        let tk = ui.tk;
        let list = self.list.clone();
        let here = list.as_ref().map(|l| l.path.clone()).unwrap_or_default();
        let root = list
            .as_ref()
            .and_then(|l| {
                l.roots
                    .iter()
                    .find(|r| here.to_lowercase().starts_with(&r.to_lowercase()))
                    .cloned()
            })
            .unwrap_or_default();
        let drives = list.as_ref().filter(|l| l.roots.len() > 1).map(|l| {
            Select::new(
                ui,
                "folder-drive",
                root.clone(),
                l.roots
                    .iter()
                    .map(|r| SelectOption::new("hard-drive", r.clone(), r.clone()).mono())
                    .collect(),
                {
                    let this = cx.entity();
                    move |value, window, cx| {
                        let value = value.to_string();
                        this.update(cx, |p, cx| p.go(&value, window, cx))
                    }
                },
            )
            .width(ui.r(6.))
            .mono()
        });
        let parent = list.as_ref().and_then(|l| l.parent.clone());
        let home = list.as_ref().map(|l| l.home.clone());
        let rows = list.iter().flat_map(|l| l.dirs.iter()).map(|name| {
            let target = join(&here, name);
            div()
                .id(SharedString::from(format!("dir-{name}")))
                .flex()
                .w_full()
                .items_center()
                .gap(ui.r(0.5))
                .rounded(ui.radius(0.8))
                .px(ui.r(0.5))
                .py(ui.r(0.375))
                .text(ui, Size::Sm)
                .cursor_pointer()
                .hover(move |s| s.bg(tk.accent))
                .on_click(cx.listener(move |this, _, window, cx| this.go(&target, window, cx)))
                .child(icon("folder", ui.r(1.), tk.muted_foreground))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(crate::thai::breakable(name).into_owned()),
                )
        });
        let empty = list.as_ref().is_some_and(|l| l.dirs.is_empty());
        let truncated = list.as_ref().is_some_and(|l| l.truncated);
        let note = |key: &str| {
            div()
                .px(ui.r(0.5))
                .py(ui.r(0.375))
                .text(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .child(ui.t(key))
        };
        let toolbar = div()
            .flex()
            .gap(ui.r(0.375))
            .children(drives)
            .child(
                Button::new("folder-up", ui)
                    .tip(ui.t("folder.up"))
                    .variant(Variant::Outline)
                    .size(BtnSize::Icon)
                    .disabled(parent.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(parent) = &parent {
                            this.go(parent, window, cx);
                        }
                    }))
                    .child(icon("arrow-up", ui.r(1.), tk.foreground)),
            )
            .child(
                Button::new("folder-home", ui)
                    .tip(ui.t("folder.home"))
                    .variant(Variant::Outline)
                    .size(BtnSize::Icon)
                    .disabled(home.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(home) = &home {
                            this.go(home, window, cx);
                        }
                    }))
                    .child(icon("house", ui.r(1.), tk.foreground)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextField::new(ui, "folder-path", &self.path).mono()),
            );
        let picked = here.clone();
        let this = cx.entity();
        Dialog::new(ui, "folder", move |_, cx| {
            this.update(cx, |_, cx| cx.emit(Picked::Closed))
        })
        .max_w(36.)
        .max_h(0.85)
        .child(dialog_header(ui, ui.t("folder.title"), ui.t("folder.desc"), None))
        .child(toolbar)
        .child(
            div()
                .h(ui.r(12.))
                .rounded(ui.radius(1.))
                .border_1()
                .border_color(tk.border)
                .child(
                    ScrollY::new(
                        ui,
                        "folder-list",
                        div()
                            .flex()
                            .flex_col()
                            .children(self.failed.as_ref().map(|f| {
                                div()
                                    .border_b_1()
                                    .border_color(tk.border)
                                    .px(ui.r(0.75))
                                    .py(ui.r(0.5))
                                    .text(ui, Size::Xs)
                                    .child(f.text(ui.locale))
                            }))
                            .child(div().flex().flex_col().p(ui.r(0.25)).children(rows))
                            .children(empty.then(|| note("folder.empty")))
                            .children(truncated.then(|| note("tree.truncated"))),
                    )
                    .fill(),
                ),
        )
        .child(
            dialog_footer(ui)
                .items_center()
                .justify_between()
                .child(
                    div()
                        .id("folder-here")
                        .min_w_0()
                        .truncate()
                        .mono(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .tip(here.clone())
                        .child(here),
                )
                .child(
                    Button::new("folder-use", ui)
                        .pill()
                        .disabled(self.list.is_none())
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Picked::Folder(picked.clone()))))
                        .child(ui.t("folder.use")),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it brings gpui's `test` attribute, which shadows the built-in.
    use super::{join, unquote};

    #[test]
    fn join_keeps_the_separator_of_the_path() {
        assert_eq!(join("F:\\Work", "app"), "F:\\Work\\app");
        assert_eq!(join("F:\\", "app"), "F:\\app");
        assert_eq!(join("/home/me", "app"), "/home/me/app");
        assert_eq!(join("/", "app"), "/app");
    }

    #[test]
    fn unquote_strips_the_quotes_of_copy_as_path() {
        assert_eq!(unquote(" \"F:\\My App\" "), "F:\\My App");
        assert_eq!(unquote("F:\\plain"), "F:\\plain");
        assert_eq!(unquote("\"half"), "\"half");
    }
}
