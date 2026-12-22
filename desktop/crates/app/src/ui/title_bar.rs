//! The window's title bar, which the app draws in place of the system's: what a view leads it with, room to drag the
//! window by, and the system's three buttons. Windows itself moves, snaps and closes the window: the areas say what they are.

use super::{Ui, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What a window with this bar asks the system for: its name for the taskbar, and no bar of the system's own.
pub fn titlebar_options(title: &'static str) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: cfg!(windows),
        ..Default::default()
    }
}

pub fn title_bar(ui: &Ui, lead: impl IntoIterator<Item = AnyElement>, window: &Window) -> Div {
    let tk = ui.tk;
    let max = if window.is_maximized() {
        ("copy", "window.restore")
    } else {
        ("square", "window.maximize")
    };
    let buttons = [
        (WindowControlArea::Min, "minus", "window.minimize"),
        (WindowControlArea::Max, max.0, max.1),
        (WindowControlArea::Close, "x", "window.close"),
    ]
    .map(|(area, name, label)| {
        div()
            .id(label)
            .role(Role::Button)
            .aria_label(ui.t(label))
            .window_control_area(area)
            .flex()
            .flex_none()
            .w(ui.r(2.75))
            .h_full()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(tk.accent))
            .child(icon(name, ui.r(0.875), tk.foreground))
    });
    div()
        .flex()
        .flex_none()
        .h(ui.bar())
        .border_b_1()
        .border_color(tk.border)
        .bg(tk.surface)
        .children(lead)
        .child(
            div()
                .flex_1()
                .min_w(ui.r(3.))
                .window_control_area(WindowControlArea::Drag),
        )
        .when(cfg!(windows), |d| d.children(buttons))
}

/// The dim of a dialog over the bar. A modal leaves nothing behind it to press, but the window can still be moved, and its
/// buttons work: they are only dimmed.
pub fn title_bar_veil(ui: &Ui, veil: Hsla, dim: Hsla) -> impl IntoElement {
    let buttons = if cfg!(windows) { ui.r(2.75) * 3. } else { px(0.) };
    let layer = || {
        div()
            .relative()
            .h_full()
            .bg(veil)
            .child(div().absolute().inset_0().bg(dim))
    };
    deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .flex()
                .w(px(ui.width))
                .h(ui.bar())
                .child(layer().flex_1().occlude().window_control_area(WindowControlArea::Drag))
                .child(layer().w(buttons)),
        ),
    )
}
