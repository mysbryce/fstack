//! The page's `title="..."` tooltips: a short note that comes up when the pointer rests on a control.
//!
//! The browser draws its own for a `title`; this one is the app's popover, in the page's tokens, since a desktop app has no
//! browser to ask. GPUI shows it after half a second of the pointer staying, as the browser does.

use super::{Size, Tw, Ui, popover_shadow};
use gpui_kit::*;

/// `title`: `.tip("text")` on any element that has an id.
pub trait Tip: StatefulInteractiveElement + Sized {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        if text.is_empty() {
            return self;
        }
        self.tooltip(move |_, cx| cx.new(|_| TipView(text.clone())).into())
    }
}

impl<T: StatefulInteractiveElement + Sized> Tip for T {}

struct TipView(SharedString);

impl Render for TipView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        // The wrapper's margin keeps the note off the pointer, which GPUI puts it at.
        div().m(px(12.)).child(
            div()
                .debug_selector(|| "tip".into())
                .max_w(ui.r(20.))
                .rounded(ui.radius(0.8))
                .bg(tk.popover)
                .px(ui.r(0.5))
                .py(ui.r(0.25))
                .text_color(tk.popover_foreground)
                .text(&ui, Size::Xs)
                .font_features(crate::fonts::features())
                .shadow(popover_shadow(tk.foreground.opacity(0.1)))
                .child(self.0.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Tip;
    use gpui_kit::{
        Context, InteractiveElement, IntoElement, Modifiers, ParentElement, Render, Styled, TestAppContext,
        VisualTestContext, Window, div, point, px,
    };
    use std::ops::Deref;
    use std::time::Duration;

    struct Host;

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .id("target")
                    .debug_selector(|| "target".into())
                    .size(px(40.))
                    .tip("Edit provider"),
            )
        }
    }

    #[gpui_kit::test]
    fn the_note_comes_up_after_the_pointer_rests_and_goes_when_it_leaves(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let window = cx.add_window(|_, _| Host);
        let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        cx.run_until_parked();
        let target = cx.debug_bounds("target").expect("the target is drawn");
        cx.simulate_mouse_move(target.center(), None, Modifiers::none());
        assert!(
            cx.debug_bounds("tip").is_none(),
            "nothing shows before the pointer has rested"
        );
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        assert!(cx.debug_bounds("tip").is_some(), "the note shows once it has");
        cx.simulate_mouse_move(point(px(900.), px(700.)), None, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("tip").is_none(), "and goes when the pointer leaves");
    }
}
