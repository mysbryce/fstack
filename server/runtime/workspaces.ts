import { randomUUID } from "node:crypto";
import { rmSync } from "node:fs";
import path from "node:path";
import type { AgentKind, StreamEvent, Workspace, WorkspaceConfig, WorkspaceState } from "../../shared/types.ts";
import { AGY_ARG_LIMIT } from "../agents/cli.ts";
import { gatherHistory, learnPrompt, writeHistory } from "../agents/learn.ts";
import { stoppedMessage } from "../agents/protocol.ts";
import { reopenTasks } from "./board.ts";
import { FOREVER } from "./retry.ts";
import { checkBudget, overBudget } from "./checks.ts";
import { enqueue, isSlash, pumpAll } from "./routing.ts";
import {
  emit,
  hydrate,
  newSession,
  note,
  publicSession,
  type Runtime,
  runtimes,
  save,
  type SessionRecord,
  setPaused,
  switchConfig,
  syncSessions,
  touchSession,
  WS_DIR,
} from "./state.ts";
import { killTree } from "./turn.ts";

export function listWorkspaces(): Workspace[] {
  return [...runtimes.values()].map((rt) => rt.workspace).sort((a, b) => b.createdAt - a.createdAt);
}

export function getRuntime(id: string): Runtime | undefined {
  return runtimes.get(id);
}

export function snapshot(rt: Runtime): WorkspaceState {
  return {
    workspace: rt.workspace,
    sessions: rt.sessions.map(publicSession),
    log: rt.log,
    paused: rt.paused,
    drafts: Object.fromEntries(rt.drafts),
    thinking: Object.fromEntries(rt.thinking),
    health: Object.fromEntries([...rt.procs].flatMap(([name, p]) => (p.health ? [[name, p.health]] : []))),
    shared: rt.shared,
    board: rt.board,
    turns: rt.turns,
    review: rt.review ?? null,
    retired: rt.retired,
  };
}

export function subscribe(rt: Runtime, fn: (e: StreamEvent) => void): () => void {
  rt.listeners.add(fn);
  return () => rt.listeners.delete(fn);
}

export function createWorkspace(cfg: WorkspaceConfig): Workspace {
  const workspace: Workspace = {
    ...cfg,
    id: randomUUID(),
    createdAt: Date.now(),
  };
  const rt = hydrate({
    workspace,
    sessions: [newSession("orchestrator", "orchestrator", cfg.orchestrator)],
    log: [],
    paused: false,
    autoTurns: 0,
    shared: { text: "", rev: 0, by: "", at: 0 },
    board: { goal: "", tasks: [], rev: 0 },
    turns: [],
  });
  save(rt);
  return workspace;
}

export function updateWorkspace(rt: Runtime, cfg: WorkspaceConfig): Workspace {
  if (cfg.budget !== rt.workspace.budget) {
    rt.budgetWarned = false;
    // A resume granted under the old budget does not carry over.
    rt.grace = 0;
    rt.budgetRev++;
  }
  if (cfg.cwd !== rt.workspace.cwd) {
    // Another folder: what the old one looked like says nothing about it.
    rt.baseline = undefined;
    rt.baselineTask = undefined;
    rt.owners = undefined;
  }
  rt.workspace = { ...rt.workspace, ...cfg };
  checkBudget(rt);
  emit(rt, { type: "workspace", workspace: rt.workspace });
  syncSessions(rt);
  save(rt);
  return rt.workspace;
}

export function deleteWorkspace(rt: Runtime) {
  stop(rt);
  rt.deleted = true;
  if (rt.saveTimer) clearTimeout(rt.saveTimer);
  for (const t of rt.timers.values()) clearTimeout(t);
  runtimes.delete(rt.workspace.id);
  rmSync(path.join(WS_DIR, `${rt.workspace.id}.json`), { force: true });
}

/** Returns false when no session has that name. */
/** "ok", or why the message was refused. */
/** `agent`: the CLI the sender saw the session on; a slash command is for that one, so another one refuses it. */
/** `bound`: the text names a skill or plugin in `agent`'s own syntax, so it is for that CLI like a slash command. */
export function sendUserMessage(
  rt: Runtime,
  to: string,
  text: string,
  agent?: AgentKind,
  bound = false,
): "ok" | "noSession" | "slashTooLong" | "agentChanged" {
  const s = rt.sessions.find((x) => x.name === to);
  if (!s) return "noSession";
  // A command for the CLI the sender saw, judged as that CLI would: codex reads none, so a switch to it must not hide one.
  const slash = isSlash({ ...s, agent: agent ?? s.agent }, { id: 0, from: "user", text });
  const tied = slash || (bound && !!agent);
  if (tied && agent && agent !== s.agent) return "agentChanged";
  if (s.agent === "agy" && text.length > AGY_ARG_LIMIT && slash) return "slashTooLong";
  rt.autoTurns = 0;
  if (rt.paused) setPaused(rt, false);
  // Every CLI failing for good leaves the orchestrator in error: a new message from the user is the cue to try again.
  if (s.rests?.length && s.rests.every((r) => r.until >= FOREVER)) s.rests = [];
  // Bound to this CLI: a fallback switch before the turn starts drops it instead of sending it to another as text.
  enqueue(rt, s, "user", text, tied ? { forAgent: s.agent } : {});
  pumpAll(rt);
  return "ok";
}

