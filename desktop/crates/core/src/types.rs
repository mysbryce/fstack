//! The JSON of `shared/types.ts`: what the page and server pass each other, and what the server saves.
//!
//! Field names are the TypeScript ones. An optional field (`x?:`) is left out when `None`; `T | null` is an `Option`
//! that always shows, so a saved file keeps its shape. Fields are in the order the TypeScript builds them.

use crate::locale::Params;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// "api" is fstack's own agent: it calls an OpenAI-compatible provider the user added in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    Agy,
    Api,
}

impl AgentKind {
    pub const ALL: [AgentKind; 4] = [Self::Claude, Self::Codex, Self::Agy, Self::Api];
    /// CLIs whose agents can generate images: codex with its image_gen tool, agy with its built-in image tool.
    pub const IMAGE: [AgentKind; 2] = [Self::Codex, Self::Agy];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    Read,
    Edit,
    /// Each CLI's own reviewer answers what it would ask a person; the orchestrator decides what is left.
    Auto,
    Full,
}

/// Empty model/effort means: let the CLI use its default (or, in a roster entry, let the orchestrator pick).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConfig {
    pub agent: AgentKind,
    pub model: String,
    pub effort: String,
}

/// `Auto` ("") lets the orchestrator decide (sessions see the shared context unless it hides it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharedVisibility {
    #[default]
    #[serde(rename = "")]
    Auto,
    On,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterEntry {
    pub name: String,
    pub agent: AgentKind,
    pub model: String,
    pub effort: String,
    #[serde(default)]
    pub shared: SharedVisibility,
}

// Fields a file written before they existed lacks take what `backfill` in server/runtime/state.ts gives them.
fn all_agents() -> Vec<AgentKind> {
    AgentKind::ALL.to_vec()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConfig {
    pub name: String,
    pub cwd: String,
    pub permission: Permission,
    /// At the edit and auto levels: command prefixes agents may run without approval, e.g. "npm test".
    #[serde(default)]
    pub allow: Vec<String>,
    pub instructions: String,
    pub orchestrator: AgentConfig,
    /// Tried in order when the orchestrator's turn fails, e.g. on a usage limit.
    #[serde(default)]
    pub fallbacks: Vec<AgentConfig>,
    pub roster: Vec<RosterEntry>,
    /// CLIs the team may run on. The orchestrator's, its fallbacks' and the roster's are always among them.
    #[serde(default = "all_agents")]
    pub agents: Vec<AgentKind>,
    /// Tokens (input, cached included once, plus output) all sessions may use before the workspace pauses. 0: no limit.
    #[serde(default)]
    pub budget: u64,
    /// Workers the orchestrator may have at a time: past it, a dispatch that starts one is refused. 0: no limit.
    #[serde(default)]
    pub max_workers: u32,
    /// Hold every orchestrator batch (dispatches, plan, shared context) until the user approves it.
    #[serde(default)]
    pub review: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    #[serde(flatten)]
    pub config: WorkspaceConfig,
    pub id: String,
    pub created_at: u64,
}

/// What a new workspace starts with, as the user set it on the settings page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDefaults {
    pub orchestrator: AgentConfig,
    pub agents: Vec<AgentKind>,
    pub permission: Permission,
    pub budget: u64,
    pub max_workers: u32,
    pub review: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub owner: String,
    pub title: String,
}

/// A `<plan>` block: a goal and tasks for the board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanBlock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    pub items: Vec<PlanItem>,
}

/// What a dispatch would run, roster values applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Effective {
    pub agent: String,
    pub model: String,
    pub effort: String,
    pub is_new: bool,
    /// Whether the worker would get the shared context.
    pub shared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewDispatch {
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedVisibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
    pub body: String,
    pub effective: Effective,
}

