//! `components/feed/composer.tsx`: the message box under the feed, its menus, its attachments and how a message is sent.

use super::menu::{APP_COMMANDS, Menu, MenuItem, Trigger, menu_items, opens_with_command, panel, trigger_at};
use crate::backend::{self, Answer, Env, Failure};
use crate::fields::{permission_icon, permission_text};
use crate::ui::{
    BtnSize, Button, HoverIf, Select, SelectOption, Size, Tip, Tw, Ui, Variant, agent_mark, agent_name, icon, on_answer,
};
use base64::Engine as _;
use fstack_agents::protocol::parse_task_line;
use fstack_core::{AgentKind, BoardEdit, CliCommand, Locale, Params, Permission, Session};
use gpui_kit::component::input::{Enter, Escape, IndentInline, InputEvent, MoveDown, MoveUp, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAX_FILE: u64 = 20 * 1024 * 1024;

/// What the CLI listed for a folder is trusted this long, as the page's `staleTime`.
const COMMANDS_FRESH: Duration = Duration::from_secs(30);

/// Ids of attachments, across every composer, so a chip keeps its element id when another one is removed.
static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

/// What the composer tells the page.
pub enum ComposerEvent {
    /// A session's pill was pressed: write to it.
    To(String),
    /// Another level was picked for the workspace.
    Permission(Permission),
}

/// A CLI command, skill or plugin picked from a menu, and the CLI it was listed for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Route {
    name: String,
    agent: AgentKind,
}

enum Stored {
    Saving,
    /// The full path the runtime saved it at.
    Saved(String),
    Failed(Failure),
}

struct Attachment {
    id: u64,
    name: String,
    stored: Stored,
}

/// A file on its way to an attachment: from disk (picked or dropped), or bytes (a pasted image).
enum Incoming {
    Path(PathBuf),
    Bytes { name: String, bytes: Vec<u8> },
}

/// What a message did.
enum Done {
    /// An fstack command ran: nothing went to a CLI.
    App,
    Sent,
}

/// What the runtime is asked for one message, fixed when it is submitted.
struct Job {
    env: Env,
    id: String,
    to: String,
    text: String,
    paths: Vec<String>,
    via: Option<Route>,
    tied: Vec<Route>,
    agent: Option<AgentKind>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Up,
    Down,
    Tab,
    Escape,
    Enter,
}

/// A refusal of the composer's own, in the words of the page.
fn refuse(key: &str) -> Failure {
    Failure {
        key: key.into(),
        params: Params::new(),
        raw: None,
    }
}

/// `/^\/([\w-]+)(?:\s+([\s\S]*))?$/` on the trimmed text: the command and what follows it.
fn app_command(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim().strip_prefix('/')?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(rest.len());
    let (name, tail) = rest.split_at(end);
    let spaced = tail.is_empty() || tail.starts_with(char::is_whitespace);
    (!name.is_empty() && spaced).then(|| (name, tail.trim()))
}

async fn run_app(env: &Env, id: &str, to: &str, command: &str, arg: &str) -> Result<(), Failure> {
    match command {
        "stop" => backend::stop(env, id, Some(to)),
        "stop-all" => backend::stop(env, id, None),
        "resume" => backend::resume(env, id),
        "goal" => backend::edit_board(env, id, &BoardEdit::Goal { goal: arg.into() }),
        "learn-my-flow" => backend::learn(env, id, to, arg).await,
        "interrogate" => backend::interrogate(env, id, arg).await,
        _ => {
            let task = parse_task_line(arg).ok_or_else(|| refuse("cmd.taskUsage"))?;
            backend::edit_board(
                env,
                id,
                &BoardEdit::Add {
                    title: task.title,
                    owner: task.owner,
                },
            )
        }
    }
}

/// The page's `mutationFn`: an fstack command runs here, anything else goes to the session as text.
async fn deliver(job: Job) -> Result<Done, Failure> {
    let Job {
        env,
        id,
        to,
        text,
        paths,
        via,
        tied,
        agent,
    } = job;
    let trimmed = text.trim();
    if let Some((name, arg)) = app_command(trimmed)
        .filter(|(name, _)| APP_COMMANDS.contains(name) && via.as_ref().is_none_or(|v| v.name != *name))
    {
        run_app(&env, &id, &to, name, arg).await?;
        return Ok(Done::App);
    }
    // Full paths: the message may wait in a queue while the workspace moves to another folder.
    let attached = if paths.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = paths.iter().map(|p| format!("- {p}")).collect();
        format!("\n\nAttached files:\n{}", list.join("\n"))
    };
    // The CLI the command was picked for, not whatever the session shows now: the runtime refuses it if they differ.
    let head = trimmed
        .strip_prefix('/')
        .map(|rest| &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())])
        .filter(|head| !head.is_empty());
    let mentions: Vec<Route> = tied.into_iter().filter(|x| text.contains(&x.name)).collect();
    let routes: Vec<&Route> = via
        .iter()
        .filter(|v| Some(v.name.as_str()) == head)
        .chain(&mentions)
        .collect();
    // One message goes to one CLI: commands and skills picked for two cannot both be read.
    if routes.iter().any(|r| r.agent != routes[0].agent) {
        return Err(refuse("err.mixedCli"));
    }
    let claim = routes.first().map(|r| r.agent).or(agent);
    let body = format!(
        "{}{attached}",
        if trimmed.is_empty() {
            "(see the attached files)"
        } else {
            trimmed
        }
    );
    backend::send(&env, &id, &to, &body, claim, !mentions.is_empty())?;
    Ok(Done::Sent)
}

/// Reads a file (or takes the bytes), and has the runtime keep it under the folder's `.fstack/attachments`.
fn store(env: &Env, id: &str, name: &str, from: Incoming) -> Result<String, Failure> {
    let bytes = match from {
        Incoming::Path(path) => std::fs::read(path).map_err(|e| Failure {
            key: String::new(),
            params: Params::new(),
            raw: Some(e.to_string()),
        })?,
        Incoming::Bytes { bytes, .. } => bytes,
    };
    backend::attach(env, id, name, &base64::engine::general_purpose::STANDARD.encode(bytes))
}

