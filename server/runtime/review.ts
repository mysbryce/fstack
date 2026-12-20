import type { PlanBlock, ReviewDispatch } from "../../shared/types.ts";
import { fileDiff, listChanges, takeBaseline, writeIgnored } from "../folder/changes.ts";
import { INTERROGATE_DIR, interrogatePrompt, protocolErrorMessage, type Dispatch } from "../agents/protocol.ts";
import { applyPlan } from "./board.ts";
import { checkDispatches, nextAgent } from "./checks.ts";
import { deliver, enqueue, pumpAll, runningNames } from "./routing.ts";
import { emit, note, type Runtime, save, type SessionRecord, setPaused } from "./state.ts";
import { setShared } from "./workspaces.ts";

export async function changes(rt: Runtime) {
  // A turn that just ended is attributed first, or its files would show as changed while nobody ran.
  await rt.trackTask;
  return listChanges(rt.workspace.id, rt.workspace.cwd, () => ({
    baseline: rt.baseline,
    owners: rt.owners ?? {},
    running: runningNames(rt),
  }));
}
export const diffOf = (rt: Runtime, file: string) => fileDiff(rt.workspace.cwd, file);

/** /interrogate: the orchestrator has workers on other CLIs try to break the change, and keeps what a run proves. */
export async function interrogate(rt: Runtime, focus: string): Promise<"ok" | "noSession" | "readOnly" | "outside"> {
  const s = rt.sessions.find((x) => x.role === "orchestrator");
  if (!s) return "noSession";
  // Adversaries prove each finding with a run, and keep their repros in the folder.
  if (rt.workspace.permission === "read") return "readOnly";
  if (!writeIgnored(rt.workspace.cwd, INTERROGATE_DIR, [])) return "outside";
  const files = focus ? [] : (await changes(rt)).files.map((f) => f.path);
  rt.autoTurns = 0;
  if (rt.paused) setPaused(rt, false);
  enqueue(rt, s, "app", interrogatePrompt(focus, files));
  pumpAll(rt);
  return "ok";
}

/** Counts every current change as seen: from now on only newer ones show as the team's. */
export async function resetBaseline(rt: Runtime) {
  const cwd = rt.workspace.cwd;
  const baseline = await takeBaseline(cwd);
  // The folder changed while this was read: it describes the old one.
  if (rt.workspace.cwd !== cwd) return;
  rt.baseline = baseline;
  rt.owners = {};
  save(rt);
}

interface Changes {
  dispatches: Dispatch[];
  shared?: string;
  plan?: PlanBlock;
}

export function applyChanges(rt: Runtime, s: SessionRecord, c: Changes) {
  if (c.shared !== undefined) {
    setShared(rt, c.shared, s.name);
    s.sharedRev = rt.shared.rev;
  }
  if (c.plan) applyPlan(rt, s, c.plan);
  // Approved dispatches carry what the card showed, and run with exactly that.
  for (const d of c.dispatches) deliver(rt, s.name, d, "effective" in d ? (d as ReviewDispatch).effective : undefined);
}

/** What a dispatch would run, the way deliver() resolves it. */
function effective(rt: Runtime, d: Dispatch): ReviewDispatch["effective"] {
  const target = rt.sessions.find((x) => x.name === d.to);
  const fixed = rt.workspace.roster.find((r) => r.name === d.to);
  // A reset to another CLI that waits for the worker's turn to end leaves it on that CLI's defaults.
  const switching = !!target && nextAgent(target) !== target.agent;
  return {
    agent: nextAgent(target) ?? fixed?.agent ?? d.agent ?? "",
    model: fixed?.model || d.model || (switching ? "" : target?.model) || "",
    effort: fixed?.effort || d.effort || (switching ? "" : target?.effort) || "",
    isNew: !target,
    // As deliver() decides it: the roster's fixed choice, else the dispatch's, else what the worker has now.
    shared: target
      ? target.role === "worker" && d.shared && !fixed?.shared
        ? d.shared === "on"
        : target.shared
      : fixed?.shared
        ? fixed.shared === "on"
        : d.shared !== "off",
  };
}

export function holdForReview(rt: Runtime, c: Changes) {
  const dispatches = c.dispatches.map((d) => ({
    ...d,
    effective: effective(rt, d),
  }));
  // The orchestrator is held while a batch waits, so this merge is only a safety net.
  const prev = rt.review;
  rt.review = {
    id: Date.now(),
    at: Date.now(),
    dispatches: [...(prev?.dispatches ?? []), ...dispatches],
    plan: c.plan ?? prev?.plan,
    shared: c.shared ?? prev?.shared,
  };
  emit(rt, { type: "review", review: rt.review });
  note(rt, "note.reviewWaiting", { n: rt.review.dispatches.length });
  // The caller saves at once when its turn is recorded, so the held batch and that turn reach disk together.
}

/** Approves or rejects the waiting batch. False when it was already decided (or never existed): nothing happens twice. */
export function decideReview(rt: Runtime, id: number, approve: boolean, why: string): boolean {
  const r = rt.review;
  const s = rt.sessions.find((x) => x.role === "orchestrator");
  if (!r || r.id !== id || !s) return false;
  if (approve) {
    // Settings changed since the card was shown can make a dispatch invalid (another CLI, a model it lacks).
    const errors = checkDispatches(rt, s, r.dispatches);
    if (errors.length) {
      rt.review = undefined;
      emit(rt, { type: "review", review: null });
      note(rt, "note.reviewInvalid", { n: errors.length });
      enqueue(
        rt,
        s,
        "app",
        `The user approved your last batch, but settings changed since then and it no longer fits, so none of it happened.\n\n${protocolErrorMessage(errors)}`,
      );
      save(rt, true);
      pumpAll(rt);
      return true;
    }
    // Settings changed since the card was shown: what would run now differs, so it has to be shown again.
    const now = r.dispatches.map((d) => effective(rt, d));
    if (now.some((e, i) => JSON.stringify(e) !== JSON.stringify(r.dispatches[i].effective))) {
      rt.review = {
        ...r,
        id: Date.now(),
        dispatches: r.dispatches.map((d, i) => ({ ...d, effective: now[i] })),
      };
      emit(rt, { type: "review", review: rt.review });
      note(rt, "note.reviewChanged");
      save(rt, true);
      return false;
    }
  }
  rt.review = undefined;
  emit(rt, { type: "review", review: null });
  if (approve) {
    note(rt, "note.reviewApproved", { n: r.dispatches.length });
    applyChanges(rt, s, {
      dispatches: r.dispatches,
      shared: r.shared,
      plan: r.plan,
    });
  } else {
    note(rt, "note.reviewRejected");
    rt.autoTurns = 0;
    enqueue(
      rt,
      s,
      "user",
      `The user rejected your last batch. None of it happened: no dispatch was sent${r.plan ? ", the plan was not applied" : ""}${r.shared !== undefined ? ", the shared context did not change" : ""}.${why ? `\nTheir note: ${why}` : "\nThey left no note: ask what they want instead."}`,
    );
  }
  save(rt, true);
  pumpAll(rt);
  return true;
}
