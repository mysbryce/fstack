import type { MessageKey, Params } from "./i18n.ts";

// Shared between the browser and server/ (server imports these as types only).

// "api" is fstack's own agent: it calls an OpenAI-compatible provider the user added in Settings.
export const AGENTS = ["claude", "codex", "agy", "api"] as const;
export type AgentKind = (typeof AGENTS)[number];
/** CLIs whose agents can generate images: codex with its image_gen tool, agy with its built-in image tool. */
export const IMAGE_AGENTS: readonly AgentKind[] = ["codex", "agy"];

export const PERMISSIONS = ["read", "edit", "full"] as const;
export type Permission = (typeof PERMISSIONS)[number];

/** Empty model/effort means: let the CLI use its default (or, in a roster entry, let the orchestrator pick). */
export interface AgentConfig {
  agent: AgentKind;
  model: string;
  effort: string;
}

/** "" lets the orchestrator decide (sessions see the shared context unless it hides it). */
export type SharedVisibility = "" | "on" | "off";

export interface RosterEntry extends AgentConfig {
  name: string;
  shared: SharedVisibility;
}

export interface WorkspaceConfig {
  name: string;
  cwd: string;
  permission: Permission;
  /** At the edit level: command prefixes agents may run without approval, e.g. "npm test". */
  allow: string[];
  instructions: string;
  orchestrator: AgentConfig;
  /** Tried in order when the orchestrator's turn fails, e.g. on a usage limit. */
  fallbacks: AgentConfig[];
  roster: RosterEntry[];
  /** Tokens (input, cached included once, plus output) all sessions may use before the workspace pauses. 0: no limit. */
  budget: number;
  /** CLIs the team may run on. The orchestrator's, its fallbacks' and the roster's are always among them. */
  agents: AgentKind[];
  /** Workers the orchestrator may have at a time: past it, a dispatch that starts one is refused. 0: no limit. */
  maxWorkers: number;
  /** Hold every orchestrator batch (dispatches, plan, shared context) until the user approves it. */
  review: boolean;
}

/** A `<plan>` block: a goal and tasks for the board. */
export interface PlanBlock {
  goal?: string;
  items: { owner: string; title: string }[];
}

export interface ReviewDispatch {
  to: string;
  agent?: string;
  model?: string;
  effort?: string;
  shared?: "on" | "off";
  body: string;
  /** What would run, roster values applied. */
  effective: {
    agent: string;
    model: string;
    effort: string;
    isNew: boolean;
    /** Whether the worker would get the shared context. */ shared: boolean;
  };
}

export interface FileChange {
  /** Relative to the workspace folder, forward slashes. */
  path: string;
  /** A rename's old path. */
  from?: string;
  kind: "modified" | "added" | "deleted" | "renamed" | "untracked";
  staged: boolean;
  unstaged: boolean;
  /** Left unmerged by a merge, pull or stash: both sides changed it. */
  conflict?: boolean;
  /**
   * Missing: already changed before the team's first turn and not since. Otherwise who changed it last: the sessions
   * that were running at the time, or none ([]) when it changed while no turn ran.
   */
  by?: string[];
}

export interface GitBranch {
  /** As git shortens it: "main", or "origin/main" for a remote branch. */
  name: string;
  remote: boolean;
  current: boolean;
  sha: string;
  subject: string;
  /** Last commit time, ms. */
  at: number;
  upstream?: string;
  ahead?: number;
  behind?: number;
  /** Its upstream branch was deleted on the remote. */
  gone?: boolean;
}

export interface GitCommit {
  sha: string;
  short: string;
  author: string;
  at: number;
  /** Branches and tags pointing at it, as `git log` decorates them. */
  refs: string;
  subject: string;
}

export interface GitOverview {
  state: "ok" | "nogit" | "norepo";
  /** The current branch; null when HEAD is detached. */
  branch: string | null;
  /** Short hash of HEAD; "" before the first commit. */
  head: string;
  upstream?: string;
  ahead: number;
  behind: number;
  /** A merge stopped on conflicts and waits to be finished or aborted. */
  merging: boolean;
  branches: GitBranch[];
  remotes: string[];
  stashes: { ref: string; subject: string }[];
  /** The latest 50 commits on HEAD. */
  log: GitCommit[];
}

