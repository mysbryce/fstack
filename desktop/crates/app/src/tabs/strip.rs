//! `client/src/components/tabs/tab-strip.tsx`: the open workspaces, files and code graphs, like an editor's tabs. The cross or a
//! middle click closes one; a dot marks unsaved edits.

use super::file_icon::file_icon;
use super::model::{Tab, Tabs};
use crate::backend::{self, Env};
use crate::ui::{Button, Dialog, Size, Tw, Ui, Variant, agent_mark, dialog_footer, dialog_header, icon};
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

// shortcut: no hover tooltip on a tab or its cross (the page's `title`), and no keyboard focus ring on them; add both with
// the app's tooltip, when a window-wide one exists.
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
        let items = shown.iter().enumerate().map(|(i, tab)| {
            let workspace = self.workspaces.iter().find(|w| w.id == tab.ws);
            let name = tab_name(tab, workspace, &graph_title);
            let on = active.as_ref() == Some(tab);
            let dirty = self.tabs.read(cx).draft(tab).is_some();
            let group = SharedString::from(format!("tab-{i}"));
            let color = if on { tk.foreground } else { tk.muted_foreground };
            let mark: AnyElement = match (&tab.file, tab.graph, workspace) {
                (Some(file), _, _) => file_icon(&tk, file, ui.r(0.875)).into_any_element(),
                (None, true, _) => icon("network", ui.r(0.875), color).into_any_element(),
                (None, false, Some(w)) => {
                    agent_mark(w.config.orchestrator.agent, ui.r(0.875), color).into_any_element()
                }
                (None, false, None) => div().into_any_element(),
            };
            let (go, aux, x) = (tab.clone(), tab.clone(), tab.clone());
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
                .when(!on, |d| {
                    d.text_color(tk.muted_foreground)
                        .hover(|s| s.bg(tk.accent.opacity(0.6)).text_color(tk.foreground))
                })
                .child(
                    div()
                        .id(SharedString::from(format!("tab-{i}-link")))
                        .flex()
                        .h_full()
                        .min_w_0()
                        .items_center()
                        .gap(ui.r(0.5))
                        .pl(ui.r(0.75))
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
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .mx(ui.r(0.375))
                        .size(ui.r(1.25))
                        .rounded(ui.radius(0.6))
                        .text_color(tk.muted_foreground)
                        .cursor_pointer()
                        .when(!(on || dirty), |d| {
                            d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
                        })
                        .hover(|s| s.bg(tk.accent).text_color(tk.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| this.close(x.clone(), cx)))
                        .when(dirty, |d| {
                            d.child(
                                div()
                                    .size(ui.r(0.5))
                                    .rounded_full()
                                    .bg(tk.muted_foreground)
                                    .group_hover(group.clone(), |s| s.hidden()),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .when(dirty, |d| d.hidden().group_hover(group.clone(), |s| s.flex()))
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
    use gpui_kit::{AppContext as _, TestAppContext};
    use serde_json::json;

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
}
