//! `client/src/lib/tabs.ts`: the open tabs, kept across runs, and the edits of each file not saved yet.

use fstack_core::{Workspace, write_atomic};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A tab in the middle of the page: a workspace, one of its files, or its code graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub ws: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub graph: bool,
}

impl Tab {
    pub fn workspace(ws: &str) -> Tab {
        Tab {
            ws: ws.to_owned(),
            file: None,
            graph: false,
        }
    }

    pub fn file(ws: &str, file: &str) -> Tab {
        Tab {
            file: Some(file.to_owned()),
            ..Tab::workspace(ws)
        }
    }

    pub fn graph(ws: &str) -> Tab {
        Tab {
            graph: true,
            ..Tab::workspace(ws)
        }
    }

    /// The text on the tab for a file, the code graph or the workspace's own tab.
    pub fn is_workspace(&self) -> bool {
        self.file.is_none() && !self.graph
    }
}

/// A file's edits not saved yet. `mtime`: the file as the edits began from it, so a save never overwrites a later change.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub text: String,
    pub mtime: f64,
}

/// What the tabs tell the page around them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabsEvent {
    /// The tab on show changed: the workspace page follows it.
    Go(Tab),
    /// The last tab closed.
    Home,
    /// A file of this workspace was saved: the lists of the folder and the code graph read it again, as the page's do.
    Saved(String),
}

/// The tabs, the tab on show (the page's route: `/w/$id?file=&line=&graph=`) and the drafts of unsaved files.
pub struct Tabs {
    tabs: Vec<Tab>,
    drafts: HashMap<(String, String), Draft>,
    active: Option<Tab>,
    /// A line to bring into view in the open file, such as one a code graph node starts at.
    line: Option<u32>,
    /// Where the tabs are saved; `None` keeps them in memory, as the snapshot tool wants.
    data: Option<PathBuf>,
}

impl EventEmitter<TabsEvent> for Tabs {}

fn file(data: &Path) -> PathBuf {
    data.join("tabs.json")
}

/// The saved tabs. One that is not a tab is dropped and the rest kept, as `load` of tabs.ts does.
fn load(data: &Path) -> Vec<Tab> {
    let saved: Vec<serde_json::Value> = std::fs::read(file(data))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    saved
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Tab>(v).ok())
        .filter(|t| t.file.as_deref() != Some("") && !(t.graph && t.file.is_some()))
        .collect()
}

impl Tabs {
    pub fn new(data: Option<PathBuf>) -> Tabs {
        Tabs {
            tabs: data.as_deref().map(load).unwrap_or_default(),
            drafts: HashMap::new(),
            active: None,
            line: None,
            data,
        }
    }

    /// The open tabs of workspaces that still exist.
    pub fn shown(&self, workspaces: &[Workspace]) -> Vec<Tab> {
        self.tabs
            .iter()
            .filter(|t| workspaces.iter().any(|w| w.id == t.ws))
            .cloned()
            .collect()
    }

    pub fn active(&self) -> Option<&Tab> {
        self.active.as_ref()
    }

    /// The home page is on show: the page's route `/` has no tab on show, though the tabs stay open.
    pub fn show_home(&mut self, cx: &mut Context<Self>) {
        if self.active.take().is_some() {
            cx.notify();
        }
    }

    pub fn line(&self) -> Option<u32> {
        self.line
    }

    fn save(&self) {
        let Some(data) = &self.data else { return };
        let text = serde_json::to_string(&self.tabs).expect("tabs are JSON");
        if let Err(err) = write_atomic(&file(data), text.as_bytes()) {
            eprintln!("could not save the tabs: {err}");
        }
    }

    /// Opens the tab if it is not open, and shows it: `openTab` and the route change together.
    pub fn go(&mut self, tab: Tab, line: Option<u32>, cx: &mut Context<Self>) {
        if !self.tabs.contains(&tab) {
            self.tabs.push(tab.clone());
            self.save();
        }
        self.line = line;
        let moved = self.active.replace(tab.clone()) != Some(tab.clone());
        if moved {
            cx.emit(TabsEvent::Go(tab));
        }
        cx.notify();
    }