/// An orchestrator batch waiting for the user. Nothing in it has happened yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub id: u64,
    pub at: u64,
    pub dispatches: Vec<ReviewDispatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    /// Relative to the workspace folder, forward slashes.
    pub path: String,
    /// A rename's old path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub kind: ChangeKind,
    pub staged: bool,
    pub unstaged: bool,
    /// Left unmerged by a merge, pull or stash: both sides changed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<bool>,
    /// Missing: already changed before the team's first turn and not since. Otherwise who changed it last: the
    /// sessions that were running at the time, or none (empty) when it changed while no turn ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranch {
    /// As git shortens it: "main", or "origin/main" for a remote branch.
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub sha: String,
    pub subject: String,
    /// Last commit time, ms.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<u32>,
    /// Its upstream branch was deleted on the remote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommit {
    pub sha: String,
    pub short: String,
    pub author: String,
    pub at: u64,
    /// Branches and tags pointing at it, as `git log` decorates them.
    pub refs: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stash {
    pub r#ref: String,
    pub subject: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoState {
    Ok,
    Nogit,
    Norepo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitOverview {
    pub state: RepoState,
    /// The current branch; null when HEAD is detached.
    pub branch: Option<String>,
    /// Short hash of HEAD; "" before the first commit.
    pub head: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// A merge stopped on conflicts and waits to be finished or aborted.
    pub merging: bool,
    pub branches: Vec<GitBranch>,
    pub remotes: Vec<String>,
    pub stashes: Vec<Stash>,
    /// The latest 50 commits on HEAD.
    pub log: Vec<GitCommit>,
}

/// Every change the Git tab can ask for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum GitOp {
    Init,
    StageAll,
    UnstageAll,
    AbortMerge,
    Fetch,
    Pull,
    Push,
    Stage {
        paths: Vec<String>,
    },
    Unstage {
        paths: Vec<String>,
    },
    Discard {
        paths: Vec<String>,
    },
    Commit {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amend: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        all: Option<bool>,
    },
    Switch {
        branch: String,
    },
    Merge {
        branch: String,
    },
    Branch {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        switch: Option<bool>,
    },
    DeleteBranch {
        branch: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        force: Option<bool>,
    },
    RenameBranch {
        branch: String,
        name: String,
    },
    Stash {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    StashApply {
        r#ref: String,
    },
    StashPop {
        r#ref: String,
    },
    StashDrop {
        r#ref: String,
    },
    Revert {
        sha: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub dir: bool,
    /// A symbolic link or junction: listed, never followed out of the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Matched by .gitignore. Last, as the TypeScript adds it after the listing is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored: Option<bool>,
}

/// One folder's subfolders, for the folder picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderList {
    pub path: String,
    pub parent: Option<String>,
    pub home: String,
    /// Drives on Windows, "/" elsewhere.
    pub roots: Vec<String>,
    pub dirs: Vec<String>,
    pub truncated: bool,
}

/// One completion a language server offers in the editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub label: String,
    /// What replaces the word before the caret.
    pub insert: String,
    /// LSP's CompletionItemKind: function, variable, class and so on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The column the replacement starts at, when it starts before the word, such as `.` becoming `?.`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u32>,
}

/// The completions for the word before the caret. Incomplete: typing more must ask the server again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestions {
    pub items: Vec<Suggestion>,
    pub incomplete: bool,
}

/// Lines of one file that a node of the code graph covers. `head` and `tail` are the text of its first and last
/// line, which find it again after lines move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphSpan {
    pub file: String,
    pub from: u32,
    pub to: u32,
    pub head: String,
    pub tail: String,
    /// Its first line or its file is gone: what the node says must be checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
}

/// A named part of the code in the code graph: what is known about it, the lines it covers, and the nodes it links to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphNode {
    pub name: String,
    pub knowledge: Vec<String>,
    pub spans: Vec<GraphSpan>,
    pub links: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileView {
    pub path: String,
    pub size: u64,
    /// When the file last changed (`mtimeMs`, so fractional), so a save does not overwrite a change made since it was read.
    pub mtime: f64,
    /// Text files, up to 300 KB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<bool>,
    /// An image the page can show from `/raw`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceChanges {
    pub state: RepoState,
    pub files: Vec<FileChange>,
    /// False until the first turn recorded how the folder looked before the team.
    pub baselined: bool,
    pub at: u64,
}

/// "staged": index against HEAD; "unstaged": working tree against the index; "new": an untracked file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffLayer {
    Staged,
    Unstaged,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffPart {
    pub layer: DiffLayer,
    pub text: String,
    /// A binary layer has no text; the others still show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub parts: Vec<DiffPart>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandKind {
    Command,
    Skill,
    Plugin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandSource {
    Project,
    User,
    Plugin,
    Builtin,
}

/// A command, skill or plugin one CLI can use, as the composer menus list it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliCommand {
    pub name: String,
    pub description: String,
    pub kind: CommandKind,
    pub source: CommandSource,
    /// claude's argument-hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// codex plugin id, name@marketplace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Orchestrator,
    Worker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    Idle,
    Running,
    Error,
}

