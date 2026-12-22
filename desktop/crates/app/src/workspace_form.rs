//! `components/settings/workspace-form.tsx`: the dialog that creates a workspace, edits one, or deletes it.

use crate::backend::{self, Env, Failure};
use crate::fields::{
    AgentEdit, AgentRow, AgentSlot, Change, FullAccess, Limits, Models, OnAgent, OnChange, agent_fields, ai_choice,
    limit_fields, main_ai, permission_choice,
};
use crate::folder_picker::{FolderPicker, Picked, unquote};
use crate::prefs;
use crate::ui::{
    BtnSize, Button, Dialog, Select, SelectOption, Size, TextArea, TextField, Tw, Ui, Variant, agent_mark, autofocus,
    dialog_footer, dialog_header, field, hint, icon, label,
};
use fstack_core::{
    AgentConfig, AgentKind, Catalog, Param, Permission, RosterEntry, SharedVisibility, SkillInfo, Workspace,
    WorkspaceConfig,
};
use gpui_kit::component::input::{Enter, InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// What the form tells the frame.
pub enum FormEvent {
    Saved { workspace: Box<Workspace>, created: bool },
    Deleted,
    Closed,
}

impl EventEmitter<FormEvent> for WorkspaceForm {}

/// A team member: the nickname typed in a box, and the CLI choice beside it.
struct Member {
    nick: Entity<InputState>,
    agent: AgentRow,
    shared: SharedVisibility,
}

/// What the dialog shows: one of the steps that make a workspace, or every setting at once, as an edit does.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
pub(crate) enum Step {
    Name,
    Ai,
    Folder,
    All,
}

pub struct WorkspaceForm {
    env: Env,
    step: Step,
    /// Which way the last step came in from: 1 the right, -1 the left, 0 before the first.
    from: f32,
    /// Holds the keys on a step that has no box to type in.
    focus: FocusHandle,
    /// The folder browser of the folder step.
    folder: Option<Entity<FolderPicker>>,
    existing: Option<Workspace>,
    config: WorkspaceConfig,
    name: Entity<InputState>,
    cwd: Entity<InputState>,
    instructions: Entity<TextareaState>,
    allow: Entity<TextareaState>,
    orchestrator: AgentRow,
    fallbacks: Vec<AgentRow>,
    members: Vec<Member>,
    limits: Limits,
    skills: Vec<SkillInfo>,
    advanced: bool,
    confirm_delete: bool,
    full: Option<Entity<FullAccess>>,
    error: Option<Failure>,
    pub picker: Option<Entity<FolderPicker>>,
}

/// Which row a change from `agent_fields` is for.
#[derive(Clone, Copy)]
enum Slot {
    Orchestrator,
    Fallback(usize),
    Member(usize),
}

fn text_box(
    window: &mut Window,
    cx: &mut Context<WorkspaceForm>,
    placeholder: SharedString,
    value: &str,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(crate::ui::placeholder(&placeholder));
        if !value.is_empty() {
            state.set_value(value.to_owned(), window, cx);
        }
        state
    })
}

fn area(
    window: &mut Window,
    cx: &mut Context<WorkspaceForm>,
    placeholder: SharedString,
    value: &str,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        // The engine sizes the box to its text: an empty one would cut a placeholder of several lines.
        let rows = placeholder.lines().count();
        let mut state = TextareaState::new(window, cx)
            .auto_grow(rows, 20)
            .placeholder(crate::ui::placeholder(&placeholder));
        if !value.is_empty() {
            state.set_value(value.to_owned(), window, cx);
        }
        state
    })
}

