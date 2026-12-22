//! `components/rail/session-rail.tsx` and the rail of `routes/workspace.tsx`: the team, the task board, the files and
//! git of a workspace, in the column beside the page.
//!
//! One view holds all four tabs, since they share what the page tells it (the sessions, the board, when the last turn
//! ended) and what it reads from the folder (the changed files). Each tab's drawing and actions are in its own file.

mod board;
mod changes;
mod dialogs;
mod files;
mod git;
mod team;
#[cfg(test)]
mod tests;

use super::{WorkspaceEvent, WorkspacePage, format, rail_rem};
use crate::backend::{self, Answer, Env, Failure};
use crate::tabs::path_menu::{Insert, path_menu, prompt_path};
use crate::ui::ContextMenu;
use crate::ui::MenuRow;
use crate::ui::{HoverIf, Size, Tw, Ui, on_answer, ring_shadow};
use fstack_core::{GitOp, WorkspaceChanges};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::future::Future;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use dialogs::RailDialogs;

/// What the rail asks of whoever shows files: the tab strip opens a file or the graph in a tab of its own.
pub enum RailEvent {
    OpenFile(String),
    OpenGraph,
    /// Something went into the message box, which is on the workspace's own tab.
    ShowWorkspace,
}

impl EventEmitter<RailEvent> for Rail {}

/// What one read of the runtime has given: the latest data stays up while the next one loads.
pub struct Loaded<T> {
    pub data: Option<T>,
    pub error: Option<String>,
    /// A read is on its way.
    pub busy: bool,
    /// The newest read's number, which no other read has: an older answer arriving late is dropped, also after a reset.
    turn: u64,
}

impl<T> Default for Loaded<T> {
    fn default() -> Self {
        Loaded {
            data: None,
            error: None,
            busy: false,
            turn: 0,
        }
    }
}

impl<T> Loaded<T> {
    fn start(&mut self) -> u64 {
        static READS: AtomicU64 = AtomicU64::new(1);
        self.turn = READS.fetch_add(1, Ordering::Relaxed);
        self.busy = true;
        self.turn
    }

