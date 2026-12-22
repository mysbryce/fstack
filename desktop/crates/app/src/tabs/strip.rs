//! `client/src/components/tabs/tab-strip.tsx`: the open workspaces, files and code graphs, like an editor's tabs. The cross or a
//! middle click closes one; a dot marks unsaved edits.

use super::file_icon::file_icon;
use super::model::{Tab, Tabs};
use crate::backend::{self, Env};
use crate::ui::{
    Button, Dialog, HoverIf, Size, Tip, Tw, Ui, Variant, agent_mark, dialog_footer, dialog_header, icon, ring_shadow,
};
use fstack_core::Workspace;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub struct TabStrip {
    env: Env,
    tabs: Entity<Tabs>,
    workspaces: Vec<Workspace>,
    /// A tab with unsaved edits, while the dialog asks whether to lose them.
    ask: Option<Tab>,
    scroll: ScrollHandle,
    /// The tab the strip last scrolled to, so it follows a change of tab and not each frame.
    scrolled_to: Option<Tab>,
    _subscriptions: [Subscription; 1],
}

/// `ring-2 ring-ring ring-inset`: the page draws a tab's ring inside it, where the strip's own scrolling cannot cut it.
fn inset_ring(color: Hsla) -> BoxShadow {
    BoxShadow {
        inset: true,
        ..ring_shadow(2., color)
    }
}

/// The name a tab shows: a file's last part, the code graph's title, or the workspace's name.
fn tab_name(tab: &Tab, workspace: Option<&Workspace>, graph_title: &str) -> String {
    match (&tab.file, tab.graph) {
        (Some(file), _) => file.rsplit('/').next().unwrap_or(file).to_owned(),
        (None, true) => graph_title.to_owned(),
        (None, false) => workspace.map(|w| w.config.name.clone()).unwrap_or_default(),
    }
}

impl TabStrip {
    pub fn new(env: Env, tabs: Entity<Tabs>, cx: &mut Context<Self>) -> Self {
        TabStrip {
            workspaces: backend::workspaces(&env),
            env,
            _subscriptions: [cx.observe(&tabs, |_, _, cx| cx.notify())],
            tabs,
            ask: None,
            scroll: ScrollHandle::new(),
            scrolled_to: None,
        }
    }

    /// Reads the workspaces again, as the page does when one is added, renamed or deleted.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.workspaces = backend::workspaces(&self.env);
        cx.notify();
    }

    fn shown(&self, cx: &App) -> Vec<Tab> {
        self.tabs.read(cx).shown(&self.workspaces)
    }

    /// Closes the tab, or asks first when it has edits that would be lost.
    fn close(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tabs.read(cx).draft(&tab).is_some() {
            self.ask = Some(tab);
        } else {
            self.close_now(&tab, cx);
        }
        cx.notify();
    }

    fn close_now(&mut self, tab: &Tab, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        self.tabs.update(cx, |tabs, cx| tabs.close(tab, &shown, cx));
        self.ask = None;
    }

    fn confirm(&self, ui: &Ui, tab: &Tab, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let name = tab_name(
            tab,
            self.workspaces.iter().find(|w| w.id == tab.ws),
            &ui.t("graph.title"),
        );
        let dismiss = {
            let this = cx.entity();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    this.ask = None;
                    cx.notify();
                })
            }
        };
        let tab = tab.clone();
        let size = window.viewport_size();
        // The dialog covers the whole window, not the strip it is declared in.
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div().relative().w(size.width).h(size.height).child(
                    Dialog::new(ui, "tab-confirm", dismiss)
                        .child(dialog_header(
                            ui,
                            ui.tp("tabs.close", &[("name", name.as_str().into())]),
                            ui.tp("tabs.unsavedClose", &[("name", name.as_str().into())]),
                            None,
                        ))
                        .child(
                            dialog_footer(ui)
                                .justify_end()
                                .child(
                                    Button::new("tab-confirm-cancel", ui)
                                        .variant(Variant::Outline)
                                        .pill()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ask = None;
                                            cx.notify();
                                        }))
                                        .child(ui.t("common.cancel")),
                                )
                                .child(
                                    Button::new("tab-confirm-close", ui)
                                        .pill()
                                        .on_click(cx.listener(move |this, _, _, cx| this.close_now(&tab, cx)))
                                        .child(ui.t("tabs.closeAnyway")),
                                ),
                        ),
                ),
            ),
        )
        .with_priority(3)
        .into_any_element()
    }
}

