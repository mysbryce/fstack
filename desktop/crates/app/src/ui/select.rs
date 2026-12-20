//! `components/ui/select.tsx`: the trigger the page draws, and a list under it.

use super::{Size, Tw, Ui, agent_mark, icon};
use fstack_core::AgentKind;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
    /// The agent whose mark comes before the label.
    pub agent: Option<AgentKind>,
    /// `font-mono text-xs` on this item.
    pub mono: bool,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        SelectOption {
            value: value.into(),
            label: label.into(),
            agent: None,
            mono: false,
        }
    }

    /// `font-mono text-xs` on this item.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn agent(mut self, agent: AgentKind) -> Self {
        self.agent = Some(agent);
        self
    }
}

type Change = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// A `Select` with its `SelectTrigger`. It keeps only whether its list is open; the value is the caller's.
// shortcut: the list opens under the trigger, where Radix's item-aligned position puts the chosen item over it; align it
// if the difference is noticed.
#[derive(IntoElement)]
pub struct Select {
    ui: Ui,
    id: SharedString,
    value: SharedString,
    options: Vec<SelectOption>,
    on_change: Change,
    disabled: bool,
    width: Option<Pixels>,
    mono: bool,
}

impl Select {
    pub fn new(
        ui: &Ui,
        id: impl Into<SharedString>,
        value: impl Into<SharedString>,
        options: Vec<SelectOption>,
        on_change: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        Select {
            ui: ui.clone(),
            id: id.into(),
            value: value.into(),
            options,
            on_change: Rc::new(on_change),
            disabled: false,
            width: None,
            mono: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// `w-20` and the like; `w-full` otherwise.
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// `font-mono text-xs` (the select's text is `text-sm` from its class; the page's folder drive picker sets this).
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let open = window.use_keyed_state(SharedString::from(format!("{}-open", self.id)), cx, |_, _| false);
        let wide = window.use_keyed_state(SharedString::from(format!("{}-width", self.id)), cx, |_, _| px(0.));
        let focus = window.use_keyed_state(SharedString::from(format!("{}-focus", self.id)), cx, |_, cx| {
            cx.focus_handle()
        });
        let focus = focus.read(cx).clone();
        let is_open = *open.read(cx);
        let current = self.options.iter().find(|o| o.value == self.value);
        let width = *wide.read(cx);
        let value = self.value.clone();
        let on_change = self.on_change.clone();
        let size = if self.mono { Size::Xs } else { Size::Sm };

        let keyboard_focus = focus.is_focused(window) && window.last_input_was_keyboard();
        let trigger = div()
            .id(SharedString::from(format!("{}-trigger", self.id)))
            .track_focus(&focus)
            .tab_stop(!self.disabled)
            .flex()
            .items_center()
            .justify_between()
            .gap(ui.r(0.375))
            .h(ui.r(2.))
            .when(self.width.is_none(), |d| d.w_full())
            .when_some(self.width, |d, w| d.w(w))
            .flex_none()
            .rounded(ui.radius(1.))
            .border_1()
            .border_color(if keyboard_focus { tk.ring } else { tk.input })
            .bg(ui.control_fill(0.3))
            .py(ui.r(0.5))
            .pr(ui.r(0.5))
            .pl(ui.r(0.625))
            .when(self.mono, |d| d.mono(ui, size))
            .when(!self.mono, |d| d.text(ui, size))
            .children(keyboard_focus.then(|| super::focus_ring(ui, ui.radius(1.))))
            .whitespace_nowrap()
            .when(self.disabled, |d| d.opacity(0.5))
            .when(!self.disabled, |d| {
                d.cursor_pointer()
                    .hover(move |s| {
                        s.bg(if tk.dark {
                            tk.input.opacity(0.5)
                        } else {
                            transparent_black()
                        })
                    })
                    .on_click({
                        let open = open.clone();
                        move |_, _, cx| {
                            open.update(cx, |o, cx| {
                                *o = !*o;
                                cx.notify();
                            })
                        }
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.375))
                    .overflow_hidden()
                    .when_some(current.and_then(|o| o.agent), |d, a| {
                        d.child(agent_mark(a, ui.r(1.), tk.foreground))
                    })
                    .child(current.map(|o| o.label.clone()).unwrap_or_default()),
            )
            .child(icon("chevron-down", ui.r(1.), tk.muted_foreground));

        let list = is_open.then(|| {
            let items = self.options.iter().enumerate().map(|(i, o)| {
                let chosen = o.value == value;
                let choose = {
                    let (open, on_change, v) = (open.clone(), on_change.clone(), o.value.clone());
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        open.update(cx, |o, cx| {
                            *o = false;
                            cx.notify();
                        });
                        on_change(&v, window, cx);
                    }
                };
                div()
                    .id(SharedString::from(format!("{}-item-{i}", self.id)))
                    .relative()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(ui.r(0.375))
                    .rounded(ui.radius(0.8))
                    .py(ui.r(0.25))
                    .pr(ui.r(2.))
                    .pl(ui.r(0.375))
                    .when(o.mono, |d| d.mono(ui, Size::Xs))
                    .when(!o.mono, |d| d.text(ui, Size::Sm))
                    .cursor_default()
                    .hover(move |s| s.bg(tk.accent).text_color(tk.accent_foreground))
                    .on_click(choose)
                    .when_some(o.agent, |d, a| d.child(agent_mark(a, ui.r(1.), tk.foreground)))
                    .child(o.label.clone())
                    .when(chosen, |d| {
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
            deferred(
                anchored().snap_to_window_with_margin(px(8.)).child(
                    div()
                        .id(SharedString::from(format!("{}-list", self.id)))
                        .occlude()
                        .mt(px(4.))
                        .min_w(ui.r(9.).max(width))
                        .max_h(ui.r(18.))
                        .overflow_y_scroll()
                        .rounded(ui.radius(1.))
                        .bg(tk.popover)
                        .text_color(tk.foreground)
                        .shadow(vec![
                            BoxShadow {
                                color: hsla(0., 0., 0., 0.1),
                                offset: point(px(0.), px(4.)),
                                blur_radius: px(6.),
                                spread_radius: px(-1.),
                                inset: false,
                            },
                            BoxShadow {
                                color: hsla(0., 0., 0., 0.1),
                                offset: point(px(0.), px(2.)),
                                blur_radius: px(4.),
                                spread_radius: px(-2.),
                                inset: false,
                            },
                            super::ring_shadow(1., tk.foreground.opacity(0.1)),
                        ])
                        .on_mouse_down_out({
                            let open = open.clone();
                            move |_, _, cx| {
                                open.update(cx, |o, cx| {
                                    *o = false;
                                    cx.notify();
                                })
                            }
                        })
                        .children(items),
                ),
            )
            .with_priority(1)
        });

        div()
            .relative()
            .when(self.width.is_none(), |d| d.w_full())
            .child(
                canvas(
                    {
                        let wide = wide.clone();
                        move |bounds, _, cx| wide.update(cx, |w, _| *w = bounds.size.width)
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(trigger)
            .children(list)
    }
}
