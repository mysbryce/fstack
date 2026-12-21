//! The list of `components/ui/select.tsx` under a control that is not a `<select>`: the status of a task.

use super::{Size, Tw, Ui, icon, ring_shadow};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

pub type Pick = Rc<dyn Fn(&mut Window, &mut App)>;

/// One item of the list: its icon in a color, its text, and a check mark at the right when it is the value.
pub struct Item {
    pub text: SharedString,
    pub icon: &'static str,
    pub color: Hsla,
    pub checked: bool,
    pub pick: Pick,
}

/// `shadow-md ring-1 ring-foreground/10`.
fn popup_shadow(ui: &Ui) -> Vec<BoxShadow> {
    let shade = |y: f32, blur: f32, spread: f32| BoxShadow {
        color: hsla(0., 0., 0., 0.1),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    vec![
        shade(4., 6., -1.),
        shade(2., 4., -2.),
        ring_shadow(1., ui.tk.foreground.opacity(0.1)),
    ]
}

/// A list under the control it belongs to: put it as the control's sibling inside a `relative` wrapper. A press anywhere
/// else closes it.
pub fn dropdown(ui: &Ui, id: impl Into<SharedString>, items: Vec<Item>, close: Pick) -> Deferred {
    let tk = ui.tk;
    let id: SharedString = id.into();
    let on_close = close.clone();
    let rows = items.into_iter().enumerate().map(|(i, item)| {
        let (pick, close) = (item.pick, close.clone());
        div()
            .id(SharedString::from(format!("{id}-item-{i}")))
            .relative()
            .flex()
            .w_full()
            .items_center()
            .gap(ui.r(0.375))
            .rounded(ui.radius(0.8))
            .py(ui.r(0.25))
            .pr(ui.r(2.))
            .pl(ui.r(0.375))
            .text(ui, Size::Sm)
            .cursor_default()
            .hover(move |s| s.bg(tk.accent).text_color(tk.accent_foreground))
            .on_click(move |_, window, cx| {
                close(window, cx);
                pick(window, cx);
            })
            .child(icon(item.icon, ui.r(1.), item.color))
            .child(item.text)
            .when(item.checked, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(ui.r(0.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(ui.r(1.))
                        .child(icon("check", ui.r(1.), tk.foreground)),
                )
            })
    });
    let list = div()
        .id(SharedString::from(format!("{id}-menu")))
        .occlude()
        .min_w(ui.r(9.))
        .max_h(ui.r(18.))
        .overflow_y_scroll()
        .rounded(ui.radius(1.))
        .bg(tk.popover)
        .text_color(tk.popover_foreground)
        .shadow(popup_shadow(ui))
        .on_mouse_down_out(move |_, window, cx| on_close(window, cx))
        .children(rows);
    deferred(
        anchored()
            .snap_to_window_with_margin(px(8.))
            .child(div().mt(px(4.)).child(list)),
    )
    .with_priority(1)
}