/// quota: a usage limit. fatal: retrying cannot help (bad model, not logged in). transient: network or overload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FailureKind {
    Quota,
    Fatal,
    Transient,
    Unknown,
}

/// Model and effort of the turn now running, when the dispatch chose them for that turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnChoice {
    pub model: String,
    pub effort: String,
}

/// Set while the session waits to run its pending messages again after a failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retry {
    pub at: u64,
    pub attempt: u32,
    pub kind: FailureKind,
}

/// Until when an orchestrator config rests after failing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rest {
    pub until: u64,
    pub strikes: u32,
}

/// All input tokens, cached ones included.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub name: String,
    pub role: Role,
    pub agent: AgentKind,
    pub model: String,
    pub effort: String,
    pub cli_session_id: Option<String>,
    pub status: SessionStatus,
    pub queued: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Whether this session receives the shared context.
    pub shared: bool,
    /// Orchestrator only: 0 is the primary config, n is fallbacks[n - 1].
    pub fallback: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnChoice>,
    /// When the running turn started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// Tokens used across all of this session's turns, as its CLI reports them.
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<Retry>,
    /// Orchestrator only: per config (0 primary, n fallback n), until when it rests after failing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rests: Option<Vec<Rest>>,
}

/// How a running CLI that has gone quiet looks from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthState {
    Quiet,
    Busy,
    Waiting,
    Stalled,
}

/// The CLI and every process it started, such as a test run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub cmd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub state: HealthState,
    /// When the CLI last wrote anything.
    pub last_output_at: u64,
    /// Cores its process tree used over the last check, or null when the process list could not be read.
    pub cpu: Option<f64>,
    pub procs: Vec<Proc>,
    /// The latest plain text the CLI printed: stderr and any stdout line that is not a stream event.
    pub output: String,
    /// For "waiting": the line that looks like a prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    pub checked_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedContext {
    pub text: String,
    pub rev: u64,
    pub by: String,
    pub at: u64,
}

/// How a worker's task went, in the order a reader cares: finished, partly, stuck on someone else, or not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportStatus {
    Done,
    Partial,
    Blocked,
    Failed,
}

impl ReportStatus {
    /// Line keys a report may use. Other lines are free text, such as an answer the sender asked for.
    pub const FIELDS: [&str; 6] = ["changed", "check", "left", "need", "why", "note"];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub status: ReportStatus,
    pub body: String,
}

/// todo: planned, not handed out. doing: a worker has it. The rest come from the worker's report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Todo,
    Doing,
    Done,
    Partial,
    Blocked,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: u64,
    pub title: String,
    /// The session doing it, or "" when nobody has it yet.
    pub owner: String,
    pub status: TaskStatus,
    pub at: u64,
    /// The file writes `owner` before `title` for a task a plan made, as the Bun app does; it keeps the order it read.
    pub owner_first: bool,
}

#[derive(Serialize, Deserialize)]
struct TaskTitleFirst<'a> {
    id: u64,
    title: std::borrow::Cow<'a, str>,
    owner: std::borrow::Cow<'a, str>,
    status: TaskStatus,
    at: u64,
}

#[derive(Serialize)]
struct TaskOwnerFirst<'a> {
    id: u64,
    owner: &'a str,
    title: &'a str,
    status: TaskStatus,
    at: u64,
}

impl Serialize for Task {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let Task {
            id,
            title,
            owner,
            status,
            at,
            ..
        } = self;
        if self.owner_first {
            TaskOwnerFirst {
                id: *id,
                owner,
                title,
                status: *status,
                at: *at,
            }
            .serialize(s)
        } else {
            TaskTitleFirst {
                id: *id,
                title: title.into(),
                owner: owner.into(),
                status: *status,
                at: *at,
            }
            .serialize(s)
        }
    }
}

impl<'de> Deserialize<'de> for Task {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let map = Map::<String, Value>::deserialize(d)?;
        let place = |key: &str| map.keys().position(|k| k == key);
        let owner_first = place("owner") < place("title");
        let t: TaskTitleFirst = serde_json::from_value(Value::Object(map)).map_err(D::Error::custom)?;
        Ok(Task {
            id: t.id,
            title: t.title.into_owned(),
            owner: t.owner.into_owned(),
            status: t.status,
            at: t.at,
            owner_first,
        })
    }
}

