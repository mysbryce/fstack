//! `components/ui/context-menu.tsx`: the menu a right-click opens, at the pointer.

use super::menu::{Choose, Nav, on_keys};
use super::{Size, Tip, Tw, Ui, icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

type Action = Rc<dyn Fn(&mut Window, &mut App)>;

/// A row of the menu: its icon, its text and what choosing it does. The menu closes after.
pub struct MenuRow {
    icon: &'static str,
    text: SharedString,
    on_select: Action,
    destructive: bool,
    /// `ContextMenuSeparator` instead of a row.
    separator: bool,
}

impl MenuRow {
    pub fn new(
        icon: &'static str,
        text: impl Into<SharedString>,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        MenuRow {
            icon,
            text: text.into(),
            on_select: Rc::new(on_select),
            destructive: false,
            separator: false,
        }
    }

    /// `ContextMenuSeparator`: `-mx-1 my-1 h-px bg-border`.
    pub fn separator() -> Self {
        MenuRow {
            separator: true,
            ..MenuRow::new("", "", |_, _| {})
        }
    }

    /// `variant="destructive"`.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// The menu over everything else, with an optional `ContextMenuLabel` first. A press outside closes it. The keyboard
/// works as in Radix: the arrows, Home and End walk the rows, Enter picks, Escape closes, and the focus goes back to
/// where it was.
// shortcut: no type-ahead (a letter jumps to the row that starts with it), add it when a menu has enough rows to need it.
#[derive(IntoElement)]
pub struct ContextMenu {
    ui: Ui,
    id: SharedString,
    at: Point<Pixels>,
    label: Option<SharedString>,
    label_tip: Option<SharedString>,
    items: Vec<MenuRow>,
    on_close: Action,
}

impl ContextMenu {
    pub fn new(
        ui: &Ui,
        id: impl Into<SharedString>,
        at: Point<Pixels>,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        ContextMenu {
            ui: ui.clone(),
            id: id.into(),
            at,
            label: None,
            label_tip: None,
            items: Vec::new(),
            on_close: Rc::new(on_close),
        }
    }

    /// `ContextMenuLabel`: `truncate px-2 py-1 font-mono text-[0.6875rem] text-muted-foreground`.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The `title` of the label: the whole text, where the label is cut short.
    pub fn label_tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.label_tip = Some(tip.into());
        self
    }

    pub fn item(mut self, item: MenuRow) -> Self {
        self.items.push(item);
        self
    }

    pub fn separator(self) -> Self {
        self.item(MenuRow::separator())
    }
}

/// Tailwind's `shadow-md`, which the page's popovers and menus carry.
pub fn shadow_md() -> Vec<BoxShadow> {
    let black = hsla(0., 0., 0., 0.1);
    let shadow = |y: f32, blur: f32, spread: f32| BoxShadow {
        color: black,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    vec![shadow(4., 6., -1.), shadow(2., 4., -2.)]
}

impl RenderOnce for ContextMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.ui;
        let tk = ui.tk;
        let size = window.viewport_size();
        let id = self.id;
        let label_tip = self.label_tip;
        let nav = window.use_keyed_state(SharedString::from(format!("{id}-nav")), cx, |window, cx| {
            Nav::new(None, window, cx)
        });
        // A press outside only closes it, and what had the focus goes on taking the keys.
        let close: Action = {
            let (close, nav) = (self.on_close.clone(), nav.clone());
            Rc::new(move |window, cx| {
                Nav::restore(&nav, window, cx);
                close(window, cx);
            })
        };
        let close_right = close.clone();
        let (focus, lit) = (nav.read(cx).focus().clone(), nav.read(cx).active());
        // p-1, the label (`text-[0.6875rem]` at the page's 1.6 line height, py-1) and rows of py-1.5 around a `text-sm` line.
        let (rule, rows_n) = (
            self.items.iter().filter(|i| i.separator).count() as f32,
            self.items.len() as f32,
        );
        let height = ui.r(0.5)
            + ui.r(0.6875 * 1.6 + 0.5) * f32::from(self.label.is_some())
            + ui.r(2.) * (rows_n - rule)
            + (ui.r(0.5) + px(1.)) * rule;
        // A click and Enter do the same: give the focus back, do the row's work, close.
        let choose: Choose = {
            let picks: Vec<Action> = self.items.iter().map(|item| item.on_select.clone()).collect();
            let (close, nav) = (self.on_close.clone(), nav.clone());
            Rc::new(move |i, window, cx| {
                Nav::restore(&nav, window, cx);
                picks[i](window, cx);
                close(window, cx);
            })
        };
        let keys = on_keys(
            &nav,
            self.items.iter().map(|item| !item.separator).collect(),
            choose.clone(),
            self.on_close.clone(),
        );
        let rows = self.items.into_iter().enumerate().map(|(i, item)| {
            if item.separator {
                return div()
                    .mx(-ui.r(0.25))
                    .my(ui.r(0.25))
                    .h(px(1.))
                    .bg(tk.border)
                    .into_any_element();
            }
            let (choose, nav) = (choose.clone(), nav.clone());
            let (color, wash) = if item.destructive {
                (tk.destructive, tk.destructive.opacity(0.1))
            } else {
                (tk.accent_foreground, tk.accent)
            };
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .flex()
                .items_center()
                .gap(ui.r(0.5))
                .rounded(ui.radius(0.8))
                .px(ui.r(0.5))
                .py(ui.r(0.375))
                .text(ui, Size::Sm)
                .cursor_default()
                .when(item.destructive, |d| d.text_color(color))
                .when(lit == Some(i), |d| d.bg(wash).text_color(color))
                .on_hover(move |over, _, cx| nav.update(cx, |nav, cx| nav.point(i, *over, cx)))
                .child(icon(item.icon, ui.r(1.), tk.muted_foreground))
                .child(item.text)
                .on_click(move |_, window, cx| choose(i, window, cx))
                .into_any_element()
        });
        // Radix opens it 2px to the right of the pointer, and shifts it left and up when it would run off the window.
        let at = point(
            (self.at.x + px(2.)).min(size.width - ui.r(12.5)),
            self.at.y.min(size.height - height),
        );
        let menu = div()
            .id(SharedString::from(format!("{id}-menu")))
            .debug_selector({
                let id = id.clone();
                move || format!("{id}-menu")
            })
            .track_focus(&focus)
            .on_key_down(keys)
            .min_w(ui.r(12.))
            .max_w(size.width)
            .p(ui.r(0.25))
            .rounded(ui.radius(1.))
            .bg(tk.popover)
            .text_color(tk.popover_foreground)
            .shadow(shadow_md())
            .ring(1., tk.foreground.opacity(0.1))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .when_some(self.label, |m, label| {
                m.child(
                    div()
                        .id(SharedString::from(format!("{id}-label")))
                        .debug_selector({
                            let id = id.clone();
                            move || format!("{id}-label")
                        })
                        .when_some(label_tip, |d, tip| d.tip(tip))
                        .px(ui.r(0.5))
                        .py(ui.r(0.25))
                        .mono(ui, Size::Rem(0.6875))
                        .text_color(tk.muted_foreground)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
            })
            .children(rows);
        // Anchored at the window's corner, so the overlay and the menu use window coordinates wherever the owner sits.
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id(SharedString::from(format!("{id}-overlay")))
                    .relative()
                    .w(size.width)
                    .h(size.height)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| close(window, cx))
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| close_right(window, cx))
                    .child(anchored().position(at).snap_to_window().child(menu)),
            ),
        )
        .with_priority(2)
    }
}
