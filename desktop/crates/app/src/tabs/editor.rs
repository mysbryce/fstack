//! `client/src/components/tabs/code-editor.tsx`: the code editor. GPUI Component's editing engine does the text; this adds
//! the page's colors and measures, completion from the language server (or the file's own words), Ctrl+S to save and
//! Escape then Tab to leave.

use super::edit::{self, Word};
use super::highlight::CodeHighlighter;
use crate::fonts;
use crate::ui::{Bar, Size, Tw, Ui, icon, shadow_md};
use fstack_core::{Suggestion, Suggestions};
use gpui_kit::base::input::EditorScrollbarContext;
use gpui_kit::component::input::{
    Editor, EditorState, Enter, Escape, GutterStyle, IndentInline, InputEditsEvent, InputEvent, MoveDown, MoveUp,
    OutdentInline, RopeExt as _, TabSize,
};
use gpui_kit::component::{Sizable as _, Size as Dense};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

actions!(code_editor, [Save, Suggest]);

const CONTEXT: &str = "CodeEditor";

/// Binds the editor's own keys; the engine's (arrows, Tab, Enter) are GPUI Component's.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" },
            Save,
            Some(CONTEXT),
        ),
        KeyBinding::new("ctrl-space", Suggest, Some(CONTEXT)),
    ]);
}

/// Asks the language server for completion at a line and column; none when no server answers for this file, and an error
/// when asking failed.
pub type Ask = Rc<dyn Fn(String, usize, usize) -> Pin<Box<dyn Future<Output = Result<Option<Suggestions>, ()>>>>>;

pub enum EditorEvent {
    /// The text changed.
    Edited,
    Save,
    /// A right-click, with the lines selected at that moment.
    ContextMenu {
        at: Point<Pixels>,
        lines: Option<(usize, usize)>,
    },
}

impl EventEmitter<EditorEvent> for CodeEditor {}

struct Menu {
    /// Where the word starts, and the line holding it.
    from: usize,
    start: usize,
    items: Vec<Suggestion>,
    active: usize,
    line: usize,
    col: usize,
}

