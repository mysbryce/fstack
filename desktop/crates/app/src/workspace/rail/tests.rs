//! The rail driven the way a person drives it, over a team on stand-in CLIs and a scratch git repository: what each panel
//! asks of the runtime is read back from the runtime, and from git itself. Every state is drawn once.

use super::changes::LINES;
use super::dialogs::BranchEvent;
use super::{Act, Loaded, Rail, RailEvent, Tab, Target, mount};
use crate::backend;
use crate::testing::{self, Lab, meeting, pump};
use crate::workspace::{POLL, WorkspacePage};
use fstack_core::{BoardEdit, GitOp, RepoState, TaskStatus};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render,
    ScrollDelta, ScrollEvent, Styled as _, TestAppContext, VisualTestContext, WeakEntity, Window, WindowHandle, div,
    point, px,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::ops::Deref;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

/// The page, which holds the rail, and its dialogs.
struct Host {
    page: Entity<WorkspacePage>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The shell draws the page's dialogs over it.
        div()
            .size_full()
            .flex()
            .child(self.page.clone())
            .children(self.page.read(cx).overlays())
    }
}

struct Rig {
    lab: Lab,
    window: WindowHandle<Host>,
    page: Entity<WorkspacePage>,
    rail: Entity<Rail>,
    id: String,
    /// What the rail asked the tab strip for.
    opened: Rc<RefCell<Vec<String>>>,
}

/// Runs git in `dir` and returns what it printed, trimmed; a refusal fails the test.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A repository on `main` with two commits and a bare remote beside it, which the work folder tracks.
fn repo(work: &Path) {
    let origin = work.parent().expect("a parent").join("origin.git");
    git(work, &["init", "-q", "-b", "main"]);
    // The runtime runs git with a home of its own, where nobody is named.
    git(work, &["config", "user.name", "Test"]);
    git(work, &["config", "user.email", "test@example.com"]);
    git(work, &["config", "core.autocrlf", "false"]);
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src").join("a.ts"), "export const a = 1;\n").unwrap();
    git(work, &["add", "."]);
    git(work, &["commit", "-q", "-m", "first"]);
    std::fs::write(work.join("b.txt"), "two\n").unwrap();
    git(work, &["add", "."]);
    git(work, &["commit", "-q", "-m", "second"]);
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    git(work, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(work, &["push", "-q", "-u", "origin", "main"]);
}

impl Rig {
    /// `setup` runs on the work folder before the workspace is made, which is when its baseline is taken.
    fn new(cx: &mut TestAppContext, rules: Value, setup: impl FnOnce(&Path)) -> Rig {
        testing::init(cx);
        let lab = Lab::new(rules);
        setup(&lab.work);
        let ws = lab.create(json!({}));
        let (env, id) = (lab.env.clone(), ws.id.clone());
        let mut made = None;
        let window = cx.add_window(|window, cx| {
            let page = cx.new(|cx| WorkspacePage::new(WeakEntity::new_invalid(), env.clone(), id.clone(), window, cx));
            let rail = mount(&page, env, window, cx);
            made = Some((page.clone(), rail));
            Host { page }
        });
        cx.run_until_parked();
        let (page, rail) = made.expect("the window was made");
        let opened = Rc::new(RefCell::new(Vec::new()));
        let seen = opened.clone();
        cx.update(|cx| {
            cx.subscribe(&rail, move |_, event: &RailEvent, _| {
                seen.borrow_mut().push(match event {
                    RailEvent::OpenFile(path) => format!("file {path}"),
                    RailEvent::OpenGraph => "graph".into(),
                    RailEvent::ShowWorkspace => "workspace".into(),
                })
            })
            .detach()
        });
        Rig {
            lab,
            window,
            page,
            rail,
            id: ws.id,
            opened,
        }
    }

    /// Does `f` to the rail the way one of its own handlers would.
    fn rail<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Rail, &mut Window, &mut Context<Rail>) -> R) -> R {
        let rail = self.rail.clone();
        self.window
            .update(cx, move |_, window, cx| rail.update(cx, |rail, cx| f(rail, window, cx)))
            .unwrap()
    }

    fn read<T>(&self, cx: &mut TestAppContext, f: impl FnOnce(&Rail) -> T) -> T {
        self.window.read_with(cx, |_, cx| f(self.rail.read(cx))).unwrap()
    }

    /// `read`, for what lives in a box of the rail and so needs the app to be read.
    fn text(&self, cx: &mut TestAppContext, f: impl FnOnce(&Rail, &App) -> String) -> String {
        self.window.read_with(cx, |_, cx| f(self.rail.read(cx), cx)).unwrap()
    }

    /// Lets time pass until `until` holds of the rail.
    fn until(&self, cx: &mut TestAppContext, what: &str, until: impl Fn(&Rail) -> bool) {
        pump(cx, what, |cx| self.read(cx, &until));
    }

    /// Until nothing is being read or changed.
    fn idle(&self, cx: &mut TestAppContext) {
        self.until(cx, "the rail to be idle", |r| {
            r.git.pending.is_none()
                && !r.changes.busy
                && !r.git.overview.busy
                && r.files.dirs.values().all(|d| !d.busy)
                && r.diffs.files.values().all(|d| !d.busy)
        });
    }

    fn tab(&self, cx: &mut TestAppContext, tab: Tab) {
        self.rail(cx, |rail, window, cx| rail.set_tab(tab, window, cx));
        self.idle(cx);
    }

    /// Draws the window itself, so that the frame stays for a click to land on: a view that cannot paint its state fails here.
    fn show(&self, cx: &mut TestAppContext) {
        // The page reads the runtime's events on a timer: it hears of them first, or it draws what was there before.
        cx.executor().advance_clock(POLL);
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn click(&self, cx: &mut TestAppContext, x: f32, y: f32) {
        VisualTestContext::from_window(*self.window.deref(), cx)
            .into_mut()
            .simulate_click(point(px(x), px(y)), Modifiers::none());
        cx.run_until_parked();
    }

    /// One change to the repository through the rail, and what git refused it with, if it did.
    fn op(&self, cx: &mut TestAppContext, op: GitOp) -> Option<String> {
        self.rail(cx, |rail, window, cx| rail.run_op(op, window, cx));
        self.idle(cx);
        self.read(cx, |r| r.git.error.clone())
    }

    fn page_text(&self, cx: &mut TestAppContext) -> String {
        self.window
            .read_with(cx, |_, cx| {
                let page = self.page.read(cx);
                page.composer.read(cx).text(cx)
            })
            .unwrap()
    }

    fn files(&self, cx: &mut TestAppContext) -> Vec<(String, Option<Vec<String>>)> {
        self.read(cx, |r| {
            r.changes().map_or_else(Vec::new, |c| {
                c.files.iter().map(|f| (f.path.clone(), f.by.clone())).collect()
            })
        })
    }
}