    /// Takes the answer of read `turn` unless a newer one began. Returns whether it was taken.
    fn finish(&mut self, turn: u64, answer: Result<T, String>) -> bool {
        if turn != self.turn {
            return false;
        }
        self.busy = false;
        match answer {
            Ok(data) => {
                self.data = Some(data);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        true
    }

    /// Nothing to show yet.
    pub fn pending(&self) -> bool {
        self.data.is_none() && self.error.is_none()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Team,
    Tasks,
    Files,
    Git,
}

impl Tab {
    fn parse(name: &str) -> Option<Tab> {
        Some(match name {
            "team" => Tab::Team,
            "tasks" => Tab::Tasks,
            "files" => Tab::Files,
            "git" => Tab::Git,
            _ => return None,
        })
    }
}

/// What a right click was on.
#[derive(Clone)]
pub enum Target {
    /// A path of the folder. `tree`: in the Files tab, which can open a file in a tab; in the Git tab it can stage and
    /// discard the file instead.
    Path { path: String, dir: bool, tree: bool },
    Commit {
        sha: String,
        short: String,
        subject: String,
    },
}

/// Things a menu or a button does, so that they can be named before the view is at hand to do them.
#[derive(Clone)]
pub enum Act {
    Insert(String),
    Open(String),
    Git(GitOp),
    Discard(String),
    BranchHere { sha: String, short: String },
    Revert { sha: String, subject: String },
}

pub struct Rail {
    env: Env,
    id: String,
    page: WeakEntity<WorkspacePage>,
    tab: Tab,
    /// The workspace folder and when its latest turn ended, as the page last said: a change of either reads again.
    cwd: String,
    last_turn: u64,
    /// The file open in the current tab.
    viewing: Option<String>,
    changes: Loaded<WorkspaceChanges>,
    diffs: changes::Diffs,
    files: files::Files,
    git: git::Git,
    board: board::Board,
    menu: Option<(Target, Point<Pixels>)>,
    dialogs: dialogs::Dialogs,
    _subs: Vec<Subscription>,
}

/// Makes the rail of `page` and puts it in the page's rail slot, with its dialogs over the window.
pub fn mount(page: &Entity<WorkspacePage>, env: Env, window: &mut Window, cx: &mut App) -> Entity<Rail> {
    let id = page.read(cx).id().to_owned();
    let rail = cx.new(|cx| Rail::new(page, env, id, window, cx));
    let dialogs = cx.new(|cx| RailDialogs::new(&rail, cx));
    page.update(cx, |page, cx| {
        page.set_rail(Some(rail.clone().into()), cx);
        page.set_rail_dialogs(Some(dialogs.into()), cx);
    });
    rail
}

impl Rail {
    pub fn new(
        page: &Entity<WorkspacePage>,
        env: Env,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subs = vec![
            cx.subscribe_in(page, window, |rail, _, _: &WorkspaceEvent, window, cx| {
                rail.sync(window, cx)
            }),
        ];
        let mut rail = Rail {
            git: git::Git::new(window, cx),
            board: board::Board::new(window, cx),
            env,
            id,
            page: page.downgrade(),
            tab: Tab::Team,
            cwd: String::new(),
            last_turn: 0,
            viewing: None,
            changes: Loaded::default(),
            diffs: Default::default(),
            files: Default::default(),
            menu: None,
            dialogs: Default::default(),
            _subs: subs,
        };
        rail.sync(window, cx);
        rail
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.refresh(false, window, cx);
        cx.notify();
    }

    /// The file the current tab shows, which the Files tab marks.
    pub fn set_viewing(&mut self, file: Option<String>, cx: &mut Context<Self>) {
        self.viewing = file;
        cx.notify();
    }

    /// The file the current tab shows, as the rail last was told.
    #[cfg(test)]
    pub(crate) fn viewing(&self) -> Option<&str> {
        self.viewing.as_deref()
    }

    /// The files read for the Git tab.
    pub fn changes(&self) -> Option<&WorkspaceChanges> {
        self.changes.data.as_ref()
    }

    /// What the page said: another folder starts over, and a turn that ended reads the folder again.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cwd, last)) = self.page.upgrade().and_then(|p| {
            p.read(cx)
                .state()
                .map(|s| (s.workspace.config.cwd.clone(), s.turns.last().map_or(0, |t| t.at)))
        }) else {
            return;
        };
        let (moved, turned) = (cwd != self.cwd, last != self.last_turn);
        if !moved && !turned {
            return;
        }
        self.cwd = cwd;
        self.last_turn = last;
        if moved {
            self.files = Default::default();
            self.diffs = Default::default();
            self.changes = Loaded::default();
            self.git.overview = Loaded::default();
        }
        self.refresh(true, window, cx);
    }

