//! `components/ui/select.tsx`: the trigger the page draws, and a list under it.

use super::{HoverIf as _, Size, Tip as _, Tw, Ui, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// An item's height and the list's padding around the items, in rem.
const ITEM: f32 = 2.25;
const PAD: f32 = 0.25;

pub struct SelectOption {
    /// The icon before the label, in the list and on the trigger.
    pub icon: &'static str,
    pub value: SharedString,
    pub label: SharedString,
    /// `font-mono text-xs` on this item.
    pub mono: bool,
    /// `title` on the item: the model's id, under its label.
    pub tip: Option<SharedString>,
    /// Drawn in red: a choice that takes a risk.
    pub danger: bool,
}

impl SelectOption {
    pub fn new(icon: &'static str, value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        SelectOption {
            icon,
            value: value.into(),
            label: label.into(),
            mono: false,
            tip: None,
            danger: false,
        }
    }

    /// `font-mono text-xs` on this item.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn tip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = Some(text.into());
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

type Change = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// The selects that start open, by id: what the snapshot tool sets to photograph a list that is down.
#[derive(Default)]
pub struct OpenSelects(pub std::collections::HashSet<String>);

impl Global for OpenSelects {}

/// A `Select` with its `SelectTrigger`. It keeps only whether its list is open; the value is the caller's.
// shortcut: a list taller than the window starts scrolled to its top, where Radix scrolls the chosen item to the trigger;
// scroll it there if a model list that long is noticed.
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
    pill: bool,
    tip: Option<SharedString>,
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
            pill: false,
            tip: None,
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

    /// A pill as wide as its label, with no frame: for the row under the message box.
    pub fn pill(mut self) -> Self {
        self.pill = true;
        self
    }

    /// A note on the trigger, which would lie over the list, so not while that is down.
    pub fn tip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = Some(text.into());
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let start_open = cx
            .try_global::<OpenSelects>()
            .is_some_and(|o| o.0.contains(self.id.as_ref()));
        let open = window.use_keyed_state(SharedString::from(format!("{}-open", self.id)), cx, |_, _| start_open);
        let wide = window.use_keyed_state(SharedString::from(format!("{}-width", self.id)), cx, |_, _| px(0.));
        let focus = window.use_keyed_state(SharedString::from(format!("{}-focus", self.id)), cx, |_, cx| {
            cx.focus_handle()
        });
        // The flag is the handle's: `tab_stop` on the element only reaches a handle the element made itself.
        let focus = focus.read(cx).clone().tab_stop(!self.disabled);
        // The item the pointer is on: the one Radix has focused, and so highlighted. None is the chosen one.
        let pointed = window.use_keyed_state(SharedString::from(format!("{}-pointed", self.id)), cx, |_, _| {
            None::<usize>
        });
        let scroll = window.use_keyed_state(SharedString::from(format!("{}-scroll", self.id)), cx, |_, _| {
            ScrollHandle::new()
        });
        let scroll = scroll.read(cx).clone();
        let chosen_at = self.options.iter().position(|o| o.value == self.value);
        let is_open = *open.read(cx);
        // Radix moves the focus into the list it opens, so a text box that had it lets go. The trigger's handle stands in for
        // the list, and takes the focus when a list starts open (a click or a key has given it already).
        let started = window.use_keyed_state(SharedString::from(format!("{}-started", self.id)), cx, |_, _| false);
        if start_open && !*started.read(cx) {
            started.update(cx, |s, _| *s = true);
            let focus = focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let values: Vec<SharedString> = self.options.iter().map(|o| o.value.clone()).collect();
        let current = self.options.iter().find(|o| o.value == self.value);
        let width = *wide.read(cx);
        let value = self.value.clone();
        let on_change = self.on_change.clone();
        let size = if self.mono || self.pill { Size::Xs } else { Size::Sm };
        let pill = self.pill;
        let fills = self.width.is_none() && !pill;
        let trigger_height = ui.r(if self.pill { 1.75 } else { 2. });
        let radius = if self.pill { trigger_height / 2. } else { ui.radius(1.) };

        // The focus is in the list while it is down, so the trigger shows no ring until it closes.
        let keyboard_focus = !is_open && focus.is_focused(window) && window.last_input_was_keyboard();
        let trigger = div()
            .id(SharedString::from(format!("{}-trigger", self.id)))
            .track_focus(&focus)
            .when_some(self.tip.filter(|_| !is_open), |d, text| d.tip(text))
            .flex()
            .items_center()
            .justify_between()
            .gap(ui.r(0.375))
            .h(trigger_height)
            .when(fills, |d| d.w_full())
            .when_some(self.width, |d, w| d.w(w))
            .flex_none()
            .rounded(radius)
            .border_1()
            .border_color(match (keyboard_focus, self.pill) {
                (true, _) => tk.ring,
                (false, true) => transparent_black(),
                (false, false) => tk.input,
            })
            .when(!self.pill, |d| d.bg(ui.control_fill(0.3)))
            .when(self.pill, |d| d.text_color(tk.muted_foreground))
            .py(ui.r(0.5))
            .pr(ui.r(0.5))
            .pl(ui.r(0.625))
            .when(self.mono, |d| d.mono(ui, size))
            .when(!self.mono, |d| d.text(ui, size))
            .children(keyboard_focus.then(|| super::focus_ring(ui, radius)))
            .whitespace_nowrap()
            .when(self.disabled, |d| d.opacity(0.5))
            .hover_if(!self.disabled, move |s| {
                if pill {
                    return s.bg(tk.accent).text_color(tk.foreground);
                }
                s.bg(if tk.dark {
                    tk.input.opacity(0.5)
                } else {
                    transparent_black()
                })
            })
            .when(!self.disabled, |d| {
                d.cursor_pointer()
                    .on_click({
                        let (open, pointed, on_change, values, scroll) = (
                            open.clone(),
                            pointed.clone(),
                            on_change.clone(),
                            values.clone(),
                            scroll.clone(),
                        );
                        move |click, window, cx| {
                            // Enter or Space on an open list takes the item the arrows are on, as Radix's does.
                            let at = *pointed.read(cx);
                            if let Some(at) = at.filter(|_| click.is_keyboard() && *open.read(cx)) {
                                open.update(cx, |o, cx| {
                                    *o = false;
                                    cx.notify();
                                });
                                // The options can be fewer than when the arrows came here: a model list was read again.
                                if let Some(value) = values.get(at) {
                                    on_change(value, window, cx);
                                }
                                return;
                            }
                            scroll.scroll_to_item(chosen_at.unwrap_or(0));
                            pointed.update(cx, |p, _| *p = None);
                            open.update(cx, |o, cx| {
                                *o = !*o;
                                cx.notify();
                            })
                        }
                    })
                    .on_key_down({
                        let (open, pointed, scroll, n) = (open.clone(), pointed.clone(), scroll.clone(), values.len());
                        move |event, _, cx| {
                            let down = match event.keystroke.key.as_str() {
                                "escape" if *open.read(cx) => {
                                    open.update(cx, |o, cx| {
                                        *o = false;
                                        cx.notify();
                                    });
                                    cx.stop_propagation();
                                    return;
                                }
                                "down" => true,
                                "up" => false,
                                _ => return,
                            };
                            cx.stop_propagation();
                            if !*open.read(cx) {
                                pointed.update(cx, |p, _| *p = None);
                                scroll.scroll_to_item(chosen_at.unwrap_or(0));
                                open.update(cx, |o, cx| {
                                    *o = true;
                                    cx.notify();
                                });
                                return;
                            }
                            if n == 0 {
                                return;
                            }
                            let at = pointed.read(cx).or(chosen_at).unwrap_or(0).min(n - 1);
                            let next = if down { (at + 1) % n } else { (at + n - 1) % n };
                            scroll.scroll_to_item(next);
                            pointed.update(cx, |p, cx| {
                                *p = Some(next);
                                cx.notify();
                            });
                        }
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(if pill { 0.375 } else { 0.5 }))
                    .min_w_0()
                    .children(current.map(|o| {
                        let color = match (o.danger, pill) {
                            (true, _) => tk.bad,
                            (false, true) => tk.muted_foreground,
                            (false, false) => tk.foreground,
                        };
                        icon(o.icon, ui.r(if pill { 0.875 } else { 1. }), color)
                    }))
                    .children(current.map(|o| {
                        div()
                            .min_w_0()
                            .truncate()
                            .when(o.danger, |d| d.text_color(tk.bad))
                            .child(o.label.clone())
                    })),
            )
            .child(icon("chevron-down", ui.r(1.), tk.muted_foreground));

        let list = is_open.then(|| {
            // Radix's item-aligned popup: it is set so that the chosen item lies over the trigger, icon on icon, and the
            // list grows up and down from there.
            let chosen_middle = ui.r(PAD) + ui.r(ITEM) * (chosen_at.unwrap_or(0) as f32 + 0.5);
            // How far the list reaches past the trigger on each side: an item's icon starts after the list's padding and its
            // own, the trigger's after its border and the same padding.
            let reach = ui.r(PAD) - px(1.);
            let pointed_now = *pointed.read(cx);
            let items = self.options.iter().enumerate().map(|(i, o)| {
                let chosen = o.value == value;
                let lit = pointed_now.map_or(chosen, |p| p == i);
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
                    .debug_selector({
                        let id = self.id.clone();
                        move || format!("{id}-item-{i}")
                    })
                    .relative()
                    .flex()
                    .w_full()
                    .flex_none()
                    .items_center()
                    .gap(ui.r(0.625))
                    .rounded(ui.radius(0.8))
                    .h(ui.r(ITEM))
                    .pr(ui.r(2.5))
                    .pl(ui.r(0.625))
                    .when(o.mono, |d| d.mono(ui, Size::Xs))
                    .when(!o.mono, |d| d.text(ui, Size::Sm))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(lit && !o.danger, |d| d.bg(tk.accent).text_color(tk.accent_foreground))
                    .when(o.danger, |d| d.text_color(tk.bad))
                    .when(lit && o.danger, |d| d.bg(tk.bad.opacity(0.1)))
                    .on_hover({
                        let pointed = pointed.clone();
                        move |on, _, cx| {
                            pointed.update(cx, |p, cx| {
                                if *on {
                                    *p = Some(i);
                                } else if *p == Some(i) {
                                    *p = None;
                                }
                                cx.notify();
                            })
                        }
                    })
                    .on_click(choose)
                    .when_some(o.tip.clone(), |d, text| d.tip(text))
                    .child(icon(
                        o.icon,
                        ui.r(1.),
                        match (o.danger, lit) {
                            (true, _) => tk.bad,
                            (false, true) => tk.accent_foreground,
                            (false, false) => tk.muted_foreground,
                        },
                    ))
                    .child(o.label.clone())
                    .when(chosen, |d| {
                        d.child(div().absolute().right(ui.r(0.625)).child(icon(
                            "check",
                            ui.r(1.),
                            if o.danger { tk.bad } else { tk.foreground },
                        )))
                    })
            });
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(10.))
                    .offset(point(-reach, -trigger_height / 2. - chosen_middle))
                    .child(
                        div()
                            .id(SharedString::from(format!("{}-list", self.id)))
                            .debug_selector({
                                let id = self.id.clone();
                                move || format!("{id}-list")
                            })
                            .occlude()
                            .flex()
                            .flex_col()
                            .min_w(ui.r(12.).max(width + reach * 2.))
                            .max_h(window.viewport_size().height - px(20.))
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .p(ui.r(PAD))
                            .rounded(ui.radius(1.2))
                            .bg(tk.popover)
                            .text_color(tk.foreground)
                            .shadow(super::popover_shadow(tk.foreground.opacity(0.1)))
                            .on_mouse_down_out({
                                let open = open.clone();
                                move |_, _, cx| {
                                    // The press only closes the list, as with Radix: the trigger under it would open it again.
                                    cx.stop_propagation();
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
            .when(fills, |d| d.w_full())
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

#[cfg(test)]
mod tests {
    use super::{Select, SelectOption};
    use crate::ui::Ui;
    use gpui_kit::{
        Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
        ParentElement, PlatformInput, Render, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
    };
    use std::cell::RefCell;
    use std::ops::Deref;
    use std::rc::Rc;

    /// What the select chose, and a text box that has the focus to begin with.
    struct Host(Rc<RefCell<Vec<String>>>, FocusHandle);

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = Ui::new(window, cx);
            let chosen = self.0.clone();
            let options = ["a", "b", "c"]
                .into_iter()
                .map(|v| SelectOption::new("box", v, v))
                .collect();
            div()
                .size(px(600.))
                .child(
                    Select::new(&ui, "pick", "a", options, move |v, _, _| {
                        chosen.borrow_mut().push(v.to_string())
                    })
                    .tip("note"),
                )
                .child(div().id("box").track_focus(&self.1))
        }
    }

    fn host(chosen: Rc<RefCell<Vec<String>>>, window: &mut Window, cx: &mut Context<Host>) -> Host {
        let text_box = cx.focus_handle();
        window.focus(&text_box, cx);
        Host(chosen, text_box)
    }

    /// Whether the text box the host began with still has the focus.
    fn box_has_focus(cx: &mut VisualTestContext, window: gpui_kit::WindowHandle<Host>) -> bool {
        window.update(cx, |host, window, _| host.1.is_focused(window)).unwrap()
    }

    /// A key as the keyboard sends it: down, then up, which is when a focused control takes Enter as a click.
    fn press(cx: &mut VisualTestContext, keys: &'static str) {
        for key in keys.split(' ') {
            let keystroke = Keystroke::parse(key).expect("a key");
            cx.update(|window, cx| {
                let down = KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                };
                window.dispatch_event(PlatformInput::KeyDown(down), cx);
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            });
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn arrows_and_enter_choose_and_escape_closes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window({
            let chosen = chosen.clone();
            move |window, cx| host(chosen, window, cx)
        });
        let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        cx.run_until_parked();
        cx.update(|window, cx| window.focus_next(cx));
        press(cx, "down");
        assert!(cx.debug_bounds("pick-list").is_some(), "Down opens the list");
        press(cx, "escape");
        assert!(cx.debug_bounds("pick-list").is_none(), "Escape closes it");
        press(cx, "down down down enter");
        assert_eq!(
            *chosen.borrow(),
            ["c"],
            "Down opens, then moves on to b and c, and Enter takes c"
        );
    }
    #[gpui_kit::test]
    fn a_list_that_opens_takes_the_focus_from_a_text_box(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let window = cx.add_window(|window, cx| host(Rc::default(), window, cx));
        let vcx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        vcx.run_until_parked();
        assert!(box_has_focus(vcx, window), "the box has it at first");
        // A click on the trigger, which is the first thing in the host.
        vcx.simulate_click(point(px(20.), px(10.)), Modifiers::none());
        assert!(vcx.debug_bounds("pick-list").is_some(), "the click opens the list");
        assert!(!box_has_focus(vcx, window), "and the box lets go");
    }

    #[gpui_kit::test]
    fn the_triggers_note_does_not_lie_over_the_open_list(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let window = cx.add_window(|window, cx| host(Rc::default(), window, cx));
        let vcx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        vcx.run_until_parked();
        // The trigger's left edge, which the list leaves uncovered: it keeps 10 px from the window's edge.
        let at = point(px(2.), px(10.));
        let rest = |cx: &mut VisualTestContext| {
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.executor().advance_clock(std::time::Duration::from_millis(600));
            cx.run_until_parked();
        };
        rest(vcx);
        assert!(vcx.debug_bounds("tip:note").is_some(), "the note shows on the trigger");
        vcx.simulate_click(at, Modifiers::none());
        rest(vcx);
        assert!(vcx.debug_bounds("pick-list").is_some(), "the list is down");
        assert!(vcx.debug_bounds("tip:note").is_none(), "and the note is not over it");
    }

    #[gpui_kit::test]
    fn a_press_on_the_trigger_beside_the_open_list_closes_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let window = cx.add_window(|window, cx| host(Rc::default(), window, cx));
        let vcx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        vcx.run_until_parked();
        vcx.simulate_click(point(px(20.), px(10.)), Modifiers::none());
        // The list keeps 10 px from the window's edge, which leaves the trigger's left edge uncovered.
        let list = vcx.debug_bounds("pick-list").expect("the list is down");
        assert!(list.left() > px(2.), "{list:?}");
        vcx.simulate_click(point(px(2.), px(10.)), Modifiers::none());
        assert!(vcx.debug_bounds("pick-list").is_none(), "and does not open it again");
    }

    #[gpui_kit::test]
    fn a_list_that_starts_open_takes_it_too(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
            crate::open_select("pick", cx);
        });
        let window = cx.add_window(|window, cx| host(Rc::default(), window, cx));
        let vcx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("pick-list").is_some(), "the list is down");
        assert!(!box_has_focus(vcx, window), "the box does not keep the focus");
    }

    /// A select of `n` options, the first of them chosen.
    struct Long(usize);

    impl Render for Long {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = Ui::new(window, cx);
            let options = (0..self.0)
                .map(|i| SelectOption::new("box", format!("v{i}"), format!("option {i}")))
                .collect();
            div()
                .size(px(300.))
                .child(Select::new(&ui, "pick", "v0", options, |_, _, _| {}))
        }
    }

    fn long(cx: &mut TestAppContext, n: usize) -> (gpui_kit::WindowHandle<Long>, &mut VisualTestContext) {
        cx.update(|cx| {
            crate::init(cx);
            crate::prefs::init(crate::prefs::Prefs::default(), None, cx);
        });
        let window = cx.add_window(move |_, _| Long(n));
        let cx = VisualTestContext::from_window(*window.deref(), cx).into_mut();
        cx.run_until_parked();
        cx.update(|window, cx| window.focus_next(cx));
        (window, cx)
    }

    #[gpui_kit::test]
    fn an_open_list_whose_options_went_away_takes_no_choice(cx: &mut TestAppContext) {
        let (window, cx) = long(cx, 5);
        press(cx, "down up");
        // A model list read again can be shorter than the one that is open.
        for n in [2, 0] {
            window
                .update(cx, |host, _, cx| {
                    host.0 = n;
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            press(cx, "enter down down");
        }
    }

    #[gpui_kit::test]
    fn the_arrows_bring_an_option_past_the_end_of_the_list_into_view(cx: &mut TestAppContext) {
        let (_, cx) = long(cx, 200);
        press(cx, "down");
        let list = cx.debug_bounds("pick-list").expect("the list is down");
        press(cx, "up");
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let last = cx.debug_bounds("pick-item-199").expect("the last option");
        assert!(
            last.top() >= list.top() && last.bottom() <= list.bottom(),
            "{last:?} in {list:?}"
        );
    }
}