#[gpui_kit::test]
fn a_session_is_focused_and_a_worker_removed(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, meeting(json!([])), |_| {});
    rig.lab.meet(&rig.id);
    pump(cx, "the page to know both workers", |cx| {
        rig.window
            .read_with(cx, |_, cx| {
                rig.page.read(cx).state().is_some_and(|s| {
                    ["alpha", "beta"]
                        .iter()
                        .all(|n| s.sessions.iter().any(|x| x.name == *n))
                })
            })
            .unwrap()
    });
    rig.show(cx);

    // Focusing a session turns the feed and the next message to it; focusing it again lets go.
    rig.rail(cx, |rail, _, cx| rail.focus_session(Some("alpha".into()), cx));
    let focus = |cx: &mut TestAppContext| {
        rig.window
            .read_with(cx, |_, cx| {
                let page = rig.page.read(cx);
                (page.focus().map(str::to_owned), page.to().to_owned())
            })
            .unwrap()
    };
    assert_eq!(focus(cx), (Some("alpha".into()), "alpha".into()));
    rig.show(cx);
    rig.rail(cx, |rail, _, cx| rail.focus_session(None, cx));
    assert_eq!(focus(cx), (None, "orchestrator".into()));

    // Removing a worker asks first: a no does nothing, a yes takes it out of the team and out of the focus.
    rig.rail(cx, |rail, _, cx| rail.focus_session(Some("beta".into()), cx));
    rig.rail(cx, |rail, window, cx| rail.ask_remove("beta".into(), window, cx));
    assert!(rig.read(cx, |r| r.dialogs.ask.is_some()));
    rig.show(cx);
    rig.rail(cx, |rail, window, cx| rail.answer(None, window, cx));
    assert!(rig.read(cx, |r| r.dialogs.ask.is_none()));
    assert!(rig.lab.state(&rig.id).sessions.iter().any(|x| x.name == "beta"));

    rig.rail(cx, |rail, window, cx| rail.ask_remove("beta".into(), window, cx));
    rig.rail(cx, |rail, window, cx| rail.answer(Some(String::new()), window, cx));
    rig.lab.wait(&rig.id, "the worker to be gone", |s| {
        !s.sessions.iter().any(|x| x.name == "beta")
    });
    pump(cx, "the page to follow", |cx| focus(cx).0.is_none());
    assert_eq!(focus(cx), (None, "orchestrator".into()));
    rig.show(cx);
}