    /// Closes the tab, dropping its unsaved edits. When it was on show, the one after it comes up, else the one before, else
    /// the home page. `shown`: the tabs the strip lists, in order.
    pub fn close(&mut self, tab: &Tab, shown: &[Tab], cx: &mut Context<Self>) {
        self.drafts.remove(&draft_key(tab));
        self.tabs.retain(|t| t != tab);
        self.save();
        if self.active.as_ref() == Some(tab) {
            let at = shown.iter().position(|t| t == tab).unwrap_or(0);
            match shown.get(at + 1).or(at.checked_sub(1).and_then(|i| shown.get(i))) {
                Some(next) => self.go(next.clone(), None, cx),
                None => {
                    self.active = None;
                    cx.emit(TabsEvent::Home);
                }
            }
        }
        cx.notify();
    }

    /// The workspace was deleted: its tabs go, and with them the edits nobody can save any more.
    pub fn forget(&mut self, ws: &str, cx: &mut Context<Self>) {
        self.tabs.retain(|t| t.ws != ws);
        self.drafts.retain(|(of, _), _| of != ws);
        self.save();
        cx.notify();
    }

    pub fn draft(&self, tab: &Tab) -> Option<&Draft> {
        self.drafts.get(&draft_key(tab))
    }

    /// No `draft`: the edits are saved or dropped.
    pub fn set_draft(&mut self, tab: &Tab, draft: Option<Draft>, cx: &mut Context<Self>) {
        match draft {
            Some(draft) => self.drafts.insert(draft_key(tab), draft),
            None if self.drafts.contains_key(&draft_key(tab)) => self.drafts.remove(&draft_key(tab)),
            None => return,
        };
        cx.notify();
    }

    /// Any file with edits not saved: closing the window would lose them.
    pub fn has_drafts(&self) -> bool {
        !self.drafts.is_empty()
    }
}

fn draft_key(tab: &Tab) -> (String, String) {
    (tab.ws.clone(), tab.file.clone().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{Draft, Tab, Tabs, TabsEvent, file, load};
    use gpui_kit::{AppContext as _, TestAppContext};

    #[test]
    fn saved_tabs_keep_the_good_ones() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            file(dir.path()),
            r#"[{"ws":"a"},{"ws":"a","file":"x.ts"},{"ws":"a","file":""},{"ws":"a","graph":true},{"ws":"a","file":"y","graph":true},{"file":"z"},7]"#,
        )
        .unwrap();
        assert_eq!(
            load(dir.path()),
            [Tab::workspace("a"), Tab::file("a", "x.ts"), Tab::graph("a")]
        );
        std::fs::write(file(dir.path()), "not json").unwrap();
        assert!(load(dir.path()).is_empty());
    }

    #[gpui_kit::test]
    fn closing_the_tab_on_show_shows_the_next_then_the_previous_then_home(cx: &mut TestAppContext) {
        let tabs = cx.new(|_| Tabs::new(None));
        let (a, b, c) = (Tab::workspace("w"), Tab::file("w", "b.ts"), Tab::graph("w"));
        let all = [a.clone(), b.clone(), c.clone()];
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        cx.update(|cx| {
            cx.subscribe(&tabs, move |_, event: &TabsEvent, _| {
                log.borrow_mut().push(event.clone())
            })
            .detach();
            tabs.update(cx, |t, cx| {
                for tab in &all {
                    t.go(tab.clone(), None, cx);
                }
                t.go(b.clone(), None, cx);
                t.close(&b, &all, cx);
                assert_eq!(t.active(), Some(&c));
                t.close(&c, &[a.clone(), c.clone()], cx);
                assert_eq!(t.active(), Some(&a));
                t.close(&a, std::slice::from_ref(&a), cx);
                assert_eq!(t.active(), None);
            });
        });
        assert_eq!(seen.borrow().last(), Some(&TabsEvent::Home));
        assert!(seen.borrow().contains(&TabsEvent::Go(c)));
    }

    #[gpui_kit::test]
    fn drafts_belong_to_a_file_and_go_with_its_tab(cx: &mut TestAppContext) {
        let tabs = cx.new(|_| Tabs::new(None));
        let file = Tab::file("w", "a.ts");
        cx.update(|cx| {
            tabs.update(cx, |t, cx| {
                assert!(!t.has_drafts());
                t.go(file.clone(), None, cx);
                t.set_draft(
                    &file,
                    Some(Draft {
                        text: "x".into(),
                        mtime: 1.,
                    }),
                    cx,
                );
                assert_eq!(t.draft(&file).map(|d| d.mtime), Some(1.));
                assert!(t.has_drafts());
                t.close(&file, std::slice::from_ref(&file), cx);
                assert!(!t.has_drafts());
            });
        });
    }
}