pub struct CodeEditor {
    read_only: bool,
    state: Entity<EditorState>,
    ask: Option<Ask>,
    menu: Option<Menu>,
    /// The last answer and the one on its way: typing on in the same word filters the answer instead of asking again.
    answer: Option<(Word, Suggestions)>,
    waiting: Option<Word>,
    asking: u64,
    no_server: bool,
    /// The next edit is a completion going in: it opens no menu.
    accepting: bool,
    /// The text is being set from outside, which is no edit of the user's.
    quiet: bool,
    /// The last key was Escape: a Tab now leaves the editor.
    escaped: bool,
    words: Option<BTreeSet<String>>,
    menu_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

/// The page's scrollbar (`index.css`): a 10px track at the right of the editor, with the thumb of `Bar`.
fn scrollbar(bar: EditorScrollbarContext, window: &mut Window, cx: &mut App) -> AnyElement {
    let ui = Ui::new(window, cx);
    div()
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(px(10.))
        .child(Bar::new(&ui, "editor-bar", Rc::new(bar), Axis::Vertical))
        .into_any_element()
}

/// The file's indent, for the engine's Tab.
fn tab_size(text: &str) -> TabSize {
    let unit = edit::indent_unit(text);
    TabSize {
        tab_size: if unit == "\t" { 4 } else { unit.len() },
        hard_tabs: unit == "\t",
    }
}

/// How many columns `line` takes, a tab four.
fn columns(line: &str) -> usize {
    edit::utf16(line) + 3 * line.matches('\t').count()
}

impl CodeEditor {
    pub fn new(
        file: &str,
        text: &str,
        read_only: bool,
        ask: Option<Ask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(CodeHighlighter::language(file))
                .line_number(true)
                .folding(false)
                .indent_guides(false)
                .soft_wrap(false)
                .auto_close(false)
                .tab_size(tab_size(text))
                .scroll_beyond_last_line(Some(0))
        });
        state.update(cx, |s, cx| {
            s.set_highlighter_factory(CodeHighlighter::factory(), cx);
            s.set_context_menu_enabled(false);
            s.set_scrollbar_renderer(Some(Rc::new(scrollbar)));
            s.set_value(text.to_owned(), window, cx);
        });
        let subscriptions = vec![
            cx.subscribe_in(&state, window, |this, _, event: &InputEditsEvent, window, cx| {
                this.edited(event, window, cx)
            }),
            cx.subscribe_in(&state, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Focus => this.warm_up(window, cx),
                InputEvent::Blur => this.close(cx),
                _ => {}
            }),
        ];
        CodeEditor {
            read_only,
            state,
            ask,
            menu: None,
            answer: None,
            waiting: None,
            asking: 0,
            no_server: false,
            accepting: false,
            quiet: false,
            escaped: false,
            words: None,
            menu_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn text(&self, cx: &App) -> String {
        self.state.read(cx).value().to_string()
    }

    /// Puts `text` in place of the whole text, as a file loaded again does; it is no edit of the user's.
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.text(cx) == text {
            return;
        }
        self.quiet = true;
        self.state.update(cx, |s, cx| {
            let (scroll, selected) = (s.scroll_offset(), s.selected_range());
            // It starts the text over: the caret and the scroll go back to where the reader had them.
            s.set_value(text.to_owned(), window, cx);
            s.set_selected_range(
                text.floor_char_boundary(selected.start)..text.floor_char_boundary(selected.end),
                cx,
            );
            s.set_scroll_offset(scroll, cx);
        });
        self.quiet = false;
        self.words = None;
        self.close(cx);
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| s.focus(window, cx));
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.state.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Brings a line into view, a few lines below the top, as the page's `(line - 4) * 1.25rem`.
    pub fn scroll_to_line(&mut self, line: u32, window: &Window, cx: &mut Context<Self>) {
        let top = window.rem_size() * 1.25 * line.saturating_sub(4) as f32;
        self.state
            .update(cx, |s, cx| s.set_scroll_offset(point(px(0.), -top), cx));
    }

    /// The lines the selection covers, from 1.
    pub fn selected_lines(&self, cx: &App) -> Option<(usize, usize)> {
        let range = self.state.read(cx).selected_range();
        edit::selected_lines(&self.text(cx), range.start, range.end)
    }

    /// Where the caret is, as a byte offset of the text.
    pub fn set_caret(&mut self, at: usize, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.set_selected_range(at..at, cx));
    }

    /// Puts the caret at the end of the file and focuses it, as a click below the last line does.
    pub fn focus_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        let end = self.text(cx).len();
        self.set_caret(end, cx);
    }

    /// Types `text` at the end of the file, as a person who clicked below the last line and typed.
    pub fn type_at_end(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.text(cx).len();
        self.state.update(cx, |s, cx| {
            s.set_selected_range(end..end, cx);
            s.replace(text.to_owned(), window, cx);
        });
    }

    /// Selects whole lines, counting from 1.
    pub fn select_lines(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let range = edit::line_bytes(&self.text(cx), from, to);
        self.state.update(cx, |s, cx| s.set_selected_range(range, cx));
    }

    /// The rows of the open completion menu.
    pub fn suggestions(&self) -> Vec<String> {
        self.menu
            .as_ref()
            .map(|m| m.items.iter().map(|s| s.label.clone()).collect())
            .unwrap_or_default()
    }

    fn word(&self, cx: &App) -> (String, Word) {
        let text = self.text(cx);
        let word = edit::word_at(&text, self.state.read(cx).cursor());
        (text, word)
    }

    fn edited(&mut self, event: &InputEditsEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.words = None;
        if self.quiet {
            return;
        }
        cx.emit(EditorEvent::Edited);
        let accepted = std::mem::take(&mut self.accepting);
        // One character typed at the caret opens or narrows the menu; anything else (a paste, a delete) closes it.
        let typed = match event.edits() {
            [(e, rope)] => {
                e.old_end_byte == e.start_byte && rope.slice(e.start_byte..e.new_end_byte).chars().count() == 1
            }
            _ => false,
        };
        if typed && !accepted && !self.read_only {
            self.suggest(false, window, cx);
        } else {
            self.close(cx);
        }
    }

    /// The server starts, and reads the folder, before the first word is typed.
    fn warm_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.clone() else { return };
        if self.read_only || self.answer.is_some() || self.no_server {
            return;
        }
        let text = self.text(cx);
        let fut = ask(text, 0, 0);
        cx.spawn_in(window, async move |this, cx| {
            let none = matches!(fut.await, Ok(None));
            this.update(cx, |this, _| this.no_server = none).ok();
        })
        .detach();
    }

    fn own_words(&mut self, text: &str, prefix: &str) -> Vec<Suggestion> {
        if !prefix.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$') {
            return Vec::new();
        }
        let words = self.words.get_or_insert_with(|| edit::words_of(text));
        edit::complete(words, prefix)
            .into_iter()
            .map(|w| Suggestion {
                label: w.clone(),
                insert: w,
                kind: None,
                detail: None,
                from: None,
            })
            .collect()
    }

    fn show(&mut self, text: &str, w: &Word, items: Vec<Suggestion>, cx: &mut Context<Self>) {
        self.menu = (!items.is_empty()).then(|| Menu {
            from: w.from,
            start: w.start,
            items,
            active: 0,
            line: w.line,
            col: columns(&text[w.start..w.from]),
        });
        self.menu_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Closes the menu, and drops an answer still on its way.
    fn close(&mut self, cx: &mut Context<Self>) {
        self.asking += 1;
        self.waiting = None;
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    /// Opens the menu on a word, after `.`, `::` or `->`, or on Ctrl+Space.
    pub fn suggest(&mut self, forced: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (text, w) = self.word(cx);
        if !forced && w.prefix.is_empty() && !edit::opens_menu(&w.head) {
            return self.close(cx);
        }
        let ask = self.ask.clone().filter(|_| !self.no_server);
        let Some(ask) = ask else {
            let items = self.own_words(&text, &w.prefix);
            return self.show(&text, &w, items, cx);
        };
        if let Some((word, res)) = &self.answer
            && edit::same_spot(word, &w)
            && (!res.incomplete || word.prefix == w.prefix)
        {
            let items = edit::narrow(&res.items, &w.prefix);
            return self.show(&text, &w, items, cx);
        }
        if self.waiting.as_ref().is_some_and(|x| edit::same_spot(x, &w)) {
            return;
        }
        self.asking += 1;
        let seq = self.asking;
        self.waiting = Some(w.clone());
        let fut = ask(text.clone(), w.line, edit::utf16(&text[w.start..w.at]));
        cx.spawn_in(window, async move |this, cx| {
            let res = fut.await;
            this.update_in(cx, |this, window, cx| this.answered(seq, w, res, window, cx))
                .ok();
        })
        .detach();
    }

    fn answered(
        &mut self,
        seq: u64,
        w: Word,
        res: Result<Option<Suggestions>, ()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if seq != self.asking {
            return;
        }
        self.waiting = None;
        let Ok(res) = res else { return };
        if !self.is_focused(window, cx) {
            return;
        }
        let (text, now) = self.word(cx);
        if !edit::same_spot(&w, &now) {
            return;
        }
        let items = match res {
            None => {
                self.no_server = true;
                Vec::new()
            }
            Some(res) => {
                let items = edit::narrow(&res.items, &now.prefix);
                self.answer = Some((w, res));
                items
            }
        };
        let items = if items.is_empty() {
            self.own_words(&text, &now.prefix)
        } else {
            items
        };
        self.show(&text, &now, items, cx);
    }

    /// Shows the menu with `items` on the word at the caret, as an answer of the server does.
    pub fn open_menu(&mut self, items: Vec<Suggestion>, cx: &mut Context<Self>) {
        let (text, w) = self.word(cx);
        let items = edit::narrow(&items, &w.prefix);
        self.show(&text, &w, items, cx);
    }

    fn accept(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_ref() else { return };
        let Some(item) = menu.items.get(index).cloned() else {
            return;
        };
        let (text, start) = (self.text(cx), menu.start);
        let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        let from = item.from.map_or(menu.from, |c| {
            start + edit::byte_of_column(&text[start..line_end], c as usize)
        });
        let cursor = self.state.read(cx).cursor();
        self.accepting = true;
        self.state.update(cx, |s, cx| {
            s.set_selected_range(from.min(cursor)..cursor, cx);
            s.replace(item.insert, window, cx);
        });
        self.close(cx);
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_mut() else { return };
        let n = menu.items.len() as isize;
        menu.active = ((menu.active as isize + by).rem_euclid(n)) as usize;
        self.menu_scroll.scroll_to_item(menu.active);
        cx.notify();
    }

    /// Leaves the editor for the next control: what Tab does after Escape.
    fn leave(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.escaped) {
            return false;
        }
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        true
    }

    /// The completion menu, under the word it completes, as the page places it: `left: Nch; top: (line + 1) * 1.25rem`.
    fn menu_view(&self, ui: &Ui, cx: &Context<Self>) -> Option<impl IntoElement> {
        let menu = self.menu.as_ref()?;
        let tk = ui.tk;
        let scroll = self.state.read(cx).scroll_offset();
        // The text starts 3.5rem in, after the line numbers, and 12px down; JetBrains Mono is 0.6em wide.
        let x = ui.r(3.5) + ui.r(0.45) * menu.col as f32 + scroll.x;
        let y = ui.steps().next(0.75) + ui.r(1.25) * (menu.line + 1) as f32 + scroll.y;
        // The page's menu makes its box scroll further; this one would be cut off, so it goes over the word instead.
        let height = (ui.r(1.25) * menu.items.len() as f32 + ui.r(0.5) + px(2.)).min(ui.r(15.));
        let over = y - ui.r(1.25) - height;
        let room = self.state.read(cx).input_bounds().size.height;
        let y = if room > px(0.) && y + height > room && over >= px(0.) {
            over
        } else {
            y
        };
        let rows = menu.items.iter().enumerate().map(|(i, s)| {
            let name = match s.kind {
                Some(2..=4) => "square-function",
                Some(5 | 6 | 10 | 12 | 20 | 21) => "variable",
                Some(7 | 8 | 13 | 22 | 25) => "box",
                Some(9 | 17 | 19) => "package",
                Some(14 | 15 | 24) => "code",
                _ => "whole-word",
            };
            div()
                .id(SharedString::from(format!("suggestion-{i}")))
                .flex()
                .items_center()
                .gap(ui.r(0.5))
                .px(ui.r(0.5))
                .when(i == menu.active, |d| d.bg(tk.accent).text_color(tk.accent_foreground))
                .cursor_pointer()
                .child(icon(name, ui.r(0.875), tk.muted_foreground))
                .child(div().flex_none().child(s.label.clone()))
                .children(s.detail.clone().map(|d| {
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(tk.muted_foreground)
                        .child(d)
                }))
                // The press must not move the caret out of the word before the completion goes in.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.accept(i, window, cx);
                    }),
                )
        });
        Some(
            div()
                .id("suggestions")
                .debug_selector(|| "suggestions".into())
                .absolute()
                .left(x)
                .top(y)
                .min_w(ui.r(12.))
                .max_w(ui.r(36.))
                .max_h(ui.r(15.))
                .overflow_y_scroll()
                .track_scroll(&self.menu_scroll)
                .py(ui.r(0.25))
                .rounded(ui.radius(0.8))
                .border_1()
                .border_color(tk.border)
                .bg(tk.popover)
                .text_color(tk.popover_foreground)
                .shadow(shadow_md())
                .mono(ui, Size::Xs)
                .line_height(ui.r(1.25))
                .children(rows),
        )
    }
}