/// The workspace goal and its tasks. The app moves tasks along from dispatches and reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub goal: String,
    pub tasks: Vec<Task>,
    /// Counts changes the orchestrator did not make itself, so it is shown the board again.
    pub rev: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum BoardEdit {
    Goal { goal: String },
    Add { title: String, owner: String },
    Status { id: u64, status: TaskStatus },
    Remove { id: u64 },
}

/// How a turn ended: the CLI's own outcome, or the report status its worker gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Ok,
    Error,
    Stopped,
    Retry,
    Done,
    Partial,
    Blocked,
    Failed,
}

/// One CLI turn: what it cost and how it ended. Usage is the turn's own, not the session total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnStat {
    pub at: u64,
    pub session: String,
    pub agent: AgentKind,
    /// "" when the CLI's default ran.
    pub model: String,
    pub effort: String,
    pub ms: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Message,
    Reply,
    Activity,
    Notice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: u64,
    pub at: u64,
    pub kind: LogKind,
    /// "user", "app", or a session name
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Reply only: the CLI that wrote it (the session may run another one now).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    pub text: String,
    /// Message only: the model and effort the sender chose for that turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    /// Notice only: translatable text (a key of the locale files). `text` holds the English version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Params>,
    /// Reply only: the turn that wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stat: Option<TurnStat>,
    /// Reply only: the worker's report block, taken out of `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
    /// Message or reply: the app's request for a handoff note, or the note. Kept out of the history others read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<bool>,
    /// Message only: dropped before delivery, because the CLI it was for no longer runs the session or it was stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsent: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceState {
    pub workspace: Workspace,
    pub sessions: Vec<Session>,
    pub log: Vec<LogEntry>,
    pub paused: bool,
    pub drafts: IndexMap<String, String>,
    /// Reasoning text a running turn has shown so far, for CLIs that stream it.
    pub thinking: IndexMap<String, String>,
    /// Running sessions that have gone quiet, by name.
    pub health: IndexMap<String, Health>,
    pub shared: SharedContext,
    pub board: Board,
    /// The latest turns, oldest first.
    pub turns: Vec<TurnStat>,
    pub review: Option<Review>,
    /// Tokens of workers removed from the team: they still count toward the budget and the totals.
    pub retired: Usage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum StreamEvent {
    Snapshot { state: Box<WorkspaceState> },
    Log { entry: LogEntry },
    Session { session: Session },
    Removed { name: String, retired: Usage },
    Draft { name: String, text: String },
    Thinking { name: String, text: String },
    Health { name: String, health: Option<Health> },
    Paused { paused: bool },
    Shared { shared: SharedContext },
    Board { board: Board },
    Turn { stat: TurnStat },
    Review { review: Option<Review> },
    Workspace { workspace: Box<Workspace> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogModel {
    pub id: String,
    pub label: String,
    /// What that model takes (it may be none); when left out, the CLI's list applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCatalog {
    pub models: Vec<CatalogModel>,
    pub efforts: Vec<String>,
}

pub type Catalog = IndexMap<AgentKind, AgentCatalog>;

/// One effort level of a provider's model: its name, and the JSON merged into each request sent with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderEffort {
    pub name: String,
    pub params: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModel {
    /// The id the provider knows the model by.
    pub id: String,
    pub label: String,
    pub efforts: Vec<ProviderEffort>,
}

/// An OpenAI-compatible endpoint added in Settings; the API agent runs its models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    /// Made from the name when added, then fixed: workspaces name its models "<id>/<model id>".
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub models: Vec<ProviderModel>,
    /// Whether a key is saved: the key itself stays out of what the page sees.
    pub has_key: bool,
}

/// What Settings sends: an `apiKey` left out keeps the saved one, "" removes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInput {
    pub name: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    pub models: Vec<ProviderModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// The CLIs whose project skill folder in the workspace already holds this skill.
    pub installed: Vec<AgentKind>,
    /// Drafted by /learn-my-flow in this workspace, not shipped with fstack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learned: Option<bool>,
    /// Every CLI's skill folder in the user's home holds it, so it applies in every project.
    pub everywhere: bool,
}

