//! `components/settings/folder-picker.tsx`: a folder browser on this computer, for people who would rather click than
//! paste a path. A dialog of its own, or a step of the dialog that creates a workspace.

use crate::backend::{self, Env, Failure};
use crate::ui::{
    BtnSize, Button, Dialog, ScrollY, Size, TextField, Tip as _, Tw, Ui, Variant, autofocus, dialog_footer,
    dialog_header, icon,
};
use fstack_core::FolderList;
use gpui_kit::component::input::{Enter, Escape, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What the picker tells whoever opened it.
pub enum Picked {
    Folder(String),
    Closed,
}

impl EventEmitter<Picked> for FolderPicker {}

pub struct FolderPicker {
    env: Env,
    /// As a step of another dialog, with what a new folder is called there: each folder opened is the one picked.
    step: Option<String>,
    list: Option<FolderList>,
    /// The last path that did not open, or the folder that was not made, with why: the list on screen stays.
    failed: Option<Failure>,
    path: Entity<InputState>,
    /// The name box of a new folder, while it is up.
    naming: Option<Entity<InputState>>,
    /// Icon, message key and path of the folders people keep projects in.
    places: Vec<(&'static str, &'static str, String)>,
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

/// A workspace's name as the name of a folder, without what Windows takes in none.
fn folder_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .collect();
    kept.trim().trim_end_matches(['.', ' ']).to_owned()
}

impl FolderPicker {
    /// Opens at `start`; a start that no longer opens (a typo, a deleted folder) falls back to the home folder.
    pub fn new(env: Env, start: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = cx.new(|cx| InputState::new(window, cx));
        let places = [
            ("house", "folder.home", dirs::home_dir()),
            ("monitor", "folder.desktop", dirs::desktop_dir()),
            ("file-text", "folder.documents", dirs::document_dir()),
        ];
        let mut picker = FolderPicker {
            env,
            step: None,
            list: None,
            failed: None,
            path,
            naming: None,
            places: places
                .into_iter()
                .filter_map(|(icon, key, dir)| Some((icon, key, dir?.to_string_lossy().into_owned())))
                .collect(),
        };
        if !picker.open(start, window, cx) {
            picker.open("", window, cx);
        }
        picker
    }

    /// The picker as a step of the dialog for the workspace `name`.
    pub fn step(env: Env, start: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        FolderPicker {
            step: Some(folder_name(name)),
            ..Self::new(env, start, window, cx)
        }
    }

    /// Shows `dir`'s folders, or keeps what is on screen and says why not.
    fn open(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match backend::folders(&self.env, dir) {
            Ok(list) => {
                self.path.update(cx, |s, cx| s.set_value(list.path.clone(), window, cx));
                self.list = Some(list);
                self.failed = None;
                self.naming = None;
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

    pub(crate) fn go(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.open(dir, window, cx)
            && let (Some(_), Some(list)) = (&self.step, &self.list)
        {
            cx.emit(Picked::Folder(list.path.clone()));
        }
    }

    /// Asks for the name of a new folder in the one on screen.
    pub(crate) fn name_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = Ui::new(window, cx).t("folder.name");
        let suggested = self.step.clone().unwrap_or_default();
        let naming = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(crate::ui::placeholder(&hint));
            state.set_value(suggested, window, cx);
            state
        });
        // Create waits for a name.
        cx.subscribe(&naming, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        autofocus(&naming, window, cx);
        self.naming = Some(naming);
        self.failed = None;
        cx.notify();
    }

    fn make_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(list), Some(naming)) = (&self.list, &self.naming) else {
            return;
        };
        let made = backend::make_folder(&self.env, &list.path, &naming.read(cx).value());
        match made {
            Ok(path) => {
                self.go(&path, window, cx);
                self.focus_path(window, cx);
            }
            Err(err) => {
                self.failed = Some(err);
                cx.notify();
            }
        }
    }

    /// Keeps the keys in the dialog once the name box is gone.
    fn focus_path(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.path.read(cx).focus_handle(cx), cx);
    }

    fn cancel_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.naming = None;
        self.failed = None;
        self.focus_path(window, cx);
        cx.notify();
    }

    /// The places to start from, the path, and the folders in it.
    fn body(&self, ui: &Ui, cx: &mut Context<Self>) -> Div {
        let tk = ui.tk;
        let here = self.list.as_ref().map(|l| l.path.clone()).unwrap_or_default();
        let roots = self.list.iter().flat_map(|l| l.roots.iter());
        let places = self
            .places
            .iter()
            .map(|(mark, key, path)| (*mark, ui.t(key), path.clone()))
            .chain(roots.map(|r| ("hard-drive", SharedString::from(r.clone()), r.clone())))
            .map(|(mark, name, path)| {
                let at = path == here;
                div()
                    .id(SharedString::from(format!("place-{path}")))
                    .flex()
                    .items_center()
                    .gap(ui.r(0.5))
                    .rounded(ui.radius(0.8))
                    .px(ui.r(0.5))
                    .py(ui.r(0.375))
                    .text(ui, Size::Sm)
                    .cursor_pointer()
                    .when(at, |d| d.bg(tk.accent))
                    .hover(move |s| s.bg(tk.accent))
                    .on_click(cx.listener(move |this, _, window, cx| this.go(&path, window, cx)))
                    .child(icon(mark, ui.r(1.), tk.muted_foreground))
                    .child(div().min_w_0().truncate().child(name))
            });
        let parent = self.list.as_ref().and_then(|l| l.parent.clone());
        let toolbar = div()
            .flex()
            .gap(ui.r(0.375))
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
                div()
                    .on_action(cx.listener(|this, _: &Enter, window, cx| {
                        let typed = unquote(&this.path.read(cx).value());
                        this.go(&typed, window, cx);
                    }))
                    .flex_1()
                    .min_w_0()
                    .child(TextField::new(ui, "folder-path", &self.path).mono()),
            )
            .child(
                Button::new("folder-new", ui)
                    .variant(Variant::Outline)
                    .disabled(self.list.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.name_folder(window, cx)))
                    .child(icon("folder-plus", ui.r(1.), tk.foreground))
                    .child(ui.t("folder.new")),
            );
        let naming = self.naming.as_ref().map(|naming| {
            div()
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel_naming(window, cx)))
                .on_action(cx.listener(|this, _: &Enter, window, cx| this.make_folder(window, cx)))
                .flex()
                .items_center()
                .gap(ui.r(0.375))
                .border_b_1()
                .border_color(tk.border)
                .p(ui.r(0.5))
                .child(icon("folder-plus", ui.r(1.), tk.muted_foreground))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(TextField::new(ui, "folder-name", naming)),
                )
                .child(
                    Button::new("folder-make", ui)
                        .disabled(naming.read(cx).value().trim().is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.make_folder(window, cx)))
                        .child(ui.t("folder.make")),
                )
                .child(
                    Button::new("folder-name-cancel", ui)
                        .tip(ui.t("common.cancel"))
                        .variant(Variant::Ghost)
                        .size(BtnSize::Icon)
                        .on_click(cx.listener(|this, _, window, cx| this.cancel_naming(window, cx)))
                        .child(icon("x", ui.r(1.), tk.foreground)),
                )
        });
        let rows = self.list.iter().flat_map(|l| l.dirs.iter()).map(|name| {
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
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(crate::thai::breakable(name).into_owned()),
                )
                .child(icon("chevron-right", ui.r(0.875), tk.muted_foreground))
        });
        let empty = self.list.as_ref().is_some_and(|l| l.dirs.is_empty());
        let truncated = self.list.as_ref().is_some_and(|l| l.truncated);
        let note = |key: &str| {
            div()
                .px(ui.r(0.5))
                .py(ui.r(0.375))
                .text(ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .child(ui.t(key))
        };
        div().flex().flex_col().gap(ui.r(0.5)).child(toolbar).child(
            div()
                .h(ui.r(15.))
                .flex()
                .rounded(ui.radius(1.))
                .border_1()
                .border_color(tk.border)
                .overflow_hidden()
                .child(
                    div()
                        .flex_none()
                        .w(ui.r(9.))
                        .h_full()
                        .border_r_1()
                        .border_color(tk.border)
                        .child(
                            ScrollY::new(
                                ui,
                                "folder-places",
                                div().flex().flex_col().p(ui.r(0.25)).children(places),
                            )
                            .fill(),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .children(naming)
                        .children(self.failed.as_ref().map(|f| {
                            div()
                                .border_b_1()
                                .border_color(tk.border)
                                .px(ui.r(0.75))
                                .py(ui.r(0.5))
                                .text(ui, Size::Xs)
                                .text_color(tk.bad)
                                .child(f.text(ui.locale))
                        }))
                        .child(
                            div().flex_1().min_h_0().child(
                                ScrollY::new(
                                    ui,
                                    // A folder just opened starts at its top.
                                    format!("folder-list-{here}"),
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(div().flex().flex_col().p(ui.r(0.25)).children(rows))
                                        .children(empty.then(|| note("folder.empty")))
                                        .children(truncated.then(|| note("tree.truncated"))),
                                )
                                .fill(),
                            ),
                        ),
                ),
        )
    }
}

impl Render for FolderPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = &Ui::new(window, cx);
        let body = self.body(ui, cx);
        if self.step.is_some() {
            return body.into_any_element();
        }
        let here = self.list.as_ref().map(|l| l.path.clone()).unwrap_or_default();
        let picked = here.clone();
        let this = cx.entity();
        Dialog::new(ui, "folder", move |_, cx| {
            this.update(cx, |_, cx| cx.emit(Picked::Closed))
        })
        .max_w(36.)
        .max_h(0.85)
        .child(dialog_header(ui, ui.t("folder.title"), ui.t("folder.desc"), None))
        .child(body)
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
                        .text_color(ui.tk.muted_foreground)
                        .when(!here.is_empty(), |d| d.tip(here.clone()))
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
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it brings gpui's `test` attribute, which shadows the built-in.
    use super::{folder_name, join, unquote};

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

    #[test]
    fn a_workspace_name_becomes_a_name_a_folder_can_have() {
        assert_eq!(folder_name(" ร้านค้าออนไลน์ "), "ร้านค้าออนไลน์");
        assert_eq!(folder_name("Shop: v2/api?"), "Shop v2api");
        assert_eq!(folder_name("etc. ."), "etc");
        assert_eq!(folder_name("???"), "");
    }
}
