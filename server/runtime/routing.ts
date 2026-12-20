import type { AgentConfig, ReviewDispatch } from "../../shared/types.ts";
import { AGENTS } from "../../shared/types.ts";
import { track } from "../folder/changes.ts";
import { NAME_RE, RESERVED_NAMES, type Dispatch } from "../agents/protocol.ts";
import { FOREVER, pickConfig } from "./retry.ts";
import { trackDispatch } from "./board.ts";
import { overBudget, tokensUsed } from "./checks.ts";
import {
  addLog,
  MAX_AUTO_TURNS,
  type Msg,
  newSession,
  note,
  orchestratorConfigs,
  type Runtime,
  save,
  type SessionRecord,
  setPaused,
  switchConfig,
  touchSession,
} from "./state.ts";
import { runTurn } from "./turn.ts";

export function enqueue(
  rt: Runtime,
  s: SessionRecord,
  from: string,
  text: string,
  turn: Pick<Msg, "model" | "effort" | "pin" | "forAgent" | "handoff"> = {},
) {
  const meta = [turn.model, turn.effort].filter(Boolean).join(" ");
  const entry = addLog(rt, {
    kind: "message",
    from,
    to: s.name,
    text,
    ...(meta ? { meta } : {}),
    ...(turn.handoff ? { handoff: true } : {}),
  });
  s.inbox.push({ id: entry.id, from, text, ...turn });
  touchSession(rt, s);
}

/** `pinned`: what the user approved in a review, held to instead of whatever the settings say when the turn runs. */
export function deliver(rt: Runtime, from: string, d: Dispatch, pinned?: ReviewDispatch["effective"]) {
  const bounce = (why: string) => {
    const sender = rt.sessions.find((x) => x.name === from);
    if (sender) enqueue(rt, sender, "app", why);
  };
  if (d.to === "user") return bounce('Text for the user goes outside dispatch blocks, not to="user".');

  let target = rt.sessions.find((x) => x.name === d.to);
  if (!target) {
    if (from !== "orchestrator")
      return bounce(`There is no session named "${d.to}". Only the orchestrator can start sessions.`);
    if (!NAME_RE.test(d.to) || RESERVED_NAMES.has(d.to)) {
      return bounce(
        `"${d.to}" is not a valid nickname. Use lowercase letters, digits, - or _ (at most 32), and not orchestrator, user or app.`,
      );
    }
    const fixed = rt.workspace.roster.find((r) => r.name === d.to);
    const agent = fixed?.agent ?? d.agent;
    if (!AGENTS.includes(agent as never)) {
      return bounce(
        `Session "${d.to}" does not exist yet. Add agent="claude", agent="codex" or agent="agy" to start it.`,
      );
    }
    target = newSession(
      d.to,
      "worker",
      {
        agent: agent as AgentConfig["agent"],
        model: fixed?.model || d.model || "",
        effort: fixed?.effort || d.effort || "",
      },
      fixed?.shared ? fixed.shared === "on" : d.shared !== "off",
    );
    rt.sessions.push(target);
    note(rt, target.shared ? "note.spawn" : "note.spawnHidden", {
      name: target.name,
      agent: target.agent,
    });
  } else if (from === "orchestrator" && target.role === "worker" && d.shared) {
    const fixed = rt.workspace.roster.find((r) => r.name === target!.name);
    const shared = d.shared === "on";
    if (!fixed?.shared && target.shared !== shared) {
      target.shared = shared;
      note(rt, shared ? "note.sharedShown" : "note.sharedHidden", {
        name: target.name,
      });
    }
  }
  // Model and effort on a dispatch are for this one turn; values the user fixed in the roster win.
  const turn: Pick<Msg, "model" | "effort" | "pin"> = {};
  if (pinned && target.role === "worker") {
    turn.model = pinned.model;
    turn.effort = pinned.effort;
    turn.pin = { agent: pinned.agent, shared: pinned.shared };
  } else if (from === "orchestrator" && target.role === "worker") {
    const fixed = rt.workspace.roster.find((r) => r.name === target.name);
    if (d.model && !fixed?.model) turn.model = d.model;
    if (d.effort && !fixed?.effort) turn.effort = d.effort;
  }
  if (from === "orchestrator" && target.role === "worker") trackDispatch(rt, target.name, d.body);
  enqueue(rt, target, from, d.body, turn);
}

export function pumpAll(rt: Runtime) {
  for (const s of rt.sessions) pump(rt, s);
}

