//! `components/rail/git-dialogs.tsx`, and the browser's `confirm` and `prompt` that the rail asks with: the dialogs of
//! the rail, which the page draws over the whole window (`RailDialogs`).

use super::eid;
use super::git::drift;
use super::{Loaded, Rail};
use crate::backend::{self, Answer, Env};
use crate::ui::{
    BtnSize, Button, Dialog, ScrollY, Size, TextField, Tw, Ui, Variant, autofocus, dialog_footer, dialog_header, icon,
    on_answer,
};
use crate::workspace::markdown::Spread;
use fstack_core::{GitBranch, GitOverview, Param};
use fstack_folder::git::Shown;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What the rail asked to be told, and what to do with it.
type Then = Box<dyn FnOnce(&mut Rail, Option<String>, &mut Window, &mut Context<Rail>)>;

#[derive(Default)]
pub struct Dialogs {
    pub branches: Option<Entity<BranchesDialog>>,
    pub show: Option<Entity<ShowDialog>>,
    pub ask: Option<Entity<AskDialog>>,
    then: Option<Then>,
    ask_subscription: Option<Subscription>,
}

/// Draws whichever dialogs the rail has open, over the whole window.
pub struct RailDialogs {
    rail: Entity<Rail>,
    _sub: Subscription,
}

impl RailDialogs {
    pub fn new(rail: &Entity<Rail>, cx: &mut Context<Self>) -> Self {
        RailDialogs {
            rail: rail.clone(),
            _sub: cx.observe(rail, |_, _, cx| cx.notify()),
        }
    }
}

impl Render for RailDialogs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rail = self.rail.read(cx);
        let (branches, show, ask) = (
            rail.dialogs.branches.clone(),
            rail.dialogs.show.clone(),
            rail.dialogs.ask.clone(),
        );
        let any = branches.is_some() || show.is_some() || ask.is_some();
        // Taffy places an absolute child against its parent: with a dialog open this is the whole window.
        div()
            .when(any, |d| d.absolute().inset_0())
            .children(branches)
            .children(show)
            .children(ask)
    }
}

