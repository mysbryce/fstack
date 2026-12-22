//! `client/src/components/tabs/file-view.tsx`: a file of the workspace in its own tab: text to edit, an image, or a note.

use super::editor::{Ask, CodeEditor, EditorEvent};
use super::file_icon::file_icon;
use super::model::{Draft, Tab, Tabs, TabsEvent};
use super::path_menu::{Lines, path_menu, prompt_path};
use crate::backend::{self, Env, Failure};
use crate::ui::{BtnSize, Button, Size, Tip, Tw, Ui, Variant, icon};
use fstack_core::FileView as Contents;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum FileEvent {
    /// The path (or the lines of it) to put in the message box.
    Insert(String),
}

impl EventEmitter<FileEvent> for FileView {}

pub struct FileView {
    env: Env,
    ws: String,
    cwd: String,
    file: String,
    tabs: Entity<Tabs>,
    data: Result<Contents, Failure>,
    /// The file's text when it could last be read, for the line endings a save gives it.
    was: String,
    editor: Option<Entity<CodeEditor>>,
    image: Option<Arc<Image>>,
    /// Why the last save failed, when the file did not just change.
    save_error: Option<Failure>,
    /// The right-click menu: where it opened, and the lines selected then.
    menu: Option<(Point<Pixels>, Option<Lines>)>,
    _subscriptions: Vec<Subscription>,
}

/// `Intl.NumberFormat` with `notation: "compact", maximumFractionDigits: 1`, which the page prints sizes with. English and Thai
/// give the same letters.
pub fn compact(n: u64) -> String {
    const UNITS: [(&str, f64); 4] = [("K", 1e3), ("M", 1e6), ("B", 1e9), ("T", 1e12)];
    if n < 1000 {
        return n.to_string();
    }
    let mut at = UNITS.iter().rposition(|(_, size)| n as f64 >= *size).unwrap_or(0);
    let round = |at: usize| (n as f64 / UNITS[at].1 * 10.).round() / 10.;
    // 999,999 rounds to 1000K, which is 1M.
    if round(at) >= 1000. && at + 1 < UNITS.len() {
        at += 1;
    }
    let value = round(at);
    format!(
        "{}{}",
        if value.fract() == 0. {
            format!("{value:.0}")
        } else {
            format!("{value:.1}")
        },
        UNITS[at].0
    )
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// `text`, which has `\n` alone between lines, with the line endings of the file it was edited from. In a file that mixes
/// them a line keeps its own, and a new or changed line takes that of the line before it.
fn with_endings(text: &str, was: &str) -> String {
    let crlf = was.matches("\r\n").count();
    if crlf == 0 {
        return text.to_owned();
    }
    if crlf == was.matches('\n').count() {
        return text.replace('\n', "\r\n");
    }
    let old: Vec<&str> = was.split('\n').collect();
    let bare: Vec<&str> = old.iter().map(|line| line.strip_suffix('\r').unwrap_or(line)).collect();
    let new: Vec<&str> = text.split('\n').collect();
    let mut from = vec![None; new.len()];
    // A diff that takes too long pairs fewer lines, which then count as changed.
    let deadline = Instant::now() + Duration::from_millis(500);
    for op in similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &bare, &new, Some(deadline)) {
        if let similar::DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            (0..len).for_each(|i| from[new_index + i] = Some(old_index + i));
        }
    }
    let mut out = String::with_capacity(text.len() + new.len());
    let mut cr = old[0].ends_with('\r');
    for (i, line) in new.iter().enumerate() {
        // The last piece has no ending of its own.
        if let Some(at) = from[i].filter(|at| at + 1 < old.len()) {
            cr = old[at].ends_with('\r');
        }
        out.push_str(line);
        if i + 1 < new.len() {
            out.push_str(if cr { "\r\n" } else { "\n" });
        }
    }
    out
}

fn image_format(content_type: &str) -> Option<ImageFormat> {
    Some(match content_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/svg+xml" => ImageFormat::Svg,
        "image/bmp" => ImageFormat::Bmp,
        "image/tiff" => ImageFormat::Tiff,
        _ => return None,
    })
}

