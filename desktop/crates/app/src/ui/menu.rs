//! The list of `components/ui/select.tsx` over a control that is not a `<select>`: the status of a task. It also holds
//! the keyboard of every menu of the app (`Nav`), which Radix gives them all the same way.

use super::{Size, Tw, Ui, icon, ring_shadow};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

pub type Pick = Rc<dyn Fn(&mut Window, &mut App)>;

/// What choosing row `i` does.
pub type Choose = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Where a key moves the highlight of a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walk {
    Down,
    Up,
    First,
    Last,
}

impl Walk {
    pub fn of(key: &str) -> Option<Walk> {
        match key {
            "down" => Some(Walk::Down),
            "up" => Some(Walk::Up),
            "home" => Some(Walk::First),
            "end" => Some(Walk::Last),
            _ => None,
        }
    }
}

/// The row a key moves to, `pickable[i]` saying whether row `i` can be chosen (a separator cannot). It stops at the ends,
/// as Radix's menus do without `loop`. With no row lit, Down lights the first and Up the last.
pub fn step(pickable: &[bool], active: Option<usize>, walk: Walk) -> Option<usize> {
    let ok = |i: &usize| pickable[*i];
    let all = 0..pickable.len();
    match (walk, active) {
        (Walk::First, _) | (Walk::Down, None) => all.clone().find(ok),
        (Walk::Last, _) | (Walk::Up, None) => all.rev().find(ok),
        (Walk::Down, Some(at)) => (at + 1..pickable.len()).find(ok).or(Some(at)),
        (Walk::Up, Some(at)) => (0..at).rev().find(ok).or(Some(at)),
    }
}

/// What a menu remembers while it is open: the row that is lit, the focus that holds its keys, and the focus to give
/// back when it closes, as Radix returns it to the trigger.
pub struct Nav {
    focus: FocusHandle,
    active: Option<usize>,
    prior: Option<FocusHandle>,
}

impl Nav {
    /// Takes the keyboard focus for the menu once it is drawn. `active` is the row lit at the start.
    pub fn new(active: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let prior = window.focused(cx);
        let handle = focus.clone();
        window.defer(cx, move |window, cx| window.focus(&handle, cx));
        Nav { focus, active, prior }
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// Lights row `at`, or, for a pointer that left a row, takes the light off that row only.
    pub fn point(&mut self, at: usize, over: bool, cx: &mut Context<Self>) {
        let next = if over {
            Some(at)
        } else if self.active == Some(at) {
            None
        } else {
            return;
        };
        self.active = next;
        cx.notify();
    }

    /// Gives the focus back to what had it before the menu opened.
    pub fn restore(nav: &Entity<Nav>, window: &mut Window, cx: &mut App) {
        if let Some(prior) = nav.read(cx).prior.clone() {
            window.focus(&prior, cx);
        }
    }
}

/// The keys of a menu: arrows, Home and End walk the rows, Enter and Space choose the lit one and Escape closes. Both
/// give the focus back first. `choose` does what a click on a row does, and closes the menu itself.
pub fn on_keys(
    nav: &Entity<Nav>,
    pickable: Vec<bool>,
    choose: Choose,
    close: Pick,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    let nav = nav.clone();
    move |event, window, cx| {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                close(window, cx);
                Nav::restore(&nav, window, cx);
            }
            "enter" | "space" => {
                let Some(at) = nav.read(cx).active() else { return };
                Nav::restore(&nav, window, cx);
                choose(at, window, cx);
            }
            _ => {
                let Some(walk) = Walk::of(key) else { return };
                nav.update(cx, |nav, cx| {
                    nav.active = step(&pickable, nav.active, walk);
                    cx.notify();
                });
            }
        }
        cx.stop_propagation();
    }
}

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

/// A list over the control it belongs to, with the checked item on the control (under it, with none checked): put it as
/// the control's sibling inside a `relative` wrapper that is the control's size. `items` is `None` while it is closed. A
/// press anywhere else closes it, and so does Escape; the arrow keys walk the items and Enter picks.
#[derive(IntoElement)]
pub struct Dropdown {
    ui: Ui,
    id: SharedString,
    items: Option<Vec<Item>>,
    close: Pick,
}

impl Dropdown {
    pub fn new(ui: &Ui, id: impl Into<SharedString>, items: Option<Vec<Item>>, close: Pick) -> Self {
        Dropdown {
            ui: ui.clone(),
            id: id.into(),
            items,
            close,
        }
    }
}

