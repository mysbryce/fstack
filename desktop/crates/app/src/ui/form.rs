//! The page's form controls: label, field, input, textarea, checkbox, radio and the cards and pills built from them.

use super::{Size, Tw, Ui, focus_ring, icon};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// `<Label>`: `flex items-center gap-2 text-sm leading-none font-medium`.
pub fn label(ui: &Ui, text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(ui.r(0.5))
        .text(ui, Size::Sm)
        .line_height(relative(1.))
        .medium()
        .child(text.into())
}

/// `<legend className="mb-2 text-sm font-medium">`, the heading of a group of controls.
pub fn legend(ui: &Ui, text: impl Into<SharedString>) -> Div {
    div().mb(ui.r(0.5)).text(ui, Size::Sm).medium().child(text.into())
}

/// `text-xs text-muted-foreground`.
pub fn hint(ui: &Ui, text: impl Into<SharedString>) -> Div {
    div()
        .text(ui, Size::Xs)
        .text_color(ui.tk.muted_foreground)
        .child(text.into())
}

/// `text-xs leading-relaxed text-muted-foreground`.
pub fn hint_relaxed(ui: &Ui, text: impl Into<SharedString>) -> Div {
    div()
        .text(ui, Size::Xs)
        .line_height(relative(1.625))
        .text_color(ui.tk.muted_foreground)
        .child(text.into())
}

/// `Field`: a label, the control, and an optional hint, `grid gap-1.5`.
pub fn field(
    ui: &Ui,
    text: impl Into<SharedString>,
    hint_text: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(ui.r(0.375))
        .child(label(ui, text))
        .child(control)
        .children(hint_text.map(|h| hint(ui, h)))
}

/// A text box: the page's `Input` around GPUI Component's editing engine.
#[derive(IntoElement)]
pub struct TextField {
    ui: Ui,
    id: SharedString,
    state: Entity<InputState>,
    mono: bool,
    width: Option<Pixels>,
}

impl TextField {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, state: &Entity<InputState>) -> Self {
        TextField {
            ui: ui.clone(),
            id: id.into(),
            state: state.clone(),
            mono: false,
            width: None,
        }
    }

    /// `font-mono text-xs`.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// `w-48` and the like: a fixed width in place of the full row.
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }
}

/// The text size of a control: `text-base md:text-sm`, and `text-xs` where the caller asks, which `md:text-sm` overrides.
fn control_size(ui: &Ui, mono: bool) -> Size {
    match (ui.md(), mono) {
        (true, _) => Size::Sm,
        (false, true) => Size::Xs,
        (false, false) => Size::Base,
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let size = control_size(ui, self.mono);
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        // The frame of the editing engine: no border or fill of its own, the page's are on the wrapper.
        let inner = Styled::h(
            Input::new(&self.state).appearance(false).id(self.id.clone()),
            ui.r(2.) - px(2.),
        )
        .w_full()
        .px(ui.r(0.625))
        .py(ui.r(0.25))
        .text_color(tk.foreground)
        .when(self.mono, |i| i.mono(ui, size))
        .when(!self.mono, |i| i.text(ui, size));
        div()
            .id(SharedString::from(format!("{}-box", self.id)))
            .h(ui.r(2.))
            .w(self.width.unwrap_or_else(|| px(0.)))
            .when(self.width.is_none(), |d| d.w_full())
            .min_w_0()
            .flex_none()
            .rounded(ui.radius(1.))
            .border_1()
            .border_color(if focused { tk.ring } else { tk.input })
            .bg(ui.control_fill(0.3))
            .children(focused.then(|| focus_ring(ui, ui.radius(1.))))
            .child(inner)
    }
}

/// The page's `Textarea` (`field-sizing: content`, at least `min-h-16`), around the multi-line engine.
#[derive(IntoElement)]
pub struct TextArea {
    ui: Ui,
    id: SharedString,
    state: Entity<TextareaState>,
    mono: bool,
    min_h: f32,
    /// `bg-background`: opaque in light mode, where the page's default is transparent.
    opaque: bool,
}