    /// A file of the folder was saved: its changes and the tab on show are read again, as the page invalidates them.
    pub fn file_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(true, window, cx);
    }

    /// Reads what the tab on show needs. `all`: again even what is already here.
    fn refresh(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if all || self.changes.pending() {
            self.load_changes(window, cx);
        }
        match self.tab {
            Tab::Files => self.load_tree(all, window, cx),
            Tab::Git if all || self.git.overview.pending() => self.load_git(window, cx),
            _ => {}
        }
    }

    /// Reads everything that a change to the folder may have moved, as the page does after a git op.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_changes(window, cx);
        self.load_git(window, cx);
        self.load_tree(true, window, cx);
    }

    /// Starts a read of the runtime: `slot` is where its answer goes, `then` runs once it has.
    fn fetch<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Failure>> + Send + 'static,
        slot: impl Fn(&mut Rail) -> &mut Loaded<T> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Rail, &mut Window, &mut Context<Rail>) + 'static,
    ) {
        let turn = slot(self).start();
        on_answer(Answer::run(call), window, cx, move |rail, answer, window, cx| {
            let locale = crate::prefs::get(cx).locale;
            if slot(rail).finish(turn, answer.map_err(|f| f.text(locale))) {
                then(rail, window, cx);
            }
            cx.notify();
        });
    }

    fn load_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (env, id) = (self.env.clone(), self.id.clone());
        self.fetch(
            async move { backend::changes(&env, &id).await },
            |rail| &mut rail.changes,
            window,
            cx,
            |rail, window, cx| rail.load_diffs(window, cx),
        );
    }

    /// Runs `call` away from the UI and hands its answer to `then` as text.
    fn ask<T: Send + 'static>(
        call: impl Future<Output = Result<T, Failure>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Rail, Result<T, String>, &mut Window, &mut Context<Rail>) + 'static,
    ) {
        on_answer(Answer::run(call), window, cx, move |rail, answer, window, cx| {
            let locale = crate::prefs::get(cx).locale;
            then(rail, answer.map_err(|f| f.text(locale)), window, cx);
            cx.notify();
        });
    }

    fn page_do<R>(&self, cx: &App, f: impl FnOnce(&WorkspacePage) -> R) -> Option<R> {
        self.page.upgrade().map(|p| f(p.read(cx)))
    }

    /// Puts text into the message box on the workspace's own tab.
    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.page.upgrade() {
            page.update(cx, |page, cx| page.insert(text, window, cx));
            cx.emit(RailEvent::ShowWorkspace);
        }
    }

    pub fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Insert(text) => self.insert(&text, window, cx),
            Act::Open(path) => cx.emit(RailEvent::OpenFile(path)),
            Act::Git(op) => self.run_op(op, window, cx),
            Act::Discard(path) => {
                let text = translate_with(cx, "git.discardConfirm", &[("path", path.clone().into())]);
                self.confirm(
                    text,
                    "git.discard",
                    move |rail, window, cx| rail.run_op(GitOp::Discard { paths: vec![path] }, window, cx),
                    window,
                    cx,
                );
            }
            Act::BranchHere { sha, short } => {
                let text = translate_with(cx, "git.branchHerePrompt", &[("sha", short.into())]);
                self.prompt(
                    text,
                    String::new(),
                    "git.branchHere",
                    move |rail, name, window, cx| {
                        if !name.is_empty() {
                            rail.run_op(
                                GitOp::Branch {
                                    name,
                                    from: Some(sha),
                                    switch: Some(true),
                                },
                                window,
                                cx,
                            );
                        }
                    },
                    window,
                    cx,
                );
            }
            Act::Revert { sha, subject } => {
                let text = translate_with(cx, "git.revertConfirm", &[("subject", subject.into())]);
                self.confirm(
                    text,
                    "git.revert",
                    move |rail, window, cx| rail.run_op(GitOp::Revert { sha }, window, cx),
                    window,
                    cx,
                );
            }
        }
    }

    /// A session the page's feed and composer turn to, or none.
    fn focus_session(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        if let Some(page) = self.page.upgrade() {
            page.update(cx, |page, cx| page.set_focus(name, cx));
        }
    }

    /// The key that opens a context menu from the keyboard: the page's browser fires `contextmenu` on it, on Shift+F10 too.
    fn is_menu_key(e: &KeyDownEvent) -> bool {
        e.keystroke.key == "menu" || (e.keystroke.key == "f10" && e.keystroke.modifiers.shift)
    }

    fn open_menu(&mut self, target: Target, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some((target, at));
        cx.notify();
    }

    /// The menu of what a right click was on: its path or commit for the message or the clipboard, and what the place adds.
    fn context_menu(&self, ui: &Ui, target: &Target, at: Point<Pixels>, cx: &mut Context<Self>) -> ContextMenu {
        let rail = cx.entity();
        let close = {
            let rail = rail.clone();
            move |_: &mut Window, cx: &mut App| {
                rail.update(cx, |rail, cx| {
                    rail.menu = None;
                    cx.notify();
                })
            }
        };
        let run = move |act: Act| {
            let rail = rail.clone();
            move |window: &mut Window, cx: &mut App| {
                let act = act.clone();
                rail.update(cx, |rail, cx| rail.act(act, window, cx))
            }
        };
        let insert: Insert = {
            let run = run.clone();
            Rc::new(move |text, window, cx| run(Act::Insert(text))(window, cx))
        };
        match target {
            Target::Path { path, dir, tree } => {
                let change = if *tree {
                    None
                } else {
                    self.changes().and_then(|c| c.files.iter().find(|f| f.path == *path))
                };
                let mut menu = path_menu(ui, at, &self.cwd, path, *dir, None, insert, close);
                if *tree && !*dir {
                    menu = menu
                        .separator()
                        .item(MenuRow::new("eye", ui.t("tree.view"), run(Act::Open(path.clone()))));
                }
                if let Some(f) = change {
                    let paths = vec![f.path.clone()];
                    menu = menu.separator();
                    if f.unstaged || f.kind == fstack_core::ChangeKind::Untracked {
                        let op = Act::Git(GitOp::Stage { paths: paths.clone() });
                        menu = menu.item(MenuRow::new("plus", ui.t("git.stage"), run(op)));
                    }
                    if f.staged {
                        let op = Act::Git(GitOp::Unstage { paths });
                        menu = menu.item(MenuRow::new("minus", ui.t("git.unstage"), run(op)));
                    }
                    menu = menu.item(
                        MenuRow::new("undo-2", ui.t("git.discard"), run(Act::Discard(f.path.clone()))).destructive(),
                    );
                }
                menu
            }
            Target::Commit { sha, short, subject } => {
                let branch = Act::BranchHere {
                    sha: sha.clone(),
                    short: short.clone(),
                };
                let revert = Act::Revert {
                    sha: sha.clone(),
                    subject: subject.clone(),
                };
                let copy = sha.clone();
                ContextMenu::new(ui, "rail-context", at, close)
                    .label(short.clone())
                    .item(MenuRow::new("message-square-plus", ui.t("git.insertCommit"), {
                        let text = prompt_path(short, false);
                        move |window, cx| insert(text.clone(), window, cx)
                    }))
                    .item(MenuRow::new("copy", ui.t("git.copySha"), move |_, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }))
                    .separator()
                    .item(MenuRow::new("git-branch-plus", ui.t("git.branchHere"), run(branch)))
                    .item(MenuRow::new("undo-2", ui.t("git.revert"), run(revert)).destructive())
            }
        }
    }

    /// Puts the rail in a state the snapshot tool photographs, from steps joined by `;`: `tasks`, `files`, `git` pick a tab;
    /// `open:src` opens a folder of the tree; `diff:path` opens a changed file's diff; `branches`, `show:n` (the nth commit)
    /// and `menu:path` open what they name; `edit` edits the goal; `status:n` opens the status list of the nth task; `remove:name` and `prompt` ask the questions the page puts to the browser.
    pub fn script(&mut self, steps: &str, window: &mut Window, cx: &mut Context<Self>) {
        for step in steps.split(';') {
            if let Some(tab) = Tab::parse(step) {
                self.set_tab(tab, window, cx);
                continue;
            }
            let (name, arg) = step.split_once(':').unwrap_or((step, ""));
            match name {
                "open" => self.toggle_dir(arg.to_owned(), window, cx),
                "diff" => self.toggle_diff(arg.to_owned(), window, cx),
                "stashes" => self.git.stashes_open = true,
                "branches" => self.open_branches(window, cx),
                "show" => {
                    let (rev, title) = arg.split_once('|').unwrap_or((arg, arg));
                    self.open_show(rev.to_owned(), title.to_owned(), window, cx);
                }
                // The page is being updated (it called this), and the goal is read from it.
                "edit" => cx.defer_in(window, |rail, window, cx| rail.edit_goal(window, cx)),
                "status" => {
                    let n: usize = arg.parse().unwrap_or(0);
                    cx.defer_in(window, move |rail, _, cx| {
                        let task = rail
                            .page
                            .upgrade()
                            .and_then(|page| page.read(cx).state()?.board.tasks.get(n).map(|t| t.id));
                        rail.board.status_open = task;
                        cx.notify();
                    })
                }
                "remove" => self.ask_remove(arg.to_owned(), window, cx),
                "prompt" => self.act(
                    Act::BranchHere {
                        sha: String::new(),
                        short: "1911725".into(),
                    },
                    window,
                    cx,
                ),
                "menu" => {
                    let target = Target::Path {
                        path: arg.to_owned(),
                        dir: false,
                        tree: self.tab == Tab::Files,
                    };
                    self.menu = Some((target, point(px(1000.), px(300.))));
                }
                _ => {}
            }
        }
        cx.notify();
    }
}

