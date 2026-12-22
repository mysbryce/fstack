//! `components/common/update-notice.tsx`: a slim bar at the top of the window when a newer release is out, the release's
//! notes, and the steps of an update while it runs. The check and the update are the updater crate's (`backend::update_*`).

use crate::backend::{self, Env};
use crate::prefs;
use crate::ui::{BtnSize, Button, Dialog, ScrollY, Size, Tip as _, Tw, Ui, Variant, icon, on_answer, title_bar};
use crate::workspace::md;
use fstack_core::translate;
use fstack_updater::{Applied, Info, Phase, UpdateError};
use gpui_kit::*;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

const DAY: Duration = Duration::from_secs(24 * 3600);
/// How often the running update's step is read.
const LOOK: Duration = Duration::from_millis(100);
/// The steps of an update, in the order it runs them.
const STEPS: [Phase; 4] = [Phase::Download, Phase::Verify, Phase::Swap, Phase::Restart];

/// An update that is in place on disk and waits for the program to end: `restart` starts the new one once the runtime
/// is saved and stopped, which only the end of the last window does (`windows_gone`). What it holds is the start itself,
/// which ends the program when it works and answers only when it does not.
struct Restart(Option<Box<dyn FnOnce() -> UpdateError>>);

impl Global for Restart {}

/// Starts the new program when an update is waiting, and returns only when it could not start, with the old files back.
/// Call it once the runtime is shut down.
pub fn restart(cx: &mut App) -> Option<UpdateError> {
    cx.has_global::<Restart>()
        .then(|| cx.remove_global::<Restart>().0)
        .flatten()
        .map(|start| start())
}

/// Opens a window that says why the program, or the new one after an update, did not start, for the user who sees nothing
/// else. `title` is a locale key. Closing the window ends the program.
pub fn report(
    title: &'static str,
    message: String,
    cx: &mut App,
) -> Task<Result<(AnyWindowHandle, Entity<RestartFailed>)>> {
    let options = WindowOptions {
        titlebar: Some(crate::ui::titlebar_options("fstack")),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(560.), px(320.)),
            cx,
        ))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        let run = cx.new(|_| Run {
            title,
            ..Run::at("", State::Failed(message))
        });
        cx.new(|cx| {
            cx.subscribe_in(&run, window, |_, _, _: &Closed, window, _| window.remove_window())
                .detach();
            RestartFailed { run }
        })
    })
}

/// The window of `report`: the dialog of a failed update, alone on the page's background.
pub struct RestartFailed {
    run: Entity<Run>,
}

impl Render for RestartFailed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme::apply(prefs::get(cx).theme, window, cx);
        window.set_rem_size(px(prefs::get(cx).text_size.px()));
        let ui = Ui::new(window, cx);
        let name = div()
            .flex()
            .items_center()
            .px(ui.r(1.))
            .text(&ui, Size::Sm)
            .child("fstack")
            .into_any_element();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(ui.tk.background)
            .text_color(ui.tk.foreground)
            .font_family(crate::fonts::sans(ui.rem))
            .font_features(crate::fonts::features())
            .text_size(px(ui.rem))
            .line_height(relative(1.6))
            .child(title_bar(&ui, [name], window))
            .child(div().relative().flex_1().min_h_0().child(self.run.clone()))
    }
}

/// The notes of the release a snapshot shows.
const SAMPLE_NOTES: &str = "## What's new\n\n- The window title and the taskbar count what needs you.\n- Notifications name the workspace and the reason, never a message.\n- `fstack update --check` prints what the notice shows.\n\nSee the [guide](https://github.com/mysbryce/fstack) for the rest.";

/// Fired by a dialog when it is done.
struct Closed;

/// Fired when an update is in place: the window has to close for the new program to start.
pub struct Ready;

impl EventEmitter<Ready> for UpdateNotice {}