/** Every change the Git tab can ask for. The server checks each name, path and ref before git sees it. */
export type GitOp =
  | { op: "init" | "stageAll" | "unstageAll" | "abortMerge" | "fetch" | "pull" | "push" }
  | { op: "stage" | "unstage" | "discard"; paths: string[] }
  | { op: "commit"; message: string; amend?: boolean; all?: boolean }
  | { op: "switch" | "merge"; branch: string }
  | { op: "branch"; name: string; from?: string; switch?: boolean }
  | { op: "deleteBranch"; branch: string; force?: boolean }
  | { op: "renameBranch"; branch: string; name: string }
  | { op: "stash"; message?: string }
  | { op: "stashApply" | "stashPop" | "stashDrop"; ref: string }
  | { op: "revert"; sha: string };

export interface FileEntry {
  name: string;
  dir: boolean;
  /** A symbolic link or junction: listed, never followed out of the folder. */
  link?: boolean;
  /** Matched by .gitignore. */
  ignored?: boolean;
  size?: number;
}

/** One folder's subfolders, for the folder picker. */
export interface FolderList {
  path: string;
  parent: string | null;
  home: string;
  /** Drives on Windows, "/" elsewhere. */
  roots: string[];
  dirs: string[];
  truncated: boolean;
}

/** One completion a language server offers in the editor. */
export interface Suggestion {
  label: string;
  /** What replaces the word before the caret. */
  insert: string;
  /** LSP's CompletionItemKind: function, variable, class and so on. */
  kind?: number;
  detail?: string;
  /** The column the replacement starts at, when it starts before the word, such as `.` becoming `?.`. */
  from?: number;
}

/** The completions for the word before the caret. Incomplete: typing more must ask the server again. */
export interface Suggestions {
  items: Suggestion[];
  incomplete: boolean;
}

/** Lines of one file that a node of the code graph covers. `head` and `tail`: the text of its first and last line, which find it again after lines move. */
export interface GraphSpan {
  file: string;
  from: number;
  to: number;
  head: string;
  tail: string;
  /** Its first line or its file is gone: what the node says must be checked. */
  stale?: boolean;
}

/** A named part of the code in the code graph: what is known about it, the lines it covers, and the nodes it links to. */
export interface GraphNode {
  name: string;
  knowledge: string[];
  spans: GraphSpan[];
  links: string[];
}

export interface FileView {
  path: string;
  size: number;
  /** When the file last changed, so a save does not overwrite a change made since it was read. */
  mtime: number;
  /** Text files, up to 300 KB. */
  text?: string;
  truncated?: boolean;
  binary?: boolean;
  /** An image the page can show from `/raw`. */
  image?: boolean;
}

export interface WorkspaceChanges {
  state: "ok" | "nogit" | "norepo";
  files: FileChange[];
  /** False until the first turn recorded how the folder looked before the team. */
  baselined: boolean;
  at: number;
}

export interface FileDiff {
  path: string;
  /** "staged": index against HEAD; "unstaged": working tree against the index; "new": an untracked file. */
  /** A binary layer has no text; the others still show. */
  parts: { layer: "staged" | "unstaged" | "new"; text: string; binary?: boolean }[];
  truncated: boolean;
}

/** An orchestrator batch waiting for the user. Nothing in it has happened yet. */
export interface Review {
  id: number;
  at: number;
  dispatches: ReviewDispatch[];
  plan?: PlanBlock;
  shared?: string;
}

/** A command, skill or plugin one CLI can use, as the composer menus list it. */
export interface CliCommand {
  name: string;
  description: string;
  kind: "command" | "skill" | "plugin";
  source: "project" | "user" | "plugin" | "builtin";
  /** claude's argument-hint. */
  hint?: string;
  /** codex plugin id, name@marketplace. */
  id?: string;
}

export interface Workspace extends WorkspaceConfig {
  id: string;
  createdAt: number;
}

export interface Session extends AgentConfig {
  name: string;
  role: "orchestrator" | "worker";
  cliSessionId: string | null;
  status: "idle" | "running" | "error";
  queued: number;
  error?: string;
  /** Whether this session receives the shared context. */
  shared: boolean;
  /** Orchestrator only: 0 is the primary config, n is fallbacks[n - 1]. */
  fallback: number;
  /** Model and effort of the turn now running, when the dispatch chose them for that turn. */
  turn?: { model: string; effort: string };
  /** When the running turn started. */
  startedAt?: number;
  /** Tokens used across all of this session's turns, as its CLI reports them. */
  usage: Usage;
  /** Set while the session waits to run its pending messages again after a failure. */
  retry?: { at: number; attempt: number; kind: FailureKind };
  /** Orchestrator only: per config (0 primary, n fallback n), until when it rests after failing. */
  rests?: { until: number; strikes: number }[];
}

