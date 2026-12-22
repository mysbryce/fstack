//! `components/feed/shared-context.tsx`: the workspace's shared context in the right rail, and the dialog that edits it.

use super::format;
use crate::backend::{self, Env};
use crate::thai::breakable;
use crate::ui::{BtnSize, Button, Dialog, Size, TextArea, Tw, Ui, Variant, dialog_footer, dialog_header, icon};
use fstack_core::{Param, SharedContext};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub enum SharedEvent {
    /// The pencil was pressed: the page opens the editor over the whole window.
    Edit(String),
}

/// The section at the foot of the rail: who last wrote the shared context and its first lines.
pub struct SharedPanel {
    shared: SharedContext,
}

impl EventEmitter<SharedEvent> for SharedPanel {}

impl SharedPanel {
    pub fn new(shared: SharedContext) -> Self {
        SharedPanel { shared }
    }

    pub fn set_shared(&mut self, shared: &SharedContext, cx: &mut Context<Self>) {
        if &self.shared != shared {
            self.shared = shared.clone();
            cx.notify();
        }
    }
}

impl Render for SharedPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let shared = &self.shared;
        let by = if shared.by == "user" {
            ui.t("common.you").to_string()
        } else {
            shared.by.clone()
        };
        let text = shared.text.clone();
        div()
            .flex_none()
            .border_t_1()
            .border_color(tk.border)
            .px(ui.r(1.25))
            .py(ui.r(0.75))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.5))
                    .child(div().text(&ui, Size::Sm).semibold().child(ui.t("shared.title")))
                    .when(shared.rev > 0, |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text(&ui, Size::Xs)
                                .text_color(tk.muted_foreground)
                                .child(ui.tp(
                                    "shared.meta",
                                    &[
                                        ("rev", Param::from(shared.rev)),
                                        ("by", Param::from(by)),
                                        ("time", Param::from(format::time(ui.locale, shared.at))),
                                    ],
                                )),
                        )
                    })
                    .child(
                        div().ml_auto().child(
                            Button::new("shared-edit", &ui)
                                .variant(Variant::Ghost)
                                .size(BtnSize::IconSm)
                                .pill()
                                .on_click(
                                    cx.listener(|this, _, _, cx| cx.emit(SharedEvent::Edit(this.shared.text.clone()))),
                                )
                                .tip(ui.t("shared.edit"))
                                .child(icon("pencil", ui.r(1.), tk.foreground)),
                        ),
                    ),
            )
            .child(
                div()
                    .mt(ui.r(0.25))
                    // A long line wraps: past the same number of rows it is cut too.
                    .when(!text.is_empty(), |d| {
                        d.max_h(Size::Xs.leading(ui.rem) * LINES as f32).overflow_hidden()
                    })
                    .text(&ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .child(if text.is_empty() {
                        ui.t("shared.empty")
                    } else {
                        breakable(&first_lines(&text)).into_owned().into()
                    }),
            )
    }
}

/// How many lines of the shared context the rail shows.
const LINES: usize = 3;

/// The text's first lines, with a mark when there are more: GPUI's `line_clamp` cuts each line by itself, not the text.
fn first_lines(text: &str) -> String {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let mut out = lines.by_ref().take(LINES).collect::<Vec<_>>().join("\n");
    if lines.next().is_some() {
        out.push_str(" …");
    }
    out
}

pub enum EditEvent {
    Closed,
}

/// The editor: the whole text in a box, saved as the user's revision.
pub struct SharedEdit {
    env: Env,
    workspace: String,
    /// What the context says now, as the page's Save compares with `shared.text`: it follows a change another writer
    /// makes while the editor is open, and the box keeps what was typed.
    live: String,
    text: Entity<TextareaState>,
    error: Option<String>,
}

impl EventEmitter<EditEvent> for SharedEdit {}

