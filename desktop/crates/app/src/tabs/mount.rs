//! What `client/src/routes/workspace.tsx` does with the tabs: the strip above the middle column, the file or code graph that
//! covers the feed, a path going into the message box on the workspace's own tab, and a read of the open file and graph again
//! when a turn ends.

use super::body::{BodyEvent, TabBody};
use super::model::{Tab, Tabs};
use super::strip::TabStrip;
use crate::backend::Env;
use crate::workspace::{WorkspaceEvent, WorkspacePage};
use gpui_kit::*;

pub struct Mount {
    page: Entity<WorkspacePage>,
    tabs: Entity<Tabs>,
    strip: Entity<TabStrip>,
    body: Entity<TabBody>,
    /// Whether the page shows the body over its feed now.
    covered: bool,
    /// The time of the last turn the open views have read; a later one means an agent may have changed the files.
    turn: Option<u64>,
    _subscriptions: [Subscription; 3],
}

impl Mount {
    /// Puts the strip in `page`'s slot and keeps the body there while a file or the code graph is on show.
    pub fn new(
        page: Entity<WorkspacePage>,
        tabs: Entity<Tabs>,
        env: Env,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let strip = cx.new(|cx| TabStrip::new(env.clone(), tabs.clone(), cx));
        let body = cx.new(|cx| TabBody::new(env, tabs.clone(), cx));
        page.update(cx, |page, cx| page.set_tabs(Some(strip.clone().into()), cx));
        let mut mount = Mount {
            turn: last_turn(&page, cx),
            covered: false,
            _subscriptions: [
                cx.observe(&tabs, |this, _, cx| this.cover(cx)),
                cx.subscribe_in(&body, window, |this, _, event: &BodyEvent, window, cx| {
                    let BodyEvent::Insert(text) = event;
                    this.insert(text, window, cx);
                }),
                cx.subscribe_in(&page, window, |this, _, _: &WorkspaceEvent, window, cx| {
                    this.changed(window, cx)
                }),
            ],
            page,
            tabs,
            strip,
            body,
        };
        mount.cover(cx);
        mount
    }

    /// The page shows the body over its feed for a file or the code graph of its own workspace, and the feed alone otherwise.
    /// Only a change is passed on: the page draws its whole feed each time it is told.
    fn cover(&mut self, cx: &mut Context<Self>) {
        let ws = self.page.read(cx).id().to_owned();
        let want = self
            .tabs
            .read(cx)
            .active()
            .is_some_and(|tab| tab.ws == ws && !tab.is_workspace());
        if want != self.covered {
            self.covered = want;
            let body = want.then(|| self.body.clone().into());
            self.page.update(cx, |page, cx| page.set_tab_content(body, cx));
        }
    }

    /// A path goes into the message box on the workspace's own tab, which a file or the code graph covers.
    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.page.read(cx).id().to_owned();
        self.tabs.update(cx, |tabs, cx| tabs.go(Tab::workspace(&ws), None, cx));
        self.page.update(cx, |page, cx| page.insert(text, window, cx));
    }

    /// The page's `at`: the time of the newest turn, which the file and the graph are read again for.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let turn = last_turn(&self.page, cx);
        if turn != self.turn {
            self.turn = turn;
            self.body.update(cx, |body, cx| body.reload(window, cx));
        }
    }

    /// A workspace was added, renamed or deleted: the strip names its tabs again.
    pub fn workspaces_changed(&self, cx: &mut App) {
        let strip = self.strip.clone();
        strip.update(cx, |strip, cx| strip.reload(cx));
    }

    /// Whether the page shows the file or the code graph over its feed.
    pub fn covered(&self) -> bool {
        self.covered
    }

    pub fn body(&self) -> &Entity<TabBody> {
        &self.body
    }
}

fn last_turn(page: &Entity<WorkspacePage>, cx: &App) -> Option<u64> {
    page.read(cx)
        .state()
        .and_then(|state| state.turns.last().map(|turn| turn.at))
}