pub struct UpdateNotice {
    env: Env,
    info: Option<Info>,
    /// The checks have begun (`watch`): a snapshot or a test never asks.
    watching: bool,
    asking: bool,
    notes: Option<Entity<Notes>>,
    run: Option<Entity<Run>>,
}

impl UpdateNotice {
    pub fn new(env: Env) -> Self {
        UpdateNotice {
            env,
            info: None,
            watching: false,
            asking: false,
            notes: None,
            run: None,
        }
    }

    /// Asks when the window opens and once a day while it stays open, as the page does.
    pub fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watching = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                if this
                    .update_in(cx, |notice, window, cx| notice.check(window, cx))
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(DAY).await;
            }
        })
        .detach();
    }

    /// Asks for the newest release, off the UI thread, while the preference is on: with it off fstack asks nothing.
    pub fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = prefs::get(cx);
        if !prefs.updates || self.asking {
            return;
        }
        self.asking = true;
        on_answer(
            backend::update_info(&self.env, prefs.locale),
            window,
            cx,
            |this, info, _, cx| {
                (this.asking, this.info) = (false, Some(info));
                cx.notify();
            },
        );
    }

    /// Puts a release in the bar without asking, for a snapshot of it.
    pub fn show(&mut self, info: Info, cx: &mut Context<Self>) {
        self.info = Some(info);
        cx.notify();
    }

    /// Opens the release's notes.
    pub fn open_notes(&mut self, cx: &mut Context<Self>) {
        let Some(info) = &self.info else { return };
        let notes = cx.new(|_| Notes {
            version: info.latest.clone().unwrap_or_default(),
            notes: info.notes.clone(),
            url: info.url.clone(),
        });
        cx.subscribe(&notes, |this, _, _: &Closed, cx| {
            this.notes = None;
            cx.notify();
        })
        .detach();
        self.notes = Some(notes);
        cx.notify();
    }

    /// Starts the update and shows its steps: it runs on a thread of its own, and the dialog follows its step until it
    /// answers.
    pub fn update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let version = self.info.as_ref().and_then(|i| i.latest.clone()).unwrap_or_default();
        let (answer, env) = (backend::update_apply(&self.env), self.env.clone());
        self.mount(Run::at(&version, State::Going(Phase::Download)), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = loop {
                match answer.poll() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => {}
                }
                if let Some(phase) = backend::update_phase(&env) {
                    this.update(cx, |notice, cx| {
                        if let Some(run) = &notice.run {
                            run.update(cx, |run, cx| run.set(State::Going(phase), cx));
                        }
                    })
                    .ok();
                }
                cx.background_executor().timer(LOOK).await;
            };
            this.update(cx, |notice, cx| {
                if let Some(run) = notice.run.clone() {
                    run.update(cx, |run, cx| run.done(result, cx));
                }
                if cx.has_global::<Restart>() {
                    cx.emit(Ready);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Puts the notice in the state the snapshot tool `step` names (`update-bar`, `-busy`, `-notes`, `-run`, `-failed`).
    pub fn script(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        let locale = prefs::get(cx).locale;
        let can_update = step != "update-busy";
        let reason = if can_update {
            String::new()
        } else {
            translate(locale, "err.updateBusy", None)
        };
        self.show(
            Info {
                current: "0.1.0".into(),
                latest: Some("0.2.0".into()),
                available: true,
                notes: SAMPLE_NOTES.into(),
                url: "https://github.com/mysbryce/fstack/releases/tag/v0.2.0".into(),
                can_update,
                reason,
                phase: None,
            },
            cx,
        );
        match step {
            "update-notes" => self.open_notes(cx),
            "update-run" => self.mount(Run::at("0.2.0", State::Going(Phase::Swap)), window, cx),
            "update-failed" => {
                let why = translate(locale, "err.updateChecksum", None);
                self.mount(Run::at("0.2.0", State::Failed(why)), window, cx);
            }
            _ => {}
        }
    }

    fn mount(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        let run = cx.new(|_| run);
        cx.subscribe_in(&run, window, |this, _, _: &Closed, window, cx| {
            this.run = None;
            // A failed update says why it could not go: the check is read again, as the page's is when this closes.
            this.check(window, cx);
            cx.notify();
        })
        .detach();
        self.run = Some(run);
    }

    /// Takes the steps off the window, for edits to be saved before the restart. The bar then offers no second update.
    pub fn wait(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run = None;
        self.check(window, cx);
        cx.notify();
    }

    /// The release the bar speaks of, when it shows: newer than this program, and not one the user hid.
    pub fn shown<'a>(&'a self, prefs: &prefs::Prefs) -> Option<(&'a Info, &'a str)> {
        let info = self.info.as_ref()?;
        let latest = info.latest.as_deref()?;
        (prefs.updates && info.available && latest != prefs.dismissed_update).then_some((info, latest))
    }

    /// The notes and the running update, to be drawn over the whole window.
    pub fn overlays(&self) -> Vec<AnyView> {
        let notes = self.notes.iter().map(|n| n.clone().into());
        notes.chain(self.run.iter().map(|r| r.clone().into())).collect()
    }
}

impl Render for UpdateNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Switched on while the app runs: the first answer comes now.
        if self.watching && self.info.is_none() {
            self.check(window, cx);
        }
        let prefs = prefs::get(cx).clone();
        let Some((info, latest)) = self.shown(&prefs) else {
            return div().into_any_element();
        };
        let (latest, info) = (latest.to_owned(), info.clone());
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        // `py-1.5` around a 1.75rem button, and the line under them.
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui.r(0.75))
            .px(ui.r(1.))
            .min_h(ui.steps().next(2.5) + px(1.))
            .border_b_1()
            .border_color(tk.border)
            .bg(tk.muted)
            .text(&ui, Size::Sm)
            .child(icon("circle-arrow-up", ui.r(1.), tk.foreground))
            .child(
                div()
                    .flex_none()
                    .medium()
                    .child(ui.tp("update.out", &[("version", latest.clone().into())])),
            )
            .child(
                // The page's link button: primary text, underlined under the pointer.
                div()
                    .id("update-notes")
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(ui.r(1.75))
                    .px(ui.r(0.25))
                    .rounded(ui.radius(0.8).min(px(12.)))
                    .text(&ui, Size::Rem(0.8))
                    .medium()
                    .text_color(tk.primary)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(cx.listener(|this, _, _, cx| this.open_notes(cx)))
                    .child(ui.t("update.notes")),
            )
            .child(if info.can_update {
                Button::new("update-go", &ui)
                    .size(BtnSize::Sm)
                    .pill()
                    .px(0.75)
                    .on_click(cx.listener(|this, _, window, cx| this.update(window, cx)))
                    .child(ui.t("update.go"))
                    .into_any_element()
            } else {
                div()
                    .id("update-reason")
                    .min_w_0()
                    .truncate()
                    .text(&ui, Size::Xs)
                    .text_color(tk.muted_foreground)
                    .tip(info.reason.clone())
                    .child(info.reason.clone())
                    .into_any_element()
            })
            .child(
                div().ml_auto().flex_none().child(
                    Button::new("update-dismiss", &ui)
                        .variant(Variant::Ghost)
                        .size(BtnSize::IconSm)
                        .on_click(move |_, _, cx| prefs::update(cx, |p| p.dismissed_update = latest.clone()))
                        .child(icon("x", ui.r(1.), tk.foreground)),
                ),
            )
            .into_any_element()
    }
}

