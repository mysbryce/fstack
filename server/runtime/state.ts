import type { Subprocess } from "bun";
import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import path from "node:path";
import type {
  AgentConfig,
  AgentKind,
  Board,
  Health,
  Review,
  LogEntry,
  Session,
  SharedContext,
  StreamEvent,
  TurnStat,
  Usage,
  Workspace,
} from "../../shared/types.ts";
import { AGENTS } from "../../shared/types.ts";
import { translate, type MessageKey, type Params } from "../../shared/i18n.ts";
import type { Baseline, Owners } from "../folder/changes.ts";
import type { MemberAction } from "../agents/protocol.ts";
import { wake } from "./routing.ts";

const DATA_DIR = path.resolve(import.meta.dirname, "..", "..", "data");
export const WS_DIR = path.join(DATA_DIR, "workspaces");
export const PROMPT_DIR = path.join(DATA_DIR, "prompts");
/** Commands fstack puts first on its sessions' PATH. */
export const BIN_DIR = path.join(DATA_DIR, "bin");
mkdirSync(WS_DIR, { recursive: true });
mkdirSync(PROMPT_DIR, { recursive: true });

/** Turns agents may trigger on each other after the last user message before the workspace pauses itself. */
export const MAX_AUTO_TURNS = 40;
/** Replies in a row with malformed blocks from one session before the workspace pauses itself. */
export const MAX_PROTOCOL_STRIKES = 3;
/** Input tokens (cached included) in one turn at which a session hands off and its CLI conversation starts over. */
export const ROTATE_AT = Number(process.env.FSTACK_ROTATE_AT) || 150_000;
export const HANDOFF_MAX = 12_000;
export const HANDOFF_ASK = [
  "Your CLI conversation has grown large, so it will be closed after this turn and a new one will start, to keep turns cheap.",
  "Write a handoff note for the new conversation: what you are working on and why, what is done, what is left, files you changed, decisions and open questions.",
  "Reply with the note only, as plain text, without dispatch, shared, plan or report blocks. Do not start any new work in this turn.",
].join("\n");

export interface Msg {
  id: number;
  from: string;
  text: string;
  /** Chosen by the orchestrator for the turn that handles this message. */
  model?: string;
  effort?: string;
  /** Approved in a review: the agent and shared-context choice the user saw, held to when the turn runs. */
  pin?: { agent: string; shared: boolean };
  /** A slash command the user sent to the CLI the session ran then: another CLI would not know it. */
  forAgent?: AgentKind;
  /** The app asks for a handoff note before the session's CLI conversation starts over. */
  handoff?: boolean;
}

export interface SessionRecord extends Omit<Session, "queued"> {
  inbox: Msg[];
  /** The shared context revision this session's CLI conversation has seen. */
  sharedRev: number;
  /** Replies in a row whose blocks broke the format. */
  protocolStrikes: number;
  /** The note the session wrote before its last CLI conversation was closed, for the next one's first turn. */
  handoff?: string;
  /** Orchestrator only: the board revision its CLI conversation has seen. */
  boardRev: number;
  /** Orchestrator only: the team (members, settings, failures) its CLI conversation last saw, as teamKey gives it. */
  teamSeen?: string;
  /** A reset or removal that waits for this busy worker's stopped turn to end. */
  after?: MemberAction;
  /** False when the CLI conversation began with a raw slash command: the role preamble still has to go out. */
  briefed?: boolean;
}

/** A turn's CLI process and what the hang check knows about it. */
export interface Running {
  child: Subprocess;
  stopped: boolean;
  /** Stopped by the orchestrator's own tag: it knows, so the sessions that messaged it are not told. */
  quiet?: boolean;
  lastOutputAt: number;
  /** Plain text the CLI printed (stderr and non-event stdout), newest kept. */
  output: string;
  /** The last CPU reading of its process tree, by pid. */
  cpu?: { at: number; byPid: Map<number, number> };
  health?: Health;
  /** Warnings already written to the log this turn. */
  warned: Set<string>;
  /** The session's usage when the turn started, to count this turn's own. */
  usage0: Usage;
  /** When the CLI was launched. */
  at: number;
  /** The folder it was launched in. */
  cwd: string;
  /** The model the CLI said it runs, when it says (an alias or the default resolved). */
  resolved?: string;
  /** This turn's prompt carried the session's handoff note. */
  gaveHandoff?: boolean;
  /** What the turn was started with: settings changed meanwhile apply to the next turn, not this one's record. */
  agent: AgentKind;
  model: string;
  effort: string;
}

