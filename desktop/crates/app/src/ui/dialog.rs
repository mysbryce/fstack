//! `components/ui/dialog.tsx`: the page's modal.

use super::{BtnSize, Button, ScrollY, Size, Tw, Ui, Variant, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

type Close = Rc<dyn Fn(&mut Window, &mut App)>;

/// The overlay and the box in its middle. Build the box's parts with `dialog_header` and `dialog_footer`.
#[derive(IntoElement)]
pub struct Dialog {
    ui: Ui,
    id: SharedString,
    /// `sm:max-w-*` in rem; below `sm` the box is the window less 2rem.
    max_w: f32,
    /// `max-h-[90dvh] overflow-y-auto`: the box never grows past this share of the window, and scrolls past it.
    max_h: Option<f32>,
    /// The `X` in the corner: `showCloseButton`.
    close_button: bool,
    on_close: Close,
    children: Vec<AnyElement>,
}

impl Dialog {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, on_close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Dialog {
            ui: ui.clone(),
            id: id.into(),
            max_w: 24.,
            max_h: None,
            close_button: true,
            on_close: Rc::new(on_close),
            children: Vec::new(),
        }
    }

    /// `sm:max-w-2xl` is 42 here.
    pub fn max_w(mut self, rem: f32) -> Self {
        self.max_w = rem;
        self
    }

    pub fn max_h(mut self, share: f32) -> Self {
        self.max_h = Some(share);
        self
    }

    /// `showCloseButton={false}`: the dialog is left by its own buttons.
    pub fn no_close_button(mut self) -> Self {
        self.close_button = false;
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let height: f32 = window.viewport_size().height.into();
        let width = if ui.sm() {
            (self.max_w * ui.rem).min(ui.width - ui.rem * 2.)
        } else {
            ui.width - ui.rem * 2.
        };
        // The browser puts a box centred at a half pixel on the pixel below, GPUI on the one above: place the box from
        // its measured height, one frame late.
        let measured = window.use_keyed_state(SharedString::from(format!("{}-height", self.id)), cx, |_, _| 0f32);
        let box_height = *measured.read(cx);
        let close = self.on_close.clone();
        let close_button = self.on_close.clone();
        let column = div()
            .relative()
            .flex()
            .flex_col()
            .gap(ui.r(1.))
            .p(ui.r(1.))
            .children(self.children)
            .children(self.close_button.then(|| {
                div().absolute().top(ui.r(0.5)).right(ui.r(0.5)).child(
                    Button::new(SharedString::from(format!("{}-close", self.id)), ui)
                        .variant(Variant::Ghost)
                        .size(BtnSize::IconSm)
                        .on_click(move |_, window, cx| close_button(window, cx))
                        .child(icon("x", ui.r(1.), tk.foreground)),
                )
            }));
        let panel = div()
            .id(SharedString::from(format!("{}-box", self.id)))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .rounded(ui.radius(1.4))
            .bg(tk.popover)
            .text_color(tk.popover_foreground)
            .text(ui, Size::Sm)
            .ring(1., tk.foreground.opacity(0.1))
            // A press inside must not reach the overlay's dismiss.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(self.max_h, |d, share| d.max_h(px(height * share)).overflow_hidden())
            .child(if self.max_h.is_some() {
                ScrollY::new(ui, SharedString::from(format!("{}-scroll", self.id)), column).into_any_element()
            } else {
                column.into_any_element()
            });
        div()
            .on_children_prepainted(move |bounds, window, cx| {
                let Some(panel) = bounds.first() else { return };
                let now: f32 = panel.size.height.into();
                if measured.update(cx, |m, _| std::mem::replace(m, now)) != now {
                    window.refresh();
                }
            })
            .id(SharedString::from(format!("{}-overlay", self.id)))
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .when(box_height == 0., |d| d.items_center())
            .when(box_height > 0., |d| {
                d.items_start().pt(px(((height - box_height) / 2. + 0.5).floor()))
            })
            .bg(hsla(0., 0., 0., 0.1))
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| close(window, cx))
            .child(panel)
    }
}

/// `DialogHeader` with its title (`text-base leading-none font-medium`, the form passes `text-lg`) and description.
pub fn dialog_header(ui: &Ui, title: SharedString, description: SharedString, title_size: Option<Size>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(ui.r(0.5))
        .child(
            div()
                // `text-base leading-none`; a size class passed in drops `leading-none` (tailwind-merge), so it brings its
                // own line height.
                .text(ui, title_size.unwrap_or(Size::Base))
                .when(title_size.is_none(), |d| d.line_height(relative(1.)))
                .medium()
                .child(title),
        )
        .child(
            div()
                .text(ui, Size::Sm)
                .text_color(ui.tk.muted_foreground)
                .child(description),
        )
}

/// `DialogFooter`: `-mx-4 -mb-4 flex ... rounded-b-xl border-t bg-muted/50 p-4`, the buttons in a row.
pub fn dialog_footer(ui: &Ui) -> Div {
    let tk = ui.tk;
    div()
        .flex()
        .items_center()
        .gap(ui.r(0.5))
        .mx(-ui.r(1.))
        .mb(-ui.r(1.))
        .p(ui.r(1.))
        .rounded_b(ui.radius(1.4))
        .border_t_1()
        .border_color(tk.border)
        .bg(tk.muted.opacity(0.5))
}