impl FileView {
    pub fn new(
        env: Env,
        ws: &str,
        file: &str,
        line: Option<u32>,
        tabs: Entity<Tabs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cwd = backend::workspaces(&env)
            .into_iter()
            .find(|w| w.id == ws)
            .map(|w| w.config.cwd)
            .unwrap_or_default();
        let mut view = FileView {
            env,
            ws: ws.to_owned(),
            cwd,
            file: file.to_owned(),
            tabs: tabs.clone(),
            data: Err(Failure {
                key: "files.loading".into(),
                params: Default::default(),
                raw: None,
            }),
            was: String::new(),
            editor: None,
            image: None,
            save_error: None,
            menu: None,
            // The unsaved mark and the banner follow the drafts.
            _subscriptions: vec![cx.observe(&tabs, |_, _, cx| cx.notify())],
        };
        view.reload(window, cx);
        if let Some(line) = line {
            view.go_to(line, window, cx);
        }
        view
    }

    fn tab(&self) -> Tab {
        Tab::file(&self.ws, &self.file)
    }

    fn draft(&self, cx: &App) -> Option<Draft> {
        self.tabs.read(cx).draft(&self.tab()).cloned()
    }

    /// The file's text with `\n` alone between lines: `with_endings` puts the file's own back when it is saved.
    fn base(&self) -> Option<String> {
        self.data.as_ref().ok()?.text.as_deref().map(normalize)
    }

    fn remember(&mut self) {
        if let Ok(Contents { text: Some(text), .. }) = &self.data {
            self.was.clone_from(text);
        }
    }

    fn read_only(&self) -> bool {
        let truncated = self.data.as_ref().is_ok_and(|d| d.truncated == Some(true));
        truncated || self.base().is_some_and(|t| t.contains('\u{FFFD}'))
    }

