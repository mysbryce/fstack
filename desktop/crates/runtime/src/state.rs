//! A workspace in memory: what is saved to its file, what only lives while the app runs, and the stream of changes
//! (server/runtime/state.ts). The functions of the other modules take `&mut Rt`, so each runs to its end between two
//! awaits, as the TypeScript does on its one thread.

use fstack_core::{
    AgentConfig, AgentKind, CliCommands, DebouncedSave, Health, Locale, LogEntry, LogKind, Msg, Params, Role,
    SAVE_DELAY, SavedWorkspace, Session, SessionRecord, SessionStatus, StreamEvent, TurnStat, Usage, WorkspaceState,
    save_workspace, translate,
};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::runtime::Handle;
use tokio::sync::OnceCell;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

/// Turns agents may trigger on each other after the last user message before the workspace pauses itself.
pub const MAX_AUTO_TURNS: u32 = 40;
/// Replies in a row with malformed blocks from one session before the workspace pauses itself.
pub const MAX_PROTOCOL_STRIKES: u32 = 3;
pub const HANDOFF_MAX: usize = 12_000;
pub const HANDOFF_ASK: &str = "Your CLI conversation has grown large, so it will be closed after this turn and a new one will start, to keep turns cheap.\nWrite a handoff note for the new conversation: what you are working on and why, what is done, what is left, files you changed, decisions and open questions.\nReply with the note only, as plain text, without dispatch, shared, plan or report blocks. Do not start any new work in this turn.";

/// Input tokens (cached included) in one turn at which a session hands off and its CLI conversation starts over.
pub fn rotate_at() -> f64 {
    rotate_value(std::env::var("FSTACK_ROTATE_AT").ok().as_deref())
}

/// `Number(value) || 150000`: any number but 0 counts, a negative one (rotate every turn) too.
fn rotate_value(v: Option<&str>) -> f64 {
    v.and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|n| *n != 0.0 && !n.is_nan())
        .unwrap_or(150_000.0)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// What the app tells the runtime about the machine it runs on.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Folders searched for the CLIs before the PATH, and put first on the PATH the sessions get.
    pub path: Vec<PathBuf>,
    /// The user's home folder, where codex keeps its model list. The OS one when left out.
    pub home: Option<PathBuf>,
    /// Search only `path`, not the machine's PATH: a snapshot or a test must never start a CLI that is installed.
    pub isolated: bool,
}

/// What every workspace shares.
pub struct Shared {
    pub data: PathBuf,
    pub options: Options,
    pub handle: Handle,
    pub workspaces: Mutex<IndexMap<String, Arc<Ws>>>,
    /// The CLIs' model lists load once; the api agent's follow Settings.
    pub catalog: OnceCell<[fstack_core::AgentCatalog; 3]>,
    /// The / command names claude reported, per folder.
    pub commands: Mutex<CliCommands>,
    /// Numbers each CLI launch, so a timer of one turn never touches the next one's state.
    pub launches: AtomicU64,
    /// A hang check is under way: the next one waits.
    pub checking: std::sync::atomic::AtomicBool,
    /// What the hang watch reads processes with: it keeps each one's CPU use between checks.
    pub sampler: Mutex<crate::watch::Sampler>,
    /// Every CLI, with all it started: what one leaves running stops with the app.
    pub job: fstack_folder::job::Job,
}

/// One workspace: its state behind one lock, and the gates that keep two reads of the folder from overlapping.
pub struct Ws {
    pub shared: Arc<Shared>,
    pub state: Mutex<Rt>,
    /// The baseline is read by one turn; turns that start meanwhile wait for it.
    pub baseline_gate: tokio::sync::Mutex<()>,
    /// File attribution is read one turn after another, so each sees the turns in order.
    pub track_gate: tokio::sync::Mutex<()>,
}

impl Shared {
    pub fn new(data: PathBuf, options: Options, handle: Handle) -> Arc<Shared> {
        let commands = fstack_core::load_cli_commands(&data).unwrap_or_default();
        Arc::new(Shared {
            data,
            options,
            handle,
            workspaces: Mutex::default(),
            catalog: OnceCell::new(),
            commands: Mutex::new(commands),
            launches: AtomicU64::new(1),
            checking: std::sync::atomic::AtomicBool::new(false),
            sampler: Mutex::default(),
            job: Default::default(),
        })
    }
}

impl Ws {
    pub fn new(shared: &Arc<Shared>, saved: SavedWorkspace) -> Arc<Ws> {
        Arc::new_cyclic(|me| Ws {
            shared: shared.clone(),
            state: Mutex::new(Rt::new(me.clone(), shared.clone(), saved)),
            baseline_gate: Default::default(),
            track_gate: Default::default(),
        })
    }