#[gpui_kit::test]
fn the_board_is_edited_from_the_rail(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), |_| {});
    rig.tab(cx, Tab::Tasks);
    rig.show(cx);
    let board = || rig.lab.state(&rig.id).board;

    // The goal opens in a box, and leaving it with new text keeps the text.
    rig.rail(cx, |rail, window, cx| rail.edit_goal(window, cx));
    rig.show(cx);
    rig.rail(cx, |rail, window, cx| {
        let goal = rail.board.goal.clone().expect("the goal box is open");
        goal.update(cx, |input, cx| input.set_value("Ship the wishlist", window, cx));
        rail.save_goal(window, cx);
    });
    assert_eq!(board().goal, "Ship the wishlist");
    assert!(rig.read(cx, |r| r.board.goal.is_none()));

    // `@owner title` adds a task for that worker; a line without an owner adds one for nobody.
    for line in ["@alpha Draw the heart", "Write the copy"] {
        rig.rail(cx, |rail, window, cx| {
            rail.board.add.update(cx, |input, cx| input.set_value(line, window, cx));
            rail.add_task(window, cx);
        });
    }
    let tasks = board().tasks;
    assert_eq!(
        tasks
            .iter()
            .map(|t| (t.title.as_str(), t.owner.as_str()))
            .collect::<Vec<_>>(),
        [("Draw the heart", "alpha"), ("Write the copy", "")]
    );
    assert_eq!(rig.text(cx, |r, cx| r.board.add.read(cx).value().to_string()), "");
    // The rows are drawn from the page's state, which hears of a task after the runtime has it.
    pump(cx, "the page to know both tasks", |cx| {
        rig.window
            .read_with(cx, |_, cx| {
                rig.page.read(cx).state().is_some_and(|s| s.board.tasks.len() == 2)
            })
            .unwrap()
    });
    rig.show(cx);

    let first = tasks[0].id;
    rig.rail(cx, |rail, _, cx| {
        rail.edit_board(
            BoardEdit::Status {
                id: first,
                status: TaskStatus::Done,
            },
            cx,
        )
    });
    assert_eq!(board().tasks[0].status, TaskStatus::Done);
    rig.rail(cx, |rail, _, cx| {
        rail.board.status_open = Some(first);
        cx.notify();
    });
    rig.show(cx);

    let second = tasks[1].id;
    rig.rail(cx, |rail, _, cx| rail.edit_board(BoardEdit::Remove { id: second }, cx));
    assert_eq!(board().tasks.len(), 1);
    // A refusal of the runtime is shown, not lost.
    rig.rail(cx, |rail, _, cx| rail.edit_board(BoardEdit::Remove { id: second }, cx));
    assert!(rig.read(cx, |r| r.board.error.is_some()));
    rig.show(cx);
}

/// The page's rows are buttons: Tab reaches one, Enter clicks it, and the menu key (Shift+F10 too) opens its menu.
#[gpui_kit::test]
fn the_keyboard_reaches_a_row_of_the_tree_and_opens_its_menu(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    rig.tab(cx, Tab::Files);
    rig.show(cx);
    let mut vcx = VisualTestContext::from_window(*rig.window.deref(), cx);
    // The first stop is the message box, which the menu key means nothing to: Tab on until a row answers.
    let mut tabs = 0;
    while rig.read(&mut vcx, |r| r.menu.is_none()) {
        assert!(tabs < 12, "no row took the focus");
        vcx.update(|window, cx| window.focus_next(cx));
        vcx.simulate_keystrokes("shift-f10");
        tabs += 1;
    }
    let menu = rig.read(&mut vcx, |r| r.menu.clone());
    assert!(
        matches!(&menu, Some((Target::Path { path, tree: true, .. }, _)) if path == "src"),
        "the first row of the tree is the folder src"
    );
    // The menu takes the keys, and Escape gives the row its focus back; Enter then opens the folder.
    vcx.simulate_keystrokes("escape");
    assert!(rig.read(&mut vcx, |r| r.menu.is_none()));
    press(&mut vcx, "enter");
    rig.idle(&mut vcx);
    assert!(rig.read(&mut vcx, |r| r.files.open.contains("src")));
}

/// A key press is down and up, and a button is clicked on the up, which the keystroke helper does not send.
fn press(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_keystrokes(key);
    vcx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
}

#[gpui_kit::test]
fn the_tabs_of_the_rail_are_reached_with_tab_and_switch_with_enter_or_space(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    rig.show(cx);
    let mut vcx = VisualTestContext::from_window(*rig.window.deref(), cx);
    // The page's tabs are buttons, in the order they are drawn. The stops before them are the message box and its buttons:
    // Tab on, pressing Enter at each, until a press changes the tab. Team is on, so the first change is Tasks.
    let mut stops = 0;
    while rig.read(&mut vcx, |r| r.tab) == Tab::Team {
        assert!(stops < 12, "no tab took the focus");
        vcx.update(|window, cx| window.focus_next(cx));
        press(&mut vcx, "enter");
        stops += 1;
    }
    assert_eq!(rig.read(&mut vcx, |r| r.tab), Tab::Tasks);
    vcx.update(|window, cx| window.focus_next(cx));
    press(&mut vcx, "space");
    assert_eq!(rig.read(&mut vcx, |r| r.tab), Tab::Files);
}

#[gpui_kit::test]
fn a_session_card_is_reached_with_tab_and_focused_with_enter_and_let_go_with_space(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    rig.show(cx);
    let mut vcx = VisualTestContext::from_window(*rig.window.deref(), cx);
    let focus = |rig: &Rig, vcx: &mut VisualTestContext| rig.page.read_with(vcx, |p, _| p.focus().map(str::to_owned));
    // Tab on, pressing Enter at each stop: the message box and the rail's tabs come first, and a tab that took the press
    // is put back, so the card is still there to be reached.
    let mut stops = 0;
    while focus(&rig, &mut vcx).is_none() {
        assert!(stops < 16, "no card took the focus");
        vcx.update(|window, cx| window.focus_next(cx));
        press(&mut vcx, "enter");
        if rig.read(&mut vcx, |r| r.tab) != Tab::Team {
            rig.tab(&mut vcx, Tab::Team);
        }
        stops += 1;
    }
    assert_eq!(focus(&rig, &mut vcx).as_deref(), Some("orchestrator"));
    press(&mut vcx, "space");
    assert_eq!(focus(&rig, &mut vcx), None, "the card is a toggle");
}

