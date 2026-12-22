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
    div().relaxed(ui).text_color(ui.tk.muted_foreground).child(text.into())
}

/// `Field`: a label, the control, and an optional hint, `grid gap-1.5`.
pub fn field(
    ui: &Ui,
    text: impl Into<SharedString>,
    hint_text: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    let mut down = ui.steps();
    let (name, gap) = (down.next(0.875), down.next(0.375));
    down.next(2.);
    let under = down.next(0.375);
    div()
        .flex()
        .flex_col()
        .child(label(ui, text).h(name).mb(gap))
        .child(control)
        .children(hint_text.map(|h| hint(ui, h).mt(under)))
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
        // A placeholder is words, and the monospace font has no Thai: only what is typed is monospace.
        let mono = self.mono && !self.state.read(cx).value().is_empty();
        // The frame of the editing engine: no border or fill of its own, the page's are on the wrapper.
        let inner = Styled::h(
            Input::new(&self.state).appearance(false).id(self.id.clone()),
            ui.r(2.) - px(2.),
        )
        .w_full()
        .px(ui.r(0.625))
        .py(ui.r(0.25))
        .text_color(tk.foreground)
        .when(mono, |i| i.mono(ui, size))
        .when(!mono, |i| i.text(ui, size));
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

/// A box's placeholder, a little to the right: the engine draws the caret of an empty box over the first letter, which then
/// looks cut.
pub fn placeholder(text: &str) -> SharedString {
    let lines: Vec<String> = text.lines().map(|line| format!("\u{2009}\u{2009}{line}")).collect();
    lines.join("\n").into()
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
        let mono = self.mono && !self.state.read(cx).value().is_empty();
        let inner = Textarea::new(&self.state)
            .appearance(false)
            .text_color(tk.foreground)
            .when(mono, |i| i.mono(ui, size))
            .when(!mono, |i| i.text(ui, size));
        div()
            .id(SharedString::from(format!("{}-box", self.id)))
            .debug_selector({
                let id = self.id.clone();
                move || format!("{id}-box")
            })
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
            // The engine pads its text by 10px and 8px; the page by 0.625rem and 0.5rem.
            .child(div().mx(ui.r(0.625) - px(10.)).my(ui.r(0.5) - px(8.)).child(inner))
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

/// A radio button: a ring, with a dot in it when chosen. It is as wide as a checkbox, so rows of the two line up.
pub fn radio(ui: &Ui, checked: bool) -> Div {
    let tk = ui.tk;
    let rim: Hsla = rgb(0x767676).into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(ui.r(1.))
        .rounded_full()
        .bg(ui.control_fill(0.3))
        .border_1()
        .border_color(if checked { tk.foreground } else { rim })
        .when(checked, |d| {
            d.child(div().size(ui.r(0.5)).rounded_full().bg(tk.foreground))
        })
}

/// The `CARD` class of workspace-fields.tsx: a bordered, rounded row that is a whole control. It holds a radio or a checkbox,
/// so `tab_stop` says whether Tab reaches it (a radio group has one stop, its chosen card), and `has-focus-visible:ring-2
/// ring-ring` rings it for the keyboard, not for a click.
pub fn card(
    ui: &Ui,
    id: impl Into<ElementId>,
    checked: bool,
    tab_stop: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let tk = ui.tk;
    let id: ElementId = id.into();
    let (focus, keyed) = super::key_focus(id.clone(), tab_stop, window, cx);
    let radius = ui.radius(1.4);
    div()
        .id(id)
        .track_focus(&focus)
        .relative()
        .flex()
        .gap(ui.r(0.75))
        .rounded(radius)
        .border_1()
        .border_color(if checked { tk.foreground } else { tk.border })
        .p(ui.r(0.75))
        .cursor_pointer()
        .hover(move |s| s.bg(tk.surface))
        .children(keyed.then(|| super::ring_2(ui, radius, 1.)))
}

/// One pill of a `Segmented` row: `rounded-full border px-3.5 py-1.5 text-sm`, filled when chosen. The row is a radio group: the
/// chosen pill is its one tab stop, and `has-focus-visible:ring-2 ring-ring` rings it for the keyboard, not for a click.
pub fn pill(
    ui: &Ui,
    id: impl Into<ElementId>,
    text: SharedString,
    chosen: bool,
    focus: &FocusHandle,
    window: &Window,
) -> Stateful<Div> {
    let tk = ui.tk;
    let focused = focus.is_focused(window) && window.last_input_was_keyboard();
    // The flag is the handle's: `tab_stop` on the element only reaches a handle the element made itself.
    let focus = focus.clone().tab_stop(chosen);
    div()
        .id(id)
        .track_focus(&focus)
        .relative()
        .cursor_pointer()
        .rounded_full()
        .border_1()
        .border_color(if chosen { tk.foreground } else { tk.border })
        .px(ui.r(0.875))
        .py(ui.r(0.375))
        .text(ui, Size::Sm)
        .when(chosen, |d| d.bg(tk.foreground).text_color(tk.background))
        .hover_if(!chosen, move |s| s.bg(tk.accent))
        .children(focused.then(|| super::ring_2(ui, px(9999.), 1.)))
        .child(text)
}

/// `hover:` on an element that has it only at times. GPUI follows the pointer only while an element has a hover style: under
/// a `when`, an item selected under the pointer would come back lit when another one is selected.
pub trait HoverIf: InteractiveElement + Sized {
    fn hover_if(self, on: bool, style: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.hover(move |s| if on { style(s) } else { s })
    }
}

impl<T: InteractiveElement + Sized> HoverIf for T {}

/// What Radix's dialog does on open: the first text box takes focus, with what is in it selected.
pub fn autofocus(state: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let state = state.clone();
    window.defer(cx, move |window, cx| {
        window.focus(&state.read(cx).focus_handle(cx), cx);
        // Not the SelectAll action: it goes to what has focus in the last frame, and this input is not in one yet.
        state.update(cx, |input, cx| input.select_all(window, cx));
    });
}

#[cfg(test)]
mod tests {
    use super::{HoverIf as _, Ui, pill};
    use gpui_kit::{
        Context, FocusHandle, InteractiveElement as _, IntoElement, Modifiers, ParentElement, Render, Styled,
        TestAppContext, VisualTestContext, Window, div, point, px,
    };
    use std::ops::Deref;

    /// An item 20px high that is wider under the pointer, unless it is selected.
    struct Item {
        selected: bool,
    }

    impl Render for Item {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("item")
                .debug_selector(|| "item".into())
                .w(px(100.))
                .h(px(20.))
                .hover_if(!self.selected, |s| s.w(px(200.)))
        }
    }

    #[gpui_kit::test]
    fn an_item_the_pointer_left_while_it_was_selected_is_not_lit_after(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Item { selected: false });
        let vcx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        vcx.run_until_parked();
        let select = |cx: &mut VisualTestContext, selected| {
            window
                .update(cx, |item, _, cx| {
                    item.selected = selected;
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            cx.debug_bounds("item").unwrap().size.width
        };
        vcx.simulate_mouse_move(point(px(10.), px(10.)), None, Modifiers::none());
        assert_eq!(select(vcx, false), px(200.));
        assert_eq!(select(vcx, true), px(100.));
        vcx.simulate_mouse_move(point(px(10.), px(300.)), None, Modifiers::none());
        // One frame, as when the mouse is kept still: a second one would put it right.
        assert_eq!(select(vcx, false), px(100.));
    }

    struct Row([FocusHandle; 2]);

    impl Render for Row {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = Ui::new(window, cx);
            div()
                .size(px(400.))
                .child(pill(&ui, "a", "Light".into(), true, &self.0[0], window))
                .child(pill(&ui, "b", "Dark".into(), false, &self.0[1], window))
        }
    }

    #[gpui_kit::test]
    fn only_the_chosen_pill_is_a_tab_stop(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let window = cx.add_window(|_, cx| Row([cx.focus_handle(), cx.focus_handle()]));
        let handles = window
            .read_with(cx, |row, _| row.0.clone())
            .expect("the window is open");
        let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        cx.run_until_parked();
        cx.update(|window, cx| window.focus_next(cx));
        cx.update(|window, _| {
            assert!(handles[0].is_focused(window), "Tab lands on the chosen pill");
            assert!(!handles[1].is_focused(window));
        });
        cx.update(|window, cx| window.focus_next(cx));
        cx.update(|window, _| {
            assert!(
                handles[0].is_focused(window),
                "and the row is one stop, as a radio group is"
            )
        });
    }
}