    pub fn lock(&self) -> MutexGuard<'_, Rt> {
        // A panic elsewhere must not take every workspace down with it.
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A turn's CLI process and what the hang check knows about it.
pub struct Running {
    pub pid: u32,
    /// Which launch this is.
    pub launch: u64,
    pub stopped: bool,
    /// Stopped by the orchestrator's own tag: it knows, so the sessions that messaged it are not told.
    pub quiet: bool,
    pub last_output_at: u64,
    /// Plain text the CLI printed (stderr and non-event stdout), newest kept.
    pub output: String,
    /// The last CPU reading of its process tree, by pid.
    pub cpu: Option<(u64, HashMap<u32, f64>)>,
    pub health: Option<Health>,
    /// Warnings already written to the log this turn.
    pub warned: HashSet<&'static str>,
    /// The session's usage when the turn started, to count this turn's own.
    pub usage0: Usage,
    /// How long the CLI's conversation is, in tokens; 0 when it has not said.
    pub context: u64,
    /// When the CLI was launched.
    pub at: u64,
    /// The folder it was launched in.
    pub cwd: String,
    /// The model the CLI said it runs, when it says (an alias or the default resolved).
    pub resolved: Option<String>,
    /// This turn's prompt carried the session's handoff note.
    pub gave_handoff: bool,
    /// What the turn was started with: settings changed meanwhile apply to the next turn, not this one's record.
    pub agent: AgentKind,
    pub model: String,
    pub effort: String,
    /// What the CLI has written so far, shown on the page every 120 ms.
    pub draft: String,
    pub draft_timer: Option<JoinHandle<()>>,
    pub thinking: String,
    pub thinking_timer: Option<JoinHandle<()>>,
}

/// A turn between `pump` and its CLI's launch (waiting for git reads): a stop marks it so it never launches.
#[derive(Debug, Default)]
pub struct Start {
    pub stopped: bool,
    pub quiet: bool,
}

/// The state of one workspace.
pub struct Rt {
    pub me: Weak<Ws>,
    pub shared: Arc<Shared>,
    pub saved: SavedWorkspace,
    /// Bumped on every budget change: a resume's extra turn belongs to the budget it was granted under.
    pub budget_rev: u64,
    pub procs: IndexMap<String, Running>,
    /// When each session's CLI last started or ended: attribution counts one that ran only during a read, too.
    pub last_ran: IndexMap<String, (u64, String)>,
    pub starting: HashMap<String, Start>,
    pub timers: HashMap<String, JoinHandle<()>>,
    pub drafts: IndexMap<String, String>,
    pub thinking: IndexMap<String, String>,
    pub listeners: Vec<UnboundedSender<StreamEvent>>,
    pub save: DebouncedSave,
    /// Nothing more is written: the workspace was deleted, or the app is closing.
    pub closed: bool,
}

/// What a new workspace starts with: the orchestrator, nothing said.
pub fn blank(config: fstack_core::WorkspaceConfig) -> SavedWorkspace {
    let orchestrator = new_session("orchestrator", Role::Orchestrator, &config.orchestrator, true);
    SavedWorkspace {
        workspace: fstack_core::Workspace {
            config,
            id: uuid::Uuid::new_v4().to_string(),
            created_at: now_ms(),
        },
        sessions: vec![orchestrator],
        log: vec![],
        paused: false,
        auto_turns: 0,
        shared: Default::default(),
        board: Default::default(),
        turns: vec![],
        review: None,
        baseline: None,
        owners: None,
        grace: 0,
        budget_warned: false,
        retired: Usage::default(),
    }
}

pub fn entry(kind: LogKind, from: &str, text: impl Into<String>) -> LogEntry {
    LogEntry {
        id: 0,
        at: 0,
        kind,
        from: from.into(),
        to: None,
        agent: None,
        text: text.into(),
        meta: None,
        key: None,
        params: None,
        stat: None,
        report: None,
        handoff: None,
        unsent: None,
    }
}

/// `params!("name" => s.name.clone(), "n" => 3u64)`
#[macro_export]
macro_rules! params {
    ($($key:literal => $value:expr),* $(,)?) => {{
        #[allow(unused_mut)]
        let mut p = fstack_core::Params::new();
        $(p.insert($key.to_string(), fstack_core::Param::from($value));)*
        p
    }};
}

/// What the page is shown of a session.
pub fn public(s: &SessionRecord) -> Session {
    Session {
        name: s.name.clone(),
        role: s.role,
        agent: s.agent,
        model: s.model.clone(),
        effort: s.effort.clone(),
        cli_session_id: s.cli_session_id.clone(),
        status: s.status,
        queued: s.inbox.len() as u32,
        error: s.error.clone(),
        shared: s.shared,
        fallback: s.fallback,
        turn: s.turn.clone(),
        started_at: s.started_at,
        usage: s.usage.clone(),
        retry: s.retry.clone(),
        rests: s.rests.clone(),
    }
}

pub fn new_session(name: &str, role: Role, cfg: &AgentConfig, shared: bool) -> SessionRecord {
    SessionRecord {
        name: name.into(),
        role,
        agent: cfg.agent,
        model: cfg.model.clone(),
        effort: cfg.effort.clone(),
        cli_session_id: None,
        status: SessionStatus::Idle,
        inbox: vec![],
        shared,
        fallback: 0,
        shared_rev: 0,
        protocol_strikes: 0,
        board_rev: 0,
        usage: Usage::default(),
        cli_total: None,
        error: None,
        started_at: None,
        turn: None,
        briefed: None,
        team_seen: None,
        permission_seen: None,
        retry: None,
        rests: None,
        handoff: None,
        after: None,
    }
}

/// Points a session at another CLI config. Its CLI conversation starts over.
pub fn switch_config(s: &mut SessionRecord, cfg: &AgentConfig) {
    s.agent = cfg.agent;
    s.model = cfg.model.clone();
    s.effort = cfg.effort.clone();
    s.cli_session_id = None;
    s.shared_rev = 0;
    s.board_rev = 0;
}

impl Rt {
    pub fn new(me: Weak<Ws>, shared: Arc<Shared>, saved: SavedWorkspace) -> Rt {
        let weak = me.clone();
        let save = DebouncedSave::new(SAVE_DELAY, move || match weak.upgrade() {
            Some(ws) => ws.lock().write(),
            None => Ok(()),
        });
        Rt {
            me,
            shared,
            saved,
            budget_rev: 0,
            procs: IndexMap::new(),
            last_ran: IndexMap::new(),
            starting: HashMap::new(),
            timers: HashMap::new(),
            drafts: IndexMap::new(),
            thinking: IndexMap::new(),
            listeners: vec![],
            save,
            closed: false,
        }
    }

