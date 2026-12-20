import type { AgentKind } from "../../shared/types.ts";
import { catalogNow } from "../agents/cli.ts";
import type { Dispatch, MemberAction } from "../agents/protocol.ts";
import { note, type Runtime, type SessionRecord } from "./state.ts";

/** Input tokens (cached ones counted once, as part of input) plus output, across every session. */
export function tokensUsed(rt: Runtime): number {
  return rt.sessions.reduce((n, s) => n + s.usage.input + s.usage.output, rt.retired.input + rt.retired.output);
}

export const overBudget = (rt: Runtime) => rt.workspace.budget > 0 && tokensUsed(rt) >= rt.workspace.budget;

/** Notes once when usage passes 80% of the budget. Running turns can still go past 100%: the check is per turn. */
export function checkBudget(rt: Runtime) {
  const { budget } = rt.workspace;
  if (!budget || rt.budgetWarned || tokensUsed(rt) < budget * 0.8) return;
  rt.budgetWarned = true;
  note(rt, "note.budgetWarn", { used: tokensUsed(rt), budget });
}

/** Checks of a reply's blocks that need the workspace: who may message whom, and with which settings. */
export function checkMembers(
  rt: Runtime,
  from: SessionRecord,
  members: MemberAction[],
  dispatches: Dispatch[],
): string[] {
  if (!members.length) return [];
  if (from.role !== "orchestrator")
    return ["only the orchestrator can stop, reset or remove a worker: ask the orchestrator"];
  const errors: string[] = [];
  for (const m of members) {
    const fail = (why: string) => void errors.push(`<member to="${m.to}">: ${why}`);
    if (!rt.sessions.some((x) => x.name === m.to && x.role === "worker")) {
      fail(`there is no worker named "${m.to}"`);
      continue;
    }
    const fixed = rt.workspace.roster.find((r) => r.name === m.to)?.agent;
    if (m.agent && fixed && m.agent !== fixed) fail(`the user set "${m.to}" to run on ${fixed}`);
    else if (m.agent && !rt.workspace.agents.includes(m.agent))
      fail(`this workspace does not allow ${m.agent}: use ${rt.workspace.agents.join(", ")}`);
    if (m.action === "remove" && dispatches.some((d) => d.to === m.to))
      fail('a worker removed in this reply cannot get a dispatch in it: use action="reset" to start it over instead');
  }
  return errors;
}

/** The CLI a worker runs on once a reset waiting for its turn to end is applied. */
export const nextAgent = (s: SessionRecord | undefined) =>
  s?.after?.action === "reset" ? (s.after.agent ?? s.agent) : s?.agent;

export function checkDispatches(
  rt: Runtime,
  from: SessionRecord,
  dispatches: Dispatch[],
  members: MemberAction[] = [],
): string[] {
  const errors: string[] = [];
  const catalog = catalogNow();
  for (const d of dispatches) {
    const fail = (why: string) => void errors.push(`Block to="${d.to}": ${why}`);
    if (d.to === from.name) {
      fail("a session cannot message itself");
      continue;
    }
    const target = rt.sessions.find((x) => x.name === d.to);
    if (from.role === "worker") {
      const others = rt.sessions.filter((x) => x !== from).map((x) => x.name);
      if (!target) fail(`there is no session named "${d.to}" (you can message ${others.join(", ")})`);
      if (d.agent || d.model || d.effort || d.shared) fail("only the orchestrator sets agent, model, effort or shared");
      continue;
    }
    const fixed = rt.workspace.roster.find((r) => r.name === d.to);
    // A reset in the same reply moves the worker first.
    const reset = members.find((m) => m.to === d.to && m.action === "reset");
    const existing = (target && (reset?.agent ?? nextAgent(target))) ?? fixed?.agent;
    if (!existing && !d.agent)
      fail(`a new session needs one of ${rt.workspace.agents.map((a) => `agent="${a}"`).join(", ")}`);
    if (existing && d.agent && d.agent !== existing) {
      fail(`"${d.to}" runs on ${existing}: leave agent out, or start a ${d.agent} session under a new nickname`);
    }
    const agent = (existing ?? d.agent) as AgentKind | undefined;
    if (agent && !rt.workspace.agents.includes(agent) && target?.role !== "orchestrator") {
      fail(
        target
          ? `"${d.to}" runs on ${agent}, which this workspace no longer allows: reset it onto ${rt.workspace.agents.join(" or ")}, or remove it`
          : `this workspace does not allow ${agent}: use ${rt.workspace.agents.join(", ")}`,
      );
      continue;
    }
    const c = agent && catalog?.[agent];
    if (!c || target?.role === "orchestrator") continue;
    if (agent === "api" && !c.models.length) {
      fail("api has no provider set up in Settings: use another agent");
      continue;
    }
    const knownModel = (m: string) => c.models.some((x) => x.id === m);
    // With no list for this CLI (its cache missing), only its default can be named, by leaving the attribute out.
    // Checked even when the roster fixes it: a reply that names a wrong value is wrong, whatever runs.
    if (d.model && !knownModel(d.model)) {
      fail(
        c.models.length
          ? `"${d.model}" is not a ${agent} model in your list`
          : `there is no ${agent} model list: leave model out to use its default`,
      );
    }
    // A model that names its own efforts takes only those.
    const own = d.model ? c.models.find((x) => x.id === d.model)?.efforts : undefined;
    const efforts = own ?? c.efforts;
    const who = own ? `${agent} model ${d.model}` : agent;
    if (d.effort && !efforts.includes(d.effort)) {
      fail(
        efforts.length
          ? `${who} effort must be one of ${efforts.join(", ")}`
          : `${who} has no effort levels to choose: leave effort out`,
      );
    }
  }
  const max = rt.workspace.maxWorkers;
  if (from.role === "orchestrator" && max > 0) {
    const leaving = new Set(members.filter((m) => m.action === "remove").map((m) => m.to));
    const kept = rt.sessions.filter(
      (x) => x.role === "worker" && !leaving.has(x.name) && x.after?.action !== "remove",
    ).length;
    const added = dispatches.filter((d) => !rt.sessions.some((x) => x.name === d.to)).map((d) => `"${d.to}"`);
    if (added.length && kept + added.length > max) {
      errors.push(
        `the team holds at most ${max} workers and has ${kept}, so ${added.join(", ")} cannot start: give that work to a worker you have, or remove one with <member to="NICKNAME" action="remove"/>`,
      );
    }
  }
  return errors;
}
