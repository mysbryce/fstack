//! `components/ui/dialog.tsx`: the page's modal.

use super::{BtnSize, Button, ScrollY, Size, Tw, Ui, Variant, icon, title_bar_veil};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::input::Escape;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

type Close = Rc<dyn Fn(&mut Window, &mut App)>;

/// The page's overlay is `bg-black/10 backdrop-blur-xs`. GPUI has no backdrop filter, so the blur is imitated: a veil of the
/// page's own background under the dim washes out what is behind the box, as 4px of blur does to text, and the share of
/// pixels that differ from the page falls, by up to 0.9 points. Large dark shapes (a selected pill) wash out more than blur
/// would, since a blur keeps them dark in the middle. Between 0.5 and 0.7 gave the lowest share on the dialog screens; 0.85 was worse.
const VEIL: f32 = 0.6;
const DIM: Hsla = Hsla {
    h: 0.,
    s: 0.,
    l: 0.,
    a: 0.1,
};

/// The overlay and the box in its middle. Build the box's parts with `dialog_header` and `dialog_footer`.
#[derive(IntoElement)]
pub struct Dialog {
    ui: Ui,
    id: SharedString,
    /// `sm:max-w-*` in rem; below `sm` the box is the window less 2rem.
    max_w: f32,
    /// `max-h-[90dvh] overflow-y-auto`: the box never grows past this share of the window, and scrolls past it.
    max_h: Option<f32>,
    /// How much taller the box is than the page's, whose line heights keep their fractions.
    over: f32,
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
            over: 0.,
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

    /// The page's box is `px` shorter: it is centred, and its text drawn, by the height it has there.
    pub fn over(mut self, px: f32) -> Self {
        self.over = px;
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
        let height = ui.height;
        let veil = tk.background.opacity(VEIL);
        let width = if ui.sm() {
            (self.max_w * ui.rem).min(ui.width - ui.rem * 2.)
        } else {
            ui.width - ui.rem * 2.
        };
        // The browser puts a box centred at a half pixel on the pixel below, GPUI on the one above: place the box from
        // its measured height, one frame late.
        let measured = window.use_keyed_state(SharedString::from(format!("{}-height", self.id)), cx, |_, _| 0f32);
        let mut box_height = *measured.read(cx);
        // A box at its limit has the limit's height, whatever its lines add up to.
        if box_height > 0. && self.max_h.is_none_or(|share| box_height < (height * share).floor()) {
            box_height -= self.over;
        }
        // Radix puts focus inside a dialog when it opens, so its keys (Escape) reach it. A first field that asked for focus
        // has had it by then (its request was made when the form was built), and keeps it.
        let focus = window.use_keyed_state(SharedString::from(format!("{}-focus", self.id)), cx, |_, cx| {
            cx.focus_handle()
        });
        let focus = focus.read(cx).clone();
        let opened = window.use_keyed_state(SharedString::from(format!("{}-opened", self.id)), cx, |_, _| false);
        if !opened.update(cx, |o, _| std::mem::replace(o, true)) {
            let focus = focus.clone();
            window.defer(cx, move |window, cx| {
                if !focus.contains_focused(window, cx) {
                    window.focus(&focus, cx)
                }
            });
        }
        let (close, close_button, close_key, close_action) = (
            self.on_close.clone(),
            self.on_close.clone(),
            self.on_close.clone(),
            self.on_close.clone(),
        );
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
        // Chrome keeps ClearType in a box that lands on whole pixels, and draws the text of one centred at a half pixel (its
        // `translate(-50%, -50%)`) in grayscale: what is painted between the two marks is. They are zero-size and paint
        // nothing but the mode.
        let whole = |gap: f32| (gap / 2.).fract().abs() < 0.01;
        let gray = box_height > 0. && !(whole(height - box_height) && whole(ui.width - width));
        let saved = Rc::new(Cell::new(TextRenderingMode::PlatformDefault));
        let restore = saved.clone();
        let mark =
            |paint: Box<dyn FnOnce(&mut App)>| canvas(|_, _, _| {}, move |_, _, _, cx| paint(cx)).absolute().size_0();
        div()
            .on_children_prepainted(move |bounds, window, cx| {
                let Some(panel) = bounds.get(2) else { return };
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
            .bg(veil)
            .child(div().absolute().inset_0().bg(DIM))
            .occlude()
            // Tab stays in the box: what is behind a modal cannot be reached.
            .focus_trap(SharedString::from(format!("{}-trap", self.id)), &focus)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| close(window, cx))
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    close_key(window, cx);
                    cx.stop_propagation();
                }
            })
            // A text box takes Escape as an action first, and passes it on when it has nothing to cancel.
            .on_action(move |_: &Escape, window, cx| close_action(window, cx))
            .child(mark(Box::new(move |cx| {
                saved.set(cx.text_rendering_mode());
                if gray {
                    cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
                }
            })))
            .child(panel)
            .child(mark(Box::new(move |cx| cx.set_text_rendering_mode(restore.get()))))
            .child(title_bar_veil(ui, veil, DIM))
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