impl SharedEdit {
    pub fn new(env: Env, workspace: String, text: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = SharedString::from(fstack_core::translate(
            crate::prefs::get(cx).locale,
            "shared.placeholder",
            None,
        ));
        let state = cx.new(|cx| {
            // The engine sizes the box to its text: an empty one would cut a placeholder of several lines.
            let rows = placeholder.lines().count();
            let mut state = TextareaState::new(window, cx)
                .auto_grow(rows, 16)
                .placeholder(crate::ui::placeholder(&placeholder));
            state.set_value(text.clone(), window, cx);
            state
        });
        // What Radix does on open: the first field takes focus, with the caret at the start.
        let focus = state.clone();
        window.defer(cx, move |window, cx| {
            let handle = focus.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        });
        cx.subscribe(&state, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        SharedEdit {
            env,
            workspace,
            live: text,
            text: state,
            error: None,
        }
    }

    pub fn set_live(&mut self, live: &str, cx: &mut Context<Self>) {
        if self.live != live {
            self.live = live.to_owned();
            cx.notify();
        }
    }

    /// Save stays off while the box says what the context says.
    pub(super) fn unchanged(&self, cx: &App) -> bool {
        self.text.read(cx).value() == self.live.as_str()
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value().to_string();
        match backend::set_shared(&self.env, &self.workspace, &text) {
            Ok(()) => cx.emit(EditEvent::Closed),
            Err(failure) => {
                self.error = Some(failure.text(crate::prefs::get(cx).locale));
                cx.notify();
            }
        }
    }
}

impl Render for SharedEdit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let unchanged = self.unchanged(cx);
        let this = cx.entity();
        let close = move |_: &mut Window, cx: &mut App| this.update(cx, |_, cx| cx.emit(EditEvent::Closed));
        Dialog::new(&ui, "shared", close)
            .max_w(42.)
            .max_h(0.9)
            .child(dialog_header(
                &ui,
                ui.t("shared.title"),
                ui.t("shared.desc"),
                Some(Size::Lg),
            ))
            .child(TextArea::new(&ui, "shared-text", &self.text).mono().min_h(4.))
            .children(self.error.as_ref().map(|error| {
                div()
                    .rounded(ui.radius(1.4))
                    .bg(tk.muted)
                    .px(ui.r(0.75))
                    .py(ui.r(0.5))
                    .text(&ui, Size::Sm)
                    .child(error.clone())
            }))
            .child(
                dialog_footer(&ui)
                    .debug_selector(|| "shared-footer".into())
                    .justify_end()
                    .child(
                        Button::new("shared-cancel", &ui)
                            .variant(Variant::Ghost)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditEvent::Closed)))
                            .child(ui.t("common.cancel")),
                    )
                    .child(
                        Button::new("shared-save", &ui)
                            .disabled(unchanged)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                            .child(ui.t("common.save")),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{EditEvent, SharedEdit, first_lines};
    use crate::testing::{self, Lab};
    use gpui_kit::{ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size};
    use serde_json::json;
    use std::{cell::Cell, ops::Deref, rc::Rc};

    #[gpui_kit::test]
    fn saving_writes_the_users_revision_and_closes_the_editor(cx: &mut TestAppContext) {
        testing::init(cx);
        let lab = Lab::new(json!([]));
        let ws = lab.create(json!({}));
        let (env, id) = (lab.env.clone(), ws.id.clone());
        let window = cx.add_window(|window, cx| SharedEdit::new(env, id, "old".into(), window, cx));
        let closed = Rc::new(Cell::new(false));
        let edit = window.root(cx).unwrap();
        let flag = closed.clone();
        cx.update(|cx| cx.subscribe(&edit, move |_, _: &EditEvent, _| flag.set(true)).detach());

        window
            .update(cx, |edit, window, cx| {
                edit.text
                    .update(cx, |text, cx| text.set_value("Goal: ship", window, cx))
            })
            .unwrap();
        window.update(cx, |edit, _, cx| edit.save(cx)).unwrap();
        assert!(closed.get(), "saving closes the editor");
        let shared = lab.state(&ws.id).shared;
        assert_eq!(
            (shared.text.as_str(), shared.by.as_str(), shared.rev),
            ("Goal: ship", "user", 1)
        );
    }

    #[test]
    fn the_rail_shows_three_lines_and_marks_that_there_are_more() {
        assert_eq!(first_lines("one\n\ntwo\nthree\n"), "one\ntwo\nthree");
        assert_eq!(first_lines("one\ntwo\nthree\nfour"), "one\ntwo\nthree …");
    }

    #[gpui_kit::test]
    fn an_empty_editor_is_as_tall_as_its_placeholder(cx: &mut TestAppContext) {
        testing::init(cx);
        let lab = Lab::new(json!([]));
        let ws = lab.create(json!({}));
        let mut height = |text: &str| {
            let (env, id, text) = (lab.env.clone(), ws.id.clone(), text.to_owned());
            let window = cx.add_window(|window, cx| SharedEdit::new(env, id, text, window, cx));
            let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
            cx.run_until_parked();
            cx.debug_bounds("shared-text-box").unwrap().size.height
        };
        // The placeholder has three lines.
        assert_eq!(height(""), height("one\ntwo\nthree"));
        assert!(height("") < height("one\ntwo\nthree\nfour"));
    }

    #[gpui_kit::test]
    fn a_long_context_leaves_save_within_reach_in_a_low_window(cx: &mut TestAppContext) {
        testing::init(cx);
        let lab = Lab::new(json!([]));
        let ws = lab.create(json!({}));
        let (env, id) = (lab.env.clone(), ws.id.clone());
        let window = cx.add_window(|window, cx| SharedEdit::new(env, id, "a line\n".repeat(38), window, cx));
        let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        cx.simulate_resize(size(px(900.), px(600.)));
        cx.run_until_parked();
        cx.simulate_event(ScrollEvent {
            // On the title: the box scrolls its own text.
            position: point(px(450.), px(45.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let footer = cx.debug_bounds("shared-footer").unwrap();
        assert!(footer.bottom() <= px(600.), "{footer:?}");
    }

    #[gpui_kit::test]
    fn save_compares_with_the_text_the_context_has_now_not_the_text_at_open(cx: &mut TestAppContext) {
        testing::init(cx);
        let lab = Lab::new(json!([]));
        let ws = lab.create(json!({}));
        let (env, id) = (lab.env.clone(), ws.id.clone());
        let window = cx.add_window(|window, cx| SharedEdit::new(env, id, "old".into(), window, cx));
        let off = |cx: &mut TestAppContext| window.update(cx, |edit, _, cx| edit.unchanged(cx)).unwrap();
        assert!(off(cx), "nothing typed yet");

        // The orchestrator writes a shared block while the editor is open: the box still holds "old", which now differs.
        window
            .update(cx, |edit, _, cx| edit.set_live("by the orchestrator", cx))
            .unwrap();
        assert!(
            !off(cx),
            "saving the old text would overwrite the newer one, and the page lets it"
        );

        // Typing what the context now says leaves nothing to save.
        window
            .update(cx, |edit, window, cx| {
                edit.text
                    .update(cx, |text, cx| text.set_value("by the orchestrator", window, cx))
            })
            .unwrap();
        assert!(off(cx));
    }
}