impl RenderOnce for Dropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (ui, id) = (&self.ui, self.id);
        let tk = ui.tk;
        // Where the control is, measured every frame even while closed so the list knows it at the first one.
        let at = window.use_keyed_state(SharedString::from(format!("{id}-at")), cx, |_, _| {
            Bounds::<Pixels>::default()
        });
        let measure = {
            let at = at.clone();
            canvas(
                move |bounds, _, cx| at.update(cx, |at, _| *at = bounds),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        let wrap = div().absolute().inset_0().child(measure);
        let Some(items) = self.items else { return wrap };
        let first = items.iter().position(|item| item.checked);
        let nav = window.use_keyed_state(SharedString::from(format!("{id}-nav")), cx, move |window, cx| {
            Nav::new(first, window, cx)
        });
        let (focus, lit) = (nav.read(cx).focus().clone(), nav.read(cx).active());
        let choose: Choose = {
            let (picks, close): (Vec<_>, _) =
                (items.iter().map(|item| item.pick.clone()).collect(), self.close.clone());
            Rc::new(move |i, window, cx| {
                close(window, cx);
                picks[i](window, cx);
            })
        };
        let keys = on_keys(&nav, vec![true; items.len()], choose.clone(), self.close.clone());
        // The press may give the focus to what is under it, after this.
        let on_close = {
            let (close, nav) = (self.close.clone(), nav.clone());
            move |window: &mut Window, cx: &mut App| {
                Nav::restore(&nav, window, cx);
                close(window, cx);
            }
        };
        let rows = items.into_iter().enumerate().map(|(i, item)| {
            let (choose, nav, light) = (choose.clone(), nav.clone(), lit == Some(i));
            div()
                .id(SharedString::from(format!("{id}-item-{i}")))
                .relative()
                .flex()
                .w_full()
                .items_center()
                .gap(ui.r(0.5))
                .rounded(ui.radius(0.8))
                .py(ui.r(0.25))
                .pr(ui.r(2.))
                .pl(ui.r(0.375))
                .text(ui, Size::Sm)
                .cursor_default()
                .when(light, |d| d.bg(tk.accent).text_color(tk.accent_foreground))
                .on_hover(move |over, _, cx| nav.update(cx, |nav, cx| nav.point(i, *over, cx)))
                .on_click(move |_, window, cx| choose(i, window, cx))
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
            .debug_selector(|| "dropdown-list".into())
            .track_focus(&focus)
            .on_key_down(keys)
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
        // Radix's item-aligned popup, as `Select` sets it: the checked item lies over the control and the list grows up and
        // down from there.
        let place = anchored().snap_to_window_with_margin(px(10.));
        let place = match first {
            Some(at_row) => {
                let row = Size::Sm.leading(ui.rem) + ui.r(0.5);
                let middle = row * (at_row as f32 + 0.5);
                place.offset(point(px(0.), at.read(cx).size.height / 2. - middle))
            }
            None => place
                .attach(*at.read(cx), Anchor::BottomLeft)
                .offset(point(px(0.), px(4.))),
        };
        wrap.child(deferred(place.child(list)).with_priority(1))
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{Dropdown, Item, Pick, Walk, step};
    use crate::testing;
    use crate::ui::{ContextMenu, MenuRow, Ui};
    use gpui_kit::{
        App, Context, FocusHandle, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Render,
        SharedString, Styled as _, TestAppContext, VisualTestContext, Window, WindowHandle, div, point, px,
    };
    use std::cell::RefCell;
    use std::ops::Deref;
    use std::rc::Rc;
    use std::time::Duration;

    #[test]
    fn the_light_walks_over_rows_and_stops_at_the_ends() {
        // A, rule, B, C.
        let rows = [true, false, true, true];
        let at = |active, walk| step(&rows, active, walk);
        assert_eq!(at(None, Walk::Down), Some(0));
        assert_eq!(at(None, Walk::Up), Some(3));
        assert_eq!(at(Some(0), Walk::Down), Some(2), "the rule is skipped");
        assert_eq!(at(Some(2), Walk::Up), Some(0));
        assert_eq!(at(Some(3), Walk::Down), Some(3), "it does not wrap");
        assert_eq!(at(Some(0), Walk::Up), Some(0));
        assert_eq!(at(Some(2), Walk::First), Some(0));
        assert_eq!(at(Some(0), Walk::Last), Some(3));
        assert_eq!(step(&[], None, Walk::Down), None);
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Context,
        /// A context menu with a label, which has a note of the whole text.
        Labelled,
        /// The same with a label wider than what is left of the window beside the pointer.
        Edge,
        Dropdown,
    }

    /// A page with a text it can focus, and a menu of three rows over it: what was chosen is kept.
    struct Host {
        kind: Kind,
        open: bool,
        focus: FocusHandle,
        chosen: Rc<RefCell<Vec<usize>>>,
        /// Where the control of a dropdown is.
        top: gpui_kit::Pixels,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ui = Ui::new(window, cx);
            let host = cx.entity();
            let close: Pick = Rc::new(move |_, cx: &mut App| {
                host.update(cx, |host, cx| {
                    host.open = false;
                    cx.notify();
                })
            });
            let root = div().size_full().track_focus(&self.focus);
            if !self.open {
                return root;
            }
            let said = |i: usize| {
                let chosen = self.chosen.clone();
                move |_: &mut Window, _: &mut App| chosen.borrow_mut().push(i)
            };
            match self.kind {
                Kind::Context => root.child(
                    ContextMenu::new(&ui, "t", point(px(20.), px(20.)), {
                        let close = close.clone();
                        move |window, cx| close(window, cx)
                    })
                    .item(MenuRow::new("check", "A", said(0)))
                    .separator()
                    .item(MenuRow::new("check", "B", said(2)))
                    .item(MenuRow::new("check", "C", said(3))),
                ),
                Kind::Labelled => root.child(
                    ContextMenu::new(&ui, "t", point(px(20.), px(20.)), move |window, cx| close(window, cx))
                        .label("src/long/path.ts")
                        .label_tip("src/long/path.ts")
                        .item(MenuRow::new("check", "A", said(0))),
                ),
                Kind::Edge => root.child(
                    ContextMenu::new(
                        &ui,
                        "t",
                        point(window.viewport_size().width - px(30.), px(20.)),
                        move |window, cx| close(window, cx),
                    )
                    .label("a/very/long/path/".repeat(5))
                    .item(MenuRow::new("check", "A", said(0))),
                ),
                Kind::Dropdown => {
                    let items = (0..3)
                        .map(|i| {
                            let chosen = self.chosen.clone();
                            Item {
                                text: SharedString::from(format!("item {i}")),
                                icon: "check",
                                color: ui.tk.foreground,
                                checked: i == 1,
                                pick: Rc::new(move |_, _| chosen.borrow_mut().push(i)),
                            }
                        })
                        .collect();
                    root.child(
                        div()
                            .absolute()
                            .top(self.top)
                            .left(px(20.))
                            .w(px(28.))
                            .h(px(28.))
                            .child(Dropdown::new(&ui, "d", Some(items), close)),
                    )
                }
            }
        }
    }

    fn rig(cx: &mut TestAppContext, kind: Kind, top: f32) -> (WindowHandle<Host>, Rc<RefCell<Vec<usize>>>) {
        testing::init(cx);
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let seen = chosen.clone();
        let window = cx.add_window(move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Host {
                kind,
                open: false,
                focus,
                chosen: seen,
                top: px(top),
            }
        });
        VisualTestContext::from_window(*window.deref(), cx).run_until_parked();
        (window, chosen)
    }

    fn open(cx: &mut TestAppContext, window: WindowHandle<Host>) -> VisualTestContext {
        window
            .update(cx, |host, _, cx| {
                host.open = true;
                cx.notify();
            })
            .unwrap();
        let vcx = VisualTestContext::from_window(*window.deref(), cx);
        vcx.run_until_parked();
        vcx
    }

    fn is_open(cx: &mut TestAppContext, window: WindowHandle<Host>) -> bool {
        window.read_with(cx, |host, _| host.open).unwrap()
    }

    /// Whether the focus is back on the page's own text.
    fn focus_is_home(cx: &mut TestAppContext, window: WindowHandle<Host>) -> bool {
        window
            .update(cx, |host, window, _| host.focus.is_focused(window))
            .unwrap()
    }

    #[gpui_kit::test]
    fn arrows_walk_a_context_menu_and_enter_picks(cx: &mut TestAppContext) {
        let (window, chosen) = rig(cx, Kind::Context, 0.);
        let mut vcx = open(cx, window);
        vcx.simulate_keystrokes("down down enter");
        // The rule between A and B is not a row to stop on.
        assert_eq!(*chosen.borrow(), [2]);
        assert!(!is_open(cx, window), "choosing closes it");
        assert!(focus_is_home(cx, window), "and the focus goes back");

        let mut vcx = open(cx, window);
        vcx.simulate_keystrokes("up enter");
        assert_eq!(*chosen.borrow(), [2, 3], "with nothing lit Up starts at the last row");

        let mut vcx = open(cx, window);
        vcx.simulate_keystrokes("down down down down home enter");
        assert_eq!(*chosen.borrow(), [2, 3, 0]);
    }

    #[gpui_kit::test]
    fn the_label_of_a_context_menu_shows_its_whole_text_in_a_note(cx: &mut TestAppContext) {
        let (window, _) = rig(cx, Kind::Labelled, 0.);
        let mut vcx = open(cx, window);
        let label = vcx.debug_bounds("t-label").expect("the label is drawn");
        vcx.simulate_mouse_move(label.center(), None, Modifiers::none());
        vcx.executor().advance_clock(Duration::from_millis(600));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("tip:src/long/path.ts").is_some());
    }

    #[gpui_kit::test]
    fn escape_closes_a_context_menu_and_gives_the_focus_back(cx: &mut TestAppContext) {
        let (window, chosen) = rig(cx, Kind::Context, 0.);
        let mut vcx = open(cx, window);
        assert!(!focus_is_home(cx, window), "the menu holds the keys while it is open");
        vcx.simulate_keystrokes("down escape");
        assert!(!is_open(cx, window));
        assert!(focus_is_home(cx, window));
        assert!(chosen.borrow().is_empty(), "nothing was chosen");
    }

    #[gpui_kit::test]
    fn a_press_outside_a_menu_gives_the_focus_back(cx: &mut TestAppContext) {
        for kind in [Kind::Context, Kind::Dropdown] {
            let (window, _) = rig(cx, kind, 0.);
            let mut vcx = open(cx, window);
            assert!(!focus_is_home(cx, window));
            vcx.simulate_click(point(px(600.), px(500.)), Modifiers::none());
            assert!(!is_open(cx, window));
            assert!(focus_is_home(cx, window));
        }
    }

    #[gpui_kit::test]
    fn a_context_menu_wider_than_the_room_beside_the_pointer_stays_in_the_window(cx: &mut TestAppContext) {
        let (window, _) = rig(cx, Kind::Edge, 0.);
        let mut vcx = open(cx, window);
        let width = vcx.update(|window, _| window.viewport_size().width);
        let menu = vcx.debug_bounds("t-menu").expect("the menu is drawn");
        assert!(menu.size.width > px(400.), "{menu:?}");
        assert!(menu.right() <= width && menu.left() >= px(0.), "{menu:?} in {width:?}");
    }

    #[gpui_kit::test]
    fn a_dropdown_starts_on_its_value_and_has_the_same_keys(cx: &mut TestAppContext) {
        let (window, chosen) = rig(cx, Kind::Dropdown, 0.);
        let mut vcx = open(cx, window);
        vcx.simulate_keystrokes("enter");
        assert_eq!(*chosen.borrow(), [1], "it opens on the checked item");
        assert!(!is_open(cx, window));

        let mut vcx = open(cx, window);
        vcx.simulate_keystrokes("down enter");
        assert_eq!(*chosen.borrow(), [1, 2]);

        let mut vcx = open(cx, window);
        vcx.simulate_keystrokes("escape");
        assert!(!is_open(cx, window));
        assert!(focus_is_home(cx, window));
    }

    /// Where the list lands for a control `gap` below the top of the window (or, with `None`, 40 px above its bottom),
    /// and how tall the window is.
    fn list_for(cx: &mut TestAppContext, gap: Option<f32>) -> (gpui_kit::Bounds<gpui_kit::Pixels>, gpui_kit::Pixels) {
        let (window, _) = rig(cx, Kind::Dropdown, gap.unwrap_or(0.));
        let end = window.update(cx, |_, window, _| window.viewport_size().height).unwrap();
        window
            .update(cx, |host, _, _| host.top = gap.map_or(end - px(40.), px))
            .unwrap();
        let mut vcx = open(cx, window);
        (vcx.debug_bounds("dropdown-list").expect("the list is drawn"), end)
    }

    #[gpui_kit::test]
    fn a_dropdown_puts_its_checked_item_over_its_control(cx: &mut TestAppContext) {
        let (list, _) = list_for(cx, Some(100.));
        let row = list.size.height / 3.;
        // The control is 28px tall from 100: its middle is 114, which is the middle of the second row.
        let middle: f32 = (list.top() + row * 1.5).into();
        assert_eq!(list.left(), px(20.), "{list:?}");
        assert!((middle - 114.).abs() < 0.01, "{list:?}");
    }

    #[gpui_kit::test]
    fn a_dropdown_stays_inside_the_window_by_its_margin(cx: &mut TestAppContext) {
        let (list, end) = list_for(cx, None);
        assert_eq!(list.bottom(), end - px(10.), "{list:?}");
    }
}