    /// Reads the file again, as the page does when a turn ends; the caret and scroll stay where they are.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.data = backend::file(&self.env, &self.ws, &self.file);
        self.remember();
        self.image = None;
        if self.data.as_ref().is_ok_and(|d| d.image == Some(true)) {
            self.image = backend::raw(&self.env, &self.ws, &self.file)
                .ok()
                .and_then(|raw| Some(Arc::new(Image::from_bytes(image_format(raw.content_type)?, raw.data))));
        }
        // Edits not saved stay on screen when the file is gone or cannot be read.
        let Some(value) = self.draft(cx).map(|d| d.text).or_else(|| self.base()) else {
            self.editor = None;
            return cx.notify();
        };
        let read_only = self.read_only();
        match &self.editor {
            Some(editor) => editor.update(cx, |e, cx| {
                e.set_text(&value, window, cx);
                e.set_read_only(read_only, cx);
            }),
            None => {
                let (env, ws, file) = (self.env.clone(), self.ws.clone(), self.file.clone());
                let ask: Ask = Rc::new(move |text, line, character| {
                    let (env, ws, file) = (env.clone(), ws.clone(), file.clone());
                    Box::pin(async move {
                        backend::complete(&env, &ws, &file, &text, line, character)
                            .await
                            .map_err(|_| ())
                    })
                });
                let editor = cx.new(|cx| CodeEditor::new(&self.file, &value, read_only, Some(ask), window, cx));
                self._subscriptions
                    .push(cx.subscribe_in(&editor, window, Self::on_editor));
                self.editor = Some(editor);
            }
        }
        cx.notify();
    }

    /// Brings a line into view, such as one a code graph node starts at.
    pub fn go_to(&mut self, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, cx| e.scroll_to_line(line, window, cx));
        }
    }

    fn on_editor(&mut self, editor: &Entity<CodeEditor>, event: &EditorEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event {
            EditorEvent::Edited => {
                let text = editor.read(cx).text(cx);
                self.edit(text, cx);
            }
            EditorEvent::Save => self.save_draft(cx),
            EditorEvent::ContextMenu { at, lines } => self.show_menu(*at, *lines, cx),
        }
    }

    /// The Save button and Ctrl+S: saves the edits, unless the file changed since they began.
    pub fn save_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = self.draft(cx) {
            self.save(draft.text, false, cx);
        }
    }

    /// The path menu, open at `at` with the lines selected then.
    pub fn show_menu(&mut self, at: Point<Pixels>, lines: Option<(usize, usize)>, cx: &mut Context<Self>) {
        self.menu = Some((at, lines));
        cx.notify();
    }

    pub fn editor(&self) -> Option<&Entity<CodeEditor>> {
        self.editor.as_ref()
    }

    /// Keeps what was typed as the file's draft, unless it is the file as it is.
    fn edit(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(mtime) = self.began(cx) else { return };
        let as_on_disk = self.data.as_ref().is_ok_and(|d| d.mtime == mtime) && self.base().as_ref() == Some(&text);
        let draft = (!as_on_disk).then_some(Draft { text, mtime });
        let tab = self.tab();
        self.tabs.update(cx, |tabs, cx| tabs.set_draft(&tab, draft, cx));
    }

    /// The file's time when the edits began, or now when there are none.
    fn began(&self, cx: &App) -> Option<f64> {
        let on_disk = self.data.as_ref().ok().map(|d| d.mtime);
        self.draft(cx).map(|d| d.mtime).or(on_disk)
    }

    /// Saves `text`; `over`: whatever the file has now is replaced, as the banner's button asks.
    fn save(&mut self, text: String, over: bool, cx: &mut Context<Self>) {
        let Some(began) = self.began(cx) else { return };
        let mtime = (!over).then_some(began);
        let on_disk = with_endings(&text, &self.was);
        match backend::save_file(&self.env, &self.ws, &self.file, &on_disk, mtime) {
            Ok(view) => {
                self.save_error = None;
                let now = self.draft(cx);
                let tab = self.tab();
                // Typed while saving: those edits stay, now on top of the saved file.
                let keep = now.filter(|d| d.text != text).map(|d| Draft {
                    text: d.text,
                    mtime: view.mtime,
                });
                self.data = Ok(view);
                self.remember();
                let ws = self.ws.clone();
                self.tabs.update(cx, |tabs, cx| {
                    tabs.set_draft(&tab, keep, cx);
                    cx.emit(TabsEvent::Saved(ws));
                });
            }
            Err(err) => self.save_error = Some(err),
        }
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab();
        self.tabs.update(cx, |tabs, cx| tabs.set_draft(&tab, None, cx));
        self.save_error = None;
        self.reload(window, cx);
    }

    /// What the last save was refused with, or why the file under the edits cannot be read.
    fn failure(&self) -> Option<&Failure> {
        let unread = self.data.as_ref().err().filter(|_| self.editor.is_some());
        self.save_error.as_ref().or(unread)
    }

    /// The locale key of what happened to the file under the edits, when they can be saved over it.
    fn conflict(&self, cx: &App) -> Option<&'static str> {
        let refused = |key: &str| self.save_error.as_ref().is_some_and(|e| e.key == key);
        let began = self.draft(cx).map(|d| d.mtime);
        let now = self.data.as_ref().map(|d| d.mtime);
        if refused(backend::FILE_GONE) || (began.is_some() && now.is_err() && self.save_error.is_none()) {
            return Some(backend::FILE_GONE);
        }
        let stale = began.zip(now.ok()).is_some_and(|(began, now)| began != now);
        (stale || refused(backend::FILE_CHANGED)).then_some(backend::FILE_CHANGED)
    }

    fn header(&self, ui: &Ui, draft: Option<&Draft>, cx: &mut Context<Self>) -> Div {
        let tk = ui.tk;
        let status = match (draft, &self.data) {
            (Some(_), _) => ui.t("file.unsaved"),
            (None, Ok(data)) => ui.tp("tree.size", &[("size", compact(data.size).as_str().into())]),
            (None, Err(_)) => ui.t("files.loading"),
        };
        let file = self.file.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui.r(0.5))
            .h(ui.r(2.75))
            .px(ui.r(1.))
            .border_b_1()
            .border_color(tk.border)
            .child(file_icon(&tk, &file, ui.r(1.)))
            .child(
                div()
                    .id("file-name")
                    .tip(file.clone())
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .mono(ui, Size::Xs)
                    .child(file),
            )
            .child(
                div()
                    .flex_none()
                    .text(ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .child(status),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(ui.r(0.25))
                    .ml_auto()
                    .when(draft.is_some(), |d| {
                        d.child(
                            Button::new("file-save", ui)
                                .variant(Variant::Outline)
                                .size(BtnSize::Sm)
                                .pill()
                                .on_click(cx.listener(|this, _, _, cx| this.save_draft(cx)))
                                .child(icon("save", ui.r(0.875), tk.foreground))
                                .child(ui.t("file.save")),
                        )
                    })
                    .child(
                        Button::new("file-insert", ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Sm)
                            .pill()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.emit(FileEvent::Insert(prompt_path(&this.file, false)));
                            }))
                            .child(icon("message-square-plus", ui.r(0.875), tk.foreground))
                            .child(ui.t("path.insert")),
                    ),
            )
    }

    /// The banner under the header: the file changed or went under the edits, or a save failed.
    fn banner(&self, ui: &Ui, cx: &mut Context<Self>) -> Option<Div> {
        let tk = ui.tk;
        let row = || {
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(ui.r(0.5))
                .px(ui.r(1.))
                .py(ui.r(0.5))
                .border_b_1()
                .border_color(tk.border)
                .text(ui, Size::Xs)
        };
        if let Some(key) = self.conflict(cx) {
            return Some(
                row()
                    .child(
                        div()
                            .text_color(tk.warn)
                            .child(ui.tp(key, &[("path", self.file.as_str().into())])),
                    )
                    .child(
                        Button::new("file-overwrite", ui)
                            .variant(Variant::Outline)
                            .size(BtnSize::Xs)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(editor) = &this.editor {
                                    let text = editor.read(cx).text(cx);
                                    this.save(text, true, cx);
                                }
                            }))
                            .child(ui.t("file.overwrite")),
                    )
                    .child(
                        Button::new("file-discard", ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Xs)
                            .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx)))
                            .child(ui.t("file.discard")),
                    ),
            );
        }
        let err = self.failure()?;
        Some(row().text_color(tk.bad).child(err.text(ui.locale)))
    }
}