/// What an update is doing now, in the order it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdatePhase {
    Fetch,
    Merge,
    Submodules,
    Install,
    Restart,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    /// The newest release; null when there is none yet or GitHub could not be asked.
    pub latest: Option<String>,
    /// `latest` is newer than `current`.
    pub available: bool,
    /// The release notes, Markdown.
    pub notes: String,
    pub url: String,
    /// This copy can update itself right now.
    pub can_update: bool,
    /// Why not, in the page's language; empty when it can.
    pub reason: String,
    /// Set while an update runs.
    pub phase: Option<UpdatePhase>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{first_difference, fixtures};
    use serde::de::DeserializeOwned;

    #[test]
    fn a_task_is_written_with_its_owner_and_title_in_the_order_its_file_had_them() {
        for text in [
            r#"{"id":1,"title":"A","owner":"x","status":"todo","at":5}"#,
            r#"{"id":1,"owner":"x","title":"A","status":"todo","at":5}"#,
        ] {
            let task: Task = serde_json::from_str(text).unwrap();
            assert_eq!(serde_json::to_string(&task).unwrap(), text);
        }
    }

    /// Every sample of `name` loads into `T` and saves back to the same JSON value. Returns `name` for the tally.
    fn same<T: Serialize + DeserializeOwned>(wire: &Value, name: &'static str) -> &'static str {
        let samples = wire[name].as_array().unwrap_or_else(|| panic!("no samples of {name}"));
        for sample in samples {
            let loaded: T =
                serde_json::from_value(sample.clone()).unwrap_or_else(|err| panic!("{name}: {err}\n{sample}"));
            let saved = serde_json::to_value(&loaded).unwrap();
            assert_eq!(first_difference(&saved, sample, ""), None, "{name}");
        }
        name
    }

    // fixtures/wire.json is written by the TypeScript from values typed as shared/types.ts, one list per type.
    #[test]
    fn every_type_that_crosses_the_wire_reads_and_writes_the_typescript_samples() {
        let wire: Value = serde_json::from_slice(&std::fs::read(fixtures().join("wire.json")).unwrap()).unwrap();
        let mut checked = [
            same::<WorkspaceState>(&wire, "WorkspaceState"),
            same::<StreamEvent>(&wire, "StreamEvent"),
            same::<Session>(&wire, "Session"),
            same::<Health>(&wire, "Health"),
            same::<Review>(&wire, "Review"),
            same::<BoardEdit>(&wire, "BoardEdit"),
            same::<GitOp>(&wire, "GitOp"),
            same::<GitOverview>(&wire, "GitOverview"),
            same::<WorkspaceChanges>(&wire, "WorkspaceChanges"),
            same::<FileEntry>(&wire, "FileEntry"),
            same::<FolderList>(&wire, "FolderList"),
            same::<Suggestions>(&wire, "Suggestions"),
            same::<GraphNode>(&wire, "GraphNode"),
            same::<FileView>(&wire, "FileView"),
            same::<FileDiff>(&wire, "FileDiff"),
            same::<CliCommand>(&wire, "CliCommand"),
            same::<UpdateInfo>(&wire, "UpdateInfo"),
            same::<SkillInfo>(&wire, "SkillInfo"),
            same::<Catalog>(&wire, "Catalog"),
            same::<Provider>(&wire, "Provider"),
            same::<ProviderInput>(&wire, "ProviderInput"),
            same::<WorkspaceDefaults>(&wire, "WorkspaceDefaults"),
        ]
        .to_vec();
        let mut listed: Vec<&str> = wire.as_object().unwrap().keys().map(String::as_str).collect();
        checked.sort_unstable();
        listed.sort_unstable();
        assert_eq!(checked, listed);
    }

    #[test]
    fn the_enums_are_the_typescript_unions() {
        assert_eq!(
            serde_json::to_string(&AgentKind::ALL).unwrap(),
            r#"["claude","codex","agy","api"]"#
        );
        assert_eq!(serde_json::to_string(&SharedVisibility::Auto).unwrap(), r#""""#);
        let outcomes = [
            Outcome::Ok,
            Outcome::Error,
            Outcome::Stopped,
            Outcome::Retry,
            Outcome::Done,
        ];
        assert_eq!(
            serde_json::to_string(&outcomes).unwrap(),
            r#"["ok","error","stopped","retry","done"]"#
        );
        assert!(serde_json::from_str::<AgentKind>(r#""gemini""#).is_err());
    }
}
