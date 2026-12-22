//! What the Bun server keeps in `data/`, field for field: a workspace's file (`Saved` in server/runtime/state.ts), the
//! providers, the command names claude reported, and the API agent's conversations.

use crate::types::{
    AgentKind, Board, LogEntry, Permission, ProviderModel, Rest, Retry, Review, Role, SessionStatus, SharedContext,
    TurnChoice, TurnStat, Usage, Workspace,
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// The agent and shared-context choice the user saw in a review, held to when the turn runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub agent: String,
    pub shared: bool,
}

/// A message waiting in a session's inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Msg {
    pub id: u64,
    pub from: String,
    pub text: String,
    /// Chosen by the orchestrator for the turn that handles this message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Full, when the orchestrator allowed it for that turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
    /// Approved in a review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<Pin>,
    /// A slash command the user sent to the CLI the session ran then: another CLI would not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_agent: Option<AgentKind>,
    /// The app asks for a handoff note before the session's CLI conversation starts over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemberVerb {
    Stop,
    Reset,
    Remove,
}

/// The orchestrator's `<member>` tag: stop a worker's turn, start its conversation over (on another CLI), or remove it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberAction {
    pub to: String,
    pub action: MemberVerb,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
}

/// A session as saved: what `Session` shows, plus the inbox and the revisions its CLI conversation has seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub name: String,
    pub role: Role,
    pub agent: AgentKind,
    pub model: String,
    pub effort: String,
    pub cli_session_id: Option<String>,
    pub status: SessionStatus,
    pub inbox: Vec<Msg>,
    // Fields from here to `usage` are filled in for a file written before they existed, as `backfill` does.
    #[serde(default = "yes")]
    pub shared: bool,
    #[serde(default)]
    pub fallback: u32,
    /// The shared context revision this session's CLI conversation has seen.
    #[serde(default)]
    pub shared_rev: u64,
    /// Replies in a row whose blocks broke the format.
    #[serde(default)]
    pub protocol_strikes: u32,
    /// Orchestrator only: the board revision its CLI conversation has seen.
    #[serde(default)]
    pub board_rev: u64,
    #[serde(default)]
    pub usage: Usage,
    /// What a CLI conversation, by its id, had used in all when its last turn ended: codex and agy report that sum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_total: Option<(String, Usage)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnChoice>,
    /// False when the CLI conversation began with a raw slash command: the role preamble still has to go out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub briefed: Option<bool>,
    /// Orchestrator only: the team (members, settings, failures) its CLI conversation last saw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_seen: Option<String>,
    /// Orchestrator only: the workspace's permission its CLI conversation last saw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_seen: Option<Permission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<Retry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rests: Option<Vec<Rest>>,
    /// The note the session wrote before its last CLI conversation was closed, for the next one's first turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<String>,
    /// A reset or removal that waits for this busy worker's stopped turn to end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<MemberAction>,
}

fn yes() -> bool {
    true
}

/// How changed files looked before the team's first turn: path to content hash.
pub type Baseline = IndexMap<String, String>;

/// Which sessions changed a file since the baseline, and the hash it had then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub hash: String,
    pub by: Vec<String>,
}

pub type Owners = IndexMap<String, Owner>;

/// `data/workspaces/<id>.json`, compact. Files from before the shared context, the board and the turn list existed
/// lack them; they load as `backfill` makes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWorkspace {
    pub workspace: Workspace,
    pub sessions: Vec<SessionRecord>,
    pub log: Vec<LogEntry>,
    pub paused: bool,
    pub auto_turns: u32,
    #[serde(default)]
    pub shared: SharedContext,
    #[serde(default)]
    pub board: Board,
    #[serde(default)]
    pub turns: Vec<TurnStat>,
    /// An orchestrator batch the user has not approved or rejected yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Baseline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owners: Option<Owners>,
    /// Turns the user allowed past the budget with one resume.
    #[serde(default)]
    pub grace: u32,
    /// Whether the 80% budget note was written for the current budget.
    #[serde(default)]
    pub budget_warned: bool,
    /// Tokens of workers removed from the team.
    #[serde(default)]
    pub retired: Usage,
}

/// An entry of `data/providers.json`, which is indented. The key stays in plain text: `data/` stays on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub models: Vec<ProviderModel>,
}

/// `data/cli-commands.json`: the command names claude's `system:init` event listed last, per `<agent>:<folder>`.
pub type CliCommands = IndexMap<String, Vec<String>>;