impl TextArea {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, state: &Entity<TextareaState>) -> Self {
        TextArea {
            ui: ui.clone(),
            id: id.into(),
            state: state.clone(),
            mono: false,
            min_h: 4.,
            opaque: false,
        }
    }

    pub fn opaque(mut self) -> Self {
        self.opaque = true;
        self
    }

    /// `min-h-9` and the like, in rem: the page's default is `min-h-16`.
    pub fn min_h(mut self, rem: f32) -> Self {
        self.min_h = rem;
        self
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let size = control_size(ui, self.mono);
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        let inner = Textarea::new(&self.state)
            .appearance(false)
            .text_color(tk.foreground)
            .when(self.mono, |i| i.mono(ui, size))
            .when(!self.mono, |i| i.text(ui, size));
        div()
            .id(SharedString::from(format!("{}-box", self.id)))
            .w_full()
            .min_h(ui.r(self.min_h))
            .rounded(ui.radius(1.))
            .border_1()
            .border_color(if focused { tk.ring } else { tk.input })
            .bg(if self.opaque && !tk.dark {
                tk.background
            } else {
                ui.control_fill(0.3)
            })
            .children(focused.then(|| focus_ring(ui, ui.radius(1.))))
            .child(inner)
    }
}

/// `Checkbox`: `size-4 rounded-[0.3rem] border border-input`, filled with the foreground when checked.
pub fn checkbox(ui: &Ui, checked: bool, disabled: bool) -> Div {
    let tk = ui.tk;
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(ui.r(1.))
        .rounded(ui.r(0.3))
        .border_1()
        .border_color(if checked { tk.foreground } else { tk.input })
        .bg(if checked { tk.foreground } else { ui.control_fill(0.3) })
        .when(disabled, |d| d.opacity(0.5))
        .when(checked, |d| d.child(icon("check", ui.r(0.875), tk.background)))
}

/// A radio button as Chrome draws it with `accent-color: currentColor`: 13px, no margin (Tailwind's preflight resets it).
pub fn radio(ui: &Ui, checked: bool) -> Div {
    let tk = ui.tk;
    // Chrome keeps form controls in the light scheme: a white face and a gray rim, here too in dark mode.
    let face = hsla(0., 0., 1., 1.);
    let rim: Hsla = rgb(0x767676).into();
    let accent = tk.foreground;
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(13.))
        .rounded_full()
        .bg(face)
        .border_1()
        .border_color(if checked { accent } else { rim })
        .when(checked, |d| d.child(div().size(px(7.)).rounded_full().bg(accent)))
}

/// The `CARD` class of workspace-fields.tsx: a bordered, rounded row that is a whole control.
pub fn card(ui: &Ui, id: impl Into<ElementId>, checked: bool) -> Stateful<Div> {
    let tk = ui.tk;
    div()
        .id(id)
        .flex()
        .gap(ui.r(0.75))
        .rounded(ui.radius(1.4))
        .border_1()
        .border_color(if checked { tk.foreground } else { tk.border })
        .p(ui.r(0.75))
        .cursor_pointer()
        .hover(move |s| s.bg(tk.surface))
}

/// One pill of a `Segmented` row: `rounded-full border px-3.5 py-1.5 text-sm`, filled when chosen.
pub fn pill(ui: &Ui, id: impl Into<ElementId>, text: SharedString, chosen: bool) -> Stateful<Div> {
    let tk = ui.tk;
    div()
        .id(id)
        .cursor_pointer()
        .rounded_full()
        .border_1()
        .border_color(if chosen { tk.foreground } else { tk.border })
        .px(ui.r(0.875))
        .py(ui.r(0.375))
        .text(ui, Size::Sm)
        .when(chosen, |d| d.bg(tk.foreground).text_color(tk.background))
        .when(!chosen, |d| d.hover(move |s| s.bg(tk.accent)))
        .child(text)
}

/// What Radix's dialog does on open: the first text box takes focus, with what is in it selected.
pub fn autofocus(state: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    window.defer(cx, move |window, cx| {
        window.focus(&state.read(cx).focus_handle(cx), cx);
        // Not the SelectAll action: it goes to what has focus in the last frame, and this input is not in one yet.
        state.update(cx, |input, cx| input.select_all(window, cx));
    });
}