    pub fn id(&self) -> &str {
        &self.saved.workspace.id
    }

    pub fn cwd(&self) -> &str {
        &self.saved.workspace.config.cwd
    }

    pub fn session(&self, name: &str) -> Option<&SessionRecord> {
        self.saved.sessions.iter().find(|s| s.name == name)
    }

    pub fn session_mut(&mut self, name: &str) -> Option<&mut SessionRecord> {
        self.saved.sessions.iter_mut().find(|s| s.name == name)
    }

    pub fn lead(&self) -> Option<&SessionRecord> {
        self.saved.sessions.iter().find(|s| s.role == Role::Orchestrator)
    }

    pub fn names(&self) -> Vec<String> {
        self.saved.sessions.iter().map(|s| s.name.clone()).collect()
    }

    /// Runs `f` on a runtime thread with this workspace.
    pub fn spawn<F, Fut>(&self, f: F) -> Option<JoinHandle<()>>
    where
        F: FnOnce(Arc<Ws>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let ws = self.me.upgrade()?;
        Some(self.shared.handle.spawn(f(ws)))
    }

    pub fn emit(&mut self, e: StreamEvent) {
        self.listeners.retain(|tx| tx.send(e.clone()).is_ok());
    }

    fn write(&self) -> io::Result<()> {
        if self.closed {
            Ok(())
        } else {
            save_workspace(&self.shared.data, &self.saved)
        }
    }

    /// Writes within 250 ms.
    pub fn save(&mut self) {
        // A stopped process still reports its exit after deletion; that must not write the file back.
        if !self.closed {
            self.save.request();
        }
    }

    /// Writes at once, for state that must survive a crash right after (review decisions).
    pub fn save_now(&mut self) {
        if let Err(err) = self.write() {
            eprintln!("could not save: {err}");
        }
    }

    pub fn touch_session(&mut self, name: &str) {
        if let Some(s) = self.session(name) {
            let session = public(s);
            self.emit(StreamEvent::Session { session });
        }
        self.save();
    }

    pub fn add_log(&mut self, mut e: LogEntry) -> u64 {
        e.id = self.saved.log.last().map_or(0, |l| l.id) + 1;
        e.at = now_ms();
        self.saved.log.push(e.clone());
        let id = e.id;
        self.emit(StreamEvent::Log { entry: e });
        self.save();
        id
    }

    /// A notice from the app: a key of the locale files, with the English text beside it.
    pub fn note(&mut self, key: &str, params: Option<Params>, stat: Option<TurnStat>) {
        let text = translate(Locale::En, key, params.as_ref());
        self.add_log(LogEntry {
            key: Some(key.into()),
            params,
            stat,
            ..entry(LogKind::Notice, "app", text)
        });
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.saved.paused = paused;
        self.emit(StreamEvent::Paused { paused });
        self.save();
    }