#[gpui_kit::test]
fn the_keyboard_reaches_a_changed_file_card_opens_its_menu_and_its_diff(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    std::fs::write(rig.lab.work.join("a.txt"), "one\ntwo\n").unwrap();
    rig.tab(cx, Tab::Git);
    rig.rail(cx, |rail, window, cx| rail.reload(window, cx));
    rig.idle(cx);
    rig.show(cx);
    let mut vcx = VisualTestContext::from_window(*rig.window.deref(), cx);
    // The menu key means nothing to the stops before the card: Tab on until the card answers.
    let mut stops = 0;
    while rig.read(&mut vcx, |r| r.menu.is_none()) {
        assert!(stops < 16, "no card took the focus");
        vcx.update(|window, cx| window.focus_next(cx));
        vcx.simulate_keystrokes("shift-f10");
        stops += 1;
    }
    let menu = rig.read(&mut vcx, |r| r.menu.clone());
    assert!(
        matches!(&menu, Some((Target::Path { path, tree: false, .. }, _)) if path == "a.txt"),
        "the menu of the card of a.txt"
    );
    // Escape gives the card its focus back; Enter then opens its diff.
    vcx.simulate_keystrokes("escape");
    assert!(rig.read(&mut vcx, |r| r.menu.is_none()));
    press(&mut vcx, "enter");
    rig.idle(&mut vcx);
    assert!(rig.read(&mut vcx, |r| r.diffs.open.contains("a.txt")));
}

#[gpui_kit::test]
fn a_file_opens_from_the_tree_and_its_path_goes_into_the_message_or_the_clipboard(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    rig.tab(cx, Tab::Files);
    let names = |rail: &Rail, dir: &str| {
        rail.files
            .dirs
            .get(dir)
            .and_then(|d| d.data.as_ref())
            .map(|l| l.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>())
    };
    assert_eq!(
        rig.read(cx, |r| names(r, "")),
        Some(vec!["src".into(), "a.txt".into(), "b.txt".into()])
    );

    // A folder lists when it opens; a file asks the tab strip for a tab.
    rig.rail(cx, |rail, window, cx| rail.toggle_dir("src".into(), window, cx));
    rig.idle(cx);
    assert_eq!(rig.read(cx, |r| names(r, "src")), Some(vec!["a.ts".into()]));
    rig.rail(cx, |rail, window, cx| {
        rail.act(Act::Open("src/a.ts".into()), window, cx)
    });
    rig.rail(cx, |rail, _, cx| rail.set_viewing(Some("src/a.ts".into()), cx));
    rig.rail(cx, |rail, window, cx| {
        rail.act(Act::Open("src/a.ts".into()), window, cx)
    });
    assert_eq!(*rig.opened.borrow(), ["file src/a.ts", "file src/a.ts"]);
    rig.show(cx);

    // The right-click menu of a file: its path for the message, to copy, to copy whole, and to view.
    let at = point(px(500.), px(300.));
    let row = |n: f32| 300. + 4. + 26. + 32. * n + 16.;
    let open = |rig: &Rig, cx: &mut TestAppContext| {
        let target = Target::Path {
            path: "src/a.ts".into(),
            dir: false,
            tree: true,
        };
        rig.rail(cx, move |rail, _, cx| rail.open_menu(target, at, cx));
        rig.show(cx);
    };
    open(&rig, cx);
    rig.click(cx, 560., row(0.));
    assert_eq!(rig.page_text(cx), "`src/a.ts` ");
    // A file on show covers the message box: the path goes in where the user can see it.
    assert_eq!(rig.opened.borrow_mut().pop().as_deref(), Some("workspace"));
    assert!(rig.read(cx, |r| r.menu.is_none()), "choosing a row closes the menu");

    open(&rig, cx);
    rig.click(cx, 560., row(1.));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("src/a.ts")
    );
    open(&rig, cx);
    rig.click(cx, 560., row(2.));
    let full = crate::tabs::path_menu::full_path(&rig.lab.work.to_string_lossy(), "src/a.ts");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(full));

    // The row below the rule views the file; a press outside the menu only closes it.
    open(&rig, cx);
    rig.click(cx, 560., row(3.) + 9.);
    assert_eq!(rig.opened.borrow().last().map(String::as_str), Some("file src/a.ts"));
    assert_eq!(rig.opened.borrow().len(), 3);
    open(&rig, cx);
    rig.click(cx, 100., 100.);
    assert!(rig.read(cx, |r| r.menu.is_none()));
    assert_eq!(rig.opened.borrow().len(), 3);

    // A folder is put in the message with its slash, and has nothing to view.
    let folder = Target::Path {
        path: "src".into(),
        dir: true,
        tree: true,
    };
    rig.rail(cx, move |rail, _, cx| rail.open_menu(folder, at, cx));
    rig.show(cx);
    rig.click(cx, 560., row(0.));
    assert!(
        rig.page_text(cx).trim_end().ends_with("`src/`"),
        "{}",
        rig.page_text(cx)
    );
}