/** Runs pumpAll when a session's retry is due. */
/** Pumps again at `at`: a retry's time, or when the first resting CLI is free. */
export function wake(rt: Runtime, s: SessionRecord, at = s.retry?.at) {
  clearTimeout(rt.timers.get(s.name));
  rt.timers.delete(s.name);
  if (at === undefined || at >= FOREVER) return;
  // setTimeout fires at once past 2^31 - 1 ms; pump schedules again if that is still early.
  const ms = Math.min(Math.max(at - Date.now(), 0), 2_147_483_647);
  rt.timers.set(
    s.name,
    setTimeout(() => {
      rt.timers.delete(s.name);
      if (!rt.deleted) pumpAll(rt);
    }, ms),
  );
}

/** Points the orchestrator at the first config that is not resting. False when every config rests. */
export function balance(rt: Runtime, s: SessionRecord, now: number): boolean {
  const configs = orchestratorConfigs(rt.workspace);
  const i = pickConfig(s.rests ?? [], configs.length, now);
  if (i === -1) return false;
  // A command bound to the CLI in use runs there first, while that CLI is available: switching now would drop it.
  const head = s.inbox[0];
  const held = (head?.pin?.agent ?? head?.forAgent) === s.agent && (s.rests?.[s.fallback]?.until ?? 0) <= now;
  if (i !== s.fallback && !held) {
    const from = s.agent;
    s.fallback = i;
    switchConfig(s, configs[i]);
    s.retry = undefined;
    if (i === 0) note(rt, "note.primary", { agent: s.agent });
    else note(rt, "note.toFallback", { from, n: i, agent: s.agent });
  }
  return true;
}

function pump(rt: Runtime, s: SessionRecord) {
  // status, not procs: runTurn awaits before its process exists, and a second turn must not start meanwhile.
  if (s.status === "running" || !s.inbox.length || rt.paused) return;
  const now = Date.now();
  if (s.retry && s.retry.at > now) return wake(rt, s);
  // Checked before every turn, retries and fallbacks included. Queued messages stay queued; a user message alone does not get past it.
  const over = overBudget(rt);
  // A resume's extra turn is for the budget that ran out, not for one reached later.
  if (!over && rt.grace) rt.grace = 0;
  if (over && rt.grace <= 0) {
    setPaused(rt, true);
    return note(rt, "note.budgetPause", {
      used: tokensUsed(rt),
      budget: rt.workspace.budget,
    });
  }
  // A batch waiting for review holds the orchestrator, so a later turn cannot pile another batch on top of it.
  if (s.role === "orchestrator" && rt.review) return;
  if (s.role === "orchestrator" && !balance(rt, s, now)) {
    // Every CLI rests: queued messages wait for the first one back, with or without a retry pending.
    const n = orchestratorConfigs(rt.workspace).length;
    return wake(rt, s, Math.min(...(s.rests ?? []).slice(0, n).map((r) => r.until)));
  }
  const fromUser = s.inbox.some((m) => m.from === "user");
  if (!fromUser && rt.autoTurns >= MAX_AUTO_TURNS) {
    setPaused(rt, true);
    note(rt, "note.autoPause", { n: MAX_AUTO_TURNS });
    return;
  }
  const want = wrongAgent(s, s.inbox[0]);
  // Dropped before a resume's extra turn is used or the session shows as running.
  if (want || staleHandoff(s, s.inbox[0])) {
    const m = s.inbox.shift()!;
    if (want) dropBound(rt, s, m, want);
    else dropHandoff(rt, s, m);
    return pumpAll(rt);
  }
  if (!fromUser) rt.autoTurns++;
  if (over) {
    rt.grace--;
    // Written before the turn starts, so a restart cannot hand the same extra turn out twice.
    save(rt, true);
  }
  s.status = "running";
  s.error = undefined;
  s.startedAt = Date.now();
  touchSession(rt, s);
  // A slash command runs alone so it can be the whole prompt. Messages before it go together, as long as they ask for
  // the same model, effort and approved settings: one turn cannot run under two.
  // A command bound to a CLI also runs alone, so it is checked against the agent on its own and never sent along as text.
  const alone = (m: Msg) => isSlash(s, m) || !!m.forAgent || !!m.handoff;
  const key = (m: Msg) => JSON.stringify([m.model, m.effort, m.pin]);
  let n = 1;
  if (!alone(s.inbox[0])) while (n < s.inbox.length && !alone(s.inbox[n]) && key(s.inbox[n]) === key(s.inbox[0])) n++;
  const token = {
    stopped: false,
    granted: over ? rt.budgetRev : undefined,
    auto: !fromUser,
  };
  rt.starting.set(s.name, token);
  void runTurn(rt, s, s.inbox.splice(0, n), token);
}

