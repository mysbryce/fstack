import type { Board, BoardEdit } from "../../shared/types.ts";
import { parseDispatches } from "../agents/protocol.ts";
import { emit, note, type Runtime, save, type SessionRecord } from "./state.ts";

/** bump: the change came from the user or a plan, so the orchestrator is shown the board again. */
/** Puts the tasks `owner` was doing back as not started: nobody runs them any more. */
export function reopenTasks(rt: Runtime, owner: string) {
  const open = rt.board.tasks.filter((t) => t.owner === owner && t.status === "doing");
  for (const t of open) Object.assign(t, { status: "todo", at: Date.now() });
  if (open.length) boardChanged(rt, false);
}

export function boardChanged(rt: Runtime, bump: boolean) {
  if (bump) rt.board.rev++;
  emit(rt, { type: "board", board: rt.board });
  save(rt);
}

const nextTaskId = (b: Board) => Math.max(0, ...b.tasks.map((t) => t.id)) + 1;

/** Returns false when the task does not exist. */
export function editBoard(rt: Runtime, e: BoardEdit): boolean {
  const b = rt.board;
  const now = Date.now();
  if (e.op === "goal") b.goal = e.goal.trim();
  else if (e.op === "add")
    b.tasks.push({
      id: nextTaskId(b),
      title: e.title.trim(),
      owner: e.owner,
      status: "todo",
      at: now,
    });
  else if (e.op === "remove") {
    if (!b.tasks.some((t) => t.id === e.id)) return false;
    b.tasks = b.tasks.filter((t) => t.id !== e.id);
  } else {
    const t = b.tasks.find((x) => x.id === e.id);
    if (!t) return false;
    t.status = e.status;
    t.at = now;
  }
  boardChanged(rt, true);
  return true;
}

/** A plan replaces the tasks nobody has started; started ones stay, and a plan line naming one is not added twice. */
export function applyPlan(
  rt: Runtime,
  s: SessionRecord,
  plan: NonNullable<ReturnType<typeof parseDispatches>["plan"]>,
) {
  const b = rt.board;
  if (plan.goal !== undefined) b.goal = plan.goal.trim();
  const started = b.tasks.filter((t) => t.status !== "todo");
  const seen = new Set(started.map((t) => t.title.toLowerCase()));
  let id = nextTaskId(b);
  const now = Date.now();
  const todo = plan.items
    .filter((i) => !seen.has(i.title.toLowerCase()))
    .map((i) => ({ id: id++, ...i, status: "todo" as const, at: now }));
  b.tasks = [...started, ...todo];
  boardChanged(rt, true);
  s.boardRev = b.rev; // it wrote the plan, so it need not read it back
  note(rt, "note.plan", { name: s.name, n: todo.length });
}

const GOAL_RE = /^\s*\**Goal\**:\s*(.+)$/im;

/** A brief starts the worker's first planned task, or a new one named after its Goal line. A follow-up revives a stuck task. */
export function trackDispatch(rt: Runtime, owner: string, body: string) {
  const b = rt.board;
  const now = Date.now();
  const goal = GOAL_RE.exec(body)?.[1].trim();
  if (goal) {
    const low = goal.toLowerCase();
    const t =
      b.tasks.find((x) => x.status === "todo" && x.owner === owner) ??
      b.tasks.find(
        (x) =>
          x.status === "todo" &&
          !x.owner &&
          (low.includes(x.title.toLowerCase()) || x.title.toLowerCase().includes(low)),
      );
    if (t) Object.assign(t, { owner, status: "doing", at: now });
    else
      b.tasks.push({
        id: nextTaskId(b),
        title: goal.slice(0, 300),
        owner,
        status: "doing",
        at: now,
      });
  } else {
    const t = b.tasks.findLast((x) => x.owner === owner && x.status !== "todo");
    if (!t || !(t.status === "blocked" || t.status === "partial" || t.status === "failed")) return;
    t.status = "doing";
    t.at = now;
  }
  boardChanged(rt, false);
}