#[gpui_kit::test]
fn changes_show_who_made_them_with_their_diff_and_a_baseline_that_moves(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    // The baseline is taken at the first turn: what changes after it, while no session runs, is nobody's.
    backend::send(&rig.lab.env, &rig.id, "orchestrator", "hello", None, false).unwrap();
    rig.lab.settle(&rig.id);
    // A read now gives the turn's own session what it changed; the next one finds the folder as it was left.
    rig.rail(cx, |rail, window, cx| rail.reload(window, cx));
    rig.idle(cx);
    std::fs::write(rig.lab.work.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(rig.lab.work.join("new.txt"), "fresh\n").unwrap();
    std::fs::remove_file(rig.lab.work.join("b.txt")).unwrap();
    git(&rig.lab.work, &["add", "a.txt"]);
    std::fs::write(rig.lab.work.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    rig.tab(cx, Tab::Git);
    rig.rail(cx, |rail, window, cx| rail.reload(window, cx));
    rig.idle(cx);
    rig.show(cx);

    let files = rig.files(cx);
    let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, ["a.txt", "b.txt", "new.txt"]);
    assert!(
        files.iter().all(|(_, by)| by.as_deref() == Some(&[][..])),
        "outside the team: {files:?}"
    );
    let changes = rig.read(cx, |r| r.changes().cloned()).unwrap();
    assert_eq!(changes.state, RepoState::Ok);
    let a = changes.files.iter().find(|f| f.path == "a.txt").unwrap();
    assert!(a.staged && a.unstaged, "staged one line, then edited it");

    // Opening a file reads its diff, split in the layers it has; closing it keeps the data for the next time.
    rig.rail(cx, |rail, window, cx| rail.toggle_diff("a.txt".into(), window, cx));
    rig.idle(cx);
    let diff = rig
        .read(cx, |r| r.diffs.files.get("a.txt").and_then(|d| d.data.clone()))
        .expect("the diff is read");
    assert!(diff.parts.iter().any(|p| p.text.contains("+two")), "{diff:?}");
    assert!(rig.read(cx, |r| r.diffs.open.contains("a.txt")));
    rig.show(cx);
    rig.rail(cx, |rail, window, cx| rail.toggle_diff("a.txt".into(), window, cx));
    assert!(rig.read(cx, |r| r.diffs.open.is_empty()));

    // "Mark all as seen" moves the baseline to now: everything is "before" the team from here on.
    rig.rail(cx, |rail, window, cx| rail.mark_seen(window, cx));
    rig.until(cx, "the baseline to move", |r| {
        r.changes()
            .is_some_and(|c| !c.files.is_empty() && c.files.iter().all(|f| f.by.is_none()))
    });
    rig.show(cx);
}

#[gpui_kit::test]
fn every_git_operation_goes_through_the_rail(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    let work = rig.lab.work.clone();
    let write = |name: &str, text: &str| std::fs::write(work.join(name), text).unwrap();
    rig.tab(cx, Tab::Git);
    let overview = rig.read(cx, |r| r.git.overview.data.clone()).expect("git is read");
    assert_eq!(overview.branch.as_deref(), Some("main"));
    rig.show(cx);

    // Staging, one file and all, and taking it back.
    write("a.txt", "one\nedited\n");
    write("c.txt", "new\n");
    rig.idle(cx);
    assert_eq!(
        rig.op(
            cx,
            GitOp::Stage {
                paths: vec!["a.txt".into()]
            }
        ),
        None
    );
    assert_eq!(git(&work, &["diff", "--cached", "--name-only"]), "a.txt");
    assert_eq!(
        rig.op(
            cx,
            GitOp::Unstage {
                paths: vec!["a.txt".into()]
            }
        ),
        None
    );
    assert_eq!(git(&work, &["diff", "--cached", "--name-only"]), "");
    rig.op(cx, GitOp::StageAll);
    assert_eq!(git(&work, &["diff", "--cached", "--name-only"]), "a.txt\nc.txt");
    rig.op(cx, GitOp::UnstageAll);
    assert_eq!(git(&work, &["diff", "--cached", "--name-only"]), "");

    // Commit from the message box, which empties after it, then amend with a new message.
    rig.rail(cx, |rail, window, cx| {
        rail.git.message.update(cx, |m, cx| m.set_value("third", window, cx));
        rail.commit(window, cx);
    });
    rig.idle(cx);
    assert_eq!(git(&work, &["log", "-1", "--format=%s"]), "third");
    assert_eq!(git(&work, &["rev-list", "--count", "HEAD"]), "3");
    assert_eq!(
        rig.text(cx, |r, cx| r.git.message.read(cx).value().to_string()),
        "",
        "the box is empty after a commit"
    );
    rig.rail(cx, |rail, window, cx| {
        rail.git.amend = true;
        rail.git
            .message
            .update(cx, |m, cx| m.set_value("third, amended", window, cx));
        rail.commit(window, cx);
    });
    rig.idle(cx);
    assert_eq!(git(&work, &["log", "-1", "--format=%s"]), "third, amended");
    assert_eq!(git(&work, &["rev-list", "--count", "HEAD"]), "3");
    assert!(!rig.read(cx, |r| r.git.amend));

    // Branches: make one and go to it, commit there, come back and merge it, rename it, delete it.
    let branch = |name: &str| GitOp::Branch {
        name: name.into(),
        from: None,
        switch: Some(true),
    };
    rig.op(cx, branch("feat"));
    assert_eq!(git(&work, &["branch", "--show-current"]), "feat");
    write("a.txt", "one\nfeat\n");
    rig.op(
        cx,
        GitOp::Commit {
            message: "feat work".into(),
            amend: None,
            all: Some(true),
        },
    );
    rig.op(cx, GitOp::Switch { branch: "main".into() });
    assert_eq!(git(&work, &["branch", "--show-current"]), "main");
    rig.op(cx, GitOp::Merge { branch: "feat".into() });
    assert_eq!(git(&work, &["log", "-1", "--format=%s"]), "feat work");
    rig.op(
        cx,
        GitOp::RenameBranch {
            branch: "feat".into(),
            name: "feature".into(),
        },
    );
    assert_eq!(git(&work, &["branch", "--list", "feature"]), "feature");
    rig.op(
        cx,
        GitOp::DeleteBranch {
            branch: "feature".into(),
            force: None,
        },
    );
    assert_eq!(git(&work, &["branch", "--list", "feature"]), "");

    // A branch with work that is not merged is refused, and git's refusal leads to a second question.
    git(&work, &["switch", "-q", "-c", "wip"]);
    write("wip.txt", "x\n");
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "wip"]);
    git(&work, &["switch", "-q", "main"]);
    let refused = rig.op(
        cx,
        GitOp::DeleteBranch {
            branch: "wip".into(),
            force: None,
        },
    );
    assert!(refused.is_some_and(|e| e.contains("-D")));
    assert!(
        rig.read(cx, |r| r.dialogs.ask.is_some()),
        "the rail asks whether to delete it anyway"
    );
    rig.show(cx);
    rig.rail(cx, |rail, window, cx| rail.answer(Some(String::new()), window, cx));
    rig.idle(cx);
    assert_eq!(git(&work, &["branch", "--list", "wip"]), "");

    // Discarding goes back to what was committed.
    write("a.txt", "scribble\n");
    rig.idle(cx);
    rig.op(
        cx,
        GitOp::Discard {
            paths: vec!["a.txt".into()],
        },
    );
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "one\nfeat\n");

    // Stash: park the work, bring it back and keep it, bring it back and drop it, and drop one that was never used.
    write("a.txt", "parked\n");
    rig.op(
        cx,
        GitOp::Stash {
            message: Some("park".into()),
        },
    );
    assert!(git(&work, &["stash", "list"]).contains("park"));
    assert_eq!(git(&work, &["status", "--porcelain", "--untracked-files=no"]), "");
    rig.op(
        cx,
        GitOp::StashApply {
            r#ref: "stash@{0}".into(),
        },
    );
    assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "parked\n");
    assert_eq!(
        git(&work, &["stash", "list"]).lines().count(),
        1,
        "apply keeps the stash"
    );
    rig.op(
        cx,
        GitOp::Discard {
            paths: vec!["a.txt".into()],
        },
    );
    rig.op(
        cx,
        GitOp::StashPop {
            r#ref: "stash@{0}".into(),
        },
    );
    assert_eq!(git(&work, &["stash", "list"]), "", "pop drops it");
    rig.op(cx, GitOp::Stash { message: None });
    rig.op(
        cx,
        GitOp::StashDrop {
            r#ref: "stash@{0}".into(),
        },
    );
    assert_eq!(git(&work, &["stash", "list"]), "");
    assert_eq!(git(&work, &["status", "--porcelain", "--untracked-files=no"]), "");

    // Revert makes a commit of its own, and the history list follows.
    let head = git(&work, &["rev-parse", "HEAD"]);
    rig.op(cx, GitOp::Revert { sha: head });
    assert!(git(&work, &["log", "-1", "--format=%s"]).starts_with("Revert"));
    rig.until(cx, "the history to list the revert", |r| {
        r.git
            .overview
            .data
            .as_ref()
            .is_some_and(|o| o.log.first().is_some_and(|c| c.subject.starts_with("Revert")))
    });
    rig.show(cx);

    // Push, fetch and pull against the remote beside the folder, which another clone moves.
    assert_eq!(rig.op(cx, GitOp::Push), None);
    assert_eq!(
        git(&work, &["rev-parse", "HEAD"]),
        git(&work, &["rev-parse", "origin/main"])
    );
    let other = work.parent().unwrap().join("other");
    git(
        work.parent().unwrap(),
        &[
            "clone",
            "-q",
            work.parent().unwrap().join("origin.git").to_str().unwrap(),
            "other",
        ],
    );
    std::fs::write(other.join("remote.txt"), "from afar\n").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-q", "-m", "from afar"]);
    git(&other, &["push", "-q", "origin", "main"]);
    assert_eq!(rig.op(cx, GitOp::Fetch), None);
    assert_ne!(
        git(&work, &["rev-parse", "HEAD"]),
        git(&work, &["rev-parse", "origin/main"])
    );
    assert_eq!(rig.op(cx, GitOp::Pull), None);
    assert_eq!(
        git(&work, &["rev-parse", "HEAD"]),
        git(&work, &["rev-parse", "origin/main"])
    );

    // A merge that conflicts leaves the folder half way: the files read again, and the merge can be given up.
    git(&work, &["switch", "-q", "-c", "other-side"]);
    write("a.txt", "theirs\n");
    git(&work, &["commit", "-q", "-am", "theirs"]);
    git(&work, &["switch", "-q", "main"]);
    write("a.txt", "ours\n");
    git(&work, &["commit", "-q", "-am", "ours"]);
    assert!(
        rig.op(
            cx,
            GitOp::Merge {
                branch: "other-side".into()
            }
        )
        .is_some()
    );
    assert!(work.join(".git").join("MERGE_HEAD").exists());
    rig.until(cx, "the conflict to show", |r| {
        r.changes()
            .is_some_and(|c| c.files.iter().any(|f| f.conflict == Some(true)))
    });
    rig.show(cx);
    assert_eq!(rig.op(cx, GitOp::AbortMerge), None);
    assert!(!work.join(".git").join("MERGE_HEAD").exists());
    rig.until(cx, "the conflict to go", |r| {
        r.changes().is_some_and(|c| c.files.is_empty())
    });
}