impl Rail {
    pub(super) fn open_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let o = self.git.overview.data.clone();
        let dialog = cx.new(|cx| BranchesDialog::new(o, window, cx));
        cx.subscribe_in(
            &dialog,
            window,
            |rail, _, event: &BranchEvent, window, cx| match event {
                BranchEvent::Close => {
                    rail.dialogs.branches = None;
                    cx.notify();
                }
                BranchEvent::Create(name) => rail.run_op(
                    fstack_core::GitOp::Branch {
                        name: name.clone(),
                        from: None,
                        switch: Some(true),
                    },
                    window,
                    cx,
                ),
                BranchEvent::Switch(branch) => {
                    rail.run_op(fstack_core::GitOp::Switch { branch: branch.clone() }, window, cx)
                }
                BranchEvent::Merge(branch) => {
                    let into = rail
                        .git
                        .overview
                        .data
                        .as_ref()
                        .and_then(|o| o.branch.clone())
                        .unwrap_or_else(|| "HEAD".into());
                    let text = super::translate_with(
                        cx,
                        "git.mergeConfirm",
                        &[
                            ("branch", Param::from(branch.clone())),
                            ("into", Param::from(into.clone())),
                        ],
                    );
                    let branch = branch.clone();
                    rail.confirm(
                        text,
                        "git.mergeOk",
                        move |rail, window, cx| rail.run_op(fstack_core::GitOp::Merge { branch }, window, cx),
                        window,
                        cx,
                    );
                }
                BranchEvent::Rename(branch) => {
                    let text = super::translate_with(cx, "git.renamePrompt", &[("name", Param::from(branch.clone()))]);
                    let from = branch.clone();
                    rail.prompt(
                        text,
                        branch.clone(),
                        "git.rename",
                        move |rail, to, window, cx| {
                            if !to.is_empty() && to != from {
                                rail.run_op(fstack_core::GitOp::RenameBranch { branch: from, name: to }, window, cx);
                            }
                        },
                        window,
                        cx,
                    );
                }
                BranchEvent::Delete(branch) => {
                    let text = super::translate_with(cx, "git.deleteConfirm", &[("name", Param::from(branch.clone()))]);
                    let branch = branch.clone();
                    rail.confirm(
                        text,
                        "git.deleteBranch",
                        move |rail, window, cx| {
                            rail.run_op(fstack_core::GitOp::DeleteBranch { branch, force: None }, window, cx)
                        },
                        window,
                        cx,
                    );
                }
            },
        )
        .detach();
        self.dialogs.branches = Some(dialog);
        // A change to the repository may be under way already, and its buttons wait for it.
        self.show_overview(cx);
        cx.notify();
    }

    pub(super) fn open_show(&mut self, rev: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let (env, id) = (self.env.clone(), self.id.clone());
        let dialog = cx.new(|cx| ShowDialog::new(env, id, rev, title, window, cx));
        cx.subscribe(&dialog, |rail, _, _: &ShowEvent, cx| {
            rail.dialogs.show = None;
            cx.notify();
        })
        .detach();
        self.dialogs.show = Some(dialog);
        cx.notify();
    }

    /// The browser's `confirm`: `ok` is the key of what the button that agrees says.
    pub(super) fn confirm(
        &mut self,
        text: String,
        ok: &'static str,
        then: impl FnOnce(&mut Rail, &mut Window, &mut Context<Rail>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_with(
            text,
            None,
            ok,
            Box::new(move |rail, answer, window, cx| {
                if answer.is_some() {
                    then(rail, window, cx)
                }
            }),
            window,
            cx,
        );
    }

    /// The browser's `prompt`: `then` gets what was typed, and is not called when it was cancelled.
    pub(super) fn prompt(
        &mut self,
        text: String,
        initial: String,
        ok: &'static str,
        then: impl FnOnce(&mut Rail, String, &mut Window, &mut Context<Rail>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_with(
            text,
            Some(initial),
            ok,
            Box::new(move |rail, answer, window, cx| {
                if let Some(text) = answer {
                    then(rail, text, window, cx)
                }
            }),
            window,
            cx,
        );
    }

    fn ask_with(
        &mut self,
        text: String,
        initial: Option<String>,
        ok: &'static str,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| AskDialog::new(text, initial, ok, window, cx));
        self.dialogs.ask_subscription =
            Some(
                cx.subscribe_in(&dialog, window, |rail, _, event: &AskEvent, window, cx| {
                    let AskEvent::Answer(answer) = event;
                    rail.answer(answer.clone(), window, cx);
                }),
            );
        self.dialogs.ask = Some(dialog);
        self.dialogs.then = Some(then);
        cx.notify();
    }

    /// The ask dialog was answered: with the typed text (or `""` for a confirm) or with `None` when it was cancelled.
    pub fn answer(&mut self, answer: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.dialogs.ask = None;
        self.dialogs.ask_subscription = None;
        if let Some(then) = self.dialogs.then.take() {
            then(self, answer, window, cx);
        }
        cx.notify();
    }
}

pub enum AskEvent {
    Answer(Option<String>),
}

/// A question the rail asks: a message, and when it wants text a box for it.
pub struct AskDialog {
    text: String,
    ok: &'static str,
    input: Option<Entity<InputState>>,
    _sub: Option<Subscription>,
}

impl EventEmitter<AskEvent> for AskDialog {}

impl AskDialog {
    fn new(
        text: String,
        initial: Option<String>,
        ok: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = initial.map(|initial| {
            cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(initial, window, cx);
                input
            })
        });
        let sub = input.as_ref().map(|input| {
            autofocus(input, window, cx);
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.accept(cx);
                }
            })
        });
        AskDialog {
            text,
            ok,
            input,
            _sub: sub,
        }
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) {
        let text = self
            .input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        cx.emit(AskEvent::Answer(Some(text)));
    }
}

impl Render for AskDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let this = cx.entity();
        let close = move |_: &mut Window, cx: &mut App| this.update(cx, |_, cx| cx.emit(AskEvent::Answer(None)));
        Dialog::new(&ui, "rail-ask", close)
            .max_w(24.)
            .child(
                div()
                    .text(&ui, Size::Sm)
                    .child(crate::thai::breakable(&self.text).into_owned()),
            )
            .children(
                self.input
                    .as_ref()
                    .map(|input| TextField::new(&ui, "rail-ask-input", input)),
            )
            .child(
                dialog_footer(&ui)
                    .justify_end()
                    .child(
                        Button::new("rail-ask-cancel", &ui)
                            .variant(Variant::Ghost)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(AskEvent::Answer(None))))
                            .child(ui.t("common.cancel")),
                    )
                    .child(
                        Button::new("rail-ask-ok", &ui)
                            .on_click(cx.listener(|this, _, _, cx| this.accept(cx)))
                            .child(ui.t(self.ok)),
                    ),
            )
    }
}