/**
 * A user message that starts with /name, for a CLI that expands slash commands in headless mode (claude, agy; codex
 * exec does not). It goes to the CLI exactly as typed, also as a conversation's first turn: the role preamble then
 * goes with the next turn.
 */
export function isSlash(s: SessionRecord, m: Msg): boolean {
  return m.from === "user" && s.agent !== "codex" && s.agent !== "api" && /^\/[\w][\w:.-]*(\s|$)/.test(m.text);
}

/** Records file changes up to now as made by `active`; reads run in turn order. `active`: who ran up to now. Sessions that started while this waited its turn in the queue are added when it reads. */
export function trackFiles(rt: Runtime, active: string[]): Promise<void> {
  const cwd = rt.workspace.cwd;
  rt.trackTask = (rt.trackTask ?? Promise.resolve()).then(async () => {
    if (!rt.baseline || rt.workspace.cwd !== cwd) return;
    // Who ran at any point of the read: sessions that launch (and maybe end) while git runs could write what it sees.
    const t0 = Date.now();
    const start = runningNames(rt);
    const ranSince = () => [...rt.lastRan].filter(([, r]) => r.at >= t0 && r.cwd === cwd).map(([name]) => name);
    const who = () => [...new Set([...active, ...start, ...runningNames(rt), ...ranSince()])];
    const owners = await track(cwd, rt.baseline, rt.owners ?? {}, who).catch(() => rt.owners);
    if (rt.workspace.cwd !== cwd) return;
    rt.owners = owners;
    save(rt);
  });
  return rt.trackTask;
}

/** The agent a message is bound to, when the session now runs another: an approved one, or a CLI's own command. */
export const wrongAgent = (s: SessionRecord, m: Msg) => {
  const want = m.pin?.agent ?? m.forAgent;
  return want && want !== s.agent ? want : undefined;
};

/** Running a bound message on another CLI would not be what the user approved or typed: it is dropped, and said so. */
/** What makes the team worth telling the orchestrator about again. Busy and idle change every turn, so they do not count. */
export function teamKey(workers: SessionRecord[]): string {
  return JSON.stringify(
    workers.map((w) => [w.name, w.agent, w.model, w.effort, w.shared, w.status === "error", !!w.retry]),
  );
}

/** A handoff request whose conversation was closed meanwhile (the session moved to another config) hands off nothing. */
export function staleHandoff(s: SessionRecord, m: Msg): boolean {
  return !!m.handoff && !s.cliSessionId;
}

/** Drops a stale handoff request, like dropBound: never sent, and the session shows it is no longer queued. */
export function dropHandoff(rt: Runtime, s: SessionRecord, m: Msg) {
  const entry = rt.log.find((e) => e.id === m.id);
  if (entry) entry.unsent = true;
  // A retry pending for the dropped request has nothing left to retry.
  if (!s.inbox.length) s.retry = undefined;
  touchSession(rt, s);
}

export function dropBound(rt: Runtime, s: SessionRecord, m: Msg, want: string, now: string = s.agent) {
  // Never sent: kept out of the history a fresh orchestrator reads, where another CLI would get it as text.
  const entry = rt.log.find((e) => e.id === m.id);
  if (entry) entry.unsent = true;
  if (m.pin) {
    note(rt, "note.pinChanged", { name: s.name, from: want, to: now });
    const lead = rt.sessions.find((x) => x.role === "orchestrator");
    if (lead && lead !== s) {
      enqueue(
        rt,
        lead,
        "app",
        `Your approved message to "${s.name}" was not sent: its agent changed from ${want} to ${now} after the user approved it. Send it again if it still applies.`,
      );
    }
  } else
    note(rt, "note.cmdAgentChanged", {
      name: s.name,
      command: m.text.split(/\s/)[0],
      from: want,
      to: now,
    });
  // A retry pending for the dropped message has nothing left to retry.
  if (!s.inbox.length) s.retry = undefined;
  touchSession(rt, s);
}

/** Sessions whose CLI runs in the current folder: one still running in a previous folder writes there, not here. */
export const runningNames = (rt: Runtime, but?: SessionRecord) =>
  rt.sessions.filter((x) => x !== but && rt.procs.get(x.name)?.cwd === rt.workspace.cwd).map((x) => x.name);