impl Render for FileView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let draft = self.draft(cx);
        let note = |text: SharedString, muted: bool| {
            div()
                .p(ui.r(1.))
                .text(&ui, Size::Xs)
                .when(muted, |d| d.text_color(tk.muted_foreground))
                .child(text)
        };
        let read_only = self.read_only();
        let body = match (&self.data, &self.editor) {
            (Err(err), None) if err.key == "files.loading" => note(ui.t("files.loading"), true).into_any_element(),
            (Err(err), None) => note(err.text(ui.locale).into(), false).into_any_element(),
            (Ok(data), _) if data.binary == Some(true) => note(ui.t("files.binary"), true).into_any_element(),
            (Ok(data), _) if data.image == Some(true) => div()
                .size_full()
                .flex()
                .justify_center()
                .p(ui.r(1.))
                .children(
                    self.image
                        .clone()
                        .map(|image| img(image).max_w_full().max_h_full().object_fit(ObjectFit::Contain)),
                )
                .into_any_element(),
            (_, Some(editor)) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(editor.clone()))
                .when(read_only, |d| {
                    d.child(
                        div()
                            .px(ui.r(1.))
                            .pb(ui.r(0.75))
                            .text(&ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .child(ui.t(if self.data.as_ref().is_ok_and(|d| d.truncated == Some(true)) {
                                "file.truncated"
                            } else {
                                "file.notUtf8"
                            })),
                    )
                })
                .into_any_element(),
            _ => div().into_any_element(),
        };
        // The page's menu opens over the whole scroller. The editor asks for it itself, with the lines it has selected.
        let in_editor =
            self.editor.is_some() && !matches!(&self.data, Ok(d) if d.binary == Some(true) || d.image == Some(true));
        let body = div()
            .size_full()
            .when(!in_editor, |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| this.show_menu(event.position, None, cx)),
                )
            })
            .child(body);
        let menu = self.menu.map(|(at, lines)| {
            let this = cx.entity().downgrade();
            let on_insert = this.clone();
            path_menu(
                &ui,
                at,
                &self.cwd,
                &self.file,
                false,
                lines,
                Rc::new(move |text, _, cx| {
                    on_insert.update(cx, |_, cx| cx.emit(FileEvent::Insert(text))).ok();
                }),
                move |_, cx| {
                    this.update(cx, |this, cx| {
                        this.menu = None;
                        cx.notify();
                    })
                    .ok();
                },
            )
        });
        div()
            .id("file-view")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .bg(tk.background)
            .child(self.header(&ui, draft.as_ref(), cx))
            .children(self.banner(&ui, cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{FileView, compact, with_endings};
    use crate::backend::FILE_GONE;
    use crate::tabs::Tabs;
    use crate::testing::{self, Lab, pump};
    use gpui_kit::{AppContext as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
    use serde_json::json;
    use std::ops::Deref;

    /// The page's menu opens over the whole scroller, also where there is no editor: a note about the file, or an image.
    #[gpui_kit::test]
    fn a_right_click_on_the_note_of_a_binary_file_opens_the_path_menu(cx: &mut TestAppContext) {
        let lab = Lab::new(json!([]));
        std::fs::write(lab.work.join("blob.bin"), [0u8, 1, 2, 0]).unwrap();
        let ws = lab.create(json!({}));
        testing::init(cx);
        let tabs = cx.new(|_| Tabs::new(None));
        let (env, id) = (lab.env.clone(), ws.id.clone());
        let window = cx.add_window(|window, cx| FileView::new(env, &id, "blob.bin", None, tabs, window, cx));
        pump(cx, "the file", |cx| {
            window.read_with(cx, |v, _| v.data.is_ok()).unwrap()
        });
        let mut vcx = VisualTestContext::from_window(*window.deref(), cx);
        vcx.run_until_parked();
        assert!(window.read_with(&vcx, |v, _| v.menu.is_none()).unwrap());
        vcx.simulate_mouse_down(point(px(40.), px(80.)), MouseButton::Right, Modifiers::none());
        let at = window.read_with(&vcx, |v, _| v.menu).unwrap();
        assert_eq!(at, Some((point(px(40.), px(80.)), None)));
    }

    #[gpui_kit::test]
    fn a_save_keeps_the_files_line_endings_and_a_change_on_disk_since_the_edits_began_is_refused(
        cx: &mut TestAppContext,
    ) {
        let lab = Lab::new(json!([]));
        std::fs::write(lab.work.join("a.txt"), "a\r\nb\r\n").unwrap();
        std::fs::write(lab.work.join("u.txt"), "a\nb\n").unwrap();
        let ws = lab.create(json!({}));
        testing::init(cx);
        let tabs = cx.new(|_| Tabs::new(None));
        let open = |cx: &mut TestAppContext, file: &'static str| {
            let (env, id, tabs) = (lab.env.clone(), ws.id.clone(), tabs.clone());
            let window = cx.add_window(|window, cx| FileView::new(env, &id, file, None, tabs, window, cx));
            pump(cx, "the file", |cx| {
                window.read_with(cx, |v, _| v.data.is_ok()).unwrap()
            });
            window
        };
        let (crlf, lf) = (open(cx, "a.txt"), open(cx, "u.txt"));
        crlf.update(cx, |v, _, cx| v.save("a\nB\n".into(), false, cx)).unwrap();
        lf.update(cx, |v, _, cx| v.save("a\nB\n".into(), false, cx)).unwrap();
        assert_eq!(std::fs::read(lab.work.join("a.txt")).unwrap(), b"a\r\nB\r\n");
        assert_eq!(std::fs::read(lab.work.join("u.txt")).unwrap(), b"a\nB\n");

        // Another program wrote the file after it was read: the save is refused and the file is left as it is.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(lab.work.join("u.txt"), "other\n").unwrap();
        lf.update(cx, |v, _, cx| v.save("mine\n".into(), false, cx)).unwrap();
        assert_eq!(std::fs::read(lab.work.join("u.txt")).unwrap(), b"other\n");
        assert!(
            lf.read_with(cx, |v, _| v.save_error.is_some()).unwrap(),
            "the tab says so"
        );
        // "Save over it" writes anyway.
        lf.update(cx, |v, _, cx| v.save("mine\n".into(), true, cx)).unwrap();
        assert_eq!(std::fs::read(lab.work.join("u.txt")).unwrap(), b"mine\n");
    }

    #[test]
    fn a_file_that_mixes_line_endings_keeps_each_lines_own() {
        let was = "a\r\nb\nc\r\nd\ne\r\nf";
        for (text, want) in [
            ("a\nb\nc\nd\ne\nf", was),
            // Edits at both ends leave what is between them.
            ("A\nb\nc\nd\nE\nf", "A\r\nb\nc\r\nd\nE\nf"),
            // New lines follow the one above; the last line had no ending to keep.
            (
                "a\nb\nb2\nc\nc2\nd\ne\nf\ng\n",
                "a\r\nb\nb2\nc\r\nc2\r\nd\ne\r\nf\r\ng\r\n",
            ),
            ("c\nd\n", "c\r\nd\n"),
            ("", ""),
        ] {
            assert_eq!(with_endings(text, was), want, "{text:?}");
        }
        assert_eq!(with_endings("x\ny\n", "a\nb"), "x\ny\n");
        assert_eq!(with_endings("x\ny\n", "a\r\nb"), "x\r\ny\r\n");
        assert_eq!(with_endings("x\ny\n", ""), "x\ny\n");
    }

    /// What `Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 })` answers.
    #[test]
    fn sizes_are_counted_as_the_page_counts_them() {
        let cases = [
            (0, "0"),
            (950, "950"),
            (999, "999"),
            (1000, "1K"),
            (1049, "1K"),
            (1050, "1.1K"),
            (1234, "1.2K"),
            (9999, "10K"),
            (12345, "12.3K"),
            (99999, "100K"),
            (123456, "123.5K"),
            (999999, "1M"),
            (1500000, "1.5M"),
            (123456789, "123.5M"),
            (1234567890, "1.2B"),
            (1_000_000_000_000, "1T"),
        ];
        for (n, want) in cases {
            assert_eq!(compact(n), want, "{n}");
        }
    }

    #[gpui_kit::test]
    fn edits_not_saved_stay_on_screen_when_the_file_is_gone_and_saving_over_it_makes_it_again(cx: &mut TestAppContext) {
        let lab = Lab::new(json!([]));
        std::fs::write(lab.work.join("a.txt"), "a\r\n").unwrap();
        let ws = lab.create(json!({}));
        testing::init(cx);
        let tabs = cx.new(|_| Tabs::new(None));
        let (env, id) = (lab.env.clone(), ws.id.clone());
        let window = cx.add_window(|window, cx| FileView::new(env, &id, "a.txt", None, tabs, window, cx));
        let shown = |v: &FileView, cx: &gpui_kit::App| v.editor.as_ref().map(|e| e.read(cx).text(cx));
        window
            .update(cx, |v, window, cx| {
                v.edit("mine\n".into(), cx);
                std::fs::remove_file(lab.work.join("a.txt")).unwrap();
                v.reload(window, cx);
                assert_eq!(shown(v, cx).as_deref(), Some("mine\n"));
                assert_eq!(v.conflict(cx), Some(FILE_GONE), "and the tab says the file is gone");
                // Typing goes on from there.
                v.edit("mine too\n".into(), cx);
                assert_eq!(v.draft(cx).map(|d| d.text).as_deref(), Some("mine too\n"));
                v.save_draft(cx);
                assert_eq!(v.conflict(cx), Some(FILE_GONE), "a save alone does not bring it back");
                assert!(v.draft(cx).is_some(), "and the edits stay");
                assert!(!lab.work.join("a.txt").exists());
                v.save("mine too\n".into(), true, cx);
                assert_eq!(std::fs::read(lab.work.join("a.txt")).unwrap(), b"mine too\r\n");
                assert!(v.conflict(cx).is_none() && v.failure().is_none() && v.draft(cx).is_none());
                // Deleted again, and this time the save finds out before the tab does.
                v.edit("more\n".into(), cx);
                std::fs::remove_file(lab.work.join("a.txt")).unwrap();
                v.save_draft(cx);
                assert_eq!(v.conflict(cx), Some(FILE_GONE));
            })
            .unwrap();

        // With nothing to lose the tab shows only that the file is gone.
        window
            .update(cx, |v, window, cx| {
                v.discard(window, cx);
                assert_eq!(shown(v, cx), None);
            })
            .unwrap();
    }
}