/// An element id made of a name and a key, for the rows of a list.
fn eid(prefix: &'static str, key: impl Into<SharedString>) -> ElementId {
    (ElementId::from(prefix), key).into()
}

fn translate_with(cx: &App, key: &str, params: &[(&str, fstack_core::Param)]) -> String {
    let params: fstack_core::Params = params.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
    fstack_core::translate(crate::prefs::get(cx).locale, key, Some(&params))
}

/// Gives a box back, as a margin under it, the px that GPUI's rounding took from its heights (`Ui::lost`): a percentage is
/// the one length GPUI does not round. So the boxes below keep to the page's rows.
trait Mend: Styled {
    /// `lost` is px, negative when the box came out too tall.
    fn mend(self, ui: &Ui, lost: f32) -> Self {
        // A percentage is of the parent's width: the rail less its padding, its border and the scroll bar. A list a little
        // narrower is off by that share of a pixel.
        self.mb(relative(lost / ((rail_rem(ui) - 1.5) * ui.rem - 11.)))
    }

    /// The same for what is above the box, inside its parent: the parent's upper padding.
    fn drop(self, ui: &Ui, lost: f32) -> Self {
        self.mt(relative(lost / ((rail_rem(ui) - 1.5) * ui.rem - 11.)))
    }

    /// And for what is left of it: a padding, or the box and the gap before it in a row.
    fn shift(self, ui: &Ui, lost: f32) -> Self {
        self.ml(relative(lost / ((rail_rem(ui) - 1.5) * ui.rem - 11.)))
    }
}