/// `DialogFooter`: `-mx-4 -mb-4 flex flex-col-reverse ... sm:flex-row border-t bg-muted/50 p-4`: the buttons in a row, and
/// below the `sm` width a column of full width with the last button on top (a call that wants them centred there, as the
/// page's `items-center` does, says so).
pub fn dialog_footer(ui: &Ui) -> Div {
    let tk = ui.tk;
    div()
        .flex()
        .when(ui.sm(), |d| d.items_center())
        .when(!ui.sm(), |d| d.flex_col_reverse())
        .gap(ui.r(0.5))
        .mx(-ui.r(1.))
        .mb(-ui.r(1.))
        .p(ui.r(1.))
        .rounded_b(ui.radius(1.4))
        .border_t_1()
        .border_color(tk.border)
        .bg(tk.muted.opacity(0.5))
}

#[cfg(test)]
mod tests {
    use super::{Dialog, dialog_footer};
    use crate::ui::Ui;
    use gpui_kit::{
        AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement, Render, Styled,
        TestAppContext, VisualTestContext, Window, div, px, size,
    };
    use std::ops::Deref;

    struct Host;

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = Ui::new(window, cx);
            let button = |id: &'static str| div().id(id).debug_selector(|| id.into()).w(px(60.)).h(px(30.));
            div()
                .size_full()
                .child(dialog_footer(&ui).child(button("first")).child(button("last")))
        }
    }

    /// A dialog of two controls over a page with one.
    struct Modal {
        handles: [FocusHandle; 3],
    }

    impl Render for Modal {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = Ui::new(window, cx);
            let stop = |i: usize| div().id(i).track_focus(&self.handles[i]).size(px(20.));
            div()
                .size_full()
                .child(stop(0))
                .child(Dialog::new(&ui, "modal", |_, _| {}).child(stop(1)).child(stop(2)))
        }
    }

    #[gpui_kit::test]
    fn tab_stays_in_the_dialog(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let view = std::cell::RefCell::new(None);
        let window = cx.add_window(|window, cx| {
            let modal = cx.new(|cx| Modal {
                handles: [0, 1, 2].map(|_| cx.focus_handle().tab_stop(true)),
            });
            view.replace(Some(modal.clone()));
            gpui_kit::base::Root::new(modal, window, cx)
        });
        let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        cx.run_until_parked();
        let modal = view.take().unwrap();
        let mut reached = [false; 3];
        for key in [
            "tab",
            "tab",
            "tab",
            "tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
            "shift-tab",
        ] {
            cx.simulate_keystrokes(key);
            cx.update(|window, cx| {
                for (i, handle) in modal.read(cx).handles.iter().enumerate() {
                    reached[i] |= handle.is_focused(window);
                }
            });
        }
        assert_eq!(reached, [false, true, true]);
    }

    #[gpui_kit::test]
    fn a_footer_is_a_row_from_sm_and_a_column_with_the_last_button_on_top_below_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let window = cx.add_window(|_, _| Host);
        let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        let [first, last] = ["first", "last"].map(|id| cx.debug_bounds(id).unwrap());
        assert_eq!(first.top(), last.top(), "wide: side by side");
        assert!(first.left() < last.left());

        cx.simulate_resize(size(px(500.), px(800.)));
        cx.run_until_parked();
        let [first, last] = ["first", "last"].map(|id| cx.debug_bounds(id).unwrap());
        assert!(
            last.bottom() <= first.top(),
            "narrow: the last one above the first, {last:?} {first:?}"
        );
        assert_eq!(first.size.width, last.size.width, "and both as wide as the footer");
    }
}