#[gpui_kit::test]
fn a_folder_without_a_repository_can_be_given_one(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), |work| {
        std::fs::write(work.join("a.txt"), "one\n").unwrap()
    });
    rig.tab(cx, Tab::Git);
    assert_eq!(
        rig.read(cx, |r| r.git.overview.data.as_ref().map(|o| o.state)),
        Some(RepoState::Norepo)
    );
    rig.show(cx);
    assert_eq!(rig.op(cx, GitOp::Init), None);
    assert!(rig.lab.work.join(".git").exists());
    assert_eq!(
        rig.read(cx, |r| r.git.overview.data.as_ref().map(|o| o.state)),
        Some(RepoState::Ok)
    );
    rig.show(cx);
}

#[gpui_kit::test]
fn the_branch_dialog_and_a_commit_are_worked_from_the_rail(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    let work = rig.lab.work.clone();
    rig.tab(cx, Tab::Git);
    git(&work, &["branch", "side"]);
    rig.op(cx, GitOp::Fetch);

    // The dialog lists the branches, local and remote, and each button is one of the operations above.
    rig.rail(cx, |rail, window, cx| rail.open_branches(window, cx));
    rig.show(cx);
    let dialog = rig
        .read(cx, |r| r.dialogs.branches.clone())
        .expect("the dialog is open");
    let emit = |rig: &Rig, cx: &mut TestAppContext, event: BranchEvent| {
        dialog.update(cx, |_, cx| cx.emit(event));
        rig.idle(cx);
        cx.run_until_parked();
    };
    emit(&rig, cx, BranchEvent::Create("made".into()));
    assert_eq!(git(&work, &["branch", "--show-current"]), "made");
    emit(&rig, cx, BranchEvent::Switch("main".into()));
    assert_eq!(git(&work, &["branch", "--show-current"]), "main");

    // Merging and deleting ask first; renaming asks for the new name, and nothing typed leaves it as it is.
    emit(&rig, cx, BranchEvent::Merge("side".into()));
    assert!(rig.read(cx, |r| r.dialogs.ask.is_some()));
    rig.show(cx);
    rig.rail(cx, |rail, window, cx| rail.answer(Some(String::new()), window, cx));
    rig.idle(cx);
    emit(&rig, cx, BranchEvent::Rename("side".into()));
    rig.rail(cx, |rail, window, cx| rail.answer(Some("renamed".into()), window, cx));
    rig.idle(cx);
    assert_eq!(git(&work, &["branch", "--list", "renamed"]), "renamed");
    emit(&rig, cx, BranchEvent::Delete("renamed".into()));
    rig.rail(cx, |rail, window, cx| rail.answer(None, window, cx));
    assert_eq!(git(&work, &["branch", "--list", "renamed"]), "renamed", "a no keeps it");
    emit(&rig, cx, BranchEvent::Delete("renamed".into()));
    rig.rail(cx, |rail, window, cx| rail.answer(Some(String::new()), window, cx));
    rig.idle(cx);
    assert_eq!(git(&work, &["branch", "--list", "renamed"]), "");
    rig.show(cx);
    emit(&rig, cx, BranchEvent::Close);
    assert!(rig.read(cx, |r| r.dialogs.branches.is_none()));

    // A commit of the history opens in a dialog of its own, with its patch.
    let sha = git(&work, &["rev-parse", "HEAD"]);
    rig.rail(cx, |rail, window, cx| {
        rail.open_show(sha.clone(), "second".into(), window, cx)
    });
    let show = rig
        .read(cx, |r| r.dialogs.show.clone())
        .expect("the commit dialog is open");
    pump(cx, "the patch", |cx| show.read_with(cx, |d, _| !d.patch().pending()));
    show.read_with(cx, |d, _| {
        let patch = d.patch().data.as_ref().expect("a patch");
        assert!(
            patch.text.contains("second") && patch.text.contains("b.txt"),
            "{}",
            patch.text
        );
    });
    rig.show(cx);

    // The right-click menu of a commit: its short hash for the message, its full one to copy, a branch from it, a revert.
    let (short, subject) = (sha[..7].to_owned(), "second".to_owned());
    let at = point(px(500.), px(300.));
    let row = |n: f32| 300. + 4. + 26. + 32. * n + 16. + if n >= 2. { 9. } else { 0. };
    let open = |rig: &Rig, cx: &mut TestAppContext| {
        let target = Target::Commit {
            sha: sha.clone(),
            short: short.clone(),
            subject: subject.clone(),
        };
        rig.rail(cx, move |rail, _, cx| rail.open_menu(target, at, cx));
        rig.show(cx);
    };
    open(&rig, cx);
    rig.click(cx, 560., row(0.));
    assert!(rig.page_text(cx).contains(&format!("`{short}`")));
    open(&rig, cx);
    rig.click(cx, 560., row(1.));
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(sha.clone()));
    open(&rig, cx);
    rig.click(cx, 560., row(2.));
    assert!(
        rig.read(cx, |r| r.dialogs.ask.is_some()),
        "a branch from here asks for a name"
    );
    rig.show(cx);
    rig.rail(cx, |rail, window, cx| rail.answer(Some("from-here".into()), window, cx));
    rig.idle(cx);
    assert_eq!(git(&work, &["branch", "--show-current"]), "from-here");
    git(&work, &["switch", "-q", "main"]);
    rig.idle(cx);
    open(&rig, cx);
    rig.click(cx, 560., row(3.));
    assert!(rig.read(cx, |r| r.dialogs.ask.is_some()), "a revert asks first");
    rig.rail(cx, |rail, window, cx| rail.answer(Some(String::new()), window, cx));
    rig.idle(cx);
    assert!(git(&work, &["log", "-1", "--format=%s"]).starts_with("Revert"));
}