/** quota: a usage limit. fatal: retrying cannot help (bad model, not logged in). transient: network or overload. */
export type FailureKind = "quota" | "fatal" | "transient" | "unknown";

/** How a running CLI that has gone quiet looks from outside. */
export type HealthState = "quiet" | "busy" | "waiting" | "stalled";

export interface Health {
  state: HealthState;
  /** When the CLI last wrote anything. */
  lastOutputAt: number;
  /** Cores its process tree used over the last check, or null when the process list could not be read. */
  cpu: number | null;
  /** The CLI and every process it started, such as a test run. */
  procs: { pid: number; name: string; cmd: string }[];
  /** The latest plain text the CLI printed: stderr and any stdout line that is not a stream event. */
  output: string;
  /** For "waiting": the line that looks like a prompt. */
  hint?: string;
  checkedAt: number;
}

/** What a new workspace starts with, as the user set it on the settings page. */
export type WorkspaceDefaults = Pick<
  WorkspaceConfig,
  "orchestrator" | "agents" | "permission" | "budget" | "maxWorkers" | "review"
>;

export interface Usage {
  /** All input tokens, cached ones included. */
  input: number;
  cached: number;
  output: number;
}

export interface SharedContext {
  text: string;
  rev: number;
  by: string;
  at: number;
}

/** How a worker's task went, in the order a reader cares: finished, partly, stuck on someone else, or not at all. */
export const REPORT_STATUSES = ["done", "partial", "blocked", "failed"] as const;
export type ReportStatus = (typeof REPORT_STATUSES)[number];
/** Line keys a report may use. Other lines are free text, such as an answer the sender asked for. */
export const REPORT_FIELDS = ["changed", "check", "left", "need", "why", "note"] as const;

export interface Report {
  status: ReportStatus;
  body: string;
}

/** A report as the sessions that messaged the worker receive it. */
export function reportText(r: Report): string {
  return [`status: ${r.status}`, r.body].filter(Boolean).join("\n");
}

/** todo: planned, not handed out. doing: a worker has it. The rest come from the worker's report. */
export const TASK_STATUSES = ["todo", "doing", ...REPORT_STATUSES] as const;
export type TaskStatus = (typeof TASK_STATUSES)[number];

export interface Task {
  id: number;
  title: string;
  /** The session doing it, or "" when nobody has it yet. */
  owner: string;
  status: TaskStatus;
  at: number;
}

/** The workspace goal and its tasks. The app moves tasks along from dispatches and reports. */
export interface Board {
  goal: string;
  tasks: Task[];
  /** Counts changes the orchestrator did not make itself, so it is shown the board again. */
  rev: number;
}

export type BoardEdit =
  | { op: "goal"; goal: string }
  | { op: "add"; title: string; owner: string }
  | { op: "status"; id: number; status: TaskStatus }
  | { op: "remove"; id: number };

/** One task line: "@owner title", where the owner is optional. List markers and checkboxes are dropped. */
export function parseTaskLine(line: string): { owner: string; title: string } | null {
  const s = line.replace(/^\s*(?:[-*•]|\d+[.)])?\s*(?:\[[ xX]?\]\s*)?/, "").trim();
  const m = /^@([a-z0-9][a-z0-9_-]{0,31})\s+(.+)$/i.exec(s);
  const title = (m ? m[2] : s).trim();
  return title ? { owner: m ? m[1].toLowerCase() : "", title: title.slice(0, 300) } : null;
}

/** One CLI turn: what it cost and how it ended. Usage is the turn's own, not the session total. */
export interface TurnStat {
  at: number;
  session: string;
  agent: AgentKind;
  /** "" when the CLI's default ran. */
  model: string;
  effort: string;
  ms: number;
  input: number;
  cached: number;
  output: number;
  outcome: "ok" | "error" | "stopped" | "retry" | ReportStatus;
}