impl Render for CodeEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let rows = self.state.read(cx).text().lines_len();
        // Three digits are reserved for small files; the engine follows the file's line count up to seven.
        let digits = rows.max(1).ilog10() as usize + 1;
        let lane = ui.r(0.45) * digits.clamp(3, 7) as f32;
        // The page's gutter is 3.5rem wide, its numbers ending 1rem before the text, wherever the digits end.
        let inset = (ui.r(2.5) - px(6.) - lane).max(px(0.));
        let numbers = tk.muted_foreground.opacity(0.7);
        let editor = Editor::new(&self.state)
            .appearance(false)
            .bordered(false)
            .with_size(Dense::Large)
            .readonly(self.read_only)
            .gutter_style(
                GutterStyle::default()
                    .with_gap(rems(1.))
                    .with_line_number_color(numbers)
                    .with_active_line_number_color(numbers),
            )
            .font_family(fonts::MONO)
            .text_size(rems(0.75))
            .line_height(rems(1.25))
            .size_full();
        // The engine pads its text by 10px; the page by 0.75rem. Away from the 16px root the space above a line's glyphs is a
        // fraction, which the engine rounds up and the browser down.
        let above = ui.steps().next(0.75) - px(if ui.rem == 16. { 10. } else { 11. });
        div()
            .id("code-editor")
            .key_context(CONTEXT)
            .relative()
            .size_full()
            .bg(tk.background)
            .on_action(cx.listener(|_, _: &Save, _, cx| cx.emit(EditorEvent::Save)))
            .on_action(cx.listener(|this, _: &Suggest, window, cx| {
                if !this.read_only {
                    this.suggest(true, window, cx);
                }
            }))
            // The menu is the first to take the keys it uses; with none open the engine's own run.
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.menu.is_some() {
                    this.step(-1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.menu.is_some() {
                    this.step(1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                if let Some(menu) = &this.menu {
                    this.accept(menu.active, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if let Some(menu) = &this.menu {
                    this.accept(menu.active, window, cx);
                    cx.stop_propagation();
                } else if this.leave(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                if this.leave(true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.menu.is_some() {
                    this.close(cx);
                    cx.stop_propagation();
                } else {
                    this.escaped = true;
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                if !matches!(key, "escape" | "tab") {
                    this.escaped = false;
                }
                if this.menu.is_some() && !matches!(key, "up" | "down" | "enter" | "tab" | "escape") {
                    // Typing on keeps an answer on its way; anything else drops it.
                    if event.keystroke.key_char.is_some() {
                        this.menu = None;
                        cx.notify();
                    } else {
                        this.close(cx);
                    }
                }
            }))
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.close(cx);
                if event.button == MouseButton::Right {
                    cx.emit(EditorEvent::ContextMenu {
                        at: event.position,
                        lines: this.selected_lines(cx),
                    });
                }
            }))
            .child(div().size_full().pl(inset).pt(above).child(editor))
            .children(self.menu_view(&ui, cx))
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{Ask, CodeEditor, EditorEvent, tab_size};
    use crate::prefs::{self, Prefs};
    use fstack_core::{Suggestion, Suggestions};
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, VisualTestContext, Window, WindowHandle, div, px,
    };
    use std::cell::Cell;
    use std::ops::Deref;
    use std::rc::Rc;

    struct Host(Entity<CodeEditor>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    fn suggestion(label: &str) -> Suggestion {
        Suggestion {
            label: label.into(),
            insert: label.into(),
            kind: Some(2),
            detail: None,
            from: None,
        }
    }

    /// An editor holding `text` in a window the language server answers `add` and `total` to, focused with the caret at the end.
    fn open(cx: &mut TestAppContext, text: &str) -> (WindowHandle<Host>, Entity<CodeEditor>) {
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(Prefs::default(), None, cx);
        });
        let ask: Ask = Rc::new(|_, _, _| {
            Box::pin(async {
                Ok(Some(Suggestions {
                    items: vec![suggestion("add"), suggestion("total")],
                    incomplete: false,
                }))
            })
        });
        let text = text.to_owned();
        let window = cx.add_window(|window, cx| {
            Host(cx.new(|cx| CodeEditor::new("cart.ts", &text, false, Some(ask), window, cx)))
        });
        let editor = window.read_with(cx, |host, _| host.0.clone()).unwrap();
        window
            .update(cx, |_, window, cx| editor.update(cx, |e, cx| e.focus_end(window, cx)))
            .unwrap();
        // The engine takes the typed text through an input handler that the first frame registers. The handle that does
        // not lease the root view, because the frame renders it.
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        (window, editor)
    }

    fn keys(cx: &mut TestAppContext, window: WindowHandle<Host>, keystrokes: &str) {
        let window: AnyWindowHandle = window.into();
        cx.simulate_keystrokes(window, keystrokes);
        cx.run_until_parked();
    }

    #[test]
    fn the_indent_is_the_files_own() {
        assert!(tab_size("a\n\tb").hard_tabs);
        assert_eq!(tab_size("a\n    b").tab_size, 4);
        assert_eq!(tab_size("a\n  b").tab_size, 2);
    }

    #[gpui_kit::test]
    fn typing_a_dot_opens_the_menu_and_enter_takes_the_chosen_row(cx: &mut TestAppContext) {
        let (window, editor) = open(cx, "cart");
        let window: AnyWindowHandle = window.into();
        cx.simulate_input(window, ".");
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, _| e.suggestions()), ["add", "total"]);

        let host: WindowHandle<Host> = window.downcast().unwrap();
        keys(cx, host, "down enter");
        assert_eq!(editor.read_with(cx, |e, cx| e.text(cx)), "cart.total");
        assert!(
            editor.read_with(cx, |e, _| e.suggestions()).is_empty(),
            "taking a row closes the menu"
        );
    }

    #[gpui_kit::test]
    fn escape_closes_the_menu_and_a_key_that_is_not_a_choice_drops_it(cx: &mut TestAppContext) {
        let (window, editor) = open(cx, "cart");
        let window: AnyWindowHandle = window.into();
        cx.simulate_input(window, ".");
        cx.run_until_parked();
        assert!(!editor.read_with(cx, |e, _| e.suggestions()).is_empty());
        let host: WindowHandle<Host> = window.downcast().unwrap();
        keys(cx, host, "escape");
        assert!(editor.read_with(cx, |e, _| e.suggestions()).is_empty());
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "cart.",
            "Escape leaves the text alone"
        );
    }

    #[gpui_kit::test]
    fn ctrl_s_asks_to_save_and_escape_then_tab_leaves_instead_of_indenting(cx: &mut TestAppContext) {
        let (window, editor) = open(cx, "a");
        let saves = Rc::new(Cell::new(0));
        let seen = saves.clone();
        let _watch = cx.update(|cx| {
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if matches!(event, EditorEvent::Save) {
                    seen.set(seen.get() + 1);
                }
            })
        });
        keys(cx, window, "ctrl-s");
        assert_eq!(saves.get(), 1);

        keys(cx, window, "escape tab");
        assert_eq!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "a",
            "Tab after Escape moves focus on"
        );
        keys(cx, window, "tab");
        assert_ne!(
            editor.read_with(cx, |e, cx| e.text(cx)),
            "a",
            "a Tab on its own indents"
        );
    }

    #[gpui_kit::test]
    fn a_new_line_keeps_the_indent_above_and_tab_moves_the_lines_a_selection_touches_by_the_files_indent(
        cx: &mut TestAppContext,
    ) {
        let (window, editor) = open(cx, "if (a) {\n    b");
        let text = |cx: &mut TestAppContext| editor.read_with(cx, |e, cx| e.text(cx));
        keys(cx, window, "enter");
        assert_eq!(
            text(cx),
            "if (a) {\n    b\n    ",
            "the new line starts at the indent of the one above"
        );
        keys(cx, window, "ctrl-a tab");
        assert_eq!(
            text(cx),
            "    if (a) {\n        b\n        ",
            "every touched line moves one indent"
        );
        keys(cx, window, "shift-tab");
        assert_eq!(text(cx), "if (a) {\n    b\n    ", "and Shift+Tab moves them back");
    }

    #[gpui_kit::test]
    fn the_menu_goes_over_the_word_on_the_last_line_in_view(cx: &mut TestAppContext) {
        let (window, _) = open(cx, &format!("{}cart.", "line\n".repeat(200)));
        keys(cx, window, "ctrl-space");
        let vcx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let menu = vcx.debug_bounds("suggestions").expect("the menu is drawn");
        let end = vcx.update(|window, _| window.viewport_size().height);
        assert!(menu.top() > px(0.) && menu.bottom() <= end, "{menu:?} in {end:?}");
    }

    #[gpui_kit::test]
    fn ctrl_space_opens_the_menu_without_typing(cx: &mut TestAppContext) {
        let (window, editor) = open(cx, "cart.");
        assert!(editor.read_with(cx, |e, _| e.suggestions()).is_empty());
        keys(cx, window, "ctrl-space");
        assert_eq!(editor.read_with(cx, |e, _| e.suggestions()), ["add", "total"]);
    }

    #[gpui_kit::test]
    fn a_file_read_again_keeps_the_caret_and_the_scroll(cx: &mut TestAppContext) {
        let lines = |last: &str| (0..300).map(|i| format!("line {i}\n")).collect::<String>() + last;
        let (window, editor) = open(cx, &lines("ก"));
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        let at = |cx: &mut TestAppContext| {
            editor.read_with(cx, |e, cx| {
                let state = e.state.read(cx);
                (state.scroll_offset(), state.selected_range())
            })
        };
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |e, cx| {
                    e.set_caret(1000, cx);
                    e.scroll_to_line(120, window, cx);
                })
            })
            .unwrap();
        draw(cx);
        let before = at(cx);
        assert!(before.0.y < gpui_kit::px(-1000.), "{before:?}");
        let set = |cx: &mut TestAppContext, text: String| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |e, cx| e.set_text(&text, window, cx))
                })
                .unwrap();
            draw(cx);
        };
        set(cx, lines("an agent's line"));
        assert_eq!(at(cx), before);

        // A caret past the end of a shorter text, or inside a character of it, goes to the nearest place that is one.
        set(cx, "ก".repeat(300) + "ก");
        assert_eq!(at(cx).1, 903..903);
        editor.update(cx, |e, cx| e.set_caret(3, cx));
        set(cx, "aกข".into());
        assert_eq!(at(cx).1, 1..1);
    }
}