#[gpui_kit::test]
fn a_branch_named_while_git_works_waits_for_it(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    rig.tab(cx, Tab::Git);
    rig.rail(cx, |rail, window, cx| {
        rail.run_op(GitOp::Fetch, window, cx);
        rail.open_branches(window, cx);
    });
    cx.run_until_parked();
    cx.update_window(rig.window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(*rig.window.deref(), cx).into_mut();
    vcx.simulate_input("made");
    vcx.simulate_keystrokes("enter");
    assert!(
        rig.read(vcx, |r| r.git.pending.is_some()),
        "the fetch is still under way"
    );
    rig.idle(vcx);
    vcx.simulate_keystrokes("enter");
    rig.idle(vcx);
    assert_eq!(git(&rig.lab.work, &["branch", "--show-current"]), "made");
}

#[gpui_kit::test]
fn a_patch_shown_in_part_says_so(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, json!([]), repo);
    std::fs::write(rig.lab.work.join("a.txt"), "line\n".repeat(LINES + 500)).unwrap();
    rig.tab(cx, Tab::Git);
    rig.rail(cx, |rail, window, cx| rail.reload(window, cx));
    rig.idle(cx);
    rig.rail(cx, |rail, window, cx| rail.toggle_diff("a.txt".into(), window, cx));
    rig.idle(cx);
    rig.show(cx);
    let drawn = |cx: &mut TestAppContext, selector| {
        VisualTestContext::from_window(*rig.window.deref(), cx)
            .into_mut()
            .debug_bounds(selector)
            .is_some()
    };
    assert!(drawn(cx, "diff-cut"));

    git(&rig.lab.work, &["commit", "-qam", "long"]);
    let sha = git(&rig.lab.work, &["rev-parse", "HEAD"]);
    rig.rail(cx, |rail, window, cx| rail.open_show(sha, "long".into(), window, cx));
    let show = rig.read(cx, |r| r.dialogs.show.clone()).unwrap();
    pump(cx, "the patch", |cx| show.read_with(cx, |d, _| !d.patch().pending()));
    rig.show(cx);
    // The note is at the end of the patch.
    VisualTestContext::from_window(*rig.window.deref(), cx)
        .into_mut()
        .simulate_event(ScrollEvent {
            position: point(px(900.), px(500.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-1e6))),
            ..Default::default()
        });
    rig.show(cx);
    assert!(drawn(cx, "patch-cut"));
}

