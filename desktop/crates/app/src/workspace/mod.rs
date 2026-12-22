//! `client/src/routes/workspace.tsx`: a workspace's page. The feed with its composer in the middle, the right rail beside it.
//!
//! The shell mounts the rail with `set_rail` and a file or graph view with `set_tab_content`;
//! the feed, the paused banner, the review card, the composer and the shared-context panel are here.

mod attention;
mod composer;
mod feed;
mod flow;
mod format;
mod highlight;
mod live;
mod markdown;
mod measure;
mod menu;
mod rail;
mod review;
mod select;
mod shared;
mod state;
mod usage;

use crate::backend::{self, Env};
use crate::fields::FullAccess;
use crate::shell::Shell;
use crate::ui::{BtnSize, Button, Size, Tip, Tw, Ui, Variant, icon};
use attention::Attention;
use feed::Feed;
use fstack_core::{
    Health, HealthState, Param, Permission, Proc, Session, SessionStatus, StreamEvent, Usage, WorkspaceState,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use review::ReviewCard;
use shared::{EditEvent, SharedEdit, SharedEvent, SharedPanel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::UnboundedReceiver;
use usage::{UsageDialog, UsageEvent};

/// The feed's key bindings.
pub fn init(cx: &mut App) {
    select::init(cx);
}

pub use attention::title as window_title;
pub use composer::{Composer, ComposerEvent};
pub use markdown::md;
pub use rail::{Rail, RailEvent, mount as mount_rail};

/// What other views of the workspace should react to.
pub enum WorkspaceEvent {
    /// The state changed: read it again with `WorkspacePage::state`.
    Changed,
}

/// The views of other phases, mounted into the page.
#[derive(Default)]
struct Slots {
    rail: Option<AnyView>,
    /// Dialogs of the rail, which draws them when it has one open.
    rail_dialogs: Option<AnyView>,
    tab_content: Option<AnyView>,
}

pub struct WorkspacePage {
    shell: WeakEntity<Shell>,
    env: Env,
    id: String,
    /// `None` until the first snapshot arrives.
    state: Option<WorkspaceState>,
    events: Option<UnboundedReceiver<StreamEvent>>,
    /// Whether the stream is still there: the page shows "lost connection" when it closed.
    connected: bool,
    /// The session the rail has chosen to look at, if any.
    focus: Option<String>,
    /// Who the next message is for, as the user chose it.
    write_to: String,
    /// The clock the running cards count from, in ms.
    now: u64,
    composer: Entity<Composer>,
    /// The history and the working cards: a list of rows, of which only the ones in view are built.
    feed: Entity<Feed>,
    review: Option<Entity<ReviewCard>>,
    shared: Entity<SharedPanel>,
    shared_edit: Option<Entity<SharedEdit>>,
    usage: Option<Entity<UsageDialog>>,
    full: Option<Entity<FullAccess>>,
    slots: Slots,
    /// What needs the user while the window is away, for the window title, the taskbar and the notifications.
    attention: Attention,
    /// A notification of this workspace is up, and looking at the window takes it down.
    toasted: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for WorkspacePage {}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// How often the stream is read. The runtime's threads must not wake a GPUI task, so the page looks instead of waiting.
const POLL: Duration = Duration::from_millis(50);

/// The right rail's width in rem.
fn rail_rem(ui: &Ui) -> f32 {
    if ui.width >= 1536. {
        28.
    } else if ui.width >= 1280. {
        24.
    } else {
        20.
    }
}

/// The middle column's width in rem: what the sidebar and the rail leave.
fn column_rem(ui: &Ui) -> f32 {
    let rail = if ui.width >= 1024. { rail_rem(ui) } else { 0. };
    ui.width / ui.rem - 15. - rail
}

impl WorkspacePage {
    pub fn new(shell: WeakEntity<Shell>, env: Env, id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| Composer::new(env.clone(), id.clone(), window, cx));
        Self::with_composer(shell, env, id, composer, window, cx)
    }

    /// A page over a message box that is already there, from an earlier visit.
    pub fn with_composer(
        shell: WeakEntity<Shell>,
        env: Env,
        id: String,
        composer: Entity<Composer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let write_to = composer.read(cx).to().to_owned();
        let feed = cx.new(|cx| Feed::new(cx));
        let shared = cx.new(|_| SharedPanel::new(Default::default()));
        let subs = vec![
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &ComposerEvent, window, cx| match event {
                    ComposerEvent::To(name) => this.set_to(name, cx),
                    ComposerEvent::Permission(p) => this.pick_permission(*p, window, cx),
                },
            ),
            cx.subscribe_in(
                &shared,
                window,
                |this, _, event: &SharedEvent, window, cx| match event {
                    SharedEvent::Edit(text) => this.edit_shared(text.clone(), window, cx),
                },
            ),
            // Looking at the window is seeing what it counted.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.looked(cx);
                }
            }),
        ];
        let events = backend::subscribe(&env, &id).ok();
        let mut page = WorkspacePage {
            shell,
            env,
            connected: events.is_some(),
            events,
            id,
            state: None,
            focus: None,
            write_to,
            now: now_ms(),
            composer,
            feed,
            review: None,
            shared,
            shared_edit: None,
            usage: None,
            full: None,
            slots: Slots::default(),
            attention: Attention::default(),
            toasted: false,
            _subs: subs,
        };
        // The snapshot is queued before `subscribe` returns, so the first frame already has the workspace.
        page.pump(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update_in(cx, |page, window, cx| page.tick(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        page
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn state(&self) -> Option<&WorkspaceState> {
        self.state.as_ref()
    }

    /// The session the rail looks at, if it still exists: a worker removed from the team is no longer a place to look at.
    pub fn focus(&self) -> Option<&str> {
        let state = self.state.as_ref()?;
        let focus = self.focus.as_deref()?;
        state.sessions.iter().any(|s| s.name == focus).then_some(focus)
    }

    /// Who the next message is for: the one chosen, or the orchestrator when that session is gone.
    pub fn to(&self) -> &str {
        match &self.state {
            Some(state) if state.sessions.iter().any(|s| s.name == self.write_to) => &self.write_to,
            _ => "orchestrator",
        }
    }

    /// The rail picked a session (or none): the feed shows only it, and the next message goes to it.
    pub fn set_focus(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.write_to = name.clone().unwrap_or_else(|| "orchestrator".into());
        self.focus = name;
        self.changed(cx);
    }

    fn set_to(&mut self, name: &str, cx: &mut Context<Self>) {
        self.write_to = name.to_owned();
        self.changed(cx);
    }

    /// The composer's pill: Full access is asked about first.
    fn pick_permission(&mut self, permission: Permission, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.state.as_ref().map(|s| s.workspace.config.permission);
        if permission != Permission::Full || now == Some(Permission::Full) {
            return self.set_permission(permission, cx);
        }
        self.full = Some(FullAccess::ask(window, cx, |this, yes, window, cx| {
            this.full = None;
            if yes {
                this.set_permission(Permission::Full, cx);
            }
            this.composer.update(cx, |composer, cx| composer.focus(window, cx));
        }));
    }

    /// The workspace's other settings stay as they are.
    fn set_permission(&mut self, permission: Permission, cx: &mut Context<Self>) {
        let Some(state) = &self.state else { return };
        let mut config = state.workspace.config.clone();
        config.permission = permission;
        let failed = backend::update(&self.env, &self.id, &config).err();
        self.composer.update(cx, |composer, cx| composer.show_error(failed, cx));
    }

    /// A path or a name into the message box (the page's `insert`, which also returns to the workspace's own tab).
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.insert(text, window, cx));
    }

    /// Stops one session, or all of them (and pauses) with `None`.
    pub fn stop(&self, name: Option<&str>) {
        // The runtime's refusals have nothing to show: the stream tells the result.
        let _ = backend::stop(&self.env, &self.id, name);
    }

    pub fn remove_worker(&self, name: &str) {
        let _ = backend::remove_worker(&self.env, &self.id, name);
    }

    pub fn use_primary(&self) {
        let _ = backend::use_primary(&self.env, &self.id);
    }

    /// The right rail's column: what Phase 9 builds goes above the shared-context panel.
    pub fn set_rail(&mut self, view: Option<AnyView>, cx: &mut Context<Self>) {
        self.slots.rail = view;
        cx.notify();
    }

    pub fn composer(&self) -> Entity<Composer> {
        self.composer.clone()
    }

    /// The rail mounted in this page, if any.
    pub fn rail(&self) -> Option<Entity<Rail>> {
        self.slots.rail.clone().and_then(|view| view.downcast::<Rail>().ok())
    }

    /// The view that draws the rail's dialogs over the window.
    pub fn set_rail_dialogs(&mut self, view: Option<AnyView>, cx: &mut Context<Self>) {
        self.slots.rail_dialogs = view;
        cx.notify();
    }

    /// A file or graph view that covers the feed, which stays where it is underneath (its scroll, the message box's text).
    /// The view fills the page's body: `absolute().inset_0()`.
    pub fn set_tab_content(&mut self, view: Option<AnyView>, cx: &mut Context<Self>) {
        self.slots.tab_content = view;
        cx.notify();
    }

    /// The dialogs, which the shell puts over the whole window.
    pub fn overlays(&self) -> Vec<AnyView> {
        let mut views: Vec<AnyView> = Vec::new();
        views.extend(self.usage.clone().map(Into::into));
        views.extend(self.full.clone().map(Into::into));
        views.extend(self.shared_edit.clone().map(Into::into));
        views.extend(self.slots.rail_dialogs.clone());
        views
    }

    fn edit_shared(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (env, id) = (self.env.clone(), self.id.clone());
        let edit = cx.new(|cx| SharedEdit::new(env, id, text, window, cx));
        cx.subscribe(&edit, |this, _, _: &EditEvent, cx| {
            this.shared_edit = None;
            cx.notify();
        })
        .detach();
        self.shared_edit = Some(edit);
        cx.notify();
    }

    fn open_usage(&mut self, cx: &mut Context<Self>) {
        let turns = self.state.as_ref().map(|s| s.turns.clone()).unwrap_or_default();
        let dialog = cx.new(|_| UsageDialog::new(turns));
        cx.subscribe(&dialog, |this, _, _: &UsageEvent, cx| {
            this.usage = None;
            cx.notify();
        })
        .detach();
        self.usage = Some(dialog);
        cx.notify();
    }

    fn open_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.state else { return };
        let workspace = state.workspace.clone();
        self.shell
            .update(cx, |shell, cx| shell.open_workspace_form(Some(workspace), window, cx))
            .ok();
    }

    /// Puts the page in a state the snapshot tool photographs: `usage`, `shared`, `full`, or one of the composer's steps.
    pub fn script(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            "usage" => self.open_usage(cx),
            "live" => self.show_running(window, cx),
            "full" => self.full = Some(FullAccess::ask(window, cx, |_, _, _, _| {})),
            "shared" => {
                let text = self.state.as_ref().map(|s| s.shared.text.clone()).unwrap_or_default();
                self.edit_shared(text, window, cx);
            }
            step => {
                if let Some(name) = step.strip_prefix("focus:") {
                    self.set_focus(Some(name.to_owned()), cx);
                } else if let Some(step) = step.strip_prefix("rail:") {
                    if let Some(rail) = self.rail() {
                        rail.update(cx, |rail, cx| rail.script(step, window, cx));
                    }
                } else {
                    self.composer
                        .update(cx, |composer, cx| composer.script(step, window, cx));
                }
            }
        }
    }

    /// A team at work, for the snapshot tool: the runtime sets running sessions idle when it loads a folder and keeps no
    /// drafts, so the three kinds of live card (brewing, thinking with a tool, typing) are fed in as the stream would.
    fn show_running(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.now;
        let Some(state) = &self.state else { return };
        let running = |name: &str, secs: u64| {
            let idle = state.sessions.iter().find(|s| s.name == name)?;
            Some(StreamEvent::Session {
                session: Session {
                    status: SessionStatus::Running,
                    started_at: Some(at - secs * 1000),
                    ..idle.clone()
                },
            })
        };
        let stalled = Health {
            state: HealthState::Stalled,
            // Past the watch's four minutes of silence: it calls a process with no CPU stuck only after that.
            last_output_at: at - 250_000,
            cpu: Some(0.),
            procs: vec![Proc {
                pid: 4120,
                name: "node".into(),
                cmd: "node ./node_modules/.bin/vitest run".into(),
            }],
            output: "RUN  v2.1.0\n ✓ wishlist.test.ts (3)".into(),
            hint: None,
            checked_at: at,
        };
        let events = [
            running("orchestrator", 83),
            Some(StreamEvent::Draft {
                name: "orchestrator".into(),
                text: "Checking the wishlist tests now.\n\n- ran `npm test`\n- **42** passed".into(),
            }),
            running("tester", 250),
            Some(StreamEvent::Thinking {
                name: "tester".into(),
                text:
                    "The suite has not printed anything for a while. I will wait for the watcher before I run it again."
                        .into(),
            }),
            Some(StreamEvent::Health {
                name: "tester".into(),
                health: Some(stalled),
            }),
            running("designer", 7),
        ];
        for event in events.into_iter().flatten() {
            state::reduce(&mut self.state, event);
        }
        self.sync(window, cx);
        self.feed.update(cx, |feed, _| feed.advance(Duration::from_secs(60)));
        cx.notify();
    }

    /// Reads what the runtime has sent since the last look. Returns whether the state changed.
    pub fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        while let Some(events) = &mut self.events {
            match events.try_recv() {
                Ok(event) => {
                    state::reduce(&mut self.state, event);
                    changed = true;
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    self.events = None;
                    self.connected = false;
                    changed = true;
                }
            }
        }
        if changed {
            self.attend(window, cx);
            self.sync(window, cx);
            cx.emit(WorkspaceEvent::Changed);
            cx.notify();
        }
        changed
    }

    /// What the window's title and taskbar count: alerts raised while the window was away, not yet seen.
    pub fn unseen(&self) -> usize {
        self.attention.unseen()
    }

    /// Counts what the change needs from the user, and tells it in a notification when the user asked for them.
    fn attend(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(state) = &self.state else { return };
        let prefs = crate::prefs::get(cx);
        let (notify, locale) = (prefs.notify, prefs.locale);
        let alerts = self.attention.observe(state, window.is_window_active(), locale);
        if alerts.is_empty() || !notify {
            return;
        }
        // The workspace's id is the tag, so a newer alert replaces the one still up. Names and reasons only.
        cx.show_system_notification(SystemNotification {
            tag: self.id.clone().into(),
            title: state.workspace.config.name.clone().into(),
            body: alerts.join("\n").into(),
            actions: Vec::new(),
        });
        self.toasted = true;
    }

    /// The window is in front: what was counted is seen, and its notification is done.
    fn looked(&mut self, cx: &mut Context<Self>) {
        let counted = self.attention.unseen() > 0;
        self.attention.see();
        if std::mem::take(&mut self.toasted) {
            cx.dismiss_system_notification(&self.id).detach();
        }
        if counted {
            cx.emit(WorkspaceEvent::Changed);
            cx.notify();
        }
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.now / 1000;
        self.now = now_ms();
        let running = self
            .state
            .as_ref()
            .is_some_and(|s| s.sessions.iter().any(|x| x.status == SessionStatus::Running) || !s.drafts.is_empty());
        let ready = self.feed.update(cx, |feed, cx| feed.tick(cx));
        if ready && let Some(state) = &self.state {
            self.feed
                .update(cx, |feed, cx| feed.set(state, self.focus(), self.now, cx));
        }
        if !self.pump(window, cx) && running && self.now / 1000 != before {
            // Only the running cards read the clock.
            let now = self.now;
            self.feed.update(cx, |feed, cx| feed.set_now(now, cx));
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = &self.state {
            let to = self.to().to_owned();
            self.composer.update(cx, |composer, cx| {
                let config = &state.workspace.config;
                composer.set_context(&config.cwd, config.permission, &state.sessions, &to, cx)
            });
            self.feed
                .update(cx, |feed, cx| feed.set(state, self.focus(), self.now, cx));
        }
        cx.emit(WorkspaceEvent::Changed);
        cx.notify();
    }

    /// Hands the parts of the state their own views need.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.state else { return };
        let to = self.to().to_owned();
        self.composer.update(cx, |composer, cx| {
            let config = &state.workspace.config;
            composer.set_context(&config.cwd, config.permission, &state.sessions, &to, cx)
        });
        self.shared.update(cx, |panel, cx| panel.set_shared(&state.shared, cx));
        if let Some(edit) = &self.shared_edit {
            edit.update(cx, |edit, cx| edit.set_live(&state.shared.text, cx));
        }
        self.feed
            .update(cx, |feed, cx| feed.set(state, self.focus(), self.now, cx));
        if let Some(dialog) = &self.usage {
            dialog.update(cx, |dialog, cx| dialog.set_turns(&state.turns, cx));
        }
        match (&state.review, &self.review) {
            (Some(held), Some(card)) => card.update(cx, |card, cx| card.set_review(held, cx)),
            (Some(held), None) => {
                let (env, id, held) = (self.env.clone(), self.id.clone(), held.clone());
                self.review = Some(cx.new(|cx| ReviewCard::new(env, id, held, window, cx)));
            }
            (None, _) => self.review = None,
        }
    }
}

