//! `client/src/routes/workspace.tsx`, the middle column's switch: the tab on show covers the workspace page with its file or
//! its code graph, and a workspace's own tab leaves the page as it is. The page shows it with `set_tab_content`, only while a
//! file or the graph is on show.

use super::file_view::{FileEvent, FileView};
use super::graph_view::GraphView;
use super::model::{Tab, Tabs};
use crate::backend::Env;
use crate::theme::Tokens;
use gpui_kit::*;

pub enum BodyEvent {
    /// A path, or a path and lines, to put in the message box on the workspace's own tab.
    Insert(String),
}

impl EventEmitter<BodyEvent> for TabBody {}

/// The view of the tab on show, when it is a file or the code graph. It is as big as its parent and sits over it, so the page
/// under it keeps its place. A view lives while its tab is on show, as the page's `key={file}` remounts it.
pub struct TabBody {
    env: Env,
    tabs: Entity<Tabs>,
    file: Option<(Tab, Entity<FileView>, Subscription)>,
    graph: Option<(Tab, Entity<GraphView>)>,
    /// The line last brought into view, so a second pick of the same line in the same file scrolls there again.
    line: Option<u32>,
    _subscription: Subscription,
}

impl TabBody {
    pub fn new(env: Env, tabs: Entity<Tabs>, cx: &mut Context<Self>) -> Self {
        TabBody {
            env,
            _subscription: cx.observe(&tabs, |_, _, cx| cx.notify()),
            tabs,
            file: None,
            graph: None,
            line: None,
        }
    }

    /// Reads the file and the graph on show again: what the page does when a turn ends.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, file, _)) = &self.file {
            file.update(cx, |file, cx| file.reload(window, cx));
        }
        if let Some((_, graph)) = &self.graph {
            graph.update(cx, |graph, cx| graph.reload(cx));
        }
    }

    pub fn file_view(&self) -> Option<&Entity<FileView>> {
        self.file.as_ref().map(|(_, view, _)| view)
    }

    pub fn graph_view(&self) -> Option<&Entity<GraphView>> {
        self.graph.as_ref().map(|(_, view)| view)
    }
}

impl Render for TabBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = *cx.global::<Tokens>();
        let (active, line) = {
            let tabs = self.tabs.read(cx);
            (tabs.active().cloned(), tabs.line())
        };
        // The views of tabs no longer on show go.
        if self.file.as_ref().map(|(t, ..)| t) != active.as_ref() {
            self.file = None;
        }
        if self.graph.as_ref().map(|(t, _)| t) != active.as_ref() {
            self.graph = None;
        }
        match active {
            Some(tab) if tab.file.is_some() => {
                let ws = tab.ws.clone();
                let file = tab.file.clone().unwrap_or_default();
                if self.file.is_none() {
                    let (env, tabs) = (self.env.clone(), self.tabs.clone());
                    let view = cx.new(|cx| FileView::new(env, &ws, &file, line, tabs, window, cx));
                    let insert = cx.subscribe(&view, |_, _, event: &FileEvent, cx| {
                        let FileEvent::Insert(text) = event;
                        cx.emit(BodyEvent::Insert(text.clone()));
                    });
                    self.file = Some((tab, view, insert));
                    self.line = line;
                } else if self.line != line {
                    self.line = line;
                    if let (Some(line), Some((_, view, _))) = (line, &self.file) {
                        view.update(cx, |view, cx| view.go_to(line, window, cx));
                    }
                }
                self.file.as_ref().map(|(_, view, _)| view.clone().into_any_element())
            }
            Some(tab) if tab.graph => {
                if self.graph.is_none() {
                    let (env, tabs, ws) = (self.env.clone(), self.tabs.clone(), tab.ws.clone());
                    let view = cx.new(|cx| GraphView::new(env, &ws, tabs, window, cx));
                    self.graph = Some((tab, view));
                }
                self.graph.as_ref().map(|(_, view)| view.clone().into_any_element())
            }
            _ => None,
        }
        // Over the page's body, with a background of its own: the feed stays laid out underneath.
        .map_or_else(
            || div().into_any_element(),
            |view| {
                div()
                    .absolute()
                    .inset_0()
                    .bg(tk.background)
                    .child(view)
                    .into_any_element()
            },
        )
    }
}
