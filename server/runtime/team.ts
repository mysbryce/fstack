import type { MemberAction } from "../agents/protocol.ts";
import { boardChanged } from "./board.ts";
import { pumpAll } from "./routing.ts";
import { emit, note, type Runtime, save, type SessionRecord, switchConfig, touchSession } from "./state.ts";
import { stop } from "./workspaces.ts";

const busy = (rt: Runtime, s: SessionRecord) => rt.procs.has(s.name) || rt.starting.has(s.name);

export function applyMembers(rt: Runtime, actions: MemberAction[]) {
  for (const a of actions) {
    const s = rt.sessions.find((x) => x.name === a.to && x.role === "worker");
    if (!s) continue;
    if (a.action === "stop") stop(rt, s.name);
    else changeMember(rt, s, a);
  }
}

/** Resets or removes a worker. A busy one is stopped, and changed once its turn has ended. */
function changeMember(rt: Runtime, s: SessionRecord, a: MemberAction) {
  if (!busy(rt, s)) return settleMember(rt, s, a);
  s.after = a;
  stop(rt, s.name);
}

export function settleMember(rt: Runtime, s: SessionRecord, a: MemberAction) {
  s.after = undefined;
  if (a.action === "remove") {
    rt.sessions.splice(rt.sessions.indexOf(s), 1);
    clearTimeout(rt.timers.get(s.name));
    rt.timers.delete(s.name);
    // Its tokens were spent: the budget and the totals keep them.
    for (const k of ["input", "cached", "output"] as const) rt.retired[k] += s.usage[k];
    const queued = new Set(s.inbox.map((m) => m.id));
    for (const e of rt.log) if (queued.has(e.id)) e.unsent = true;
    // Its unfinished task goes back to the board for someone else.
    const open = rt.board.tasks.filter((t) => t.owner === s.name && t.status === "doing");
    for (const t of open) Object.assign(t, { status: "todo", at: Date.now() });
    if (open.length) boardChanged(rt, false);
    note(rt, "note.removed", { name: s.name });
    emit(rt, { type: "removed", name: s.name, retired: rt.retired });
    return save(rt);
  }
  const fixed = rt.workspace.roster.find((r) => r.name === s.name);
  const agent = a.agent ?? s.agent;
  const moved = agent !== s.agent;
  switchConfig(s, {
    agent,
    model: fixed?.model || (moved ? "" : s.model),
    effort: fixed?.effort || (moved ? "" : s.effort),
  });
  s.handoff = undefined;
  s.protocolStrikes = 0;
  s.retry = undefined;
  s.error = undefined;
  if (s.status === "error") s.status = "idle";
  note(rt, moved ? "note.switched" : "note.reset", { name: s.name, agent });
  touchSession(rt, s);
}

/** The user's remove button. False when there is no such worker. */
export function removeWorker(rt: Runtime, name: string): boolean {
  const s = rt.sessions.find((x) => x.name === name && x.role === "worker");
  if (!s) return false;
  changeMember(rt, s, { to: name, action: "remove" });
  pumpAll(rt);
  return true;
}