/// `Notes`: the release notes as Markdown, and the link to the release.
struct Notes {
    version: String,
    notes: String,
    url: String,
}

impl EventEmitter<Closed> for Notes {}

impl Render for Notes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let height = ui.height;
        let this = cx.entity();
        let url = self.url.clone();
        let body = if self.notes.trim().is_empty() {
            div()
                .text(&ui, Size::Sm)
                .text_color(tk.muted_foreground)
                .child(ui.t("update.notesEmpty"))
        } else {
            md(&ui, "update-notes-md", &self.notes)
        };
        Dialog::new(&ui, "update-notes", move |_, cx| {
            this.update(cx, |_, cx| cx.emit(Closed));
        })
        .max_w(42.)
        .child(title(
            &ui,
            ui.tp("update.notesTitle", &[("version", self.version.clone().into())]),
        ))
        .child(
            // `max-h-[60vh] overflow-y-auto pr-1`
            div()
                .max_h(px(height * 0.6))
                .pr(ui.r(0.25))
                .child(ScrollY::new(&ui, "update-notes-scroll", body)),
        )
        .child(
            div()
                .id("update-release")
                .self_start()
                .text(&ui, Size::Sm)
                .underline()
                .cursor_pointer()
                .hover(move |s| s.text_color(tk.muted_foreground))
                .on_click(move |_, _, cx| cx.open_url(&url))
                .child(ui.t("update.release")),
        )
    }
}