pub enum BranchEvent {
    Close,
    Create(String),
    Switch(String),
    Merge(String),
    Rename(String),
    Delete(String),
}

/// `BranchesDialog`: local and remote branches, with what can be done to each.
pub struct BranchesDialog {
    /// None until the first read of git is in: the dialog is open already.
    o: Option<GitOverview>,
    pending: bool,
    error: Option<String>,
    name: Entity<InputState>,
    _sub: Subscription,
}

impl EventEmitter<BranchEvent> for BranchesDialog {}

impl BranchesDialog {
    fn new(o: Option<GitOverview>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = SharedString::from(fstack_core::translate(
            crate::prefs::get(cx).locale,
            "git.newBranchPh",
            None,
        ));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(crate::ui::placeholder(&placeholder)));
        autofocus(&name, window, cx);
        let sub = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.create(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        BranchesDialog {
            o,
            pending: false,
            error: None,
            name,
            _sub: sub,
        }
    }

    /// What the rail knows now: the branches after a change, whether one is under way, and what git said to the last.
    pub fn set(&mut self, o: Option<GitOverview>, pending: bool, error: Option<String>, cx: &mut Context<Self>) {
        self.o = o;
        self.pending = pending;
        self.error = error;
        cx.notify();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if !name.is_empty() && !self.pending {
            cx.emit(BranchEvent::Create(name));
            self.name.update(cx, |name, cx| name.set_value("", window, cx));
        }
    }

    fn row(&self, ui: &Ui, b: &GitBranch, subject: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = ui.tk;
        let pending = self.pending;
        let key = SharedString::from(b.name.clone());
        let name = b.name.clone();
        let into = self
            .o
            .as_ref()
            .and_then(|o| o.branch.clone())
            .unwrap_or_else(|| "HEAD".into());
        let icon_button = |id: &'static str, glyph: &'static str, tip: SharedString| {
            let key = key.clone();
            Button::new(eid(id, key), ui)
                .variant(Variant::Ghost)
                .size(BtnSize::Icon)
                .dim(1.75)
                .disabled(pending)
                .tip(tip)
                .child(icon(glyph, ui.r(0.875), tk.foreground))
        };
        // A name in mono with words in sans after it makes a taller line: the words go down to the name's baseline.
        let words = b.gone == Some(true) || b.ahead.unwrap_or(0) > 0 || b.behind.unwrap_or(0) > 0;
        let apart = px(ui.baseline(Size::Xs, 1., true) - ui.baseline(Size::Xs, 1., false));
        let sans = ui.lift(Size::Xs, 1., false) + apart;
        div()
            .id(eid("branch", key.clone()))
            .flex()
            .items_center()
            .gap(ui.r(0.5))
            .rounded(ui.radius(1.))
            .px(ui.r(0.5))
            .py(ui.r(0.375))
            .hover(move |s| s.bg(tk.accent))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .when(b.current, |d| d.semibold())
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .when(words, |d| d.pb(apart))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .mono(ui, Size::Xs)
                                    .lifted_mono(ui, Size::Xs, 1.)
                                    .child(format!("{}{}", if b.current { "● " } else { "" }, b.name)),
                            )
                            .when(b.gone == Some(true), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .ml(ui.r(0.375))
                                        .relative()
                                        .top(sans)
                                        .text(ui, Size::Xs)
                                        .text_color(tk.muted_foreground)
                                        .child(ui.t("git.gone")),
                                )
                            })
                            .when(b.ahead.unwrap_or(0) > 0 || b.behind.unwrap_or(0) > 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .ml(ui.r(0.375))
                                        .relative()
                                        .top(sans)
                                        .text(ui, Size::Xs)
                                        .text_color(tk.muted_foreground)
                                        .font_features(crate::fonts::tabular())
                                        // The page writes the space between the two arrows even when the first is not there.
                                        .child(format!(
                                            "{}{}",
                                            if b.behind.unwrap_or(0) > 0 { "" } else { " " },
                                            drift(b.ahead.unwrap_or(0), b.behind.unwrap_or(0))
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text(ui, Size::Rem(0.6875))
                            // The dialog's `text-sm` line height, which this span inherits.
                            .line_height(relative(20. / 14.))
                            .text_color(tk.muted_foreground)
                            .child(
                                div()
                                    .h(subject)
                                    .truncate()
                                    .lifted(ui, Size::Rem(0.6875), 0.6875 * 20. / 14.)
                                    .child(b.subject.clone()),
                            ),
                    ),
            )
            .when(!b.current, |d| {
                let (switch, merge) = (name.clone(), name.clone());
                d.child(
                    Button::new(eid("branch-switch", key.clone()), ui)
                        .variant(Variant::Outline)
                        .size(BtnSize::Xs)
                        .pill()
                        .disabled(pending)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(BranchEvent::Switch(switch.clone()))))
                        .child(ui.t("git.switch")),
                )
                .child(
                    icon_button(
                        "branch-merge",
                        "git-merge",
                        ui.tp(
                            "git.merge",
                            &[
                                ("branch", Param::from(name.clone())),
                                ("into", Param::from(into.clone())),
                            ],
                        ),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(BranchEvent::Merge(merge.clone())))),
                )
            })
            .when(!b.remote, |d| {
                let rename = name.clone();
                d.child(
                    icon_button("branch-rename", "pencil", ui.t("git.rename"))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(BranchEvent::Rename(rename.clone())))),
                )
            })
            .when(!b.remote && !b.current, |d| {
                let delete = name.clone();
                d.child(
                    icon_button("branch-delete", "trash", ui.t("git.deleteBranch"))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(BranchEvent::Delete(delete.clone())))),
                )
            })
    }
}

