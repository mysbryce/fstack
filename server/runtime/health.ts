import type { Health } from "../../shared/types.ts";
import { stuckMessage } from "../agents/protocol.ts";
import { enqueue, pumpAll } from "./routing.ts";
import { classify, cpuShare, listProcesses, promptHint, QUIET_MS, tree, type Proc } from "./watch.ts";
import { emit, note, runtimes, type Running, type Runtime } from "./state.ts";

export function setHealth(rt: Runtime, name: string, p: Running, health?: Health) {
  p.health = health;
  emit(rt, { type: "health", name, health: health ?? null });
}

let checking = false;

/**
 * Looks at every running CLI that has been silent for a while: is its process tree using CPU (working, such as a
 * long test run), showing a prompt nobody can answer, or idle? It stops nothing: it tells the user and, for a worker,
 * the orchestrator, which can stop or reset it.
 */
export async function checkHealth() {
  if (checking) return;
  const now = Date.now();
  const quiet = [...runtimes.values()].flatMap((rt) =>
    [...rt.procs]
      .filter(([, p]) => !p.stopped && now - p.lastOutputAt >= QUIET_MS)
      .map(([name, p]) => ({ rt, name, p })),
  );
  if (!quiet.length) return;
  checking = true;
  let all: Proc[] | null = null;
  try {
    all = await listProcesses();
  } catch (err) {
    console.warn("process list failed:", (err as Error).message);
  } finally {
    checking = false;
  }
  const at = Date.now();
  for (const { rt, name, p } of quiet) {
    if (rt.procs.get(name) !== p || p.stopped) continue;
    const mine = all && p.child.pid ? tree(all, p.child.pid) : [];
    let share: number | null = null;
    if (mine.length) {
      if (p.cpu) share = cpuShare(p.cpu.byPid, mine, at - p.cpu.at);
      p.cpu = { at, byPid: new Map(mine.map((x) => [x.pid, x.cpu])) };
    }
    const state = classify({
      now: at,
      lastOutputAt: p.lastOutputAt,
      cpuShare: share,
      text: p.output,
    });
    if (!state) continue;
    const hint = promptHint(p.output) ?? undefined;
    setHealth(rt, name, p, {
      state,
      lastOutputAt: p.lastOutputAt,
      // The first reading has nothing to compare with; keep the last known share rather than show none.
      cpu: share ?? p.health?.cpu ?? null,
      procs: mine.map((x) => ({ pid: x.pid, name: x.name, cmd: x.cmd })),
      output: p.output.slice(-2000),
      ...(hint ? { hint } : {}),
      checkedAt: at,
    });
    if ((state === "waiting" || state === "stalled") && !p.warned.has(state)) {
      const first = !p.warned.has("waiting") && !p.warned.has("stalled");
      p.warned.add(state);
      const min = Math.round((at - p.lastOutputAt) / 60_000);
      note(rt, state === "waiting" ? "note.waiting" : "note.stalled", {
        name,
        min,
        hint: hint ?? "",
      });
      // Nothing else wakes the orchestrator while it waits for this worker's report, so the team would sit silent.
      const lead = rt.sessions.find((x) => x.role === "orchestrator");
      if (first && lead && rt.sessions.find((x) => x.name === name)?.role === "worker") {
        const procs = mine.slice(-3).map((x) => x.cmd.replace(/\s+/g, " ").slice(0, 160));
        enqueue(rt, lead, "app", stuckMessage(name, state === "waiting", min, procs, p.output));
        pumpAll(rt);
      }
    }
  }
}