impl WorkspaceForm {
    pub fn new(env: Env, existing: Option<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let locale = prefs::get(cx).locale;
        let t = |key: &str| SharedString::from(fstack_core::translate(locale, key, None));
        let config = match &existing {
            Some(w) => w.config.clone(),
            None => {
                let d = prefs::get(cx).workspace.apply();
                WorkspaceConfig {
                    name: String::new(),
                    cwd: String::new(),
                    permission: d.permission,
                    allow: Vec::new(),
                    instructions: String::new(),
                    orchestrator: d.orchestrator,
                    fallbacks: Vec::new(),
                    roster: Vec::new(),
                    agents: d.agents,
                    budget: d.budget,
                    max_workers: d.max_workers,
                    review: d.review,
                }
            }
        };
        let name = text_box(window, cx, t("form.namePh"), &config.name);
        let cwd = text_box(window, cx, "F:\\Workspace\\my-app".into(), &config.cwd);
        // Explorer's "Copy as path" wraps the path in quotes.
        // Next waits for a name.
        cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&cwd, window, |_, state, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                let text = state.read(cx).value().to_string();
                let clean = unquote(&text);
                // Only the quotes: a space at the end is the start of the folder's next word.
                if clean != text.trim() {
                    state.update(cx, |s, cx| s.set_value(clean, window, cx));
                }
            }
        })
        .detach();
        let instructions = area(window, cx, t("form.instructionsPh"), &config.instructions);
        let allow = area(window, cx, t("form.allowPh"), &config.allow.join("\n"));
        let orchestrator = Self::row(config.orchestrator.clone(), window, cx);
        let fallbacks = config
            .fallbacks
            .iter()
            .map(|f| Self::row(f.clone(), window, cx))
            .collect();
        let members = config.roster.iter().map(|r| Self::member(r, window, cx)).collect();
        let limits = Limits::new(
            window,
            cx,
            config.budget,
            config.max_workers,
            t("form.budgetPh"),
            |this, change, _, _| match change {
                Change::Budget(n) => this.config.budget = n,
                Change::MaxWorkers(n) => this.config.max_workers = n,
                _ => {}
            },
        );
        let skills = existing
            .as_ref()
            .map(|w| backend::skills(std::path::Path::new(&w.config.cwd), &env.home))
            .unwrap_or_default();
        autofocus(&name, window, cx);
        WorkspaceForm {
            advanced: true,
            step: if existing.is_some() { Step::All } else { Step::Name },
            from: 0.,
            focus: cx.focus_handle(),
            folder: None,
            env,
            existing,
            config,
            name,
            cwd,
            instructions,
            allow,
            orchestrator,
            fallbacks,
            members,
            limits,
            skills,
            confirm_delete: false,
            full: None,
            error: None,
            picker: None,
        }
    }

    pub(crate) fn go(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.from = if step > self.step { 1. } else { -1. };
        self.step = step;
        self.error = None;
        self.folder = (step == Step::Folder).then(|| self.folder_step(window, cx));
        if matches!(step, Step::Name | Step::All) {
            autofocus(&self.name, window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The step after a name or an AI, once there is a name.
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            Step::Name if self.name.read(cx).value().trim().is_empty() => {}
            Step::Name => self.go(Step::Ai, window, cx),
            Step::Ai => self.go(Step::Folder, window, cx),
            Step::Folder | Step::All => {}
        }
    }

    /// The folder browser, at the folder chosen before, or where the newest workspace's folder is.
    fn folder_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<FolderPicker> {
        let mut start = self.cwd.read(cx).value().trim().to_owned();
        if start.is_empty() || backend::folders(&self.env, &start).is_err() {
            self.cwd.update(cx, |s, cx| s.set_value("", window, cx));
            let newest = backend::workspaces(&self.env).into_iter().next();
            start = newest
                .and_then(|w| {
                    Some(
                        std::path::Path::new(&w.config.cwd)
                            .parent()?
                            .to_string_lossy()
                            .into_owned(),
                    )
                })
                .unwrap_or_default();
        }
        let (env, name) = (self.env.clone(), self.name.read(cx).value());
        let picker = cx.new(|cx| FolderPicker::step(env, &start, &name, window, cx));
        cx.subscribe_in(&picker, window, |this, _, event: &Picked, window, cx| {
            if let Picked::Folder(path) = event {
                this.cwd.update(cx, |s, cx| s.set_value(path.clone(), window, cx));
                this.error = None;
                cx.notify();
            }
        })
        .detach();
        picker
    }

    /// Closes what shows this computer's own folders, where a test that presses at random must not go.
    #[cfg(test)]
    pub(crate) fn leave_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        if self.step == Step::Folder {
            self.go(Step::Ai, window, cx);
        }
    }

    /// Puts the dialog on a step for a snapshot, as Next would, already in place.
    pub(crate) fn script(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |s, cx| s.set_value("Online store", window, cx));
        self.go(
            match step {
                "ai" => Step::Ai,
                "all" => Step::All,
                _ => Step::Folder,
            },
            window,
            cx,
        );
        if step == "naming"
            && let Some(folder) = &self.folder
        {
            folder.update(cx, |f, cx| f.name_folder(window, cx));
        }
        if step == "chosen"
            && let Some(folder) = self.folder.clone()
        {
            let long = std::path::absolute("crates/app/src/workspace").unwrap_or_default();
            folder.update(cx, |f, cx| f.go(&long.to_string_lossy(), window, cx));
        }
        self.from = 0.;
    }

    /// The model box of one choice, which the model list's "type my own" shows.
    fn row(config: AgentConfig, window: &mut Window, cx: &mut Context<Self>) -> AgentRow {
        let model = text_box(
            window,
            cx,
            SharedString::from(fstack_core::translate(prefs::get(cx).locale, "form.modelPh", None)),
            &config.model,
        );
        // A model typed by hand is the row's model, as the page's `onChange` makes it.
        cx.subscribe(&model, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.model_typed(&state, cx);
            }
        })
        .detach();
        AgentRow {
            config,
            typing: false,
            model,
        }
    }

    fn member(entry: &RosterEntry, window: &mut Window, cx: &mut Context<Self>) -> Member {
        let nick = text_box(
            window,
            cx,
            SharedString::from(fstack_core::translate(prefs::get(cx).locale, "form.nick", None)),
            &entry.name,
        );
        // The page forces a nickname to lower case as it is typed.
        cx.subscribe_in(&nick, window, |_, state, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                let text = state.read(cx).value().to_string();
                if text.to_lowercase() != text {
                    state.update(cx, |s, cx| s.set_value(text.to_lowercase(), window, cx));
                }
            }
        })
        .detach();
        Member {
            nick,
            agent: Self::row(
                AgentConfig {
                    agent: entry.agent,
                    model: entry.model.clone(),
                    effort: entry.effort.clone(),
                },
                window,
                cx,
            ),
            shared: entry.shared,
        }
    }

    /// "Add fallback": the other of claude and codex than the main AI, with its defaults.
    fn add_fallback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let agent = if self.orchestrator.config.agent == AgentKind::Codex {
            AgentKind::Claude
        } else {
            AgentKind::Codex
        };
        let row = Self::row(
            AgentConfig {
                agent,
                model: String::new(),
                effort: String::new(),
            },
            window,
            cx,
        );
        self.fallbacks.push(row);
        cx.notify();
    }

    /// "Add member": a codex with no nickname yet.
    fn add_member(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = RosterEntry {
            name: String::new(),
            agent: AgentKind::Codex,
            model: String::new(),
            effort: String::new(),
            shared: SharedVisibility::Auto,
        };
        let member = Self::member(&entry, window, cx);
        self.members.push(member);
        cx.notify();
    }

    /// Takes what was typed in a row's model box as that row's model.
    fn model_typed(&mut self, state: &Entity<InputState>, cx: &mut Context<Self>) {
        let text = state.read(cx).value().to_string();
        let rows = std::iter::once(&mut self.orchestrator)
            .chain(self.fallbacks.iter_mut())
            .chain(self.members.iter_mut().map(|m| &mut m.agent));
        if let Some(row) = rows.into_iter().find(|r| &r.model == state)
            && row.config.model != text
        {
            row.config.model = text;
            cx.notify();
        }
    }

    fn slot(&mut self, slot: Slot) -> &mut AgentRow {
        match slot {
            Slot::Orchestrator => &mut self.orchestrator,
            Slot::Fallback(i) => &mut self.fallbacks[i],
            Slot::Member(i) => &mut self.members[i].agent,
        }
    }

    fn edit(&mut self, slot: Slot, edit: AgentEdit, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.slot(slot);
        match edit {
            AgentEdit::Typing(on) => {
                row.typing = on;
                if on {
                    autofocus(&row.model, window, cx);
                }
            }
            AgentEdit::Config(config) => {
                let changed_agent = config.agent != row.config.agent;
                row.config = config;
                let model = row.model.clone();
                let text = row.config.model.clone();
                if changed_agent {
                    row.typing = false;
                }
                model.update(cx, |s, cx| {
                    if s.value().as_ref() != text {
                        s.set_value(text, window, cx);
                    }
                });
            }
        }
        cx.notify();
    }

    fn on_agent(&self, slot: Slot, cx: &mut Context<Self>) -> OnAgent {
        let this = cx.entity();
        Rc::new(move |edit, window, cx| this.update(cx, |form, cx| form.edit(slot, edit, window, cx)))
    }

    fn on_change(&self, cx: &mut Context<Self>) -> OnChange {
        let this = cx.entity();
        Rc::new(move |change, window, cx| {
            this.update(cx, |form, cx| {
                match change {
                    Change::Orchestrator(o) => {
                        form.orchestrator.config = o.clone();
                        form.orchestrator.typing = false;
                        form.config.orchestrator = o;
                    }
                    Change::Agents(a) => form.config.agents = a,
                    Change::Permission(Permission::Full) if form.config.permission != Permission::Full => {
                        form.full = Some(FullAccess::ask(window, cx, |form, yes, _, _| {
                            form.full = None;
                            if yes {
                                form.config.permission = Permission::Full;
                            }
                        }));
                    }
                    Change::Permission(p) => form.config.permission = p,
                    Change::Budget(n) => form.config.budget = n,
                    Change::MaxWorkers(n) => form.config.max_workers = n,
                    Change::Review(r) => form.config.review = r,
                }
                cx.notify();
            })
        })
    }

    /// The config the boxes and choices hold now, as the page's `save` sends it.
    fn collect(&self, cx: &App) -> WorkspaceConfig {
        let mut config = self.config.clone();
        config.name = self.name.read(cx).value().to_string();
        config.cwd = self.cwd.read(cx).value().to_string();
        config.instructions = self.instructions.read(cx).value().to_string();
        config.allow = self.allow.read(cx).value().split('\n').map(str::to_owned).collect();
        config.orchestrator = self.orchestrator.config.clone();
        config.fallbacks = self.fallbacks.iter().map(|row| row.config.clone()).collect();
        config.roster = self
            .members
            .iter()
            .map(|m| RosterEntry {
                name: m.nick.read(cx).value().to_string(),
                agent: m.agent.config.agent,
                model: m.agent.config.model.clone(),
                effort: m.agent.config.effort.clone(),
                shared: m.shared,
            })
            .collect();
        // The main AI's CLI is always allowed: picking it is allowing it.
        config.agents = AgentKind::ALL
            .into_iter()
            .filter(|a| config.agents.contains(a) || *a == config.orchestrator.agent)
            .collect();
        config
    }

    /// The message key of the refusal the form shows, for the tests.
    #[cfg(test)]
    pub(crate) fn error_key(&self) -> Option<&str> {
        self.error.as_ref().map(|e| e.key.as_str())
    }

    pub(crate) fn set_texts(&mut self, name: &str, cwd: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |s, cx| s.set_value(name.to_owned(), window, cx));
        self.cwd.update(cx, |s, cx| s.set_value(cwd.to_owned(), window, cx));
    }

    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        let config = self.collect(cx);
        let result = match &self.existing {
            Some(w) => backend::update(&self.env, &w.id, &config),
            None => backend::create(&self.env, &config),
        };
        match result {
            Ok(workspace) => cx.emit(FormEvent::Saved {
                workspace: Box::new(workspace),
                created: self.existing.is_none(),
            }),
            Err(err) => {
                self.error = Some(err);
                cx.notify();
            }
        }
    }

    pub(crate) fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(w) = &self.existing else { return };
        if !self.confirm_delete {
            self.confirm_delete = true;
            return cx.notify();
        }
        match backend::delete(&self.env, &w.id) {
            Ok(()) => cx.emit(FormEvent::Deleted),
            Err(err) => {
                self.error = Some(err);
                cx.notify();
            }
        }
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.cwd.read(cx).value().trim().to_owned();
        let env = self.env.clone();
        let picker = cx.new(|cx| FolderPicker::new(env, &start, window, cx));
        cx.subscribe_in(&picker, window, |this, _, event: &Picked, window, cx| {
            if let Picked::Folder(path) = event {
                this.cwd.update(cx, |s, cx| s.set_value(path.clone(), window, cx));
            }
            this.picker = None;
            cx.notify();
        })
        .detach();
        self.picker = Some(picker);
        cx.notify();
    }

    fn row_grid(ui: &Ui, cols: Vec<(Option<f32>, AnyElement)>) -> Div {
        // `grid gap-2 sm:grid-cols-[...]`: a fixed rem width per column, or the rest (None); stacked below `sm`.
        if !ui.sm() {
            return div()
                .flex()
                .flex_col()
                .gap(ui.r(0.5))
                .children(cols.into_iter().map(|(_, e)| e));
        }
        div()
            .flex()
            .items_center()
            .gap(ui.r(0.5))
            .children(cols.into_iter().map(|(width, element)| match width {
                Some(w) => div().flex_none().w(ui.r(w)).child(element),
                None => div().flex_1().min_w_0().child(element),
            }))
    }

    fn fields(
        &self,
        ui: &Ui,
        catalog: &Catalog,
        slot: Slot,
        spec: AgentSlot,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        agent_fields(ui, spec, catalog, &self.config.agents, self.on_agent(slot, cx))
    }

    /// A step of a new workspace: what is asked, and what to answer it with.
    fn step_body(
        &self,
        ui: &Ui,
        catalog: &Catalog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (SharedString, SharedString, Div) {
        let tk = ui.tk;
        match self.step {
            Step::Name => (
                ui.t("form.stepName"),
                ui.t("form.desc"),
                field(
                    ui,
                    ui.t("form.name"),
                    Some(ui.t("form.nameHint")),
                    TextField::new(ui, "ws-name", &self.name),
                ),
            ),
            Step::Ai => (
                ui.t("form.stepAi"),
                ui.t("form.aiHint"),
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(1.25))
                    .child(main_ai(
                        ui,
                        self.orchestrator.config.agent,
                        &self.on_change(cx),
                        window,
                        cx,
                    ))
                    .child(self.orchestrator_model(ui, catalog, cx)),
            ),
            Step::Folder | Step::All => {
                let cwd = self.cwd.read(cx).value();
                let line = div().flex().items_center().gap(ui.r(0.375)).text(ui, Size::Sm);
                (
                    ui.t("form.stepFolder"),
                    ui.t("form.stepFolderHint"),
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui.r(0.75))
                        .children(self.folder.clone())
                        .child(if cwd.is_empty() {
                            line.text_color(tk.muted_foreground)
                                .child(icon("circle-dashed", ui.r(1.), tk.muted_foreground))
                                .child(ui.t("form.noFolder"))
                        } else {
                            line.child(icon("folder-open", ui.r(1.), tk.foreground))
                                .child(ui.t("form.worksIn"))
                                .child(
                                    // The end of a long path says which folder it is.
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_start()
                                        .mono(ui, Size::Sm)
                                        .child(cwd),
                                )
                        }),
                )
            }
        }
    }

    /// The dialog of a new workspace, a step at a time.
    fn steps(&self, ui: &Ui, catalog: &Catalog, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) -> Dialog {
        let tk = ui.tk;
        let (title, about, body) = self.step_body(ui, catalog, window, cx);
        let at = self.step as usize;
        let bars = [Step::Name, Step::Ai, Step::Folder].map(|s| {
            div()
                .h(ui.r(0.25))
                .w(ui.r(2.))
                .rounded_full()
                .bg(if s <= self.step { tk.foreground } else { tk.border })
        });
        let body = div()
            .relative()
            .track_focus(&self.focus)
            // Enter goes on from the name, a typed model, and a step that holds the keys itself.
            .when(self.step != Step::Folder, |d| {
                d.on_action(cx.listener(|this, _: &Enter, window, cx| this.next(window, cx)))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter" && this.focus.is_focused(window) {
                            this.next(window, cx);
                        }
                    }))
            })
            .flex()
            .flex_col()
            .gap(ui.r(1.25))
            // Every step is as tall, so that Next stays under the pointer.
            .min_h(ui.r(24.5))
            .child(dialog_header(ui, title, about, Some(Size::Lg)))
            .child(body);
        // The test scheduler would never go idle while a frame is asked for.
        #[cfg(not(test))]
        let body = if self.from == 0. {
            body.into_any_element()
        } else {
            let from = ui.r(1.5) * self.from;
            body.with_animation(
                ("form-step", at),
                Animation::new(std::time::Duration::from_millis(260)).with_easing(ease_out_quint()),
                move |d, t| d.opacity(t).left(from * (1. - t)),
            )
            .into_any_element()
        };
        let back = [None, Some(Step::Name), Some(Step::Ai)][at.min(2)];
        let footer = dialog_footer(ui)
            .items_center()
            .justify_between()
            .child(self.back_button(ui, back, cx))
            .child(if self.step == Step::Folder {
                div()
                    .flex()
                    .items_center()
                    .gap(ui.r(1.))
                    .child(
                        div()
                            .id("form-advanced")
                            .debug_selector(|| "form-advanced".into())
                            .text(ui, Size::Sm)
                            .underline()
                            .cursor_pointer()
                            .hover(move |s| s.text_color(tk.muted_foreground))
                            .on_click(cx.listener(|this, _, window, cx| this.go(Step::All, window, cx)))
                            .child(ui.t("form.advanced")),
                    )
                    .child(
                        div().debug_selector(|| "workspace-save".into()).child(
                            Button::new("workspace-save", ui)
                                .disabled(self.cwd.read(cx).value().is_empty())
                                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                                .child(ui.t("form.create")),
                        ),
                    )
                    .into_any_element()
            } else {
                div()
                    .debug_selector(|| "form-next".into())
                    .child(
                        Button::new("form-next", ui)
                            .disabled(self.name.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|this, _, window, cx| this.next(window, cx)))
                            .child(ui.t("form.next")),
                    )
                    .into_any_element()
            });
        dialog
            .max_w(36.)
            .child(div().flex().gap(ui.r(0.375)).children(bars))
            .child(body)
            .children(self.refusal(ui))
            .child(footer)
    }

    fn back_button(&self, ui: &Ui, to: Option<Step>, cx: &mut Context<Self>) -> AnyElement {
        let Some(to) = to else {
            return div().into_any_element();
        };
        div()
            .debug_selector(|| "form-back".into())
            .child(
                Button::new("form-back", ui)
                    .variant(Variant::Ghost)
                    .on_click(cx.listener(move |this, _, window, cx| this.go(to, window, cx)))
                    .child(icon("arrow-left", ui.r(1.), ui.tk.foreground))
                    .child(ui.t("form.back")),
            )
            .into_any_element()
    }

    /// Why the workspace was not saved.
    fn refusal(&self, ui: &Ui) -> Option<Div> {
        self.error.as_ref().map(|err| {
            div()
                .rounded(ui.radius(1.4))
                .bg(ui.tk.muted)
                .px(ui.r(0.75))
                .py(ui.r(0.5))
                .text(ui, Size::Sm)
                .child(err.text(ui.locale))
        })
    }

    fn orchestrator_model(&self, ui: &Ui, catalog: &Catalog, cx: &mut Context<Self>) -> impl IntoElement {
        let spec = AgentSlot {
            id: "orch",
            row: &self.orchestrator,
            empty: ui.t("common.default"),
            pick_agent: false,
        };
        let parts = self.fields(ui, catalog, Slot::Orchestrator, spec, cx);
        let mut it = parts.into_iter();
        let (model, effort) = (it.next().unwrap(), it.next().unwrap());
        field(
            ui,
            ui.t("form.orchModel"),
            Some(ui.t("form.orchModelHint")),
            Self::row_grid(ui, vec![(None, model), (Some(8.), effort)]),
        )
    }

    fn fallback_rows(&self, ui: &Ui, catalog: &Catalog, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let rows = self.fallbacks.iter().enumerate().map(|(i, row)| {
            let id = format!("f{i}");
            let spec = AgentSlot {
                id: &id,
                row,
                empty: ui.t("common.default"),
                pick_agent: true,
            };
            let mut parts = self.fields(ui, catalog, Slot::Fallback(i), spec, cx).into_iter();
            let (agent, model, effort) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
            let remove = Button::new(SharedString::from(format!("fallback-remove-{i}")), ui)
                .variant(Variant::Ghost)
                .size(BtnSize::Icon)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.fallbacks.remove(i);
                    cx.notify();
                }))
                .child(icon("x", ui.r(1.), tk.foreground));
            Self::row_grid(
                ui,
                vec![
                    (
                        Some(4.5),
                        div()
                            .text(ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .child(ui.tp("form.fallbackN", &[("n", Param::from(i as u64 + 1))]))
                            .into_any_element(),
                    ),
                    (Some(7.5), agent),
                    (None, model),
                    (Some(8.), effort),
                    (Some(2.), remove.into_any_element()),
                ],
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(ui.r(0.5))
            .child(label(ui, ui.t("form.fallbacks")))
            .child(hint(ui, ui.t("form.fallbacksHint")))
            .children(rows)
            .child(
                div().flex().child(
                    Button::new("fallback-add", ui)
                        .variant(Variant::Outline)
                        .size(BtnSize::Sm)
                        .on_click(cx.listener(|this, _, window, cx| this.add_fallback(window, cx)))
                        .child(icon("plus", ui.r(0.875), tk.foreground))
                        .child(ui.t("form.addFallback")),
                ),
            )
    }

    fn team_rows(&self, ui: &Ui, catalog: &Catalog, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let rows = self.members.iter().enumerate().map(|(i, m)| {
            let id = format!("r{i}");
            let spec = AgentSlot {
                id: &id,
                row: &m.agent,
                empty: ui.t("common.auto"),
                pick_agent: true,
            };
            let mut parts = self.fields(ui, catalog, Slot::Member(i), spec, cx).into_iter();
            let (agent, model, effort) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
            let shared = {
                let this = cx.entity();
                Select::new(
                    ui,
                    format!("r{i}-shared"),
                    match m.shared {
                        SharedVisibility::Auto => "__default",
                        SharedVisibility::On => "on",
                        SharedVisibility::Off => "off",
                    },
                    vec![
                        SelectOption::new("circle-dashed", "__default", ui.t("form.sharedAuto")),
                        SelectOption::new("eye", "on", ui.t("form.sharedOn")),
                        SelectOption::new("eye-off", "off", ui.t("form.sharedOff")),
                    ],
                    move |choice, _, cx| {
                        let value = match choice.as_ref() {
                            "on" => SharedVisibility::On,
                            "off" => SharedVisibility::Off,
                            _ => SharedVisibility::Auto,
                        };
                        this.update(cx, |form, cx| {
                            form.members[i].shared = value;
                            cx.notify();
                        });
                    },
                )
            };
            let remove = Button::new(SharedString::from(format!("member-remove-{i}")), ui)
                .variant(Variant::Ghost)
                .size(BtnSize::Icon)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.members.remove(i);
                    cx.notify();
                }))
                .child(icon("x", ui.r(1.), tk.foreground));
            let nick = TextField::new(ui, format!("r{i}-nick"), &m.nick);
            if ui.sm() {
                // Two rows of one grid: the shared choice sits under the CLI and the model.
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.5))
                    .child(Self::row_grid(
                        ui,
                        vec![
                            (Some(8.), nick.into_any_element()),
                            (Some(7.5), agent),
                            (None, model),
                            (Some(8.), effort),
                            (Some(2.), remove.into_any_element()),
                        ],
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(ui.r(0.5))
                            .child(div().flex_none().w(ui.r(8.)))
                            .child(div().flex_1().min_w_0().child(shared))
                            .child(div().flex_none().w(ui.r(11.5))),
                    )
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.5))
                    .rounded(ui.radius(1.4))
                    .border_1()
                    .border_color(tk.border)
                    .p(ui.r(0.5))
                    .child(nick)
                    .child(agent)
                    .child(model)
                    .child(effort)
                    .child(shared)
                    .child(remove)
            }
        });
        div()
            .flex()
            .flex_col()
            .gap(ui.r(0.5))
            .child(label(ui, ui.t("form.team")))
            .child(hint(ui, ui.t("form.teamHint")))
            .children(rows)
            .child(
                div().flex().child(
                    Button::new("member-add", ui)
                        .variant(Variant::Outline)
                        .size(BtnSize::Sm)
                        .on_click(cx.listener(|this, _, window, cx| this.add_member(window, cx)))
                        .child(icon("plus", ui.r(0.875), tk.foreground))
                        .child(ui.t("form.addMember")),
                ),
            )
    }

    /// `Skills`: bundled and learned skills, and whether each CLI here, and in every project, already has them.
    fn skills_panel(&self, ui: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let cwd = self.existing.as_ref().map(|w| w.config.cwd.clone()).unwrap_or_default();
        let badge = |on: bool, text: SharedString, mark: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(ui.r(0.25))
                .rounded_full()
                .border_1()
                .when(!on, |d| d.border_dashed())
                .border_color(if on { tk.foreground.opacity(0.4) } else { tk.border })
                .px(ui.r(0.5))
                .py(ui.r(0.125))
                .text(ui, Size::Rem(0.6875))
                .text_color(if on { tk.foreground } else { tk.muted_foreground })
                .child(mark)
                .child(text)
        };
        let items = self.skills.iter().map(|s| {
            let all = AgentKind::ALL.iter().all(|a| s.installed.contains(a));
            let name = s.name.clone();
            let install = |everywhere: bool, id: String, label: SharedString, ghost: bool, cx: &mut Context<Self>| {
                let (cwd, name) = (cwd.clone(), name.clone());
                Button::new(SharedString::from(id), ui)
                    .variant(if ghost { Variant::Ghost } else { Variant::Outline })
                    .size(BtnSize::Sm)
                    .pill()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match backend::install_skill(std::path::Path::new(&cwd), &this.env.home, &name, everywhere) {
                            Ok(()) => {
                                this.error = None;
                                this.skills = backend::skills(std::path::Path::new(&cwd), &this.env.home);
                            }
                            Err(err) => this.error = Some(err),
                        }
                        cx.notify();
                    }))
                    .child(label)
            };
            div()
                .flex()
                .items_start()
                .gap(ui.r(0.75))
                .rounded(ui.radius(1.4))
                .border_1()
                .border_color(tk.border)
                .p(ui.r(0.75))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(ui.r(0.25))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(ui.r(0.5))
                                .child(div().mono(ui, Size::Sm).medium().child(s.name.clone()))
                                .children(s.learned.unwrap_or(false).then(|| {
                                    div()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(tk.border)
                                        .px(ui.r(0.5))
                                        .py(ui.r(0.125))
                                        .text(ui, Size::Rem(0.6875))
                                        .text_color(tk.muted_foreground)
                                        .child(ui.t("skills.learned"))
                                })),
                        )
                        .child(
                            div()
                                .relaxed(ui)
                                .text_color(tk.muted_foreground)
                                .child(s.description.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(ui.r(0.375))
                                .pt(ui.r(0.125))
                                .children(AgentKind::ALL.into_iter().map(|a| {
                                    let on = s.installed.contains(&a);
                                    badge(
                                        on,
                                        crate::ui::agent_name(a).into(),
                                        if on {
                                            icon("check", ui.r(0.75), tk.foreground).into_any_element()
                                        } else {
                                            agent_mark(a, ui.r(0.75), tk.muted_foreground).into_any_element()
                                        },
                                    )
                                }))
                                .children(s.learned.unwrap_or(false).then(|| {
                                    badge(
                                        s.everywhere,
                                        ui.t("skills.everywhere"),
                                        icon(
                                            if s.everywhere { "check" } else { "globe" },
                                            ui.r(0.75),
                                            if s.everywhere {
                                                tk.foreground
                                            } else {
                                                tk.muted_foreground
                                            },
                                        )
                                        .into_any_element(),
                                    )
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .items_end()
                        .gap(ui.r(0.375))
                        .child(install(
                            false,
                            format!("skill-{}", s.name),
                            ui.t(if all { "skills.reinstall" } else { "skills.install" }),
                            all,
                            cx,
                        ))
                        .children(s.learned.unwrap_or(false).then(|| {
                            install(
                                true,
                                format!("skill-all-{}", s.name),
                                ui.t("skills.installEverywhere"),
                                s.everywhere,
                                cx,
                            )
                        })),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(ui.r(0.5))
            .child(label(ui, ui.t("skills.title")))
            .child(hint(ui, ui.t("skills.hint")))
            .children(self.skills.is_empty().then(|| {
                div()
                    .text(ui, Size::Sm)
                    .text_color(tk.muted_foreground)
                    .child(ui.t("skills.none"))
            }))
            .children(items)
    }
}

impl Render for WorkspaceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = &Ui::new(window, cx);
        let tk = ui.tk;
        let editing = self.existing.is_some();
        let catalog = cx.global::<Models>().0.clone();
        let this = cx.entity();
        let close = move |_: &mut Window, cx: &mut App| this.update(cx, |_, cx| cx.emit(FormEvent::Closed));
        let dialog = Dialog::new(ui, "workspace", close).max_h(0.9);
        if self.step != Step::All {
            return div()
                .absolute()
                .inset_0()
                .child(self.steps(ui, &catalog, dialog, window, cx));
        }

        let identity = div()
            .flex()
            .gap(ui.r(1.))
            .when(!ui.sm(), |d| d.flex_col())
            .child(div().flex_1().min_w_0().child(field(
                ui,
                ui.t("form.name"),
                None,
                TextField::new(ui, "ws-name", &self.name),
            )))
            .child(
                div().flex_1().min_w_0().child(field(
                    ui,
                    ui.t("form.folder"),
                    None,
                    div()
                        .flex()
                        .gap(ui.r(0.375))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(TextField::new(ui, "ws-cwd", &self.cwd).mono()),
                        )
                        .child(
                            Button::new("folder-browse", ui)
                                .variant(Variant::Outline)
                                .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx)))
                                .child(icon("folder-open", ui.r(1.), tk.foreground))
                                .child(ui.t("folder.browse")),
                        ),
                )),
            );
        let on_change = self.on_change(cx);
        let defaults = fstack_core::WorkspaceDefaults {
            orchestrator: self.orchestrator.config.clone(),
            agents: self.config.agents.clone(),
            permission: self.config.permission,
            budget: self.config.budget,
            max_workers: self.config.max_workers,
            review: self.config.review,
        };
        let advanced = self.advanced.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(ui.r(1.25))
                .child(self.orchestrator_model(ui, &catalog, cx))
                .child(self.fallback_rows(ui, &catalog, cx))
                .child(self.team_rows(ui, &catalog, cx))
                .child(field(
                    ui,
                    ui.t("form.instructions"),
                    Some(ui.t("form.instructionsHint")),
                    TextArea::new(ui, "ws-instructions", &self.instructions),
                ))
                .child(limit_fields(
                    ui,
                    &self.limits,
                    self.config.review,
                    on_change.clone(),
                    window,
                    cx,
                ))
                .child(permission_choice(
                    ui,
                    self.config.permission,
                    on_change.clone(),
                    window,
                    cx,
                ))
                .children(
                    matches!(self.config.permission, Permission::Edit | Permission::Auto).then(|| {
                        field(
                            ui,
                            ui.t("form.allow"),
                            Some(ui.t("form.allowHint")),
                            TextArea::new(ui, "ws-allow", &self.allow).mono(),
                        )
                    }),
                )
                .children(editing.then(|| self.skills_panel(ui, cx)))
        });
        let form = div()
            // The page's form is sent by Enter in any one-line box; a box of many lines keeps the key.
            .on_action(cx.listener(|this, _: &Enter, _, cx| this.save(cx)))
            .flex()
            .flex_col()
            .gap(ui.r(1.25))
            .child(identity)
            .child(div().mt(-ui.r(0.75)).child(hint(ui, ui.t("form.folderHint"))))
            .child(ai_choice(ui, &defaults, on_change, window, cx))
            .children(editing.then(|| {
                div().flex().child(
                    div()
                        .id("advanced-toggle")
                        .text(ui, Size::Sm)
                        .underline()
                        .cursor_pointer()
                        .hover(move |s| s.text_color(tk.muted_foreground))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.advanced = !this.advanced;
                            cx.notify();
                        }))
                        .child(ui.t(if self.advanced {
                            "form.advancedHide"
                        } else {
                            "form.advanced"
                        })),
                )
            }))
            .children(advanced);
        let footer = dialog_footer(ui)
            .items_center()
            .justify_between()
            .child(if editing {
                Button::new("workspace-delete", ui)
                    .variant(Variant::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.delete(cx)))
                    .child(ui.t(if self.confirm_delete {
                        "form.deleteConfirm"
                    } else {
                        "form.delete"
                    }))
                    .into_any_element()
            } else {
                self.back_button(ui, Some(Step::Folder), cx)
            })
            .child(
                Button::new("workspace-save", ui)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                    .child(ui.t(if editing { "common.save" } else { "form.create" })),
            );
        let dialog = dialog
            .max_w(42.)
            .child(dialog_header(
                ui,
                ui.t(if editing { "form.titleEdit" } else { "form.titleNew" }),
                ui.t("form.desc"),
                Some(Size::Lg),
            ))
            .child(form)
            .children(self.refusal(ui))
            .child(footer);
        div()
            .absolute()
            .inset_0()
            .child(dialog)
            .children(self.picker.clone())
            .children(self.full.clone())
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{AgentEdit, Change, Env, Permission, Slot, Step, WorkspaceForm, prefs};
    use crate::fields::FullAnswer;
    use gpui_kit::{AppContext as _, TestAppContext};

    #[gpui_kit::test]
    fn a_model_typed_by_hand_is_the_rows_model(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(prefs::Prefs::default(), None, cx);
            cx.set_global(crate::fields::Models(fstack_core::Catalog::default()));
        });
        let window = cx.add_window(|window, cx| WorkspaceForm::new(env, None, window, cx));
        // The box is drawn only on the advanced part, once "type my own" is chosen; it must be on screen to take typing.
        window
            .update(cx, |form, window, cx| {
                form.step = Step::All;
                form.orchestrator.typing = true;
                crate::ui::autofocus(&form.orchestrator.model, window, cx);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_input(window.into(), "my-model");
        cx.run_until_parked();
        window
            .read_with(cx, |form, cx| {
                assert_eq!(form.collect(cx).orchestrator.model, "my-model");
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn full_access_is_chosen_only_once_the_risk_is_taken(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(prefs::Prefs::default(), None, cx);
            cx.set_global(crate::fields::Models(fstack_core::Catalog::default()));
        });
        let window = cx.add_window(|window, cx| WorkspaceForm::new(env, None, window, cx));
        for (yes, level) in [(false, Permission::Edit), (true, Permission::Full)] {
            let on = window.update(cx, |form, _, cx| form.on_change(cx)).unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                on(Change::Permission(Permission::Full), window, cx)
            })
            .unwrap();
            let (now, ask) = window
                .read_with(cx, |f, _| (f.config.permission, f.full.clone()))
                .unwrap();
            assert_eq!(now, Permission::Edit);
            ask.expect("the question is up")
                .update(cx, |_, cx| cx.emit(FullAnswer(yes)));
            cx.run_until_parked();
            assert_eq!(window.read_with(cx, |f, _| f.config.permission).unwrap(), level);
        }
    }

    #[gpui_kit::test]
    fn a_fallback_and_a_member_added_to_the_form_are_saved(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(prefs::Prefs::default(), None, cx);
            cx.set_global(crate::fields::Models(fstack_core::Catalog::default()));
        });
        let window = cx.add_window(|window, cx| WorkspaceForm::new(env, None, window, cx));
        window
            .update(cx, |form, window, cx| {
                form.add_fallback(window, cx);
                form.add_member(window, cx);
                form.members[0]
                    .nick
                    .update(cx, |s, cx| s.set_value("tester", window, cx));
            })
            .unwrap();
        window
            .read_with(cx, |form, cx| {
                let config = form.collect(cx);
                // Claude is the main AI by default, so the fallback is the other one.
                assert_eq!(config.fallbacks.len(), 1);
                assert_eq!(config.fallbacks[0].agent, fstack_core::AgentKind::Codex);
                assert_eq!(config.roster.len(), 1);
                assert_eq!(config.roster[0].agent, fstack_core::AgentKind::Codex);
            })
            .unwrap();
    }

    /// A new workspace's form on screen, with the caret in its name.
    fn open(cx: &mut TestAppContext) -> (gpui_kit::WindowHandle<WorkspaceForm>, Env, tempfile::TempDir) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(prefs::Prefs::default(), None, cx);
            cx.set_global(crate::fields::Models(fstack_core::Catalog::default()));
        });
        let form_env = env.clone();
        let window = cx.add_window(|window, cx| WorkspaceForm::new(form_env, None, window, cx));
        cx.run_until_parked();
        (window, env, data)
    }

    #[gpui_kit::test]
    fn a_folder_with_a_space_in_its_name_can_be_typed(cx: &mut TestAppContext) {
        let (window, _env, _data) = open(cx);
        window
            .update(cx, |form, window, cx| form.go(Step::All, window, cx))
            .unwrap();
        let typed = |cx: &mut TestAppContext, text: &str| {
            window
                .update(cx, |form, window, cx| crate::ui::autofocus(&form.cwd, window, cx))
                .unwrap();
            cx.run_until_parked();
            for c in text.chars() {
                cx.simulate_input(window.into(), &c.to_string());
            }
            cx.run_until_parked();
            window.read_with(cx, |form, cx| form.collect(cx).cwd).unwrap()
        };
        assert_eq!(typed(cx, "C:\\my app"), "C:\\my app");
        assert_eq!(
            typed(cx, "\"C:\\my app\""),
            "C:\\my app",
            "the quotes of Copy as path still go"
        );
    }

    #[gpui_kit::test]
    fn a_workspace_is_made_in_three_steps_in_a_new_folder(cx: &mut TestAppContext) {
        let (window, env, data) = open(cx);
        let step = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            window.read_with(cx, |form, _| form.step).unwrap()
        };
        cx.simulate_keystrokes(window.into(), "enter");
        assert_eq!(step(cx), Step::Name, "it waits for a name");
        cx.simulate_input(window.into(), "Shop: one");
        cx.simulate_keystrokes(window.into(), "enter");
        assert_eq!(step(cx), Step::Ai);
        cx.simulate_keystrokes(window.into(), "enter");
        assert_eq!(step(cx), Step::Folder);

        let cwd = |cx: &mut TestAppContext| window.read_with(cx, |form, cx| form.collect(cx).cwd).unwrap();
        assert_eq!(cwd(cx), "", "where the browser starts is not a choice");
        let folder = window.read_with(cx, |form, _| form.folder.clone()).unwrap().unwrap();
        let root = data.path().to_string_lossy().into_owned();
        let name = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    folder.update(cx, |f, cx| {
                        f.go(&root, window, cx);
                        f.name_folder(window, cx);
                    })
                })
                .unwrap();
            cx.run_until_parked();
        };
        name(cx);
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert_eq!(cwd(cx), root);
        assert!(!data.path().join("Shop one").exists(), "Escape left only the name box");
        name(cx);
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let made = data.path().join("Shop one");
        assert!(made.is_dir());
        assert_eq!(cwd(cx), made.to_string_lossy());

        // The choices stay when a step is seen again.
        for to in [Step::Ai, Step::Name, Step::Folder, Step::All, Step::Folder] {
            window.update(cx, |form, window, cx| form.go(to, window, cx)).unwrap();
            assert_eq!(step(cx), to);
        }
        assert_eq!(cwd(cx), made.to_string_lossy());
        window.update(cx, |form, _, cx| form.save(cx)).unwrap();
        let saved = crate::backend::workspaces(&env);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].config.name, "Shop: one");
        assert_eq!(saved[0].config.cwd, made.to_string_lossy());
    }

    #[gpui_kit::test]
    fn enter_in_a_one_line_box_saves_the_form(cx: &mut TestAppContext) {
        let (window, env, data) = open(cx);
        window
            .update(cx, |form, window, cx| {
                form.go(Step::All, window, cx);
                let folder = data.path().to_string_lossy().into_owned();
                form.cwd.update(cx, |s, cx| s.set_value(folder, window, cx));
            })
            .unwrap();
        cx.simulate_input(window.into(), "Shop");
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        let made = crate::backend::workspaces(&env);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].config.name, "Shop");
    }

    #[gpui_kit::test]
    fn enter_in_a_box_of_many_lines_breaks_the_line(cx: &mut TestAppContext) {
        let (window, env, data) = open(cx);
        window
            .update(cx, |form, window, cx| {
                let folder = data.path().to_string_lossy().into_owned();
                form.set_texts("Shop", &folder, window, cx);
                form.step = Step::All;
                form.instructions.update(cx, |s, cx| s.focus(window, cx));
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_input(window.into(), "a");
        cx.simulate_keystrokes(window.into(), "enter");
        cx.simulate_input(window.into(), "b");
        cx.run_until_parked();
        assert!(crate::backend::workspaces(&env).is_empty(), "nothing is saved");
        assert_eq!(
            window.read_with(cx, |form, cx| form.collect(cx).instructions).unwrap(),
            "a\nb"
        );
    }

    #[gpui_kit::test]
    fn choosing_to_type_a_model_puts_the_caret_in_its_box(cx: &mut TestAppContext) {
        let (window, _env, _data) = open(cx);
        window
            .update(cx, |form, window, cx| {
                form.step = Step::All;
                form.edit(Slot::Orchestrator, AgentEdit::Typing(true), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_input(window.into(), "my-model");
        cx.run_until_parked();
        assert_eq!(
            window
                .read_with(cx, |form, cx| form.collect(cx).orchestrator.model)
                .unwrap(),
            "my-model"
        );
    }
}