impl Render for BranchesDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let this = cx.entity();
        let close = move |_: &mut Window, cx: &mut App| this.update(cx, |_, cx| cx.emit(BranchEvent::Close));
        let branches = self.o.as_ref().map_or(&[][..], |o| &o.branches[..]);
        let local: Vec<&GitBranch> = branches.iter().filter(|b| !b.remote).collect();
        let remote: Vec<&GitBranch> = branches.iter().filter(|b| b.remote).collect();
        let heading = |key: &str, title: Pixels, top: bool| {
            div()
                .px(ui.r(0.5))
                .pb(ui.r(0.25))
                .when(top, |d| d.pt(ui.r(0.75)))
                .text(&ui, Size::Xs)
                .medium()
                .text_color(tk.muted_foreground)
                .child(super::xs(&ui, ui.t(key)).h(title))
        };
        // A subject's line is 15.71px on the page: each one takes whole pixels that keep the total, with what the rest of
        // its row lost.
        let mut spread = Spread::default();
        let has_remote = !remote.is_empty();
        let local_title = px(spread.next(ui.rem + ui.lost(&[0.25]) + ui.lost_line(1.25)));
        let rows = |branches: Vec<&GitBranch>, spread: &mut Spread, cx: &mut Context<Self>| -> Vec<Stateful<Div>> {
            let each = ui.rem * 0.6875 * 20. / 14. + ui.lost(&[0.375, 0.375]);
            branches
                .into_iter()
                .map(|b| self.row(&ui, b, px(spread.next(each)), cx))
                .collect()
        };
        let local = rows(local, &mut spread, cx);
        let remote_title = match has_remote {
            true => px(spread.next(ui.rem + ui.lost(&[0.75, 0.25]))),
            false => px(0.),
        };
        let remote = rows(remote, &mut spread, cx);
        let over = spread.over();
        let empty = self.name.read(cx).value().trim().is_empty();
        Dialog::new(&ui, "rail-branches", close)
            .over(over)
            .max_w(36.)
            .max_h(0.85)
            .child(dialog_header(&ui, ui.t("git.branches"), ui.t("git.branchesDesc"), None))
            .child(
                div()
                    .flex()
                    .gap(ui.r(0.5))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(TextField::new(&ui, "rail-branch-name", &self.name).mono()),
                    )
                    .child(
                        Button::new("rail-branch-create", &ui)
                            .size(BtnSize::Sm)
                            .pill()
                            .disabled(self.pending || empty)
                            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)))
                            .child(icon("git-branch-plus", ui.r(0.875), tk.primary_foreground))
                            .child(ui.t("git.newBranch")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(self.error.clone().map(|error| {
                        div()
                            .mb(ui.r(0.5))
                            .rounded(ui.radius(1.))
                            .bg(tk.muted)
                            .px(ui.r(0.75))
                            .py(ui.r(0.5))
                            .text(&ui, Size::Xs)
                            .child(error)
                    }))
                    .child(heading("git.local", local_title, false))
                    .children(local)
                    .when(has_remote, |d| {
                        d.child(heading("git.remote", remote_title, true)).children(remote)
                    }),
            )
    }
}

pub enum ShowEvent {
    Close,
}

/// The height in rem past which the patch scrolls.
const PATCH_MAX: f32 = 40.;

/// `ShowDialog`: a commit's or a stash's patch, with each file's header set apart.
pub struct ShowDialog {
    rev: String,
    title: String,
    patch: Loaded<Shown>,
}