pub struct Composer {
    env: Env,
    workspace: String,
    input: Entity<TextareaState>,
    /// The workspace folder: project commands and skills depend on it, and so do the attachments' paths.
    cwd: String,
    sessions: Vec<(String, AgentKind)>,
    permission: Permission,
    to: String,
    /// The entry the menu highlights.
    active: usize,
    menu_closed: bool,
    files: Vec<Attachment>,
    /// A CLI command picked from the "/" menu whose name may also be an fstack command: it goes to the CLI.
    via_cli: Option<Route>,
    /// Skills and plugins put in by a CLI's own syntax ($name for codex): the message is for that CLI while they are in it.
    tied: Vec<Route>,
    /// Moved through the menu with the arrow keys since the last edit: Enter then sends what is highlighted.
    navigated: bool,
    sending: bool,
    error: Option<Failure>,
    /// What each CLI listed, by folder and CLI.
    cli: HashMap<(String, &'static str), (Instant, Vec<CliCommand>)>,
    loading: HashSet<(String, &'static str)>,
    /// What the box's placeholder was written for.
    placeholder: Option<(String, Locale)>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    pub fn new(env: Env, workspace_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Plain Enter never makes a newline: the key handlers below send, and Shift+Enter breaks the line.
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 11).submit_on_enter(true));
        let subs = vec![
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.changed(window, cx),
                InputEvent::Focus => {
                    this.menu_closed = false;
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.menu_closed = true;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {}
            }),
            // The caret moving changes the token under it.
            cx.observe(&input, |_, _, cx| cx.notify()),
        ];
        Composer {
            env,
            workspace: workspace_id,
            input,
            cwd: String::new(),
            sessions: Vec::new(),
            permission: Permission::Edit,
            to: "orchestrator".into(),
            active: 0,
            menu_closed: false,
            files: Vec::new(),
            via_cli: None,
            tied: Vec::new(),
            navigated: false,
            sending: false,
            error: None,
            cli: HashMap::new(),
            loading: HashSet::new(),
            placeholder: None,
            _subs: subs,
        }
    }

    /// What the page knows that decides what the box offers: called on every change of it, so it only notifies when one
    /// of them is not what it was.
    pub fn set_context(
        &mut self,
        cwd: &str,
        permission: Permission,
        sessions: &[Session],
        to: &str,
        cx: &mut Context<Self>,
    ) {
        let roster: Vec<(String, AgentKind)> = sessions.iter().map(|s| (s.name.clone(), s.agent)).collect();
        if self.cwd == cwd && self.permission == permission && self.sessions == roster && self.to == to {
            return;
        }
        // Attachment paths are of the folder they were saved in: another folder has no such files.
        if self.cwd != cwd {
            self.cwd = cwd.into();
            self.files.clear();
        }
        self.sessions = roster;
        self.permission = permission;
        self.to = to.into();
        cx.notify();
    }

    /// `ComposerHandle.insert`: puts `piece` at the caret (replacing a selection), spaced from the words around it, and
    /// focuses the box.
    pub fn insert(&mut self, piece: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (text, range) = {
            let input = self.input.read(cx);
            (input.value().to_string(), input.selected_range())
        };
        let (before, after) = (&text[..range.start], &text[range.end..]);
        let lead = if !before.is_empty() && !before.ends_with(char::is_whitespace) {
            " "
        } else {
            ""
        };
        let tail = if after.starts_with(char::is_whitespace) {
            ""
        } else {
            " "
        };
        let piece = format!("{lead}{piece}{tail}");
        let at = before.len() + piece.len();
        let next = format!("{before}{piece}{after}");
        self.input.update(cx, |input, cx| {
            input.set_value(next, window, cx);
            input.set_selected_range(at..at, cx);
            input.focus(window, cx);
        });
        self.changed(window, cx);
    }

    /// Puts the box in a state the snapshot tool photographs: `slash`, `dollar`, `text`, `files` or `error`.
    pub fn script(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        let write = |this: &mut Self, text: &str, window: &mut Window, cx: &mut Context<Self>| {
            this.input.update(cx, |input, cx| {
                input.set_value(text.to_owned(), window, cx);
                input.set_selected_range(text.len()..text.len(), cx);
                input.focus(window, cx);
            });
            this.changed(window, cx);
        };
        match step {
            "slash" => write(self, "/", window, cx),
            "dollar" => write(self, "$", window, cx),
            "text" => write(self, SCRIPT_TEXT, window, cx),
            "files" => {
                let kept = |name: &str, stored| Attachment {
                    id: NEXT_FILE.fetch_add(1, Ordering::Relaxed),
                    name: name.into(),
                    stored,
                };
                self.files = vec![
                    kept(
                        "notes.md",
                        Stored::Saved(format!("{}/.fstack/attachments/notes.md", self.cwd)),
                    ),
                    kept("screenshot.png", Stored::Saving),
                    kept("recording.mov", Stored::Failed(refuse("composer.fileTooBig"))),
                ];
                cx.notify();
            }
            "error" => {
                write(self, "/task", window, cx);
                self.error = Some(refuse("cmd.taskUsage"));
                cx.notify();
            }
            _ => {}
        }
    }

    /// A session's pill was pressed: the page decides who the message goes to.
    fn choose(&mut self, name: &str, cx: &mut Context<Self>) {
        cx.emit(ComposerEvent::To(name.to_owned()));
    }

    /// What the page did for the box: a refusal shows under it, as a send's does.
    pub fn show_error(&mut self, error: Option<Failure>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn has_error(&self) -> bool {
        self.error.is_some()
    }

    /// The level every session of the workspace works at, where the message that needs another one is written.
    fn permission_pill(&self, ui: &Ui, cx: &Context<Self>) -> impl IntoElement {
        let options = PERMISSIONS.map(|p| {
            let (name, detail) = permission_text(p);
            SelectOption::new(permission_icon(p), name, ui.t(name))
                .tip(ui.t(detail))
                .danger(p == Permission::Full)
        });
        let (name, detail) = permission_text(self.permission);
        let this = cx.entity().downgrade();
        let pick = move |value: &SharedString, window: &mut Window, cx: &mut App| {
            let Some(p) = PERMISSIONS
                .into_iter()
                .find(|p| permission_text(*p).0 == value.as_ref())
            else {
                return;
            };
            this.update(cx, |composer, cx| {
                cx.emit(ComposerEvent::Permission(p));
                composer.focus(window, cx);
            })
            .ok();
        };
        div()
            .debug_selector(|| "composer-permission".into())
            .flex_none()
            .pb(ui.r(0.125))
            .child(
                Select::new(ui, "composer-permission", name, options.into(), pick)
                    .pill()
                    .tip(format!("{}: {}", ui.t("form.permission"), ui.t(detail))),
            )
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Who the message is for.
    pub fn to(&self) -> &str {
        &self.to
    }

    pub(crate) fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The page's `caret`: where the selection starts.
    fn caret(&self, cx: &App) -> usize {
        self.input.read(cx).selected_range().start
    }

    fn agent(&self) -> Option<AgentKind> {
        self.sessions.iter().find(|(name, _)| *name == self.to).map(|(_, a)| *a)
    }

    /// Typed into: the menu starts over, and an emptied box forgets what was picked for it.
    fn changed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.navigated = false;
        if self.text(cx).trim().is_empty() {
            self.via_cli = None;
            self.tied.clear();
        }
        self.menu_closed = false;
        self.active = 0;
        cx.notify();
    }

    /// The menu for what is typed at the caret, if one is open.
    fn menu(&self, ui: &Ui, cx: &App) -> Option<Menu> {
        if self.menu_closed {
            return None;
        }
        let trigger = trigger_at(&self.text(cx), self.caret(cx))?;
        let agent = self.agent();
        let items = agent
            .map(|a| {
                let listed = self.cli.get(&(self.cwd.clone(), agent_name(a)));
                menu_items(ui, a, &trigger, listed.map_or(&[][..], |(_, list)| list.as_slice()))
            })
            .unwrap_or_default();
        Some(Menu {
            shown: self.active.min(items.len().saturating_sub(1)),
            note: (trigger.ch == '/' && agent == Some(AgentKind::Codex)).then_some("cmd.codexSlash"),
            trigger,
            items,
        })
    }

    /// Asks for what the CLI lists in this folder once a menu needs it, and again when what it said is 30 s old.
    fn want_commands(&mut self, agent: AgentKind, window: &mut Window, cx: &mut Context<Self>) {
        let key = (self.cwd.clone(), agent_name(agent));
        let fresh = self.cli.get(&key).is_some_and(|(at, _)| at.elapsed() < COMMANDS_FRESH);
        if fresh || !self.loading.insert(key.clone()) {
            return;
        }
        let (env, id) = (self.env.clone(), self.workspace.clone());
        let answer = Answer::run(async move { backend::commands(&env, &id, agent).unwrap_or_default() });
        on_answer(answer, window, cx, move |this, listed, _, cx| {
            this.loading.remove(&key);
            this.cli.insert(key, (Instant::now(), listed));
            cx.notify();
        });
    }

    /// The route a "/" menu entry stands for: a CLI command's name, or none for fstack's own.
    fn route_of(&self, item: &MenuItem) -> Option<Route> {
        let name = item.key.strip_prefix("cli:")?.split_once(':')?.1;
        Some(Route {
            name: name.into(),
            agent: self.agent()?,
        })
    }

    /// A codex skill mentioned by "$": the message is bound to the CLI it was listed for.
    fn tie_of(&self, item: &MenuItem, trigger: &Trigger) -> Option<Route> {
        let agent = self.agent()?;
        (trigger.ch == '$' && !item.lead && item.key.starts_with("cli:")).then(|| Route {
            name: item.insert.trim().into(),
            agent,
        })
    }

    /// The pointer over entry `i` of the menu highlights it.
    pub(super) fn hover(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.active != i {
            self.active = i;
            cx.notify();
        }
    }

    pub(super) fn pick_at(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ui = Ui::new(window, cx);
        if let Some(menu) = self.menu(&ui, cx)
            && let Some(item) = menu.items.get(i)
        {
            self.pick(item, &menu.trigger, window, cx);
        }
    }

    fn pick(&mut self, item: &MenuItem, trigger: &Trigger, window: &mut Window, cx: &mut Context<Self>) {
        let (text, caret) = (self.text(cx), self.caret(cx));
        let (before, after) = (&text[..trigger.start], &text[caret..]);
        let moved = item.lead && !before.trim().is_empty();
        let rest = format!("{before}{after}");
        let by_name = moved && opens_with_command(rest.trim_start());
        // A "/" pick says which command the message is, and so does a "$" skill that goes in as the leading command; one
        // added by name inside another command's arguments does not change it.
        if trigger.ch == '/' || (item.lead && !by_name) {
            self.via_cli = self.route_of(item);
        }
        if let Some(tie) = self.tie_of(item, trigger) {
            self.tied.push(tie);
        }
        let (next, at) = if !moved {
            (
                format!("{before}{}{after}", item.insert),
                trigger.start + item.insert.len(),
            )
        } else if by_name {
            // One command per message: with one already at the start, the skill goes in by name for the model to load.
            (
                format!("{before}{} {after}", &item.label[1..]),
                trigger.start + item.label.len(),
            )
        } else {
            let next = format!("{}{}", item.insert, rest.trim_start());
            let at = next.len();
            (next, at)
        };
        self.input.update(cx, |input, cx| {
            input.set_value(next, window, cx);
            input.set_selected_range(at..at, cx);
        });
        self.active = 0;
        cx.notify();
    }

    /// A key the menu may take: whether it did.
    fn key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ui = Ui::new(window, cx);
        let menu = self.menu(&ui, cx);
        if let Some(menu) = menu.as_ref().filter(|m| !m.items.is_empty()) {
            let (n, item) = (menu.items.len(), &menu.items[menu.shown]);
            match key {
                Key::Down | Key::Up => {
                    self.navigated = true;
                    self.active = (menu.shown + if key == Key::Down { 1 } else { n - 1 }) % n;
                    cx.notify();
                    return true;
                }
                Key::Tab => {
                    self.pick(item, &menu.trigger, window, cx);
                    return true;
                }
                Key::Enter => {
                    let text = self.text(cx);
                    // Enter on a command already typed in full sends it instead of picking it again.
                    let typed = text[menu.trigger.start..self.caret(cx)].trim() == item.insert.trim();
                    if !typed {
                        self.pick(item, &menu.trigger, window, cx);
                        return true;
                    }
                    if menu.trigger.ch == '/' {
                        // Sent as the entry chosen with the arrow keys, else as the one picked before (the CLI's or fstack's).
                        let via = if self.navigated {
                            self.route_of(item)
                        } else {
                            self.via_cli.clone().or_else(|| self.route_of(item))
                        };
                        self.submit(via, self.tied.clone(), window, cx);
                        return true;
                    }
                    // A skill typed in full is sent bound like a picked one.
                    if let Some(tie) = self.tie_of(item, &menu.trigger) {
                        let mut bound = self.tied.clone();
                        bound.push(tie);
                        self.submit(self.via_cli.clone(), bound, window, cx);
                        return true;
                    }
                }
                Key::Escape => {}
            }
        }
        match key {
            Key::Escape if menu.is_some() => {
                self.menu_closed = true;
                cx.notify();
                true
            }
            Key::Enter => {
                self.submit(self.via_cli.clone(), self.tied.clone(), window, cx);
                true
            }
            _ => false,
        }
    }

    fn pending(&self) -> bool {
        self.files.iter().any(|f| matches!(f.stored, Stored::Saving))
    }

    fn ready(&self) -> Vec<(u64, &str)> {
        self.files
            .iter()
            .filter_map(|f| match &f.stored {
                Stored::Saved(path) => Some((f.id, path.as_str())),
                _ => None,
            })
            .collect()
    }

    fn can_send(&self, cx: &App) -> bool {
        (!self.text(cx).trim().is_empty() || !self.ready().is_empty()) && !self.pending() && !self.sending
    }

    /// Sends the message: what is sent is fixed here, files attached or text typed while the request runs stay for the
    /// next one.
    fn submit(&mut self, via: Option<Route>, tied: Vec<Route>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let text = self.text(cx);
        let sent: Vec<u64> = self.ready().iter().map(|(id, _)| *id).collect();
        let job = Job {
            env: self.env.clone(),
            id: self.workspace.clone(),
            to: self.to.clone(),
            text: text.clone(),
            paths: self.ready().iter().map(|(_, path)| (*path).to_owned()).collect(),
            via,
            tied,
            agent: self.agent(),
        };
        self.sending = true;
        self.error = None;
        on_answer(Answer::run(deliver(job)), window, cx, move |this, done, window, cx| {
            this.sending = false;
            match done {
                Ok(done) => {
                    // Text typed (and a command picked) while this was sending belongs to the next message.
                    if this.text(cx) == text {
                        this.input.update(cx, |input, cx| input.set_value("", window, cx));
                        this.via_cli = None;
                        this.tied.clear();
                        this.navigated = false;
                    }
                    // An fstack command sends nothing to a CLI: the attachments wait for the next message.
                    if matches!(done, Done::Sent) {
                        this.files.retain(|f| !sent.contains(&f.id));
                    }
                }
                Err(failure) => this.error = Some(failure),
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Takes files in: each shows as a chip at once, and is read and saved off the UI thread.
    fn attach(&mut self, items: Vec<Incoming>, window: &mut Window, cx: &mut Context<Self>) {
        for item in items {
            let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
            let (name, size) = match &item {
                Incoming::Path(path) => (
                    path.file_name()
                        .map_or_else(|| "pasted".to_owned(), |n| n.to_string_lossy().into_owned()),
                    std::fs::metadata(path).map_or(0, |m| m.len()),
                ),
                Incoming::Bytes { name, bytes } => (name.clone(), bytes.len() as u64),
            };
            if size > MAX_FILE {
                self.files.push(Attachment {
                    id,
                    name,
                    stored: Stored::Failed(refuse("composer.fileTooBig")),
                });
                continue;
            }
            self.files.push(Attachment {
                id,
                name: name.clone(),
                stored: Stored::Saving,
            });
            let (env, workspace) = (self.env.clone(), self.workspace.clone());
            let answer = Answer::run(async move { store(&env, &workspace, &name, item) });
            on_answer(answer, window, cx, move |this, saved, _, cx| {
                // The chip may have been removed, or the folder changed, while it was saving.
                if let Some(file) = this.files.iter_mut().find(|f| f.id == id) {
                    file.stored = match saved {
                        Ok(path) => Stored::Saved(path),
                        Err(failure) => Stored::Failed(failure),
                    };
                    cx.notify();
                }
            });
        }
        cx.notify();
    }

    /// The paperclip: the system's file picker.
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                this.update_in(cx, |this, window, cx| {
                    this.attach(paths.into_iter().map(Incoming::Path).collect(), window, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    fn chip(&self, ui: &Ui, file: &Attachment, cx: &Context<Self>) -> impl IntoElement {
        let tk = ui.tk;
        let failed = matches!(file.stored, Stored::Failed(_));
        let id = file.id;
        let mark = match file.stored {
            Stored::Saving => icon("loader-circle", ui.r(0.875), tk.foreground)
                .with_animation(
                    ("composer-spin", id as usize),
                    Animation::new(Duration::from_secs(1)).repeat(),
                    |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
                )
                .into_any_element(),
            _ => icon(
                "file-text",
                ui.r(0.875),
                if failed { tk.muted_foreground } else { tk.foreground },
            )
            .into_any_element(),
        };
        // The page's title: what went wrong, or where the file is.
        let title: Option<SharedString> = match &file.stored {
            Stored::Saving => None,
            Stored::Saved(path) => Some(path.clone().into()),
            Stored::Failed(failure) => Some(failure.text(ui.locale).into()),
        };
        div()
            .id(("composer-file", id as usize))
            .when_some(title, |d, title| d.tip(title))
            .flex()
            .flex_none()
            .items_center()
            .gap(ui.r(0.375))
            .h(ui.r(1.75))
            .max_w(ui.r(16.))
            .rounded_full()
            .border_1()
            .when(failed, |d| d.border_dashed())
            .border_color(tk.border)
            .pl(ui.r(0.625))
            .pr(ui.r(0.25))
            .text(ui, Size::Xs)
            .text_color(if failed { tk.muted_foreground } else { tk.foreground })
            .child(mark)
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .when(failed, |d| d.line_through())
                    .child(file.name.clone()),
            )
            .child(
                div()
                    .id(("composer-remove", id as usize))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(ui.r(1.25))
                    .rounded_full()
                    .cursor_pointer()
                    .hover(move |s| s.bg(tk.accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.files.retain(|f| f.id != id);
                        cx.notify();
                    }))
                    .child(icon("x", ui.r(0.75), tk.foreground)),
            )
    }
}

/// The files and images on the clipboard: text is left to the box.
fn incoming(item: &ClipboardItem) -> Vec<Incoming> {
    let mut files = Vec::new();
    for entry in item.entries() {
        match entry {
            ClipboardEntry::ExternalPaths(paths) => files.extend(paths.paths().iter().cloned().map(Incoming::Path)),
            ClipboardEntry::Image(image) => files.push(Incoming::Bytes {
                name: format!("image.{}", image.format.extension()),
                bytes: image.bytes.clone(),
            }),
            ClipboardEntry::String(_) => {}
        }
    }
    files
}

/// What the `text` step types: Thai and English in one message.
pub const SCRIPT_TEXT: &str = "ช่วยตรวจหน้า checkout แล้วสรุปให้หน่อย";

const PERMISSIONS: [Permission; 4] = [Permission::Read, Permission::Edit, Permission::Auto, Permission::Full];

/// Whether the hint fits beside the names: it does not wrap, and gives way to them when they need its room.
fn room_for_hint(ui: &Ui, names: usize) -> bool {
    // The box is at most 48rem, 51 with its margins; a name takes about 7.
    super::column_rem(ui).min(51.) >= 35.5 + 7. * names as f32
}

/// The box's placeholder, for who the message goes to.
fn placeholder(locale: Locale, to: &str) -> String {
    if to == "orchestrator" {
        fstack_core::translate(locale, "composer.lead", None)
    } else {
        let params: Params = [("name".to_owned(), to.into())].into_iter().collect();
        fstack_core::translate(locale, "composer.direct", Some(&params))
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(window, cx);
        let tk = ui.tk;
        let want = (self.to.clone(), ui.locale);
        if self.placeholder.as_ref() != Some(&want) {
            let text = placeholder(ui.locale, &self.to);
            self.input.update(cx, |input, cx| {
                input.set_placeholder(crate::ui::placeholder(&text), window, cx)
            });
            self.placeholder = Some(want);
        }
        let menu = self.menu(&ui, cx);
        if let (Some(_), Some(agent)) = (&menu, self.agent()) {
            self.want_commands(agent, window, cx);
        }
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let can_send = self.can_send(cx);

        let this = cx.entity().downgrade();
        let paste = move |item: &ClipboardItem, window: &mut Window, cx: &mut App| {
            let files = incoming(item);
            if files.is_empty() {
                return false;
            }
            this.update(cx, |composer, cx| composer.attach(files, window, cx)).ok();
            true
        };
        // `text-base md:text-sm`, as every control of the page.
        let size = if ui.md() { Size::Sm } else { Size::Rem(0.9375) };
        let area = Textarea::new(&self.input)
            .appearance(false)
            .text_color(tk.foreground)
            .text(&ui, size)
            .aria_label(ui.tp("composer.label", &[("name", self.to.as_str().into())]))
            .on_paste(paste)
            // The editor pads 10px by 8px: `px-4 pt-3.5 pb-2` is what is left to add. It sits at the top of `min-h-14`.
            .pl(ui.r(1.) - px(10.))
            .pr(ui.r(1.) - px(10.))
            .pt(ui.r(0.875) - px(8.))
            .min_h(ui.r(3.5))
            .max_h(ui.r(16.))
            .items_start();

        // The box stands on the bottom of the window.
        let mut up = ui.steps_up();
        let (under, foot) = (up.next(1.25), up.next(0.75));
        let pill_h = px((1.75 * ui.rem).floor());
        up.next(1.75);
        let pill_gap = px((2.125 * ui.rem).round()) - pill_h;
        let mut across = ui.steps();
        across.next(1.5 + 0.75 + 2. + 0.5);
        let (pill_pad, pill_mark, pill_next) = (across.next(0.625), across.next(0.875), across.next(0.375));
        let pill_end = across.next(0.625);
        let pills = self.sessions.iter().enumerate().map(|(i, (name, agent))| {
            let on = *name == self.to;
            let to = name.clone();
            div()
                .id(("composer-to", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(pill_next)
                .h(pill_h)
                .pl(pill_pad)
                .pr(pill_end)
                .rounded_full()
                .border_1()
                .border_color(if on { tk.foreground } else { tk.border })
                .text(&ui, Size::Xs)
                .cursor_pointer()
                .when(on, |d| d.bg(tk.foreground).text_color(tk.background))
                .when(!on, |d| d.text_color(tk.muted_foreground))
                .hover_if(!on, move |s| s.bg(tk.accent).text_color(tk.foreground))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(&to, cx)))
                .child(agent_mark(
                    *agent,
                    pill_mark,
                    if on { tk.background } else { tk.muted_foreground },
                ))
                .child(name.clone())
        });

        let chips: Vec<_> = self.files.iter().map(|f| self.chip(&ui, f, cx)).collect();
        let shadow = |dy: f32, blur: f32, spread: f32| BoxShadow {
            color: hsla(0., 0., 0., 0.1),
            offset: point(px(0.), px(dy)),
            blur_radius: px(blur),
            spread_radius: px(spread),
            inset: false,
        };
        let form = div()
            .id("composer-box")
            .relative()
            .w_full()
            .max_w(ui.r(48.))
            .mx_auto()
            .rounded(ui.radius(1.8))
            .border_1()
            .border_color(if focused { tk.foreground.opacity(0.3) } else { tk.border })
            .bg(tk.background)
            .shadow(vec![shadow(1., 3., 0.), shadow(1., 2., -1.)])
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.border_dashed().border_color(tk.foreground))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.attach(paths.paths().iter().cloned().map(Incoming::Path).collect(), window, cx)
            }))
            .children(menu.as_ref().map(|menu| panel(&ui, menu, cx)))
            .when(!chips.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(ui.r(0.375))
                        .px(ui.r(0.75))
                        .pt(ui.r(0.75))
                        .children(chips),
                )
            })
            // The menu's keys, before the box reads them as text.
            .child(
                div()
                    .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                        if this.key(Key::Up, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                        if this.key(Key::Down, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                        if this.key(Key::Tab, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                        if this.key(Key::Escape, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                        // Shift+Enter breaks the line.
                        if !action.shift && this.key(Key::Enter, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(area),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(ui.r(0.5))
                    .px(ui.r(0.75))
                    .pb(foot)
                    .child(
                        Button::new("composer-attach", &ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Icon)
                            .pill()
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx)))
                            .tip(ui.t("composer.attach"))
                            .child(icon("paperclip", ui.r(1.), tk.foreground)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .flex_1()
                            .min_w_0()
                            .self_center()
                            .gap(pill_gap)
                            .children(pills),
                    )
                    .when(room_for_hint(&ui, self.sessions.len()), |d| {
                        d.child(
                            div()
                                .pb(ui.r(0.5))
                                .text(&ui, Size::Xs)
                                .whitespace_nowrap()
                                .text_color(tk.muted_foreground)
                                .child(ui.t("composer.hint")),
                        )
                    })
                    .child(self.permission_pill(&ui, cx))
                    .child(
                        Button::new("composer-send", &ui)
                            .size(BtnSize::Icon)
                            .pill()
                            .disabled(!can_send)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit(this.via_cli.clone(), this.tied.clone(), window, cx)
                            }))
                            .child(icon("arrow-up", ui.r(1.), tk.primary_foreground)),
                    ),
            );

        div()
            .id("composer")
            .px(ui.r(1.5))
            .pt(ui.r(0.5))
            .pb(under)
            .child(form)
            .children(self.error.as_ref().map(|failure| {
                div()
                    .w_full()
                    .max_w(ui.r(48.))
                    .mx_auto()
                    .mt(ui.r(0.5))
                    .px(ui.r(0.5))
                    .text(&ui, Size::Xs)
                    .child(crate::thai::breakable(&failure.text(ui.locale)).into_owned())
            }))
    }
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{
        Composer, ComposerEvent, Incoming, MAX_FILE, Route, SCRIPT_TEXT, Stored, app_command, incoming, placeholder,
    };
    use crate::testing::{Lab, meeting, pump, show};
    use crate::ui::Ui;
    use fstack_core::{
        AgentKind, Locale, LogEntry, LogKind, Outcome, Permission, SessionStatus, TaskStatus, WorkspaceState,
    };
    use gpui_kit::component::input::InputEvent;
    use gpui_kit::{
        ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat, Keystroke, Modifiers, TestAppContext,
        WindowHandle,
    };
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 13, 10, 26, 10];

    /// A composer in a window over a team on stand-in CLIs, driven by keystrokes as a person drives it.
    struct Rig {
        lab: Lab,
        window: WindowHandle<Composer>,
        id: String,
        /// How many log entries were there before the test began: the team's first meeting is not the test's.
        met: usize,
    }

    impl Rig {
        /// An orchestrator with no workers up yet.
        fn new(cx: &mut TestAppContext, rules: Value, extra: Value) -> Rig {
            Rig::over(cx, Lab::new(rules), extra, false)
        }

        /// A team whose workers alpha and beta have each had a first dispatch, so the page shows them as sessions.
        fn team(cx: &mut TestAppContext, rules: Value, extra: Value) -> Rig {
            Rig::over(cx, Lab::new(meeting(rules)), extra, true)
        }

        fn over(cx: &mut TestAppContext, lab: Lab, extra: Value, meet: bool) -> Rig {
            crate::testing::init(cx);
            let ws = lab.create(extra);
            let met = if meet { lab.meet(&ws.id) } else { 0 };
            let (env, id) = (lab.env.clone(), ws.id.clone());
            let window = cx.add_window(|window, cx| Composer::new(env, id, window, cx));
            let rig = Rig {
                lab,
                window,
                id: ws.id,
                met,
            };
            rig.context(cx, "orchestrator");
            rig.window.update(cx, |c, window, cx| c.focus(window, cx)).unwrap();
            cx.run_until_parked();
            rig
        }

        /// What `from` said as `kind` since the test began.
        fn said<'a>(&self, s: &'a WorkspaceState, from: &str, kind: LogKind) -> Vec<&'a LogEntry> {
            s.log
                .iter()
                .skip(self.met)
                .filter(|e| e.from == from && e.kind == kind)
                .collect()
        }

        /// What the page tells the composer: the workspace's folder and sessions, and who the message goes to.
        fn context(&self, cx: &mut TestAppContext, to: &str) {
            let state = self.lab.state(&self.id);
            let cwd = state.workspace.config.cwd.clone();
            self.window
                .update(cx, |c, _, cx| {
                    c.set_context(&cwd, Permission::Edit, &state.sessions, to, cx)
                })
                .unwrap();
            cx.run_until_parked();
        }

        /// Writes a file in the work folder, made along with its folders.
        fn write(&self, rel: &str, text: &str) -> PathBuf {
            let path = self.lab.work.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn text(&self, cx: &mut TestAppContext) -> String {
            self.window.read_with(cx, |c, cx| c.text(cx)).unwrap()
        }

        fn type_text(&self, cx: &mut TestAppContext, text: &str) {
            for ch in text.chars() {
                let key = ch.to_string();
                cx.dispatch_keystroke(
                    self.window.into(),
                    Keystroke {
                        modifiers: Modifiers::default(),
                        key: key.clone(),
                        key_char: Some(key),
                    },
                );
            }
            cx.run_until_parked();
        }

        fn keys(&self, cx: &mut TestAppContext, keys: &str) {
            cx.simulate_keystrokes(self.window.into(), keys);
        }

        /// Waits for the message in flight to be taken by the runtime.
        fn sent(&self, cx: &mut TestAppContext) {
            pump(cx, "the send to finish", |cx| {
                self.window.read_with(cx, |c, _| !c.sending).unwrap()
            });
        }

        /// Types a message and sends it with Enter.
        fn say(&self, cx: &mut TestAppContext, text: &str) {
            self.type_text(cx, text);
            self.keys(cx, "enter");
            self.sent(cx);
        }

        fn error(&self, cx: &mut TestAppContext) -> Option<String> {
            self.window
                .read_with(cx, |c, _| c.error.as_ref().map(|f| f.text(Locale::En)))
                .unwrap()
        }

        /// The key of the refusal shown under the box: the runtime's own, or the composer's.
        fn error_key(&self, cx: &mut TestAppContext) -> Option<String> {
            self.window
                .read_with(cx, |c, _| c.error.as_ref().map(|f| f.key.clone()))
                .unwrap()
        }

        /// The menu now: its entries' keys, and which one is highlighted.
        fn menu(&self, cx: &mut TestAppContext) -> Option<(Vec<String>, usize)> {
            self.window
                .update(cx, |c, window, cx| {
                    let ui = Ui::new(window, cx);
                    c.menu(&ui, cx)
                        .map(|m| (m.items.into_iter().map(|i| i.key).collect(), m.shown))
                })
                .unwrap()
        }

        /// Waits until the CLI's commands for this folder have come (a menu asks for them while it is open).
        fn listed(&self, cx: &mut TestAppContext) {
            pump(cx, "the CLI's commands", |cx| {
                self.window
                    .read_with(cx, |c, _| !c.cli.is_empty() && c.loading.is_empty())
                    .unwrap()
            });
        }

        fn attach(&self, cx: &mut TestAppContext, items: Vec<Incoming>) {
            self.window
                .update(cx, |c, window, cx| c.attach(items, window, cx))
                .unwrap();
            pump(cx, "the files to be saved", |cx| {
                self.window.read_with(cx, |c, _| !c.pending()).unwrap()
            });
        }

        /// Each chip's name and where it stands: its saved path, or what went wrong.
        fn chips(&self, cx: &mut TestAppContext) -> Vec<(String, String)> {
            self.window
                .read_with(cx, |c, _| {
                    c.files
                        .iter()
                        .map(|f| {
                            let state = match &f.stored {
                                Stored::Saving => "saving".to_owned(),
                                Stored::Saved(path) => path.clone(),
                                Stored::Failed(failure) => failure.text(Locale::En),
                            };
                            (f.name.clone(), state)
                        })
                        .collect()
                })
                .unwrap()
        }

        /// The box loses or gains focus. GPUI's test window is never the active one, so the window does not tell the box
        /// (`on_blur`, `on_focus` stay silent): the box's own events are sent, as it would send them.
        fn focus_moves(&self, cx: &mut TestAppContext, event: InputEvent) {
            self.window
                .update(cx, |c, _, cx| c.input.update(cx, |_, cx| cx.emit(event)))
                .unwrap();
            cx.run_until_parked();
        }

        fn blur(&self, cx: &mut TestAppContext) {
            self.focus_moves(cx, InputEvent::Blur);
        }

        fn focus(&self, cx: &mut TestAppContext) {
            self.focus_moves(cx, InputEvent::Focus);
        }
    }

    fn attachments(work: &Path) -> PathBuf {
        work.join(".fstack").join("attachments")
    }

    // The app's own commands

    #[gpui_kit::test]
    fn a_message_goes_to_the_orchestrator_and_its_reply_comes_back(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nhello"], "reply": "Hi there." }]),
            json!({}),
        );
        rig.say(cx, "hello");
        assert_eq!(rig.text(cx), "", "what was sent leaves the box");
        assert!(rig.error(cx).is_none());
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, "hello");
        assert_eq!(
            rig.said(&s, "orchestrator", LogKind::Reply)[0].text,
            "Hi there.",
            "{}",
            show(&s)
        );
    }

    #[gpui_kit::test]
    fn a_pill_picks_who_the_message_goes_to(cx: &mut TestAppContext) {
        let rig = Rig::team(
            cx,
            json!([{ "for": "codex", "match": ["[from user]\nhello alpha"], "reply": "Alpha here." }]),
            json!({}),
        );
        // Pressing a pill tells the page, which owns who is written to.
        let heard = Rc::new(RefCell::new(Vec::new()));
        rig.window
            .update(cx, |_, _, cx| {
                let heard = heard.clone();
                let me = cx.entity();
                cx.subscribe(&me, move |_, _, event, _| {
                    let ComposerEvent::To(name) = event else { return };
                    heard.borrow_mut().push(name.clone())
                })
                .detach();
            })
            .unwrap();
        rig.window.update(cx, |c, _, cx| c.choose("alpha", cx)).unwrap();
        assert_eq!(*heard.borrow(), ["alpha"]);
        rig.context(cx, "alpha");
        assert_eq!(placeholder(Locale::En, "alpha"), "Talk to alpha directly");
        assert_eq!(placeholder(Locale::En, "orchestrator"), "What should the team do?");
        rig.say(cx, "hello alpha");
        let s = rig.lab.settle(&rig.id);
        assert!(!rig.said(&s, "user", LogKind::Message).is_empty(), "{}", show(&s));
        let message = rig.said(&s, "user", LogKind::Message)[0];
        assert_eq!(
            (message.to.as_deref(), message.text.as_str()),
            (Some("alpha"), "hello alpha")
        );
        assert_eq!(
            rig.said(&s, "alpha", LogKind::Reply)[0].text,
            "Alpha here.",
            "{}",
            show(&s)
        );
        assert!(
            rig.said(&s, "orchestrator", LogKind::Reply).is_empty(),
            "the orchestrator heard nothing"
        );
    }

    #[gpui_kit::test]
    fn stop_stops_the_session_and_stop_all_pauses_the_team_until_resume(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["[from user]\nwork"], "hang": true }]),
            json!({}),
        );
        rig.say(cx, "work");
        rig.lab.started(0);
        rig.lab.wait(&rig.id, "the orchestrator to run", |s| {
            s.sessions[0].status == SessionStatus::Running
        });
        // "/stop" stops the session the box writes to.
        rig.say(cx, "/stop");
        let s = rig.lab.settle(&rig.id);
        assert!(
            s.turns
                .iter()
                .any(|t| t.session == "orchestrator" && t.outcome == Outcome::Stopped),
            "{}",
            show(&s)
        );
        assert!(!s.paused, "stopping one session leaves the team running");
        assert_eq!(rig.text(cx), "");
        assert!(rig.error(cx).is_none());

        rig.say(cx, "/stop-all");
        assert!(rig.lab.state(&rig.id).paused, "/stop-all pauses the workspace");
        rig.say(cx, "/resume");
        assert!(!rig.lab.state(&rig.id).paused, "/resume lets the team run again");
        // An fstack command is not a message: nothing was said to anyone.
        let s = rig.lab.state(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message).len(), 1, "{}", show(&s));
    }

    #[gpui_kit::test]
    fn goal_and_task_write_the_board_and_a_bad_task_says_how_to_use_it(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        rig.say(cx, "/goal Ship the cart");
        rig.say(cx, "/task @Alpha write the docs");
        let s = rig.lab.state(&rig.id);
        assert_eq!(s.board.goal, "Ship the cart");
        let task = &s.board.tasks[0];
        assert_eq!(
            (task.title.as_str(), task.owner.as_str(), task.status),
            ("write the docs", "alpha", TaskStatus::Todo),
            "the owner is lower-cased as the page's parser does"
        );
        assert!(
            rig.said(&s, "user", LogKind::Message).is_empty(),
            "nothing went to a CLI"
        );

        // "/task" with nothing after it: the menu is open on it, typed in full, and Enter sends it.
        rig.say(cx, "/task");
        assert_eq!(rig.error(cx).as_deref(), Some("Use: /task @name what to do"));
        assert_eq!(rig.text(cx), "/task", "a refused command stays to be fixed");
        assert_eq!(rig.lab.state(&rig.id).board.tasks.len(), 1);
        // A new attempt starts without the old complaint.
        rig.type_text(cx, " @beta tests");
        rig.keys(cx, "enter");
        rig.sent(cx);
        assert!(rig.error(cx).is_none());
        assert_eq!(rig.lab.state(&rig.id).board.tasks.len(), 2);
    }

    #[gpui_kit::test]
    fn learn_my_flow_asks_the_session_the_box_writes_to(cx: &mut TestAppContext) {
        let rig = Rig::team(
            cx,
            json!([
                { "for": "codex", "match": ["Learn how the user works", "The user adds: tests first"], "reply": "Drafted two skills." },
                { "for": "claude", "match": ["Learn how the user works"], "reply": "Drafted one skill." },
            ]),
            json!({}),
        );
        // Without a focus, to the orchestrator.
        rig.say(cx, "/learn-my-flow");
        assert!(rig.error(cx).is_none());
        let s = rig.lab.settle(&rig.id);
        let task = rig.said(&s, "app", LogKind::Message)[0];
        assert_eq!(task.to.as_deref(), Some("orchestrator"));
        assert!(!task.text.contains("The user adds"), "no focus, none added");
        assert_eq!(
            rig.said(&s, "orchestrator", LogKind::Reply)[0].text,
            "Drafted one skill.",
            "{}",
            show(&s)
        );
        assert!(
            rig.lab.work.join(".fstack/learned/history.md").exists(),
            "the history is gathered in the folder"
        );

        // With a focus, to the session picked.
        rig.context(cx, "alpha");
        rig.say(cx, "/learn-my-flow tests first");
        let s = rig.lab.settle(&rig.id);
        assert_eq!(
            rig.said(&s, "alpha", LogKind::Reply)[0].text,
            "Drafted two skills.",
            "{}",
            show(&s)
        );
    }

    #[gpui_kit::test]
    fn interrogate_goes_to_the_orchestrator_with_what_the_user_named(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["the cart (named by the user)"], "reply": "Interrogating." }]),
            json!({}),
        );
        rig.say(cx, "/interrogate the cart");
        assert!(rig.error(cx).is_none());
        let s = rig.lab.settle(&rig.id);
        assert_eq!(
            rig.said(&s, "orchestrator", LogKind::Reply)[0].text,
            "Interrogating.",
            "{}",
            show(&s)
        );
        assert!(rig.lab.work.join(".fstack/interrogate").exists());
    }

    #[gpui_kit::test]
    fn a_read_only_team_refuses_interrogate_and_learn_my_flow_and_the_reason_shows_under_the_box(
        cx: &mut TestAppContext,
    ) {
        let read_only = Rig::new(cx, json!([]), json!({ "permission": "read" }));
        read_only.say(cx, "/interrogate");
        assert_eq!(read_only.error_key(cx).as_deref(), Some("err.interrogateReadOnly"));
        assert_eq!(read_only.text(cx), "/interrogate", "the command stays in the box");
        let s = read_only.lab.settle(&read_only.id);
        assert!(
            read_only.said(&s, "app", LogKind::Message).is_empty(),
            "nothing was asked of anyone"
        );
        read_only.keys(cx, "ctrl-a backspace");
        read_only.say(cx, "/learn-my-flow");
        assert_eq!(read_only.error_key(cx).as_deref(), Some("err.learnReadOnly"));
    }

    // CLI commands, skills and plugins

    #[gpui_kit::test]
    fn a_cli_command_picked_from_the_menu_goes_to_the_cli_as_typed(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["/compact"], "reply": "Shrunk." }]),
            json!({}),
        );
        rig.write(
            ".claude/commands/compact.md",
            "---\ndescription: Shrink the chat\n---\n",
        );
        rig.type_text(cx, "/com");
        rig.listed(cx);
        let (keys, _) = rig.menu(cx).expect("the menu is open");
        assert_eq!(
            keys,
            ["cli:command:compact"],
            "none of fstack's commands has 'com' in it"
        );
        // Tab picks the entry: its name is typed in, and the message is the CLI's from here on.
        rig.keys(cx, "tab");
        assert_eq!(rig.text(cx), "/compact ");
        assert_eq!(
            rig.window.read_with(cx, |c, _| c.via_cli.clone()).unwrap(),
            Some(Route {
                name: "compact".into(),
                agent: AgentKind::Claude
            })
        );
        assert!(rig.menu(cx).is_none(), "the menu closes once the name is in");
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert!(!rig.said(&s, "user", LogKind::Message).is_empty(), "{}", show(&s));
        let message = rig.said(&s, "user", LogKind::Message)[0];
        assert_eq!(message.text, "/compact", "the CLI gets exactly what was typed");
        assert_eq!(
            rig.said(&s, "orchestrator", LogKind::Reply)[0].text,
            "Shrunk.",
            "{}",
            show(&s)
        );
        assert_eq!(rig.text(cx), "");
        assert!(
            rig.window.read_with(cx, |c, _| c.via_cli.is_none()).unwrap(),
            "the pick is spent"
        );
    }

    #[gpui_kit::test]
    fn a_cli_command_named_like_fstacks_goes_to_the_cli_when_picked_and_runs_here_when_typed(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["/task"], "reply": "The CLI's own task." }]),
            json!({}),
        );
        rig.write(
            ".claude/commands/task.md",
            "---\ndescription: The project's task\n---\n",
        );
        rig.type_text(cx, "/ta");
        rig.listed(cx);
        assert_eq!(rig.menu(cx).unwrap().0, ["app:task", "cli:command:task"]);
        // Down to the project's command, and Enter picks it...
        rig.keys(cx, "down");
        assert_eq!(rig.menu(cx).unwrap().1, 1);
        rig.keys(cx, "enter");
        assert_eq!(rig.text(cx), "/task ");
        // ...and Enter again sends it to the CLI: fstack's /task did not run.
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, "/task");
        assert_eq!(
            rig.said(&s, "orchestrator", LogKind::Reply)[0].text,
            "The CLI's own task.",
            "{}",
            show(&s)
        );
        assert!(s.board.tasks.is_empty(), "{}", show(&s));

        // Typed in full and moved to the CLI's entry with the arrow keys, Enter sends it to the CLI as well.
        rig.type_text(cx, "/task");
        rig.keys(cx, "down");
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message).len(), 2, "{}", show(&s));
        assert!(s.board.tasks.is_empty());

        // Typed by hand, with no pick, fstack's command runs.
        rig.say(cx, "/task @alpha by hand");
        let s = rig.lab.state(&rig.id);
        assert_eq!(s.board.tasks.len(), 1);
        assert_eq!(
            rig.said(&s, "user", LogKind::Message).len(),
            2,
            "no third message to the CLI"
        );
    }

    #[gpui_kit::test]
    fn a_skill_for_codex_is_bound_to_codex_and_the_runtime_refuses_it_when_the_cli_changed(cx: &mut TestAppContext) {
        let rig = Rig::team(
            cx,
            json!([{ "for": "codex", "match": ["$deploy"], "reply": "Deployed." }]),
            json!({}),
        );
        rig.write(
            ".agents/skills/deploy/SKILL.md",
            "---\nname: deploy\ndescription: Ship it\n---\nSteps.\n",
        );
        let home = rig.lab.env.home.clone();
        std::fs::create_dir_all(home.join(".codex/plugins/cache/market/figma/1.0/.codex-plugin")).unwrap();
        std::fs::write(
            home.join(".codex/config.toml"),
            "[plugins.\"figma@market\"]\nenabled = true\n",
        )
        .unwrap();
        std::fs::write(
            home.join(".codex/plugins/cache/market/figma/1.0/.codex-plugin/plugin.json"),
            r#"{ "description": "Designs" }"#,
        )
        .unwrap();
        rig.context(cx, "alpha");

        // codex reads no "/": fstack's commands only, with the note why.
        rig.type_text(cx, "/");
        assert_eq!(rig.menu(cx).unwrap().0.len(), 7);
        let note = rig
            .window
            .update(cx, |c, window, cx| {
                c.menu(&Ui::new(window, cx), cx).and_then(|m| m.note)
            })
            .unwrap();
        assert_eq!(note, Some("cmd.codexSlash"));
        rig.keys(cx, "backspace");

        // "$" lists its skills and plugins.
        rig.type_text(cx, "$");
        rig.listed(cx);
        let (keys, _) = rig.menu(cx).unwrap();
        assert_eq!(keys, ["cli:skill:deploy", "cli:plugin:figma"]);
        rig.type_text(cx, "dep");
        rig.keys(cx, "tab");
        assert_eq!(rig.text(cx), "$deploy ");
        let tied = rig.window.read_with(cx, |c, _| c.tied.clone()).unwrap();
        assert_eq!(
            tied,
            [Route {
                name: "$deploy".into(),
                agent: AgentKind::Codex
            }]
        );
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, "$deploy");
        assert_eq!(
            rig.said(&s, "alpha", LogKind::Reply)[0].text,
            "Deployed.",
            "{}",
            show(&s)
        );
        assert!(rig.window.read_with(cx, |c, _| c.tied.is_empty()).unwrap());

        // A plugin goes in by codex's own link syntax, and binds the message as well.
        rig.type_text(cx, "$fig");
        rig.keys(cx, "tab");
        assert_eq!(rig.text(cx), "[@figma](plugin://figma@market) ");
        rig.type_text(cx, "mock it up");
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert_eq!(
            rig.said(&s, "user", LogKind::Message)[1].text,
            "[@figma](plugin://figma@market) mock it up"
        );
    }

    #[gpui_kit::test]
    fn a_skill_picked_for_one_cli_is_refused_by_the_runtime_once_the_session_runs_on_another(cx: &mut TestAppContext) {
        // The page saw alpha on codex when the skill was picked; by the time it is sent alpha runs on agy.
        let roster = json!([
            { "name": "alpha", "agent": "agy", "model": "", "effort": "" },
            { "name": "beta", "agent": "agy", "model": "", "effort": "" },
        ]);
        let rig = Rig::team(cx, json!([]), json!({ "roster": roster }));
        rig.write(
            ".agents/skills/deploy/SKILL.md",
            "---\nname: deploy\ndescription: Ship it\n---\n",
        );
        let state = rig.lab.state(&rig.id);
        let mut seen = state.sessions.clone();
        seen.iter_mut().find(|s| s.name == "alpha").unwrap().agent = AgentKind::Codex;
        let cwd = state.workspace.config.cwd.clone();
        rig.window
            .update(cx, |c, _, cx| c.set_context(&cwd, Permission::Edit, &seen, "alpha", cx))
            .unwrap();
        rig.type_text(cx, "$dep");
        rig.listed(cx);
        rig.keys(cx, "tab");
        assert_eq!(rig.text(cx), "$deploy ");
        rig.keys(cx, "enter");
        rig.sent(cx);
        assert_eq!(rig.error_key(cx).as_deref(), Some("err.agentChanged"));
        assert_eq!(rig.text(cx), "$deploy ", "the text stays, to be picked again");
        let s = rig.lab.settle(&rig.id);
        assert!(
            rig.said(&s, "user", LogKind::Message).is_empty(),
            "nothing reached agy: {}",
            show(&s)
        );
    }

    #[gpui_kit::test]
    fn an_agy_slash_command_over_the_inline_limit_is_refused_and_the_same_text_without_the_slash_goes(
        cx: &mut TestAppContext,
    ) {
        let rig = Rig::team(cx, json!([]), json!({}));
        // beta runs on agy, which takes a slash command only inline, on its command line.
        rig.context(cx, "beta");
        let long = "x".repeat(24_000);
        let write = |cx: &mut TestAppContext, text: String| {
            rig.window
                .update(cx, |c, window, cx| {
                    c.input.update(cx, |i, cx| i.set_value(text, window, cx))
                })
                .unwrap();
            cx.run_until_parked();
        };
        write(cx, format!("/{long}"));
        rig.keys(cx, "enter");
        rig.sent(cx);
        assert_eq!(rig.error_key(cx).as_deref(), Some("err.slashTooLong"));
        assert_eq!(rig.text(cx).len(), 24_001, "the text stays to be shortened");
        let s = rig.lab.settle(&rig.id);
        assert!(rig.said(&s, "user", LogKind::Message).is_empty(), "{}", show(&s));

        write(cx, long.clone());
        rig.keys(cx, "enter");
        rig.sent(cx);
        assert!(rig.error_key(cx).is_none());
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, long);
    }

    #[gpui_kit::test]
    fn a_claude_skill_picked_mid_text_moves_to_the_start_or_goes_in_by_name(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["/ship please"], "reply": "Shipped." }]),
            json!({}),
        );
        rig.write(
            ".claude/skills/ship/SKILL.md",
            "---\nname: ship\ndescription: Release\n---\n",
        );
        rig.type_text(cx, "please $sh");
        rig.listed(cx);
        let (keys, _) = rig.menu(cx).unwrap();
        assert_eq!(keys, ["cli:skill:ship"]);
        rig.keys(cx, "tab");
        // The CLI reads a skill as a command only at the very start.
        assert_eq!(rig.text(cx), "/ship please ");
        assert_eq!(
            rig.window.read_with(cx, |c, _| c.via_cli.clone()).unwrap(),
            Some(Route {
                name: "ship".into(),
                agent: AgentKind::Claude
            })
        );
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, "/ship please");
        assert_eq!(
            rig.said(&s, "orchestrator", LogKind::Reply)[0].text,
            "Shipped.",
            "{}",
            show(&s)
        );

        // With a command already at the start, the skill goes in by name for the model to load.
        rig.type_text(cx, "/compact and $s");
        rig.keys(cx, "tab");
        assert_eq!(rig.text(cx), "/compact and ship ");
        assert!(rig.window.read_with(cx, |c, _| c.via_cli.is_none()).unwrap());
    }

    #[gpui_kit::test]
    fn commands_for_two_clis_in_one_message_are_refused(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        // A command picked for claude, and a skill of codex's put in after the box moved to codex.
        rig.window
            .update(cx, |c, _, _| {
                c.via_cli = Some(Route {
                    name: "compact".into(),
                    agent: AgentKind::Claude,
                });
                c.tied = vec![Route {
                    name: "$deploy".into(),
                    agent: AgentKind::Codex,
                }];
            })
            .unwrap();
        rig.say(cx, "/compact then $deploy");
        assert_eq!(rig.error_key(cx).as_deref(), Some("err.mixedCli"));
        assert_eq!(rig.text(cx), "/compact then $deploy");
        let s = rig.lab.settle(&rig.id);
        assert!(
            rig.said(&s, "user", LogKind::Message).is_empty(),
            "nothing was sent: {}",
            show(&s)
        );
    }

    // The menu

    #[gpui_kit::test]
    fn the_menu_lists_fstacks_commands_then_the_clis_and_follows_the_keys(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        rig.write(
            ".claude/commands/review.md",
            "---\ndescription: Review the change\n---\n",
        );
        assert!(rig.menu(cx).is_none(), "no menu until a token is typed");
        rig.type_text(cx, "/");
        rig.listed(cx);
        let (keys, shown) = rig.menu(cx).unwrap();
        assert_eq!(
            keys,
            [
                "app:stop",
                "app:stop-all",
                "app:resume",
                "app:goal",
                "app:task",
                "app:learn-my-flow",
                "app:interrogate",
                "cli:command:review"
            ]
        );
        assert_eq!(shown, 0);

        // Typing narrows it by name; Down and Up walk it, round the ends.
        rig.type_text(cx, "st");
        assert_eq!(rig.menu(cx).unwrap().0, ["app:stop", "app:stop-all"]);
        rig.keys(cx, "down");
        assert_eq!(rig.menu(cx).unwrap().1, 1);
        rig.keys(cx, "down");
        assert_eq!(rig.menu(cx).unwrap().1, 0);
        rig.keys(cx, "up");
        assert_eq!(rig.menu(cx).unwrap().1, 1);
        // Tab picks the highlighted entry.
        rig.keys(cx, "tab");
        assert_eq!(rig.text(cx), "/stop-all ");
        assert!(rig.menu(cx).is_none());

        // The CLI's description is searched too.
        rig.keys(cx, "ctrl-a backspace");
        rig.type_text(cx, "/change");
        assert_eq!(rig.menu(cx).unwrap().0, ["cli:command:review"]);
        // Nothing matches: the menu stays open to say so, and Enter sends the text as it is.
        rig.type_text(cx, "zzz");
        assert_eq!(rig.menu(cx).unwrap().0.len(), 0);

        // Enter on a name that is not yet typed in full picks it instead of sending.
        rig.keys(cx, "ctrl-a backspace");
        rig.type_text(cx, "/sto");
        rig.keys(cx, "enter");
        assert_eq!(rig.text(cx), "/stop ", "picked, not sent");
        assert!(rig.lab.state(&rig.id).log.iter().all(|e| e.kind != LogKind::Message));
        // Escape closes it, and typing opens it again.
        rig.keys(cx, "ctrl-a backspace");
        rig.type_text(cx, "/st");
        assert!(rig.menu(cx).is_some());
        rig.keys(cx, "escape");
        assert!(rig.menu(cx).is_none());
        rig.type_text(cx, "o");
        assert!(rig.menu(cx).is_some(), "an edit brings it back");
        // Leaving the box closes it; coming back opens it again.
        rig.blur(cx);
        assert!(rig.menu(cx).is_none());
        rig.focus(cx);
        assert!(rig.menu(cx).is_some());
        // A "/" past the first character is no token.
        rig.type_text(cx, " and /x");
        assert!(rig.menu(cx).is_none());
    }

    #[gpui_kit::test]
    fn shift_enter_breaks_the_line_and_enter_sends(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        rig.type_text(cx, "one");
        rig.keys(cx, "shift-enter");
        rig.type_text(cx, "two");
        assert_eq!(rig.text(cx), "one\ntwo");
        assert!(rig.lab.state(&rig.id).log.iter().all(|e| e.kind != LogKind::Message));
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, "one\ntwo");
    }

    #[gpui_kit::test]
    fn insert_puts_text_at_the_caret_spaced_from_the_words_around_it(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        let insert = |cx: &mut TestAppContext, text: &str| {
            rig.window
                .update(cx, |c, window, cx| c.insert(text, window, cx))
                .unwrap();
        };
        insert(cx, "src/app.ts");
        assert_eq!(rig.text(cx), "src/app.ts ", "an empty box: no space before, one after");
        rig.type_text(cx, "and");
        assert_eq!(rig.text(cx), "src/app.ts and");
        insert(cx, "lib.rs");
        assert_eq!(rig.text(cx), "src/app.ts and lib.rs ", "a word before: a space between");
        // In the middle of the text, over a selection.
        rig.window
            .update(cx, |c, _, cx| {
                c.input.update(cx, |input, cx| input.set_selected_range(11..14, cx))
            })
            .unwrap();
        insert(cx, "main.go");
        assert_eq!(
            rig.text(cx),
            "src/app.ts main.go lib.rs ",
            "the selection is replaced, spaced both sides"
        );
        let caret = rig.window.read_with(cx, |c, cx| c.caret(cx)).unwrap();
        assert_eq!(caret, "src/app.ts main.go".len());
    }

    #[gpui_kit::test]
    fn the_context_notifies_only_when_something_changed_and_a_new_folder_clears_the_files(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        let state = rig.lab.state(&rig.id);
        let cwd = state.workspace.config.cwd.clone();
        let notified = Rc::new(RefCell::new(0));
        let entity = rig.window.entity(cx).unwrap();
        cx.update(|cx| {
            let notified = notified.clone();
            cx.observe(&entity, move |_, _| *notified.borrow_mut() += 1).detach();
        });
        let set = |cx: &mut TestAppContext, cwd: &str, to: &str| {
            rig.window
                .update(cx, |c, _, cx| {
                    c.set_context(cwd, Permission::Edit, &state.sessions, to, cx)
                })
                .unwrap();
            cx.run_until_parked();
        };
        set(cx, &cwd, "orchestrator");
        assert_eq!(*notified.borrow(), 0, "the same context again changes nothing");
        set(cx, &cwd, "alpha");
        assert_eq!(*notified.borrow(), 1);

        let note = rig.write("notes.txt", "hello");
        rig.attach(cx, vec![Incoming::Path(note)]);
        assert_eq!(rig.chips(cx).len(), 1);
        set(cx, &cwd, "alpha");
        assert_eq!(rig.chips(cx).len(), 1, "the same folder keeps what is attached");
        set(cx, "/another/folder", "alpha");
        assert!(rig.chips(cx).is_empty(), "another folder has none of those files");
    }

    // Attachments

    #[gpui_kit::test]
    fn files_are_saved_in_the_folder_and_travel_with_the_message_by_their_full_paths(cx: &mut TestAppContext) {
        let rig = Rig::new(
            cx,
            json!([{ "for": "claude", "match": ["Attached files:"], "reply": "Seen." }]),
            json!({}),
        );
        let note = rig.write("elsewhere/notes.txt", "remember the milk");
        let shot = rig.write("elsewhere/shot.png", "");
        std::fs::write(&shot, PNG).unwrap();
        rig.attach(cx, vec![Incoming::Path(note), Incoming::Path(shot)]);
        let chips = rig.chips(cx);
        let saved = attachments(&rig.lab.work);
        // Saved under a time stamp, so two files of one name do not meet; the name is the tail.
        let (note_at, shot_at) = (Path::new(&chips[0].1), Path::new(&chips[1].1));
        assert_eq!((chips[0].0.as_str(), chips[1].0.as_str()), ("notes.txt", "shot.png"));
        assert!(
            note_at.starts_with(&saved) && note_at.to_string_lossy().ends_with("-notes.txt"),
            "{note_at:?}"
        );
        assert!(
            shot_at.starts_with(&saved) && shot_at.to_string_lossy().ends_with("-shot.png"),
            "{shot_at:?}"
        );
        assert_eq!(std::fs::read_to_string(note_at).unwrap(), "remember the milk");
        assert_eq!(std::fs::read(shot_at).unwrap(), PNG);
        assert!(
            rig.lab.work.join(".fstack/.gitignore").exists(),
            "what is attached stays out of git"
        );

        rig.say(cx, "look at these");
        assert!(rig.chips(cx).is_empty(), "sent files leave the chips");
        let s = rig.lab.settle(&rig.id);
        let want = format!("look at these\n\nAttached files:\n- {}\n- {}", chips[0].1, chips[1].1);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, want);
        assert_eq!(
            rig.said(&s, "orchestrator", LogKind::Reply)[0].text,
            "Seen.",
            "{}",
            show(&s)
        );
    }

    #[gpui_kit::test]
    fn files_alone_make_a_message_and_a_pending_file_holds_the_send(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        assert!(
            !rig.window.read_with(cx, |c, cx| c.can_send(cx)).unwrap(),
            "an empty box cannot send"
        );
        let note = rig.write("notes.txt", "x");
        // While a file is still being saved nothing is sent.
        rig.window
            .update(cx, |c, window, cx| {
                c.attach(vec![Incoming::Path(note)], window, cx);
                assert!(c.pending());
                assert!(!c.can_send(cx), "a file still saving holds the send");
                c.submit(None, vec![], window, cx);
                assert!(!c.sending, "and Enter does nothing");
            })
            .unwrap();
        pump(cx, "the file to be saved", |cx| {
            rig.window.read_with(cx, |c, _| !c.pending()).unwrap()
        });
        assert!(
            rig.window.read_with(cx, |c, cx| c.can_send(cx)).unwrap(),
            "a saved file is a message by itself"
        );
        let path = rig.chips(cx)[0].1.clone();
        rig.keys(cx, "enter");
        rig.sent(cx);
        let s = rig.lab.settle(&rig.id);
        assert_eq!(
            rig.said(&s, "user", LogKind::Message)[0].text,
            format!("(see the attached files)\n\nAttached files:\n- {path}")
        );
    }

    #[gpui_kit::test]
    fn an_fstack_command_leaves_the_files_for_the_next_message(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        let note = rig.write("notes.txt", "x");
        rig.attach(cx, vec![Incoming::Path(note)]);
        rig.say(cx, "/goal Ship it");
        assert_eq!(rig.lab.state(&rig.id).board.goal, "Ship it");
        assert_eq!(rig.text(cx), "");
        assert_eq!(rig.chips(cx).len(), 1, "a command sends no files");
        rig.say(cx, "now the files");
        assert!(rig.chips(cx).is_empty());
        let s = rig.lab.state(&rig.id);
        assert!(
            rig.said(&s, "user", LogKind::Message)[0]
                .text
                .contains("Attached files:")
        );
    }

    #[gpui_kit::test]
    fn a_file_over_20_mb_and_an_empty_one_are_refused_and_the_rest_still_attach(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        let big = rig.write("big.bin", "");
        std::fs::File::create(&big).unwrap().set_len(MAX_FILE + 1).unwrap();
        let empty = rig.write("empty.txt", "");
        let fine = rig.write("fine.txt", "ok");
        rig.attach(
            cx,
            vec![Incoming::Path(big), Incoming::Path(empty), Incoming::Path(fine)],
        );
        let chips = rig.chips(cx);
        assert_eq!(chips[0], ("big.bin".to_owned(), "Larger than 20 MB".to_owned()));
        assert_eq!(chips[1], ("empty.txt".to_owned(), "The file is empty".to_owned()));
        assert!(chips[2].1.ends_with("fine.txt"));
        assert!(
            !attachments(&rig.lab.work).join("big.bin").exists(),
            "the big file was never read in"
        );
        // Only the saved one is sent; the refused chips stay, to be removed.
        rig.say(cx, "here");
        let chips = rig.chips(cx);
        assert_eq!(chips.len(), 2);
        // A chip's x removes it.
        let first = rig.window.read_with(cx, |c, _| c.files[0].id).unwrap();
        rig.window
            .update(cx, |c, _, _| c.files.retain(|f| f.id != first))
            .unwrap();
        assert_eq!(rig.chips(cx).len(), 1);
    }

    #[gpui_kit::test]
    fn a_pasted_image_and_pasted_files_attach_and_pasted_text_is_left_to_the_box(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        // Text falls through to the box.
        cx.write_to_clipboard(ClipboardItem::new_string("pasted words".into()));
        rig.keys(cx, "secondary-v");
        assert_eq!(rig.text(cx), "pasted words");
        assert!(rig.chips(cx).is_empty());
        rig.keys(cx, "ctrl-a backspace");

        // An image comes as bytes, and is named as a browser names it.
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![ClipboardEntry::Image(Image {
                format: ImageFormat::Png,
                bytes: PNG.to_vec(),
                id: 1,
            })],
        });
        rig.keys(cx, "secondary-v");
        pump(cx, "the image to be saved", |cx| {
            rig.window.read_with(cx, |c, _| !c.pending()).unwrap()
        });
        assert_eq!(rig.text(cx), "", "nothing was typed");
        let chips = rig.chips(cx);
        assert_eq!(chips[0].0, "image.png");
        assert!(chips[0].1.ends_with("-image.png"), "{chips:?}");
        assert_eq!(std::fs::read(&chips[0].1).unwrap(), PNG);

        // Files copied in a file manager come as paths; so do dropped ones.
        let note = rig.write("copied.txt", "from the manager");
        let item = ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(vec![note.clone()].into()))],
        };
        assert!(matches!(incoming(&item)[..], [Incoming::Path(ref p)] if *p == note));
        assert!(incoming(&ClipboardItem::new_string("text".into())).is_empty());
        cx.write_to_clipboard(item);
        rig.keys(cx, "secondary-v");
        pump(cx, "the file to be saved", |cx| {
            rig.window.read_with(cx, |c, _| !c.pending()).unwrap()
        });
        assert_eq!(rig.chips(cx).len(), 2);
        assert_eq!(rig.chips(cx)[1].0, "copied.txt");
    }

    // The box

    #[gpui_kit::test]
    fn text_typed_while_a_message_is_sent_stays_for_the_next_one(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        rig.type_text(cx, "first");
        rig.window
            .update(cx, |c, window, cx| {
                c.submit(None, vec![], window, cx);
                assert!(c.sending, "the send is on its way");
                assert!(!c.can_send(cx), "a second press during it does nothing");
                // More is typed before the runtime answers.
                c.input.update(cx, |input, cx| input.insert("er", window, cx));
            })
            .unwrap();
        rig.sent(cx);
        assert_eq!(rig.text(cx), "firster", "it was not the text that was sent: it stays");
        let s = rig.lab.settle(&rig.id);
        assert_eq!(rig.said(&s, "user", LogKind::Message)[0].text, "first");
    }

    #[gpui_kit::test]
    fn a_refused_send_shows_the_reason_under_the_box_and_keeps_the_text(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        // The page still shows a session that is gone.
        rig.context(cx, "ghost");
        rig.say(cx, "anyone there");
        assert_eq!(rig.error(cx).as_deref(), Some("Session \"ghost\" not found"));
        assert_eq!(rig.text(cx), "anyone there");
        assert!(
            rig.window.read_with(cx, |c, cx| c.can_send(cx)).unwrap(),
            "it can be sent again"
        );
        // The next attempt clears the old complaint as it starts.
        rig.context(cx, "orchestrator");
        rig.keys(cx, "enter");
        rig.sent(cx);
        assert!(rig.error(cx).is_none());
        assert_eq!(rig.text(cx), "");
    }

    #[gpui_kit::test]
    fn the_scripted_states_the_snapshots_photograph_are_what_they_say(cx: &mut TestAppContext) {
        let rig = Rig::new(cx, json!([]), json!({}));
        let step = |cx: &mut TestAppContext, step: &str| {
            rig.window
                .update(cx, |c, window, cx| c.script(step, window, cx))
                .unwrap();
            cx.run_until_parked();
        };
        step(cx, "slash");
        assert_eq!(rig.text(cx), "/");
        assert_eq!(rig.menu(cx).unwrap().0.len(), 7);
        step(cx, "dollar");
        assert_eq!(rig.text(cx), "$");
        assert!(rig.menu(cx).is_some());
        step(cx, "text");
        assert_eq!(rig.text(cx), SCRIPT_TEXT);
        assert!(rig.menu(cx).is_none());
        step(cx, "files");
        let chips = rig.chips(cx);
        assert_eq!(chips.len(), 3);
        assert!(chips[0].1.ends_with("notes.md") && chips[1].1 == "saving" && chips[2].1 == "Larger than 20 MB");
        step(cx, "error");
        assert_eq!(rig.error(cx).as_deref(), Some("Use: /task @name what to do"));
    }

    #[test]
    fn an_fstack_command_is_read_as_the_page_reads_it() {
        assert_eq!(app_command("/stop"), Some(("stop", "")));
        assert_eq!(app_command("  /goal  ship it  "), Some(("goal", "ship it")));
        assert_eq!(app_command("/task @a b\nc"), Some(("task", "@a b\nc")));
        assert_eq!(app_command("/stop-all"), Some(("stop-all", "")));
        assert_eq!(app_command("/stop!"), None, "the name must end at a space");
        assert_eq!(app_command("/ stop"), None);
        assert_eq!(app_command("stop"), None);
        assert_eq!(app_command("//stop"), None);
        assert_eq!(app_command("/"), None);
        // Only some names are fstack's: the rest of the check is in deliver.
        assert_eq!(app_command("/compact now"), Some(("compact", "now")));
    }

    #[test]
    fn the_placeholder_names_who_the_box_writes_to_in_both_languages() {
        assert_eq!(placeholder(Locale::En, "orchestrator"), "What should the team do?");
        assert_ne!(
            placeholder(Locale::Th, "orchestrator"),
            placeholder(Locale::En, "orchestrator")
        );
        assert!(placeholder(Locale::Th, "beta").contains("beta"));
    }
}