impl<T: Styled> Mend for T {}

/// Words in a line of `text-xs`, on the page's baseline.
fn xs(ui: &Ui, text: impl IntoElement) -> Div {
    div().lifted(ui, Size::Xs, 1.).child(text)
}

/// Words that may wrap, over lines of `line` rem. How many lines shows once they are drawn, so the mend is a frame late.
fn wrapped(ui: &Ui, id: impl std::fmt::Display, line: f32, words: Div, window: &mut Window, cx: &mut App) -> Div {
    let lines = window.use_keyed_state(SharedString::from(format!("{id}-lines")), cx, |_, _| 0f32);
    let (each, lost) = (f32::from(ui.line(line)), ui.lost_line(line));
    let words = div()
        .mend(ui, *lines.read(cx) * lost)
        .on_children_prepainted(move |bounds, _, cx| {
            let Some(words) = bounds.first() else { return };
            let now = (f32::from(words.size.height) / each).round();
            lines.update(cx, |l, cx| {
                if *l != now {
                    *l = now;
                    cx.notify();
                }
            });
        })
        .child(words);
    // A flex box keeps the margin inside: in a plain one it would merge with the parent's own.
    div().flex().flex_col().child(words)
}

impl Render for Rail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let Some(page) = self.page.upgrade() else {
            return div().into_any_element();
        };
        let (sessions, board, health, roster, focus) = {
            let page = page.read(cx);
            let Some(state) = page.state() else {
                return div().into_any_element();
            };
            (
                state.sessions.clone(),
                state.board.clone(),
                state.health.clone(),
                state.workspace.config.roster.clone(),
                page.focus().map(str::to_owned),
            )
        };
        let waiting = roster
            .iter()
            .filter(|r| !sessions.iter().any(|s| s.name == r.name))
            .count();
        let done = board
            .tasks
            .iter()
            .filter(|t| t.status == fstack_core::TaskStatus::Done)
            .count();
        let changed = self.changes().map_or(0, |c| c.files.len());
        let tabs = [
            (Tab::Team, "rail.title", (sessions.len() + waiting).to_string()),
            (
                Tab::Tasks,
                "rail.tabTasks",
                if board.tasks.is_empty() {
                    String::new()
                } else {
                    format!("{done}/{}", board.tasks.len())
                },
            ),
            (Tab::Files, "rail.tabFiles", String::new()),
            (
                Tab::Git,
                "rail.tabGit",
                if changed > 0 {
                    changed.to_string()
                } else {
                    String::new()
                },
            ),
        ];
        let soft = BoxShadow {
            color: hsla(0., 0., 0., 0.05),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        };
        let header = div()
            .flex()
            .flex_none()
            .h(ui.r(4.))
            // The browser rounds a half pixel down the page and GPUI up it: a hair lower, every half goes the page's way.
            .drop(&ui, 0.002)
            .items_center()
            .gap(ui.r(0.25))
            .px(ui.r(0.75))
            .child(
                div()
                    .flex()
                    .gap(ui.r(0.25))
                    .shift(&ui, ui.lost(&[0.75]))
                    .children(tabs.into_iter().map(|(tab, key, extra)| {
                        let selected = self.tab == tab;
                        let (ringed, lifted) = (soft.clone(), soft.clone());
                        div()
                            .id(SharedString::from(format!("rail-tab-{tab:?}")))
                            // A button: Tab reaches it, Enter and Space click it, and it shows a ring while the keyboard is on it.
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(move |s| {
                                s.shadow(if selected {
                                    vec![ring_shadow(2., tk.ring), ringed]
                                } else {
                                    vec![ring_shadow(2., tk.ring)]
                                })
                            })
                            .flex()
                            .items_center()
                            .gap(ui.r(0.375))
                            .rounded_full()
                            .px(ui.r(0.75))
                            .h(ui.r(2.))
                            .text(&ui, Size::Sm)
                            .cursor_pointer()
                            .when(!selected, |d| d.text_color(tk.muted_foreground))
                            .hover_if(!selected, move |s| s.text_color(tk.foreground))
                            .when(selected, |d| {
                                d.bg(tk.background)
                                    .semibold()
                                    .text_color(tk.foreground)
                                    .shadow(vec![lifted])
                            })
                            .on_click(cx.listener(move |rail, _, window, cx| rail.set_tab(tab, window, cx)))
                            .child(
                                div()
                                    .shift(&ui, ui.lost(&[0.75]))
                                    .lifted(&ui, Size::Sm, 1.25)
                                    .child(ui.t(key)),
                            )
                            .when(!extra.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text(&ui, Size::Xs)
                                        .lifted(&ui, Size::Xs, 1.)
                                        .font_weight(FontWeight(400.))
                                        .text_color(tk.muted_foreground)
                                        .font_features(crate::fonts::tabular())
                                        .child(extra),
                                )
                            })
                    })),
            )
            .when(focus.is_some() && self.tab == Tab::Team, |d| {
                d.child(
                    div().ml_auto().child(
                        crate::ui::Button::new("rail-show-all", &ui)
                            .variant(crate::ui::Variant::Ghost)
                            .size(crate::ui::BtnSize::Xs)
                            .pill()
                            .on_click(cx.listener(|rail, _, _, cx| rail.focus_session(None, cx)))
                            .child(ui.t("rail.showAll")),
                    ),
                )
            });
        let body = match self.tab {
            Tab::Team => self
                .team(&ui, &sessions, &board, &health, &roster, focus.as_deref(), window, cx)
                .into_any_element(),
            Tab::Tasks => self.tasks(&ui, &board, &sessions, window, cx).into_any_element(),
            Tab::Files => self.tree(&ui, window, cx).into_any_element(),
            Tab::Git => self.git_tab(&ui, window, cx).into_any_element(),
        };
        let menu = self
            .menu
            .clone()
            .map(|(target, at)| self.context_menu(&ui, &target, at, cx));
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(header)
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .children(menu)
            .into_any_element()
    }
}