#[test]
fn an_answer_to_a_read_from_before_a_reset_is_dropped() {
    let mut files = Loaded::default();
    let late = files.start();
    // The workspace moved to another folder.
    files = Loaded::default();
    let now = files.start();
    assert!(!files.finish(late, Ok("old")) && files.data.is_none());
    assert!(files.finish(now, Ok("new")));
}

#[test]
fn rail_keys_are_in_both_languages() {
    // Every key the rail names, not only those it asks `ui.t` for: a menu or a dialog button names its text by key too.
    use fstack_core::{Locale, translate};
    let sources = [
        include_str!("board.rs"),
        include_str!("changes.rs"),
        include_str!("dialogs.rs"),
        include_str!("files.rs"),
        include_str!("git.rs"),
        include_str!("mod.rs"),
        include_str!("team.rs"),
    ];
    let mut checked = 0;
    for source in sources {
        let code = source.split("#[cfg(test)]").next().unwrap();
        for part in code.split('"').skip(1).step_by(2) {
            let known = [
                "rail.", "git.", "files.", "tree.", "path.", "board.", "task.", "common.",
            ];
            if known.iter().any(|k| part.starts_with(k)) && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
            {
                for locale in [Locale::En, Locale::Th] {
                    assert_ne!(translate(locale, part, None), part, "{part} has no text in {locale:?}");
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 40, "only {checked} keys found: the scan lost its way");
}