    /// Marks messages that were canceled, never sent: they stay out of the history a fresh orchestrator reads.
    pub fn mark_unsent(&mut self, ids: &HashSet<u64>) {
        for e in self.saved.log.iter_mut().filter(|e| ids.contains(&e.id)) {
            e.unsent = Some(true);
        }
    }

    pub fn orchestrator_configs(&self) -> Vec<AgentConfig> {
        let config = &self.saved.workspace.config;
        std::iter::once(config.orchestrator.clone())
            .chain(config.fallbacks.iter().cloned())
            .collect()
    }

    /// Applies config the user set (orchestrator, fallbacks, roster) to live sessions. A changed CLI starts a fresh
    /// conversation.
    pub fn sync_sessions(&mut self) {
        let configs = self.orchestrator_configs();
        let roster = self.saved.workspace.config.roster.clone();
        for name in self.names() {
            let Some(s) = self.session_mut(&name) else { continue };
            if s.role == Role::Orchestrator {
                // Changed settings may have fixed whatever made a config rest.
                s.rests = Some(vec![]);
                if s.fallback as usize >= configs.len() {
                    s.fallback = 0;
                }
                let cfg = &configs[s.fallback as usize];
                if cfg.agent != s.agent {
                    switch_config(s, cfg);
                }
                s.model = cfg.model.clone();
                s.effort = cfg.effort.clone();
            } else {
                let Some(cfg) = roster.iter().find(|r| r.name == name) else {
                    continue;
                };
                let wanted = AgentConfig {
                    agent: cfg.agent,
                    model: cfg.model.clone(),
                    effort: cfg.effort.clone(),
                };
                if cfg.agent != s.agent {
                    switch_config(s, &wanted);
                }
                // Empty roster values mean "orchestrator picks", so they keep what the session already runs with.
                if !cfg.model.is_empty() {
                    s.model = cfg.model.clone();
                }
                if !cfg.effort.is_empty() {
                    s.effort = cfg.effort.clone();
                }
                if cfg.shared != fstack_core::SharedVisibility::Auto {
                    s.shared = cfg.shared == fstack_core::SharedVisibility::On;
                }
            }
            self.touch_session(&name);
        }
    }

    /// What the page gets first on a stream.
    pub fn snapshot(&self) -> WorkspaceState {
        let s = &self.saved;
        WorkspaceState {
            workspace: s.workspace.clone(),
            sessions: s.sessions.iter().map(public).collect(),
            log: s.log.clone(),
            paused: s.paused,
            drafts: self.drafts.clone(),
            thinking: self.thinking.clone(),
            health: self
                .procs
                .iter()
                .filter_map(|(name, p)| Some((name.clone(), p.health.clone()?)))
                .collect(),
            shared: s.shared.clone(),
            board: s.board.clone(),
            turns: s.turns.clone(),
            review: s.review.clone(),
            retired: s.retired.clone(),
        }
    }

    pub fn set_health(&mut self, name: &str, health: Option<Health>) {
        let Some(p) = self.procs.get_mut(name) else { return };
        p.health = health.clone();
        self.emit(StreamEvent::Health {
            name: name.into(),
            health,
        });
    }
}

/// A queued message's turn settings, as `enqueue` takes them.
#[derive(Debug, Clone, Default)]
pub struct Turn {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission: Option<fstack_core::Permission>,
    pub pin: Option<fstack_core::Pin>,
    pub for_agent: Option<AgentKind>,
    pub handoff: bool,
}

impl Turn {
    pub fn msg(self, id: u64, from: &str, text: &str) -> Msg {
        Msg {
            id,
            from: from.into(),
            text: text.into(),
            model: self.model,
            effort: self.effort,
            permission: self.permission,
            pin: self.pin,
            for_agent: self.for_agent,
            handoff: self.handoff.then_some(true),
        }
    }
}

/// The last `n` characters.
pub fn tail_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

/// An `AgentKind` from the name an agent wrote.
pub fn agent_kind(name: &str) -> Option<AgentKind> {
    AgentKind::ALL
        .into_iter()
        .find(|a| fstack_agents::protocol::agent_name(*a) == name)
}

#[cfg(test)]
mod tests {
    use super::rotate_value;

    #[test]
    fn the_rotation_size_is_read_as_javascripts_number_or_150000_reads_it() {
        for (value, want) in [
            (None, 150_000.0),
            (Some(""), 150_000.0),
            (Some("0"), 150_000.0),
            (Some("abc"), 150_000.0),
            (Some("NaN"), 150_000.0),
            (Some("50"), 50.0),
            (Some(" 5 "), 5.0),
            (Some("1e5"), 100_000.0),
            (Some("-5"), -5.0),
        ] {
            assert_eq!(rotate_value(value), want, "{value:?}");
        }
    }
}