export interface Saved {
  workspace: Workspace;
  sessions: SessionRecord[];
  log: LogEntry[];
  paused: boolean;
  autoTurns: number;
  shared: SharedContext;
  board: Board;
  turns: TurnStat[];
  /** An orchestrator batch the user has not approved or rejected yet. */
  review?: Review;
  /** How changed files looked before the team's first turn, so the panel can tell its changes apart. */
  baseline?: Baseline;
  /** Which sessions changed each file since the baseline. */
  owners?: Owners;
  /** Turns the user allowed past the budget with one resume. */
  grace?: number;
  /** Tokens of workers removed from the team. */
  retired?: Usage;
  /** Whether the 80% budget note was written for the current budget. */
  budgetWarned?: boolean;
}

export interface Runtime extends Saved {
  /** The baseline being taken: turns that start meanwhile wait for the same one. */
  baselineTask?: Promise<void>;
  /** File attribution reads, one after another so each sees the turns in order. */
  trackTask?: Promise<void>;
  grace: number;
  budgetWarned: boolean;
  retired: Usage;
  /** Bumped on every budget change: a resume's extra turn belongs to the budget it was granted under. */
  budgetRev: number;
  procs: Map<string, Running>;
  /** When each session's CLI last started or ended: attribution counts one that ran only during a read, too. */
  lastRan: Map<string, { at: number; cwd: string }>;
  /** Turns between pump() and spawn (waiting for git reads): a stop marks them so they never launch. */
  starting: Map<string, { stopped: boolean; quiet?: boolean }>;
  timers: Map<string, NodeJS.Timeout>;
  drafts: Map<string, string>;
  thinking: Map<string, string>;
  listeners: Set<(e: StreamEvent) => void>;
  saveTimer: NodeJS.Timeout | null;
  deleted: boolean;
}

export const runtimes = new Map<string, Runtime>();

/** The text of a workspace's file: compact, with its keys in this order. */
export function serialize(rt: Saved): string {
  const {
    workspace,
    sessions,
    log,
    paused,
    autoTurns,
    shared,
    board,
    turns,
    review,
    baseline,
    owners,
    grace,
    budgetWarned,
    retired,
  } = rt;
  return JSON.stringify({
    workspace,
    sessions,
    log,
    paused,
    autoTurns,
    shared,
    board,
    turns,
    review,
    baseline,
    owners,
    grace,
    budgetWarned,
    retired,
  } satisfies Saved);
}

export function hydrate(saved: Saved): Runtime {
  // Files written before fallbacks and the shared context existed.
  saved.shared ??= { text: "", rev: 0, by: "", at: 0 };
  saved.board ??= { goal: "", tasks: [], rev: 0 };
  saved.turns ??= [];
  saved.workspace.fallbacks ??= [];
  saved.workspace.budget ??= 0;
  saved.workspace.review ??= false;
  saved.workspace.allow ??= [];
  // Older workspaces had no limit: they keep none until the user sets one.
  saved.workspace.maxWorkers ??= 0;
  saved.workspace.agents ??= [...AGENTS];
  for (const r of saved.workspace.roster) r.shared ??= "";
  for (const s of saved.sessions) {
    s.shared ??= true;
    s.fallback ??= 0;
    s.sharedRev ??= 0;
    s.usage ??= { input: 0, cached: 0, output: 0 };
    s.protocolStrikes ??= 0;
    s.boardRev ??= 0;
  }
  const rt: Runtime = {
    ...saved,
    grace: saved.grace ?? 0,
    budgetWarned: saved.budgetWarned ?? false,
    retired: saved.retired ?? { input: 0, cached: 0, output: 0 },
    budgetRev: 0,
    procs: new Map(),
    lastRan: new Map(),
    starting: new Map(),
    timers: new Map(),
    drafts: new Map(),
    thinking: new Map(),
    listeners: new Set(),
    saveTimer: null,
    deleted: false,
  };
  runtimes.set(saved.workspace.id, rt);
  // A retry that was waiting when the server stopped carries on.
  for (const s of rt.sessions) if (s.retry) wake(rt, s);
  return rt;
}