export interface LogEntry {
  id: number;
  at: number;
  kind: "message" | "reply" | "activity" | "notice";
  /** "user", "app", or a session name */
  from: string;
  to?: string;
  text: string;
  /** Message only: the model and effort the sender chose for that turn. */
  meta?: string;
  /** Message only: dropped before delivery, because the CLI it was for no longer runs the session or it was stopped. */
  unsent?: boolean;
  /** Message or reply: the app's request for a handoff note, or the note. Kept out of the history others read. */
  handoff?: boolean;
  /** Reply only: the CLI that wrote it (the session may run another one now). */
  agent?: AgentKind;
  /** Reply only: the worker's report block, taken out of `text`. */
  report?: Report;
  /** Reply only: the turn that wrote it. */
  stat?: TurnStat;
  /** Notice only: translatable text. `text` holds the English version for older clients and logs. */
  key?: MessageKey;
  params?: Params;
}

export interface WorkspaceState {
  workspace: Workspace;
  sessions: Session[];
  log: LogEntry[];
  paused: boolean;
  drafts: Record<string, string>;
  /** Reasoning text a running turn has shown so far, for CLIs that stream it. */
  thinking: Record<string, string>;
  /** Running sessions that have gone quiet, by name. */
  health: Record<string, Health>;
  shared: SharedContext;
  board: Board;
  /** The latest turns, oldest first. */
  turns: TurnStat[];
  review: Review | null;
  /** Tokens of workers removed from the team: they still count toward the budget and the totals. */
  retired: Usage;
}

export type StreamEvent =
  | { type: "snapshot"; state: WorkspaceState }
  | { type: "log"; entry: LogEntry }
  | { type: "session"; session: Session }
  | { type: "removed"; name: string; retired: Usage }
  | { type: "draft"; name: string; text: string }
  | { type: "thinking"; name: string; text: string }
  | { type: "health"; name: string; health: Health | null }
  | { type: "paused"; paused: boolean }
  | { type: "shared"; shared: SharedContext }
  | { type: "board"; board: Board }
  | { type: "turn"; stat: TurnStat }
  | { type: "review"; review: Review | null }
  | { type: "workspace"; workspace: Workspace };

export interface AgentCatalog {
  /** `efforts`, when given, is what that model takes (it may be none); otherwise the CLI's list applies. */
  models: { id: string; label: string; efforts?: string[] }[];
  efforts: string[];
}

export type Catalog = Record<AgentKind, AgentCatalog>;

/** One effort level of a provider's model: its name, and the JSON merged into each request sent with it. */
export interface ProviderEffort {
  name: string;
  params: Record<string, unknown>;
}

export interface ProviderModel {
  /** The id the provider knows the model by. */
  id: string;
  label: string;
  efforts: ProviderEffort[];
}

/** An OpenAI-compatible endpoint added in Settings; the API agent runs its models. */
export interface Provider {
  /** Made from the name when added, then fixed: workspaces name its models "<id>/<model id>". */
  id: string;
  name: string;
  baseUrl: string;
  models: ProviderModel[];
  /** Whether a key is saved: the key itself stays on the server. */
  hasKey: boolean;
}

/** What Settings sends: an `apiKey` left out keeps the saved one, "" removes it. */
export interface ProviderInput {
  name: string;
  baseUrl: string;
  apiKey?: string;
  models: ProviderModel[];
}

export interface SkillInfo {
  name: string;
  description: string;
  /** The CLIs whose project skill folder in the workspace already holds this skill. */
  installed: AgentKind[];
  /** Drafted by /learn-my-flow in this workspace, not shipped with fstack. */
  learned?: boolean;
  /** Every CLI's skill folder in the user's home holds it, so it applies in every project. */
  everywhere: boolean;
}

/** What an update is doing now, in the order it runs. */
export const UPDATE_PHASES = ["fetch", "merge", "submodules", "install", "restart"] as const;
export type UpdatePhase = (typeof UPDATE_PHASES)[number];

export interface UpdateInfo {
  current: string;
  /** The newest release; null when there is none yet or GitHub could not be asked. */
  latest: string | null;
  /** `latest` is newer than `current`. */
  available: boolean;
  /** The release notes, Markdown. */
  notes: string;
  url: string;
  /** This copy can update itself right now. */
  canUpdate: boolean;
  /** Why not, in the page's language; empty when it can. */
  reason: string;
  /** Set while an update runs. */
  phase: UpdatePhase | null;
}