impl EventEmitter<ShowEvent> for ShowDialog {}

impl ShowDialog {
    /// What the runtime said of the commit, once it has.
    #[cfg(test)]
    pub(super) fn patch(&self) -> &Loaded<Shown> {
        &self.patch
    }

    fn new(env: Env, id: String, rev: String, title: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut patch = Loaded::default();
        let turn = patch.start();
        let wanted = rev.clone();
        on_answer(
            Answer::run(async move { backend::git_show(&env, &id, &wanted).await }),
            window,
            cx,
            move |this: &mut Self, answer, _, cx| {
                let locale = crate::prefs::get(cx).locale;
                this.patch.finish(turn, answer.map_err(|f| f.text(locale)));
                cx.notify();
            },
        );
        ShowDialog { rev, title, patch }
    }
}

impl Render for ShowDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let this = cx.entity();
        let close = move |_: &mut Window, cx: &mut App| this.update(cx, |_, cx| cx.emit(ShowEvent::Close));
        // How far the lines' whole pixels are past the page's fractions.
        let mut over = 0.;
        let body = match (&self.patch.data, &self.patch.error) {
            (Some(shown), _) => {
                // `leading-relaxed` at 11px is 17.875px a line, which GPUI rounds: each line's box takes whole pixels that keep the total.
                let line = ui.rem * 0.6875 * 1.625;
                let mut spread = Spread::default();
                let mut height = ui.rem;
                let cut = shown.text.trim_end().split('\n').nth(super::changes::LINES).is_some();
                let rows = shown
                    .text
                    .split('\n')
                    .take(super::changes::LINES)
                    .enumerate()
                    .map(|(i, l)| {
                        let header = l.starts_with("diff --git");
                        height += line + if header { ui.rem + 1. } else { 0. };
                        div()
                            .id(("patch-line", i))
                            .px(ui.r(0.75))
                            .when(header, |d| {
                                d.mt(ui.r(0.5))
                                    .border_t_1()
                                    .border_color(tk.border)
                                    .pt(ui.r(0.5))
                                    .semibold()
                            })
                            .when(l.starts_with('+') && !l.starts_with("+++"), |d| {
                                d.bg(tk.ok.opacity(0.15))
                            })
                            .when(l.starts_with('-') && !l.starts_with("---"), |d| {
                                d.bg(tk.bad.opacity(0.15))
                            })
                            .when(l.starts_with("@@"), |d| d.text_color(tk.info))
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .h(px(spread.next(line)))
                                    .lifted_mono(&ui, Size::Rem(0.6875), 0.6875 * 1.625)
                                    .child(if l.is_empty() { " ".to_owned() } else { l.to_owned() }),
                            )
                    })
                    .collect::<Vec<_>>();
                // Past its limit the patch scrolls, and the dialog's height no longer follows its lines.
                if height < PATCH_MAX * ui.rem {
                    over = spread.over();
                }
                div()
                    .child(
                        div()
                            .py(ui.r(0.5))
                            .mono(&ui, Size::Rem(0.6875))
                            .line_height(relative(1.625))
                            .children(rows),
                    )
                    .when(shown.truncated || cut, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "patch-cut".into())
                                .px(ui.r(0.75))
                                .pb(ui.r(0.5))
                                .text(&ui, Size::Xs)
                                .text_color(tk.muted_foreground)
                                .child(ui.t("files.truncated")),
                        )
                    })
                    .into_any_element()
            }
            (None, Some(error)) => div()
                .p(ui.r(0.75))
                .text(&ui, Size::Xs)
                .child(error.clone())
                .into_any_element(),
            (None, None) => div()
                .p(ui.r(0.75))
                .text(&ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .child(ui.t("files.loading"))
                .into_any_element(),
        };
        Dialog::new(&ui, "rail-show", close)
            .over(over)
            .max_w(56.)
            .max_h(0.85)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.5))
                    .child(
                        div()
                            .truncate()
                            .text(&ui, Size::Base)
                            .line_height(relative(1.))
                            .medium()
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .text(&ui, Size::Sm)
                            .mono(&ui, Size::Sm)
                            .text_color(tk.muted_foreground)
                            .child(self.rev.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .max_h(ui.r(PATCH_MAX))
                    .overflow_hidden()
                    .rounded(ui.radius(1.))
                    .border_1()
                    .border_color(tk.border)
                    .bg(tk.background)
                    .child(ScrollY::new(&ui, "rail-show-patch", body).both()),
            )
    }
}