/// `DialogTitle` at `text-lg`.
fn title(ui: &Ui, text: SharedString) -> Div {
    div().text(ui, Size::Lg).medium().child(text)
}

/// Where a running update is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Going(Phase),
    Failed(String),
}

/// `UpdateRun`: the steps of the running update, ticked as they pass, or why it stopped.
pub struct Run {
    /// The locale key of the title once it failed.
    title: &'static str,
    version: String,
    state: State,
}

impl EventEmitter<Closed> for Run {}

impl Run {
    fn at(version: &str, state: State) -> Run {
        Run {
            title: "update.failed",
            version: version.to_owned(),
            state,
        }
    }

    fn set(&mut self, state: State, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }

    /// The answer: on success the new files are in place, and the shell closes the window (`Ready`) so that the program can
    /// save, stop and start the new one.
    fn done(&mut self, result: Result<Applied, UpdateError>, cx: &mut Context<Self>) {
        match result {
            Ok(applied) => {
                self.state = State::Going(Phase::Restart);
                let args: Vec<String> = std::env::args().skip(1).collect();
                cx.set_global(Restart(Some(Box::new(move || match applied.restart(&args) {
                    Err(err) => err,
                    Ok(never) => match never {},
                }))));
            }
            Err(err) => self.state = State::Failed(err.message(prefs::get(cx).locale)),
        }
        cx.notify();
    }