/** Writes within 250 ms, or at once with `now` for state that must survive a crash right after (review decisions). */
export function save(rt: Runtime, now = false) {
  // A stopped process still reports its exit after deletion; that must not write the file back.
  if (rt.deleted) return;
  const write = () => {
    rt.saveTimer = null;
    const file = path.join(WS_DIR, `${rt.workspace.id}.json`);
    writeFileSync(`${file}.tmp`, serialize(rt));
    renameSync(`${file}.tmp`, file);
  };
  if (now) {
    if (rt.saveTimer) clearTimeout(rt.saveTimer);
    write();
  } else rt.saveTimer ??= setTimeout(write, 250);
}

export function emit(rt: Runtime, e: StreamEvent) {
  for (const fn of rt.listeners) fn(e);
}

export function publicSession(s: SessionRecord): Session {
  const {
    inbox,
    sharedRev: _,
    protocolStrikes: __,
    boardRev: ___,
    handoff: ____,
    teamSeen: _____,
    after: ______,
    ...rest
  } = s;
  return { ...rest, queued: inbox.length };
}

export function touchSession(rt: Runtime, s: SessionRecord) {
  emit(rt, { type: "session", session: publicSession(s) });
  save(rt);
}

export function addLog(rt: Runtime, entry: Omit<LogEntry, "id" | "at">): LogEntry {
  const full: LogEntry = {
    id: (rt.log.at(-1)?.id ?? 0) + 1,
    at: Date.now(),
    ...entry,
  };
  rt.log.push(full);
  emit(rt, { type: "log", entry: full });
  save(rt);
  return full;
}

export function note(rt: Runtime, key: MessageKey, params?: Params, stat?: TurnStat) {
  addLog(rt, {
    kind: "notice",
    from: "app",
    text: translate("en", key, params),
    key,
    ...(params ? { params } : {}),
    ...(stat ? { stat } : {}),
  });
}

export function setPaused(rt: Runtime, paused: boolean) {
  rt.paused = paused;
  emit(rt, { type: "paused", paused });
  save(rt);
}

export function newSession(name: string, role: Session["role"], cfg: AgentConfig, shared = true): SessionRecord {
  const { agent, model, effort } = cfg;
  return {
    name,
    role,
    agent,
    model,
    effort,
    cliSessionId: null,
    status: "idle",
    inbox: [],
    shared,
    fallback: 0,
    sharedRev: 0,
    protocolStrikes: 0,
    boardRev: 0,
    usage: { input: 0, cached: 0, output: 0 },
  };
}

export function orchestratorConfigs(ws: Workspace): AgentConfig[] {
  return [ws.orchestrator, ...ws.fallbacks];
}

/** Points a session at another CLI config. Its CLI conversation starts over. */
export function switchConfig(s: SessionRecord, cfg: AgentConfig) {
  s.agent = cfg.agent;
  s.model = cfg.model;
  s.effort = cfg.effort;
  s.cliSessionId = null;
  s.sharedRev = 0;
  s.boardRev = 0;
}

/** Applies config the user set (orchestrator, fallbacks, roster) to live sessions. A changed CLI starts a fresh conversation. */
export function syncSessions(rt: Runtime) {
  for (const s of rt.sessions) {
    if (s.role === "orchestrator") {
      const configs = orchestratorConfigs(rt.workspace);
      // Changed settings may have fixed whatever made a config rest.
      s.rests = [];
      if (s.fallback >= configs.length) s.fallback = 0;
      const cfg = configs[s.fallback];
      if (cfg.agent !== s.agent) switchConfig(s, cfg);
      s.model = cfg.model;
      s.effort = cfg.effort;
    } else {
      const cfg = rt.workspace.roster.find((r) => r.name === s.name);
      if (!cfg) continue;
      if (cfg.agent !== s.agent) switchConfig(s, cfg);
      // Empty roster values mean "orchestrator picks", so they keep what the session already runs with.
      if (cfg.model) s.model = cfg.model;
      if (cfg.effort) s.effort = cfg.effort;
      if (cfg.shared) s.shared = cfg.shared === "on";
    }
    touchSession(rt, s);
  }
}