/** /learn-my-flow: gathers what the user typed to agents into the folder and asks session `to` to draft skills from it. */
export async function learnMyFlow(
  rt: Runtime,
  to: string,
  focus: string,
): Promise<"ok" | "noSession" | "readOnly" | "outside"> {
  const s = rt.sessions.find((x) => x.name === to);
  if (!s) return "noSession";
  // The session writes the skills into the folder.
  if (rt.workspace.permission === "read") return "readOnly";
  const all = [...runtimes.values()].map((r) => ({ name: r.workspace.name, cwd: r.workspace.cwd, log: r.log }));
  if (!writeHistory(rt.workspace.cwd, await gatherHistory(all))) return "outside";
  rt.autoTurns = 0;
  if (rt.paused) setPaused(rt, false);
  enqueue(rt, s, "app", learnPrompt(focus));
  pumpAll(rt);
  return "ok";
}

export function setShared(rt: Runtime, text: string, by: string) {
  rt.shared = { text: text.trim(), rev: rt.shared.rev + 1, by, at: Date.now() };
  emit(rt, { type: "shared", shared: rt.shared });
  const cleared = !rt.shared.text;
  if (by === "user")
    note(rt, cleared ? "note.sharedClearedByUser" : "note.sharedByUser", {
      rev: rt.shared.rev,
    });
  else
    note(rt, cleared ? "note.sharedClearedByAgent" : "note.sharedByAgent", {
      name: by,
      rev: rt.shared.rev,
    });
  save(rt);
}

/** Moves the orchestrator back to the primary config and forgets every rest. */
export function usePrimary(rt: Runtime) {
  const s = rt.sessions.find((x) => x.role === "orchestrator");
  if (!s || s.status === "running") return;
  s.rests = [];
  s.retry = undefined;
  if (s.fallback !== 0) {
    s.fallback = 0;
    switchConfig(s, rt.workspace.orchestrator);
    note(rt, "note.primary", { agent: s.agent });
  }
  touchSession(rt, s);
  pumpAll(rt);
}

export function resume(rt: Runtime) {
  rt.autoTurns = 0;
  // Over budget, resuming allows exactly one more turn: the user raises the budget for more.
  if (overBudget(rt)) rt.grace = 1;
  setPaused(rt, false);
  pumpAll(rt);
}

/** Stops one session, or every session (and pauses the workspace) when name is omitted. */
export function stop(rt: Runtime, name?: string, byOrchestrator = false) {
  if (!name) setPaused(rt, true);
  const dropped: [SessionRecord, string[]][] = [];
  for (const s of rt.sessions) {
    if (name && s.name !== name) continue;
    // Canceled, never sent: kept out of the history a fresh orchestrator reads, like a dropped message.
    const queued = new Set(s.inbox.map((m) => m.id));
    for (const e of rt.log) if (queued.has(e.id)) e.unsent = true;
    dropped.push([s, s.inbox.map((m) => m.from)]);
    s.inbox = [];
    s.retry = undefined;
    const proc = rt.procs.get(s.name);
    if (proc) {
      proc.stopped = true;
      proc.quiet = byOrchestrator;
      killTree(proc.child);
    }
    const starting = rt.starting.get(s.name);
    if (starting) Object.assign(starting, { stopped: true, quiet: byOrchestrator });
    if (s.role === "worker") reopenTasks(rt, s.name);
    touchSession(rt, s);
  }
  // After the loop: a stop of every session must not clear the notices it just queued.
  if (!byOrchestrator) for (const [s, from] of dropped) tellStopped(rt, s, from);
}

/** Tells the sessions that messaged a worker the user stopped it: they would wait for its report forever. */
export function tellStopped(rt: Runtime, s: SessionRecord, from: string[]) {
  if (s.role !== "worker") return;
  const text = stoppedMessage(s.name);
  for (const n of new Set(from)) {
    const to = rt.sessions.find((x) => x.name === n);
    // Once: the running turn and the queue it drops often come from the same session.
    if (to && to !== s && !to.inbox.some((m) => m.text === text)) enqueue(rt, to, "app", text);
  }
}