impl Render for TabStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let shown = self.shown(cx);
        if shown.is_empty() {
            return div().into_any_element();
        }
        let active = self.tabs.read(cx).active().cloned();
        let graph_title = ui.t("graph.title");
        if self.scrolled_to != active {
            if let Some(at) = active.as_ref().and_then(|a| shown.iter().position(|t| t == a)) {
                self.scroll.scroll_to_item(at);
            }
            self.scrolled_to = active.clone();
        }
        // The strip is 2.25rem with its bottom line inside.
        let (above, below) = ui.settle(2.25 - 1. / ui.rem, Size::Xs);
        let items = shown.iter().enumerate().map(|(i, tab)| {
            let workspace = self.workspaces.iter().find(|w| w.id == tab.ws);
            let name = tab_name(tab, workspace, &graph_title);
            let on = active.as_ref() == Some(tab);
            let dirty = self.tabs.read(cx).draft(tab).is_some();
            let group = SharedString::from(format!("tab-{i}"));
            let color = if on { tk.foreground } else { tk.muted_foreground };
            let mut across = ui.steps();
            let (pad, size, gap) = (across.next(0.75), across.next(0.875), across.next(0.5));
            let mark: AnyElement = match (&tab.file, tab.graph, workspace) {
                (Some(file), _, _) => file_icon(&tk, file, size).into_any_element(),
                (None, true, _) => icon("network", size, color).into_any_element(),
                (None, false, Some(w)) => agent_mark(w.config.orchestrator.agent, size, color).into_any_element(),
                (None, false, None) => div().into_any_element(),
            };
            let (go, aux, x) = (tab.clone(), tab.clone(), tab.clone());
            // A file or the code graph says where it is from; the workspace's own tab says where it works.
            let title = if tab.file.is_some() || tab.graph {
                format!(
                    "{} · {}",
                    tab.file.as_deref().unwrap_or(&name),
                    workspace.map_or("", |w| &w.config.name)
                )
            } else {
                workspace.map(|w| w.config.cwd.clone()).unwrap_or_default()
            };
            let close_title = ui.tp("tabs.close", &[("name", name.as_str().into())]);
            div()
                .id(SharedString::from(format!("tab-{i}-item")))
                .group(group.clone())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .max_w(ui.r(15.))
                .border_r_1()
                .border_color(tk.border)
                .text(&ui, Size::Xs)
                .when(on, |d| {
                    d.bg(tk.background)
                        .text_color(tk.foreground)
                        // `shadow-[inset_0_2px_0_var(--foreground)]`: a bar along the top, inside the border.
                        .child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(tk.foreground))
                })
                .when(!on, |d| d.text_color(tk.muted_foreground))
                .hover_if(!on, |s| s.bg(tk.accent.opacity(0.6)).text_color(tk.foreground))
                .child(
                    div()
                        .id(SharedString::from(format!("tab-{i}-link")))
                        .tip(title)
                        // A link on the page: Tab reaches it, Enter follows it, and the ring shows while the keyboard is on it.
                        .focusable()
                        .tab_stop(true)
                        .focus_visible(move |s| s.shadow(vec![inset_ring(tk.ring)]))
                        .flex()
                        .h_full()
                        .min_w_0()
                        .items_center()
                        .gap(gap)
                        .pl(pad)
                        .pt(above)
                        .pb(below)
                        .line_height(ui.whole_line(Size::Xs))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.tabs.update(cx, |tabs, cx| tabs.go(go.clone(), None, cx));
                        }))
                        .on_mouse_up(
                            MouseButton::Middle,
                            cx.listener(move |this, _, _, cx| this.close(aux.clone(), cx)),
                        )
                        .child(mark)
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .when(tab.file.is_none() && !tab.graph, |d| d.medium())
                                .child(name),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tab-{i}-close")))
                        .tip(close_title)
                        // A button on the page: Tab reaches it, and it shows itself and a ring while the keyboard is on it.
                        .focusable()
                        .tab_stop(true)
                        .focus_visible(move |s| s.opacity(1.).shadow(vec![ring_shadow(2., tk.ring)]))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .mx(ui.r(0.375))
                        .size(ui.r(1.25))
                        .rounded(ui.radius(0.6))
                        .text_color(tk.muted_foreground)
                        .cursor_pointer()
                        .when(!(on || dirty), |d| d.opacity(0.))
                        // Under no condition, as with `hover_if`.
                        .group_hover(group.clone(), |s| s.opacity(1.))
                        .hover(|s| s.bg(tk.accent).text_color(tk.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| this.close(x.clone(), cx)))
                        .relative()
                        // Both are always there and one is clear: GPUI panics on a hover that takes a part out or puts it in.
                        .when(dirty, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .m_auto()
                                    .size(ui.r(0.5))
                                    .rounded_full()
                                    .bg(tk.muted_foreground)
                                    .group_hover(group.clone(), |s| s.opacity(0.)),
                            )
                        })
                        .child(
                            div()
                                .debug_selector(|| "cross".into())
                                .flex()
                                .when(dirty, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                                .child(icon("x", ui.r(0.75), tk.muted_foreground)),
                        ),
                )
        });
        div()
            .flex_none()
            .child(
                div()
                    .id("tab-strip")
                    .flex()
                    .flex_none()
                    .h(ui.r(2.25))
                    .overflow_x_scroll()
                    .track_scroll(&self.scroll)
                    .border_b_1()
                    .border_color(tk.border)
                    .bg(tk.surface)
                    .children(items),
            )
            .children(self.ask.clone().map(|tab| self.confirm(&ui, &tab, window, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::TabStrip;
    use crate::tabs::model::{Draft, Tab, Tabs};
    use crate::testing::{self, Lab};
    use gpui_kit::{AppContext as _, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext, point, px};
    use serde_json::json;
    use std::ops::Deref;
    use std::time::Duration;

    #[gpui_kit::test]
    fn a_tab_with_edits_not_saved_asks_before_it_closes_and_a_clean_one_closes_at_once(cx: &mut TestAppContext) {
        let lab = Lab::new(json!([]));
        let ws = lab.create(json!({}));
        testing::init(cx);
        let tabs = cx.new(|_| Tabs::new(None));
        let env = lab.env.clone();
        let strip = cx.new(|cx| TabStrip::new(env, tabs.clone(), cx));
        let (own, clean, edited) = (
            Tab::workspace(&ws.id),
            Tab::file(&ws.id, "a.ts"),
            Tab::file(&ws.id, "b.ts"),
        );
        for tab in [&own, &clean, &edited] {
            tabs.update(cx, |t, cx| t.go(tab.clone(), None, cx));
        }
        tabs.update(cx, |t, cx| {
            t.set_draft(
                &edited,
                Some(Draft {
                    text: "x".into(),
                    mtime: 1.,
                }),
                cx,
            )
        });
        let shown = |cx: &mut TestAppContext| strip.read_with(cx, |s, cx| s.shown(cx));
        assert_eq!(shown(cx), [own.clone(), clean.clone(), edited.clone()]);

        strip.update(cx, |s, cx| s.close(clean.clone(), cx));
        assert_eq!(shown(cx), [own.clone(), edited.clone()], "nothing to lose: it closes");

        strip.update(cx, |s, cx| s.close(edited.clone(), cx));
        assert_eq!(
            shown(cx),
            [own.clone(), edited.clone()],
            "edits not saved: it asks first"
        );
        assert_eq!(strip.read_with(cx, |s, _| s.ask.clone()), Some(edited.clone()));

        // "Close anyway" is the dialog's yes: the tab and its edits go.
        strip.update(cx, |s, cx| s.close_now(&edited, cx));
        assert_eq!(shown(cx), [own]);
        assert!(strip.read_with(cx, |s, _| s.ask.is_none()));
    }

    #[gpui_kit::test]
    fn tab_reaches_each_tab_and_its_cross_and_enter_opens_or_closes_it(cx: &mut TestAppContext) {
        let lab = Lab::new(json!([]));
        let ws = lab.create(json!({}));
        testing::init(cx);
        let tabs = cx.new(|_| Tabs::new(None));
        let (own, file) = (Tab::workspace(&ws.id), Tab::file(&ws.id, "a.ts"));
        for tab in [&own, &file] {
            tabs.update(cx, |t, cx| t.go(tab.clone(), None, cx));
        }
        let env = lab.env.clone();
        let strip_tabs = tabs.clone();
        let window = cx.add_window(|_, cx| TabStrip::new(env, strip_tabs, cx));
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let mut vcx = VisualTestContext::from_window(*window.deref(), cx);
        // A key press is down and up, and a click is made on the up, which the keystroke helper does not send.
        let press = |vcx: &mut VisualTestContext, stops: usize| {
            for _ in 0..stops {
                vcx.update(|window, cx| window.focus_next(cx));
            }
            vcx.simulate_keystrokes("enter");
            vcx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
        };
        let active = |vcx: &mut VisualTestContext| tabs.read_with(vcx, |t, _| t.active().cloned());
        assert_eq!(active(&mut vcx), Some(file.clone()));
        // The pointer resting on a tab brings up its title, which the browser draws for a link's `title`.
        vcx.simulate_mouse_move(point(px(30.), px(16.)), None, Modifiers::none());
        vcx.executor().advance_clock(Duration::from_millis(600));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("tip").is_some(), "the tab shows its title");
        // The stops are each tab's link and then its cross: the first link is the workspace's own tab.
        press(&mut vcx, 1);
        assert_eq!(active(&mut vcx), Some(own.clone()));
        press(&mut vcx, 2);
        assert_eq!(active(&mut vcx), Some(file.clone()));
        press(&mut vcx, 1);
        assert_eq!(
            window.read_with(&vcx, |s, cx| s.shown(cx)).unwrap(),
            [own],
            "the cross closes a tab with nothing to lose"
        );
    }

    #[gpui_kit::test]
    fn the_dot_of_a_tab_with_edits_not_saved_turns_into_a_cross_under_the_pointer(cx: &mut TestAppContext) {
        let lab = Lab::new(json!([]));
        let ws = lab.create(json!({}));
        testing::init(cx);
        let tabs = cx.new(|_| Tabs::new(None));
        let file = Tab::file(&ws.id, "a.ts");
        let draft = Draft {
            text: "x".into(),
            mtime: 1.,
        };
        tabs.update(cx, |t, cx| {
            t.go(file.clone(), None, cx);
            t.set_draft(&file, Some(draft), cx);
        });
        let env = lab.env.clone();
        let window = cx.add_window(|_, cx| TabStrip::new(env, tabs, cx));
        let mut vcx = VisualTestContext::from_window(*window.deref(), cx);
        vcx.run_until_parked();
        for x in [30., 85., 400., 85.] {
            vcx.simulate_mouse_move(point(px(x), px(16.)), None, Modifiers::none());
            vcx.run_until_parked();
        }
        let cross = vcx.debug_bounds("cross").unwrap().center();
        vcx.simulate_click(cross, Modifiers::none());
        assert_eq!(window.read_with(&vcx, |s, _| s.ask.clone()).unwrap(), Some(file));
    }
}