    /// What the dialog lists for each step: done, current, or still to come.
    fn mark(&self, step: usize) -> Mark {
        let at = match &self.state {
            State::Going(phase) => STEPS.iter().position(|p| p == phase).unwrap_or(0),
            State::Failed(_) => 0,
        };
        match step.cmp(&at) {
            std::cmp::Ordering::Less => Mark::Done,
            std::cmp::Ordering::Equal => Mark::Now,
            std::cmp::Ordering::Greater => Mark::Later,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Mark {
    Done,
    Now,
    Later,
}

impl Render for Run {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let this = cx.entity();
        let failed = matches!(self.state, State::Failed(_));
        // The dialog cannot be closed while the update runs, but when it failed.
        let close = move |_: &mut Window, cx: &mut App| {
            this.update(cx, |run, cx| {
                if matches!(run.state, State::Failed(_)) {
                    cx.emit(Closed);
                }
            })
        };
        let dialog = Dialog::new(&ui, "update-run", close).no_close_button().child(title(
            &ui,
            if failed {
                ui.t(self.title)
            } else {
                ui.tp("update.title", &[("version", self.version.clone().into())])
            },
        ));
        match &self.state {
            State::Failed(message) => dialog
                .child(
                    div()
                        .text(&ui, Size::Sm)
                        .line_height(relative(1.625))
                        .text_color(tk.bad)
                        .child(message.clone()),
                )
                .child(
                    div().flex().justify_end().child(
                        Button::new("update-close", &ui)
                            .variant(Variant::Outline)
                            .pill()
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed)))
                            .child(ui.t("update.close")),
                    ),
                ),
            State::Going(_) => dialog
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui.r(0.5))
                        .children(STEPS.iter().enumerate().map(|(i, phase)| {
                            let mark = self.mark(i);
                            let color = if mark == Mark::Later {
                                tk.muted_foreground
                            } else {
                                tk.foreground
                            };
                            div()
                                .id(SharedString::from(format!("update-step-{i}")))
                                .flex()
                                .items_center()
                                .gap(ui.r(0.625))
                                .text(&ui, Size::Sm)
                                .text_color(color)
                                .child(match mark {
                                    Mark::Done => icon("check", ui.r(1.), color).into_any_element(),
                                    Mark::Now => icon("loader-circle", ui.r(1.), color)
                                        .with_animation(
                                            "update-spin",
                                            Animation::new(Duration::from_secs(1)).repeat(),
                                            |svg, delta| {
                                                svg.with_transformation(Transformation::rotate(percentage(delta)))
                                            },
                                        )
                                        .into_any_element(),
                                    Mark::Later => div()
                                        .flex()
                                        .flex_none()
                                        .size(ui.r(1.))
                                        .items_center()
                                        .justify_center()
                                        .child(div().size(ui.r(0.375)).rounded_full().bg(color).opacity(0.5))
                                        .into_any_element(),
                                })
                                .child(ui.t(phase.key()))
                        })),
                )
                .child(
                    div()
                        .relaxed(&ui)
                        .text_color(tk.muted_foreground)
                        .child(ui.t("update.keepOpenApp")),
                ),
        }
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{Phase, Run, State, UpdateNotice};
    use crate::prefs;
    use crate::testing::{self, Lab, pump};
    use fstack_core::{Locale, translate};
    use fstack_updater::Updater;
    use gpui_kit::{AppContext as _, TestAppContext, WindowHandle};
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A releases server on 127.0.0.1 that answers with release `tag` (the way GitHub's "latest" does) and counts the asks.
    struct Releases {
        url: String,
        asked: Arc<AtomicUsize>,
    }

    impl Releases {
        fn start(tag: &'static str) -> Releases {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let asked = Arc::new(AtomicUsize::new(0));
            let (counted, from) = (asked.clone(), base.clone());
            std::thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let mut head = [0; 1024];
                    let _ = stream.read(&mut head);
                    counted.fetch_add(1, Ordering::SeqCst);
                    let assets: Vec<_> = ["fstack-windows-x64.zip", "fstack-windows-x64.zip.sha256"]
                        .iter()
                        .map(|name| json!({ "name": name, "browser_download_url": format!("{from}/dl/{name}") }))
                        .collect();
                    let body = json!({
                        "tag_name": tag,
                        "body": "## What's new\n\n- Alerts count in the title.",
                        "html_url": format!("https://github.com/mysbryce/fstack/releases/tag/{tag}"),
                        "assets": assets,
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
            });
            Releases {
                url: format!("{base}/latest"),
                asked,
            }
        }

        fn asked(&self) -> usize {
            self.asked.load(Ordering::SeqCst)
        }
    }

    /// The notice over a team on stand-in CLIs, and a program that is version 0.1.0 asking `releases`.
    fn notice(cx: &mut TestAppContext, lab: &Lab, releases: &Releases) -> WindowHandle<UpdateNotice> {
        testing::init(cx);
        let mut env = lab.env.clone();
        env.updater = Arc::new(Updater::with(&releases.url, "0.1.0"));
        let window = cx.add_window(|_, _| UpdateNotice::new(env));
        cx.run_until_parked();
        window
    }

    fn ask(cx: &mut TestAppContext, window: WindowHandle<UpdateNotice>) {
        window
            .update(cx, |notice, window, cx| notice.check(window, cx))
            .unwrap();
        pump(cx, "the answer", |cx| {
            window.read_with(cx, |n, _| n.info.is_some()).unwrap()
        });
    }

    fn shown(cx: &mut TestAppContext, window: WindowHandle<UpdateNotice>) -> Option<String> {
        window
            .read_with(cx, |n, cx| n.shown(prefs::get(cx)).map(|(_, latest)| latest.to_owned()))
            .unwrap()
    }

    #[gpui_kit::test]
    fn a_newer_release_shows_until_it_is_hidden_and_a_newer_one_shows_again(cx: &mut TestAppContext) {
        let (lab, releases) = (Lab::new(json!([])), Releases::start("v9.9.9"));
        let window = notice(cx, &lab, &releases);
        assert_eq!(
            shown(cx, window),
            None,
            "nothing is asked until the window starts asking"
        );
        assert_eq!(releases.asked(), 0);

        ask(cx, window);
        assert_eq!(releases.asked(), 1);
        assert_eq!(shown(cx, window).as_deref(), Some("9.9.9"));
        let info = window.read_with(cx, |n, _| n.info.clone()).unwrap().unwrap();
        assert_eq!(
            (info.current.as_str(), info.notes.as_str()),
            ("0.1.0", "## What's new\n\n- Alerts count in the title.")
        );
        #[cfg(all(windows, target_arch = "x86_64"))]
        assert!(info.can_update, "{}", info.reason);

        // The close button hides this release for good, and the next one comes back.
        cx.update(|cx| prefs::update(cx, |p| p.dismissed_update = "9.9.9".into()));
        assert_eq!(shown(cx, window), None);
        cx.update(|cx| prefs::update(cx, |p| p.dismissed_update = "9.9.8".into()));
        assert_eq!(shown(cx, window).as_deref(), Some("9.9.9"));

        // With the check off, nothing shows and nothing is asked: not even the answer already kept.
        cx.update(|cx| prefs::update(cx, |p| p.updates = false));
        assert_eq!(shown(cx, window), None);
        window
            .update(cx, |notice, window, cx| notice.check(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(releases.asked(), 1);
    }

    #[gpui_kit::test]
    fn the_running_version_is_no_news(cx: &mut TestAppContext) {
        let (lab, releases) = (Lab::new(json!([])), Releases::start("v0.1.0"));
        let window = notice(cx, &lab, &releases);
        ask(cx, window);
        assert_eq!(shown(cx, window), None);
    }

    #[gpui_kit::test]
    fn a_busy_team_refuses_the_update_and_the_bar_says_why(cx: &mut TestAppContext) {
        let rules = json!([{ "for": "claude", "match": ["[from user]\nwork"], "hang": true }]);
        let (lab, releases) = (Lab::new(rules), Releases::start("v9.9.9"));
        let ws = lab.create(json!({}));
        let window = notice(cx, &lab, &releases);
        crate::backend::send(&lab.env, &ws.id, "orchestrator", "work", None, false).unwrap();
        lab.started(0);

        ask(cx, window);
        let reason = translate(Locale::En, "err.updateBusy", None);
        window
            .read_with(cx, |n, _| {
                let info = n.info.as_ref().unwrap();
                assert!(
                    info.available && !info.can_update,
                    "the bar shows the reason, not the button"
                );
                assert_eq!(info.reason, reason);
            })
            .unwrap();
    }

    /// The team starts working after the bar showed its button: pressing it is refused with the same reason, and the
    /// dialog says so instead of the steps. It touches no file: the refusal comes before the first download.
    #[gpui_kit::test]
    fn an_update_pressed_while_the_team_works_is_refused_in_the_dialog(cx: &mut TestAppContext) {
        let rules = json!([{ "for": "claude", "match": ["[from user]\nwork"], "hang": true }]);
        let (lab, releases) = (Lab::new(rules), Releases::start("v9.9.9"));
        let ws = lab.create(json!({}));
        let window = notice(cx, &lab, &releases);
        ask(cx, window);
        crate::backend::send(&lab.env, &ws.id, "orchestrator", "work", None, false).unwrap();
        lab.started(0);

        window
            .update(cx, |notice, window, cx| notice.update(window, cx))
            .unwrap();
        let run = window.read_with(cx, |n, _| n.run.clone().unwrap()).unwrap();
        assert_eq!(run.read_with(cx, |r, _| r.state.clone()), State::Going(Phase::Download));
        pump(cx, "the refusal", |cx| {
            matches!(run.read_with(cx, |r, _| r.state.clone()), State::Failed(_))
        });
        assert_eq!(
            run.read_with(cx, |r, _| r.state.clone()),
            State::Failed(translate(Locale::En, "err.updateBusy", None))
        );

        // Closing it reads the check again (the release is kept for an hour, what stands in the way is not), and the bar
        // now says why instead of offering the button.
        assert!(
            window
                .read_with(cx, |n, _| n.info.as_ref().unwrap().can_update)
                .unwrap()
        );
        run.update(cx, |_, cx| cx.emit(super::Closed));
        cx.run_until_parked();
        window.read_with(cx, |n, _| assert!(n.run.is_none())).unwrap();
        pump(cx, "the check again", |cx| {
            !window
                .read_with(cx, |n, _| n.info.as_ref().unwrap().can_update)
                .unwrap()
        });
    }

    /// A restart that fails after the last window closed: nothing is left to show it, so a window opens that does, and the
    /// program ends only when that one closes. The start itself is a stand-in here, which answers as a failed one does.
    #[gpui_kit::test]
    fn a_restart_that_fails_is_shown_in_a_window_of_its_own(cx: &mut TestAppContext) {
        testing::init(cx);
        let refusal = fstack_updater::UpdateError {
            key: "err.updateRolledBack",
            params: Some(
                [
                    ("step".to_owned(), "restart".into()),
                    ("message".to_owned(), "access denied".into()),
                ]
                .into_iter()
                .collect(),
            ),
        };
        let text = refusal.message(Locale::En);
        assert!(text.contains("access denied"), "{text}");
        // What the failed update left: the last window is gone, and the runtime was stopped already.
        let waiting = refusal.clone();
        cx.update(|cx| cx.set_global(super::Restart(Some(Box::new(move || waiting)))));
        assert_eq!(cx.update(super::restart), Some(refusal.clone()));
        assert_eq!(cx.update(super::restart), None, "it is asked once");

        // The window says what failed, in the dialog of a failed update.
        let task = cx.update(|cx| super::report("update.failed", text.clone(), cx));
        cx.run_until_parked();
        let (_, view) = cx.foreground_executor().block_on(task).unwrap();
        let run = view.read_with(cx, |v, _| v.run.clone());
        assert_eq!(run.read_with(cx, |r, _| r.state.clone()), State::Failed(text));
        cx.update_window(cx.windows()[0], |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(cx.windows().len(), 1);
        // Closing it is the end of the program: with no update waiting `windows_gone` opens nothing.
        cx.update(|cx| cx.set_global(super::Restart(Some(Box::new(move || refusal)))));
        cx.update(|cx| crate::windows_gone(None, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2, "a failed restart opens the window");
        cx.update(|cx| crate::windows_gone(None, cx));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2, "and nothing else once nothing waits");
    }

    #[gpui_kit::test]
    fn the_steps_are_ticked_as_they_pass(cx: &mut TestAppContext) {
        use super::Mark::{Done, Later, Now};
        let _ = cx;
        let marks = |phase| {
            let run = Run::at("9.9.9", State::Going(phase));
            (0..4).map(|i| run.mark(i)).collect::<Vec<_>>()
        };
        assert_eq!(marks(Phase::Download), [Now, Later, Later, Later]);
        assert_eq!(marks(Phase::Swap), [Done, Done, Now, Later]);
        assert_eq!(marks(Phase::Restart), [Done, Done, Done, Now]);
    }
}