/// What the header's usage button shows: tokens used by every session and the workers already removed.
fn tokens_used(state: &WorkspaceState) -> Usage {
    state.sessions.iter().fold(state.retired.clone(), |sum, s| Usage {
        input: sum.input + s.usage.input,
        cached: sum.cached + s.usage.cached,
        output: sum.output + s.usage.output,
    })
}

impl Render for WorkspacePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let Some(state) = self.state.as_ref() else {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text(&ui, Size::Sm)
                .text_color(tk.muted_foreground)
                .child(ui.t("ws.loading"))
                .into_any_element();
        };
        let config = &state.workspace.config;
        let running = state.sessions.iter().any(|s| s.status == SessionStatus::Running);
        let usage = tokens_used(state);
        let used = usage.input + usage.output;
        let budget = config.budget;
        let covered = self.slots.tab_content.is_some();
        let rail = rail_rem(&ui);
        let count = format::count;
        let fraction = if budget > 0 {
            (used as f32 / budget as f32).min(1.)
        } else {
            0.
        };
        let meter = if used >= budget {
            tk.bad
        } else if used as f64 >= budget as f64 * 0.8 {
            tk.warn
        } else {
            tk.foreground
        };
        // The button's `title`: what is left of the budget, or the cached tokens, then what a click does.
        let usage_tip = format!(
            "{}. {}",
            if budget > 0 {
                ui.tp(
                    "ws.budgetTitle",
                    &[("left", Param::from(count(budget.saturating_sub(used))))],
                )
            } else {
                ui.tp("ws.tokensTitle", &[("cached", Param::from(count(usage.cached)))])
            },
            ui.t("usage.open")
        );
        let usage_button = if budget > 0 {
            div()
                .id("usage-open")
                .flex()
                .flex_none()
                .items_center()
                .gap(ui.r(0.5))
                .rounded(ui.radius(0.8))
                .text(&ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .font_features(crate::fonts::tabular())
                .cursor_pointer()
                .hover(move |s| s.text_color(tk.foreground))
                .on_click(cx.listener(|this, _, _, cx| this.open_usage(cx)))
                .tip(usage_tip.clone())
                .child(
                    div()
                        .flex_none()
                        .h(ui.r(0.25))
                        .w(ui.r(4.))
                        .overflow_hidden()
                        .rounded_full()
                        .bg(tk.muted)
                        .child(div().h_full().w(relative(fraction)).rounded_full().bg(meter)),
                )
                // With no room for it, the bar alone says it: the text would push the name and Settings out.
                .when(ui.md() && column_rem(&ui) >= 32., |d| {
                    d.child(
                        div()
                            .when(used >= budget, |d| d.semibold().text_color(tk.bad))
                            .child(ui.tp(
                                "ws.budget",
                                &[
                                    ("used", Param::from(count(used))),
                                    ("budget", Param::from(count(budget))),
                                ],
                            )),
                    )
                })
        } else {
            div()
                .id("usage-open")
                .flex()
                .flex_none()
                .items_center()
                .gap(ui.r(0.375))
                .rounded(ui.radius(0.8))
                .text(&ui, Size::Xs)
                .text_color(tk.muted_foreground)
                .font_features(crate::fonts::tabular())
                .cursor_pointer()
                .hover(move |s| s.text_color(tk.foreground))
                .on_click(cx.listener(|this, _, _, cx| this.open_usage(cx)))
                .tip(usage_tip)
                .child(icon("gauge", ui.r(0.875), tk.muted_foreground))
                .when(ui.width >= 1280., |d| {
                    d.child(ui.tp(
                        "ws.tokens",
                        &[
                            ("input", Param::from(count(usage.input))),
                            ("output", Param::from(count(usage.output))),
                        ],
                    ))
                })
        };
        let header = div()
            .flex()
            .flex_none()
            .h(ui.r(4.))
            .items_center()
            .gap(ui.r(0.75))
            .border_b_1()
            .border_color(tk.border)
            .px(ui.r(1.5))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text(&ui, Size::Base)
                            .line_height(relative(1.25))
                            .semibold()
                            .child(crate::thai::breakable(&config.name).into_owned()),
                    )
                    .child(
                        div()
                            .id("workspace-cwd")
                            .truncate()
                            .mono(&ui, Size::Rem(0.6875))
                            .line_height(relative(1.5))
                            .text_color(tk.muted_foreground)
                            .tip(config.cwd.clone())
                            .child(config.cwd.clone()),
                    ),
            )
            .child(usage_button)
            .when(!self.connected, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(ui.r(0.375))
                        .rounded_full()
                        .bg(tk.muted)
                        .px(ui.r(0.625))
                        .py(ui.r(0.125))
                        .debug_selector(|| "offline".into())
                        .text(&ui, Size::Xs)
                        .child(icon("wifi-off", ui.r(0.875), tk.foreground))
                        .child(ui.t("ws.offlineApp")),
                )
            })
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .gap(ui.r(0.375))
                    .debug_selector(|| "header-end".into())
                    .when(running && !state.paused, |d| {
                        d.child(
                            Button::new("stop-all", &ui)
                                .variant(Variant::Outline)
                                .size(BtnSize::Sm)
                                .pill()
                                .on_click(cx.listener(|this, _, _, _| this.stop(None)))
                                .child(icon("square", ui.r(0.875), tk.foreground))
                                .child(ui.t("ws.stopAll")),
                        )
                    })
                    .child(
                        Button::new("workspace-settings", &ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Sm)
                            .pill()
                            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
                            .child(icon("settings-2", ui.r(0.875), tk.foreground))
                            .child(ui.t("ws.settings")),
                    ),
            );
        let log = self.feed.clone();
        let state = self.state.as_ref().expect("checked above");
        let banner = state.paused.then(|| {
            let spent = budget > 0 && used >= budget;
            let (head, hint) = if spent {
                (ui.t("ws.pausedBudget"), ui.t("ws.pausedBudgetHint"))
            } else {
                (ui.t("ws.paused"), ui.t("ws.pausedHint"))
            };
            let muted = HighlightStyle {
                color: Some(tk.muted_foreground),
                ..Default::default()
            };
            let said = format!("{head} {hint}");
            let from = head.len() + 1;
            let len = said.len();
            div().px(ui.r(1.5)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(0.75))
                    .w_full()
                    .max_w(ui.r(48.))
                    .mx_auto()
                    .rounded(ui.radius(1.8))
                    .bg(tk.muted)
                    .px(ui.r(1.))
                    .py(ui.r(0.75))
                    // GPUI measures text as max-content, so without `min_w_0` the words never wrap and push the button out.
                    .child(
                        div()
                            .min_w_0()
                            .debug_selector(|| "paused-text".into())
                            .text(&ui, Size::Sm)
                            .child(StyledText::new(said).with_highlights([(from..len, muted)])),
                    )
                    .child(
                        div().ml_auto().flex_none().debug_selector(|| "resume".into()).child(
                            Button::new("resume", &ui)
                                .size(BtnSize::Sm)
                                .pill()
                                .on_click(cx.listener(|this, _, _, _| {
                                    let _ = backend::resume(&this.env, &this.id);
                                }))
                                .child(ui.t("ws.resume")),
                        ),
                    ),
            )
        });
        let feed_pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when(covered, |d| d.invisible())
            .child(header)
            .child(div().flex().flex_1().min_h_0().child(log))
            .children(banner)
            .children(self.review.clone())
            .child(self.composer.clone());
        let main = div().flex().flex_col().flex_1().min_w_0().min_h_0().child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(feed_pane)
                .children(self.slots.tab_content.clone()),
        );
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(main)
            .when(ui.width >= 1024., |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(ui.r(rail))
                        .h_full()
                        .min_h_0()
                        .border_l_1()
                        .border_color(tk.border)
                        .bg(tk.surface)
                        .child(div().flex().flex_1().min_h_0().children(self.slots.rail.clone()))
                        .child(self.shared.clone()),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{Feed, UsageEvent, WorkspaceEvent, WorkspacePage, backend};
    use crate::fields::FullAnswer;
    use crate::testing::{self, Lab, meeting, pump};
    use fstack_core::{LogKind, Permission, SessionStatus};
    use gpui_kit::prelude::*;
    use gpui_kit::{
        AvailableSpace, Context, IntoElement, Render, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
        WeakEntity, Window, WindowHandle, div, point, px, size,
    };
    use serde_json::{Value, json};
    use std::ops::Deref;
    use std::{cell::Cell, rc::Rc};

    /// The page in a window over a team on stand-in CLIs.
    struct Rig {
        lab: Lab,
        window: WindowHandle<WorkspacePage>,
        id: String,
    }

    impl Rig {
        fn new(cx: &mut TestAppContext, rules: Value, extra: Value) -> Rig {
            testing::init(cx);
            let lab = Lab::new(rules);
            let ws = lab.create(extra);
            let (env, id) = (lab.env.clone(), ws.id.clone());
            let window = cx.add_window(|window, cx| WorkspacePage::new(WeakEntity::new_invalid(), env, id, window, cx));
            cx.run_until_parked();
            Rig { lab, window, id: ws.id }
        }

        fn read<T>(&self, cx: &mut TestAppContext, f: impl FnOnce(&WorkspacePage) -> T) -> T {
            self.window.read_with(cx, |page, _| f(page)).unwrap()
        }

        /// Lets the page's clock run until `until` holds of it.
        fn until(&self, cx: &mut TestAppContext, what: &str, until: impl Fn(&WorkspacePage) -> bool) {
            pump(cx, what, |cx| self.read(cx, &until));
        }

        /// Draws the page whole, in the state it is in: a view that cannot paint a state fails here.
        fn paint(&self, cx: &mut TestAppContext) {
            let view = self.window.root(cx).unwrap();
            let cx = VisualTestContext::from_window(*self.window.deref(), cx).into_mut();
            let space = size(AvailableSpace::Definite(px(1280.)), AvailableSpace::Definite(px(800.)));
            cx.draw(point(px(0.), px(0.)), space, |_, _| {
                div().size_full().flex().child(view)
            });
        }
    }

    #[gpui_kit::test]
    fn the_page_has_the_workspace_at_once_and_follows_it(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nhello"], "reply": "Hi." }]),
            json!({}),
        );
        assert!(
            rig.read(cx, |p| p.state().is_some_and(|s| s.log.is_empty())),
            "the snapshot is in the first frame"
        );
        rig.paint(cx);

        let changes = Rc::new(Cell::new(0));
        let count = changes.clone();
        let page = rig.window.root(cx).unwrap();
        cx.update(|cx| {
            cx.subscribe(&page, move |_, _: &WorkspaceEvent, _| count.set(count.get() + 1))
                .detach()
        });
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "hello", None, false).unwrap();
        rig.until(cx, "the reply", |p| {
            p.state()
                .is_some_and(|s| s.log.iter().any(|e| e.kind == LogKind::Reply && e.text == "Hi."))
        });
        assert!(changes.get() > 0, "others hear of the change");
        rig.paint(cx);
    }

    #[gpui_kit::test]
    fn stop_all_pauses_the_team_and_the_banner_resumes_it(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nwork"], "hang": true }]),
            json!({}),
        );
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "work", None, false).unwrap();
        rig.lab.started(0);
        rig.until(cx, "the orchestrator to run", |p| {
            p.state()
                .is_some_and(|s| s.sessions.iter().any(|x| x.status == SessionStatus::Running))
        });
        rig.paint(cx);

        // The header's "Stop all" calls this.
        rig.window.read_with(cx, |page, _| page.stop(None)).unwrap();
        rig.until(cx, "the team to pause", |p| p.state().is_some_and(|s| s.paused));
        rig.paint(cx);

        // The banner's "Resume" calls this.
        backend::resume(&rig.lab.env, &rig.id).unwrap();
        rig.until(cx, "the team to run again", |p| p.state().is_some_and(|s| !s.paused));
        rig.paint(cx);
    }

    #[gpui_kit::test]
    fn a_worker_that_leaves_is_no_longer_the_focus_or_who_the_message_is_for(cx: &mut TestAppContext) {
        let lab = Lab::new(meeting(json!([])));
        let ws = lab.create(json!({}));
        lab.meet(&ws.id);
        let (env, id) = (lab.env.clone(), ws.id.clone());
        testing::init(cx);
        let window = cx.add_window(|window, cx| WorkspacePage::new(WeakEntity::new_invalid(), env, id, window, cx));
        let rig = Rig { lab, window, id: ws.id };
        rig.window
            .update(cx, |page, _, cx| page.set_focus(Some("alpha".into()), cx))
            .unwrap();
        assert_eq!(
            rig.read(cx, |p| (p.focus().map(str::to_owned), p.to().to_owned())),
            (Some("alpha".into()), "alpha".into())
        );
        rig.paint(cx);

        rig.window.read_with(cx, |page, _| page.remove_worker("alpha")).unwrap();
        rig.until(cx, "alpha to leave", |p| {
            p.state().is_some_and(|s| s.sessions.iter().all(|x| x.name != "alpha"))
        });
        assert_eq!(
            rig.read(cx, |p| (p.focus().map(str::to_owned), p.to().to_owned())),
            (None, "orchestrator".into())
        );
        rig.paint(cx);
    }

    #[gpui_kit::test]
    fn the_pill_under_the_message_box_sets_the_workspaces_permission(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({ "budget": 400_000 }));
        let saved = |rig: &Rig| rig.lab.state(&rig.id).workspace.config;
        let before = saved(&rig);
        assert_eq!(before.permission, Permission::Edit);
        let visual = VisualTestContext::from_window(*rig.window.deref(), cx).into_mut();
        visual.simulate_resize(size(px(1280.), px(800.)));
        let draw = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
        };
        // The levels in order: Auto is the third.
        for part in ["composer-permission", "composer-permission-item-2"] {
            draw(visual);
            let at = visual.debug_bounds(part).unwrap_or_else(|| panic!("{part} is drawn"));
            visual.simulate_click(at.center(), Default::default());
        }
        let after = saved(&rig);
        assert_eq!(after.permission, Permission::Auto);
        assert_eq!(after.budget, before.budget, "the other settings stay");
        rig.until(cx, "the page to follow", |p| {
            p.state()
                .is_some_and(|s| s.workspace.config.permission == Permission::Auto)
        });

        // Full access, the fourth, is set only once the user takes the risk.
        for (yes, level) in [(false, Permission::Auto), (true, Permission::Full)] {
            let visual = VisualTestContext::from_window(*rig.window.deref(), cx).into_mut();
            for part in ["composer-permission", "composer-permission-item-3"] {
                draw(visual);
                let at = visual.debug_bounds(part).unwrap_or_else(|| panic!("{part} is drawn"));
                visual.simulate_click(at.center(), Default::default());
            }
            assert_eq!(
                saved(&rig).permission,
                Permission::Auto,
                "nothing is set before the answer"
            );
            let ask = rig.read(cx, |p| p.full.clone()).expect("the question is up");
            ask.update(cx, |_, cx| cx.emit(FullAnswer(yes)));
            cx.run_until_parked();
            assert!(rig.read(cx, |p| p.full.is_none()), "an answer closes it");
            assert_eq!(saved(&rig).permission, level);
        }
        rig.window
            .update(cx, |page, _, cx| page.set_permission(Permission::Auto, cx))
            .unwrap();

        // A folder that is gone refuses every change of the settings: the box says so.
        std::fs::remove_dir_all(&after.cwd).unwrap();
        rig.window
            .update(cx, |page, _, cx| page.set_permission(Permission::Full, cx))
            .unwrap();
        assert_eq!(saved(&rig).permission, Permission::Auto);
        assert!(rig.read(cx, |p| p.composer()).read_with(cx, |c, _| c.has_error()));
    }

    /// The banner under the feed at the width the rail leaves it (1280 px with the 24rem rail): its words wrap beside the
    /// button, which stays inside the column.
    fn banner_fits(rig: &Rig, cx: &mut TestAppContext) {
        let cx = VisualTestContext::from_window(*rig.window.deref(), cx).into_mut();
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let text = cx.debug_bounds("paused-text").expect("the banner is drawn");
        let button = cx.debug_bounds("resume").expect("the banner has its button");
        assert!(
            button.right() <= px(1280. - 384.),
            "the button is out of the column: {button:?}"
        );
        assert!(
            text.right() <= button.left(),
            "the words run under the button: {text:?} {button:?}"
        );
        assert!(text.size.height > px(30.), "the words are on one line: {text:?}");
    }

    #[gpui_kit::test]
    fn a_paused_banner_wraps_its_words_beside_its_button(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nwork"], "hang": true }]),
            json!({}),
        );
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "work", None, false).unwrap();
        rig.lab.started(0);
        rig.until(cx, "the orchestrator to run", |p| {
            p.state()
                .is_some_and(|s| s.sessions.iter().any(|x| x.status == SessionStatus::Running))
        });
        rig.window.read_with(cx, |page, _| page.stop(None)).unwrap();
        rig.until(cx, "the team to pause", |p| p.state().is_some_and(|s| s.paused));
        banner_fits(&rig, cx);
    }

    #[gpui_kit::test]
    fn the_banner_of_a_used_up_budget_wraps_too(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nwork"], "reply": "done", "usage": [100, 0, 60] }]),
            json!({ "budget": 120 }),
        );
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "work", None, false).unwrap();
        rig.until(cx, "the turn to end", |p| {
            p.state()
                .is_some_and(|s| s.log.iter().any(|e| e.kind == LogKind::Reply && e.text == "done"))
        });
        // The turn after the one that used the budget up does not start: that pauses the team.
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "more", None, false).unwrap();
        rig.until(cx, "the budget to pause the team", |p| {
            p.state().is_some_and(|s| s.paused)
        });
        banner_fits(&rig, cx);
    }

    #[gpui_kit::test]
    fn the_header_keeps_its_buttons_in_the_column_when_the_page_is_offline_and_busy(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nwork"], "hang": true }]),
            json!({ "budget": 400_000 }),
        );
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "work", None, false).unwrap();
        rig.lab.started(0);
        rig.until(cx, "the orchestrator to run", |p| {
            p.state()
                .is_some_and(|s| s.sessions.iter().any(|x| x.status == SessionStatus::Running))
        });
        rig.window
            .update(cx, |page, _, cx| {
                page.connected = false;
                cx.notify();
            })
            .unwrap();
        let cx = VisualTestContext::from_window(*rig.window.deref(), cx).into_mut();
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let chip = cx.debug_bounds("offline").expect("the chip is drawn");
        let end = cx.debug_bounds("header-end").expect("the buttons are drawn");
        assert!(
            end.right() <= px(1280. - 384.),
            "the buttons are out of the column: {end:?}"
        );
        assert!(
            chip.right() <= end.left(),
            "the chip runs under the buttons: {chip:?} {end:?}"
        );
    }

    #[gpui_kit::test]
    fn the_page_says_so_when_the_workspace_goes_away(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        assert!(rig.read(cx, |p| p.connected));
        backend::delete(&rig.lab.env, &rig.id).unwrap();
        rig.until(cx, "the stream to close", |p| !p.connected);
        rig.paint(cx);
    }

    #[gpui_kit::test]
    fn the_usage_and_shared_dialogs_open_over_the_window_and_close_again(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        assert!(rig.read(cx, |p| p.overlays().is_empty()));
        rig.window
            .update(cx, |page, window, cx| page.script("usage", window, cx))
            .unwrap();
        rig.window
            .update(cx, |page, window, cx| page.script("shared", window, cx))
            .unwrap();
        assert_eq!(rig.read(cx, |p| p.overlays().len()), 2);
        rig.paint(cx);

        rig.window
            .update(cx, |page, _, cx| {
                page.usage
                    .clone()
                    .unwrap()
                    .update(cx, |_, cx| cx.emit(UsageEvent::Closed))
            })
            .unwrap();
        rig.window
            .update(cx, |page, _, cx| {
                page.shared_edit
                    .clone()
                    .unwrap()
                    .update(cx, |_, cx| cx.emit(super::shared::EditEvent::Closed))
            })
            .unwrap();
        cx.run_until_parked();
        assert!(rig.read(cx, |p| p.overlays().is_empty()));
    }

    #[gpui_kit::test]
    fn an_open_shared_editor_follows_a_change_another_writer_makes(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        rig.window
            .update(cx, |page, window, cx| page.script("shared", window, cx))
            .unwrap();
        let edit = rig.read(cx, |p| p.shared_edit.clone()).unwrap();
        assert!(
            edit.read_with(cx, |edit, cx| edit.unchanged(cx)),
            "the box says what the context says"
        );

        // As when the orchestrator writes a shared block while the dialog is open.
        backend::set_shared(&rig.lab.env, &rig.id, "by the orchestrator").unwrap();
        pump(cx, "the editor to see it", |cx| {
            edit.read_with(cx, |edit, cx| !edit.unchanged(cx))
        });
    }

    #[gpui_kit::test]
    fn a_held_batch_shows_its_card_until_it_is_decided(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, meeting(json!([])), json!({ "review": true }));
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "meet the team", None, false).unwrap();
        rig.until(cx, "the card", |p| p.review.is_some());
        rig.paint(cx);

        rig.window
            .update(cx, |page, window, cx| {
                page.review
                    .clone()
                    .unwrap()
                    .update(cx, |card, cx| card.decide(true, window, cx))
            })
            .unwrap();
        rig.until(cx, "the card to go", |p| p.review.is_none());
        rig.paint(cx);
    }

    /// A view for a tab to put over the feed.
    struct Cover;

    impl Render for Cover {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().absolute().inset_0()
        }
    }

    impl Rig {
        /// Draws the window itself, so that a turn of the wheel has a frame to land on (`paint` draws one over it).
        fn show(&self, cx: &mut TestAppContext) {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        }

        fn feed<T>(&self, cx: &mut TestAppContext, f: impl FnOnce(&Feed) -> T) -> T {
            self.window.read_with(cx, |page, cx| f(page.feed.read(cx))).unwrap()
        }

        /// A turn of the wheel over the feed by `dy` px, up when it is positive, and the frame that follows.
        fn wheel(&self, cx: &mut TestAppContext, dy: f32) {
            let at = self.feed(cx, |f| f.list().viewport_bounds().center());
            VisualTestContext::from_window(*self.window.deref(), cx)
                .into_mut()
                .simulate_event(ScrollEvent {
                    position: at,
                    delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                    ..Default::default()
                });
            self.show(cx);
        }

        /// How far the feed is from its bottom, in px.
        fn gap(&self, cx: &mut TestAppContext) -> f32 {
            self.feed(cx, |f| {
                let list = f.list();
                f32::from((list.max_offset_for_scrollbar().y + list.scroll_px_offset_for_scrollbar().y).max(px(0.)))
            })
        }

        fn replies(&self, cx: &mut TestAppContext) -> usize {
            self.read(cx, |p| {
                p.state()
                    .map_or(0, |s| s.log.iter().filter(|e| e.kind == LogKind::Reply).count())
            })
        }
    }

    #[gpui_kit::test]
    fn an_answer_streams_into_its_card_while_the_clock_runs(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nstream"], "chunks": ["Alpha ", "beta ", "gamma ", "delta"], "chunk_ms": 600 }]),
            json!({}),
        );
        rig.show(cx);
        backend::send(&rig.lab.env, &rig.id, "orchestrator", "stream", None, false).unwrap();

        // Each look at the card, in the order they came: it grows, a word at a time, and ends as the log's reply.
        let mut seen: Vec<String> = Vec::new();
        let mut clock: Vec<u64> = Vec::new();
        pump(cx, "the answer to end", |cx| {
            rig.show(cx);
            if let Some(draft) = rig.feed(cx, |f| f.drafts().into_iter().next())
                && seen.last() != Some(&draft)
            {
                seen.push(draft);
            }
            clock.push(rig.feed(cx, Feed::clock));
            rig.replies(cx) > 0
        });
        assert!(seen.len() >= 2, "the card showed {seen:?}");
        assert!(
            seen.windows(2).all(|w| w[1].starts_with(&w[0])),
            "it only grows: {seen:?}"
        );
        assert!(seen[0].len() < "Alpha beta gamma delta".len());
        assert!(
            clock.last() > clock.first(),
            "the clock the card counts from moved with the real one: {clock:?}"
        );
        // The card stays for its last words, and goes when they are out.
        pump(cx, "the card to go", |cx| {
            seen.extend(rig.feed(cx, |f| f.drafts().into_iter().next()));
            rig.feed(cx, |f| f.drafts().is_empty())
        });
        assert_eq!(seen.last().map(String::as_str), Some("Alpha beta gamma delta"));
        rig.show(cx);
    }

    #[gpui_kit::test]
    fn the_wheel_leaves_the_bottom_and_the_feed_follows_again_when_the_reader_is_back(cx: &mut TestAppContext) {
        let long: String = (1..=40)
            .map(|n| format!("Paragraph {n} of a long answer.\n\n"))
            .collect();
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nlong"], "reply": long }]),
            json!({}),
        );
        rig.show(cx);
        let ask = |cx: &mut TestAppContext, replies: usize| {
            backend::send(&rig.lab.env, &rig.id, "orchestrator", "long", None, false).unwrap();
            pump(cx, "the reply", |cx| rig.replies(cx) == replies);
            rig.show(cx);
        };
        ask(cx, 1);
        assert!(rig.gap(cx) < 1.5, "it follows an answer to the bottom: {}", rig.gap(cx));
        assert!(rig.feed(cx, |f| f.list().is_following_tail()));

        // Up with the wheel: what comes next does not pull the reader back.
        rig.wheel(cx, 500.);
        assert!((rig.gap(cx) - 500.).abs() < 2., "{}", rig.gap(cx));
        assert!(!rig.feed(cx, |f| f.list().is_following_tail()));
        rig.window
            .update(cx, |page, window, cx| page.insert("keep me", window, cx))
            .unwrap();
        ask(cx, 2);
        // (Rows that came in are measured as they come into reach, so the gap is not the same to the pixel.)
        assert!(rig.gap(cx) > 400., "the reader was not pulled down: {}", rig.gap(cx));
        assert!(!rig.feed(cx, |f| f.list().is_following_tail()));

        // A file or graph view over the feed: the feed stays where it is under it, and so does the message box.
        let cover = rig.window.update(cx, |_, _, cx| cx.new(|_| Cover)).unwrap();
        rig.window
            .update(cx, |page, _, cx| page.set_tab_content(Some(cover.into()), cx))
            .unwrap();
        rig.show(cx);
        let kept = rig.gap(cx);
        rig.window
            .update(cx, |page, _, cx| page.set_tab_content(None, cx))
            .unwrap();
        rig.show(cx);
        assert!((rig.gap(cx) - kept).abs() < 2., "{} after {kept}", rig.gap(cx));
        let text = rig
            .window
            .read_with(cx, |page, cx| page.composer.read(cx).text(cx))
            .unwrap();
        assert_eq!(text.trim(), "keep me");

        // Back to within 80px of the bottom, as the page counts it: the next answer is followed.
        for _ in 0..4 {
            let away = rig.gap(cx);
            if away < 70. {
                break;
            }
            rig.wheel(cx, -(away - 60.));
        }
        assert!(rig.gap(cx) < 80., "{}", rig.gap(cx));
        ask(cx, 3);
        assert!(rig.gap(cx) < 1.5, "it follows again: {}", rig.gap(cx));
        assert!(rig.feed(cx, |f| f.list().is_following_tail()));
    }
}
