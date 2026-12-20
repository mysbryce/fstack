import { writeFileSync } from "node:fs";
import path from "node:path";
import type { Subprocess } from "bun";
import type { TurnStat } from "../../shared/types.ts";
import { reportText } from "../../shared/types.ts";
import { AGY_ARG_LIMIT, buildCommand, createParser, getCatalog } from "../agents/cli.ts";
import { rememberCommands } from "../agents/commands.ts";
import { takeBaseline } from "../folder/changes.ts";
import { loadGraph } from "../folder/graph.ts";
import {
  boardBlock,
  formatMessages,
  handoffBlock,
  orchestratorPreamble,
  parseDispatches,
  protocolErrorMessage,
  sharedBlock,
  noReplyMessage,
  teamBlock,
  transcript,
  workerPreamble,
} from "../agents/protocol.ts";
import { boardChanged } from "./board.ts";
import { checkBudget, checkDispatches, checkMembers, overBudget } from "./checks.ts";
import { failureReport, retryLater } from "./failures.ts";
import { setHealth } from "./health.ts";
import { applyChanges, holdForReview } from "./review.ts";
import {
  dropBound,
  dropHandoff,
  enqueue,
  isSlash,
  pumpAll,
  runningNames,
  staleHandoff,
  teamKey,
  trackFiles,
  wrongAgent,
} from "./routing.ts";
import {
  addLog,
  BIN_DIR,
  emit,
  HANDOFF_ASK,
  HANDOFF_MAX,
  MAX_PROTOCOL_STRIKES,
  type Msg,
  note,
  PROMPT_DIR,
  publicSession,
  ROTATE_AT,
  type Running,
  type Runtime,
  save,
  type SessionRecord,
  setPaused,
  touchSession,
} from "./state.ts";
import { applyMembers, settleMember } from "./team.ts";
import { tellStopped } from "./workspaces.ts";

// Set by the Claude Code session that may have launched this server; a child claude must not inherit them.
const PARENT_ENV_KEYS = [
  "CLAUDECODE",
  "CLAUDE_CODE_ENTRYPOINT",
  "CLAUDE_CODE_SESSION_ID",
  "CLAUDE_CODE_MESSAGING_SOCKET",
  "CLAUDE_CODE_MESSAGING_TOKEN",
  "CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS",
  "CLAUDE_CODE_CHILD_NOTES_DIR",
  "CLAUDE_PROJECT_DIR",
  "CLAUDE_PLUGIN_ROOT",
  "CLAUDE_PLUGIN_DATA",
];
const childEnv = { ...process.env };
for (const k of PARENT_ENV_KEYS) delete childEnv[k];
// Windows spells it Path.
const PATH_KEY = Object.keys(childEnv).find((k) => k.toUpperCase() === "PATH") ?? "PATH";

/** `granted`: the turn got past an exhausted budget on a resume's extra turn. `auto`: it counted toward the auto-turn limit. */
type StartToken = { stopped: boolean; quiet?: boolean; granted?: number; auto: boolean };

export async function runTurn(rt: Runtime, s: SessionRecord, batch: Msg[], token: StartToken) {
  let catalog: Awaited<ReturnType<typeof getCatalog>> | undefined;
  // Again from the top when the folder changes during any wait: a baseline and attribution of the old folder say
  // nothing about the new one.
  for (;;) {
    const cwd = rt.workspace.cwd;
    while (!rt.baseline) {
      const at = rt.workspace.cwd;
      rt.baselineTask ??= takeBaseline(at)
        .catch(() => ({}))
        .then((b) => {
          if (rt.workspace.cwd !== at) return;
          rt.baseline = b;
          save(rt);
        });
      await rt.baselineTask;
      if (rt.workspace.cwd !== at) rt.baselineTask = undefined;
    }
    // Changes since the last turn boundary belong to whatever ran in between, not to this turn.
    await trackFiles(rt, runningNames(rt, s));
    catalog = s.role === "orchestrator" ? await getCatalog() : undefined;
    if (rt.baseline && rt.workspace.cwd === cwd) break;
  }
  // Past the last wait: from here to spawn nothing yields, so a stop or a roster change can no longer slip in between.
  if (rt.starting.get(s.name) === token) rt.starting.delete(s.name);
  // Paused, or out of budget, while this got ready (another turn used the rest): back to the queue, unchanged.
  // Not a resume's extra turn: other queues pause the workspace again at once, and that must not take it back.
  // The extra turn was for the budget it was given under: a changed budget is checked as it stands now.
  const granted = token.granted !== undefined && token.granted === rt.budgetRev;
  if (!token.stopped && !granted && (rt.paused || overBudget(rt))) {
    s.inbox.unshift(...batch);
    if (token.auto) rt.autoTurns--;
    s.status = "idle";
    s.startedAt = undefined;
    s.turn = undefined;
    touchSession(rt, s);
    return pumpAll(rt);
  }
  if (token.stopped) {
    // Stopped before any CLI ran: no turn to record, and its messages were never sent.
    const ids = new Set(batch.map((m) => m.id));
    for (const e of rt.log) if (ids.has(e.id)) e.unsent = true;
    s.status = "idle";
    s.startedAt = undefined;
    s.turn = undefined;
    note(rt, "note.stopped", { name: s.name });
    if (!token.quiet)
      tellStopped(
        rt,
        s,
        batch.map((m) => m.from),
      );
    if (s.after) settleMember(rt, s, s.after);
    else touchSession(rt, s);
    return pumpAll(rt);
  }
  // Checked again: the session may have moved while the turn got ready.
  const want = wrongAgent(s, batch[0]);
  if (want || staleHandoff(s, batch[0])) {
    s.status = "idle";
    s.startedAt = undefined;
    s.turn = undefined;
    if (want) dropBound(rt, s, batch[0], want);
    else dropHandoff(rt, s, batch[0]);
    // No CLI ran: the resume's extra turn and the auto-turn it counted are given back.
    if (granted) rt.grace++;
    if (token.auto) rt.autoTurns--;
    touchSession(rt, s);
    return pumpAll(rt);
  }
  const ws = rt.workspace;
  // An approved model or effort of "" (the CLI's default) counts too.
  const model = batch.findLast((m) => m.model !== undefined)?.model ?? s.model;
  const effort = batch.findLast((m) => m.effort !== undefined)?.effort ?? s.effort;
  s.turn = model !== s.model || effort !== s.effort ? { model, effort } : undefined;
  touchSession(rt, s);

  const raw = batch.length === 1 && isSlash(s, batch[0]);
  if (raw && s.agent === "agy" && batch[0].text.length > AGY_ARG_LIMIT) {
    // Not a CLI failure: no retry or fallback, which would send it to another CLI as plain text.
    s.status = "error";
    s.error = `agy takes a slash command only inline, at most ${AGY_ARG_LIMIT} characters: shorten it or send it without the leading /`;
    s.startedAt = undefined;
    s.turn = undefined;
    note(rt, "note.failed", { name: s.name, error: s.error });
    touchSession(rt, s);
    return pumpAll(rt);
  }
  const parts: string[] = [];
  const fresh = !s.cliSessionId || s.briefed === false;
  if (fresh && raw) s.briefed = false;
  else if (fresh) {
    s.briefed = true;
    parts.push(
      s.role === "orchestrator"
        ? // Messages still queued arrive on their own turns, under their own checks: not in this one's history.
          orchestratorPreamble(
            ws,
            catalog!,
            transcript(rt.log, new Set([...batch, ...rt.sessions.flatMap((x) => x.inbox)].map((m) => m.id))),
          )
        : workerPreamble(
            ws,
            s.name,
            rt.sessions.filter((x) => x.role === "worker" && x !== s).map((x) => x.name),
          ),
    );
  }
  // A conversation that started over gets the note the previous one wrote; it is cleared once a turn carried it.
  const gaveHandoff = fresh && !raw && !!s.handoff;
  if (gaveHandoff) parts.push(handoffBlock(s.handoff!));
  const seenRev = s.sharedRev;
  if (!raw && ((batch[0].pin?.shared ?? s.shared) || s.role === "orchestrator") && s.sharedRev !== rt.shared.rev) {
    // A session that never saw any shared context has nothing to clear.
    if (rt.shared.text || s.sharedRev > 0) parts.push(sharedBlock(rt.shared));
    s.sharedRev = rt.shared.rev;
  }
  const seenBoard = s.boardRev;
  const board = rt.board;
  // A new CLI conversation gets the board whenever it has anything; a running one only after someone else changed it.
  if (
    !raw &&
    s.role === "orchestrator" &&
    (fresh || s.boardRev !== board.rev) &&
    (board.goal || board.tasks.length || s.boardRev > 0)
  ) {
    parts.push(boardBlock(board));
    s.boardRev = board.rev;
  }
  const seenTeam = s.teamSeen;
  const workers = rt.sessions.filter((x) => x.role === "worker");
  if (!raw && s.role === "orchestrator" && workers.length && (fresh || teamKey(workers) !== s.teamSeen)) {
    parts.push(teamBlock(workers.map(publicSession), board));
    s.teamSeen = teamKey(workers);
  }
  parts.push(raw ? batch[0].text : formatMessages(batch));
  const prompt = parts.join("\n\n");

  const cmd = buildCommand(
    {
      ...s,
      model,
      effort,
      permission: ws.permission,
      allow: ws.allow,
      resumeId: s.cliSessionId,
      prompt,
    },
    (text) => {
      const file = path.join(PROMPT_DIR, `${ws.id}-${s.name}-${Date.now()}.md`);
      writeFileSync(file, text);
      return file;
    },
  );

  let child: Subprocess<"pipe", "pipe", "pipe">;
  try {
    child = Bun.spawn([cmd.bin, ...cmd.args], {
      cwd: ws.cwd,
      // fgraph comes first on the PATH, and finds the workspace folder from wherever the session runs it.
      env: {
        ...childEnv,
        [PATH_KEY]: [BIN_DIR, childEnv[PATH_KEY]].filter(Boolean).join(path.delimiter),
        FSTACK_CWD: ws.cwd,
      },
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      windowsHide: true,
    });
  } catch (err) {
    return finishTurn(rt, s, batch, "", `could not start ${cmd.bin}: ${(err as Error).message}`, false);
  }
  const proc: Running = {
    child,
    stopped: false,
    lastOutputAt: Date.now(),
    output: "",
    warned: new Set(),
    usage0: { ...s.usage },
    at: Date.now(),
    cwd: ws.cwd,
    agent: s.agent,
    model,
    effort,
    gaveHandoff,
  };
  rt.procs.set(s.name, proc);
  rt.lastRan.set(s.name, { at: proc.at, cwd: proc.cwd });
  const heard = (plain?: string) => {
    proc.lastOutputAt = Date.now();
    proc.cpu = undefined;
    if (plain) proc.output = (proc.output + plain).slice(-4000);
    if (proc.health) setHealth(rt, s.name, proc);
  };

  let draft = "";
  let result: { text: string; error?: string } | null = null;
  let draftTimer: NodeJS.Timeout | null = null;
  let thinking = "";
  let thinkingTimer: NodeJS.Timeout | null = null;
  const parse = createParser(s.agent, {
    model: (id) => (proc.resolved = id),
    commands: (cwd, names) => rememberCommands("claude", cwd, names),
    sessionId: (id) => {
      // A CLI the user moved the session away from while it started: its conversation is not the session's now.
      if (proc.agent !== s.agent || rt.procs.get(s.name) !== proc) return;
      if (s.cliSessionId !== id) {
        s.cliSessionId = id;
        touchSession(rt, s);
      }
    },
    append: (text) => {
      heard();
      draft += text;
      draftTimer ??= setTimeout(() => {
        draftTimer = null;
        rt.drafts.set(s.name, draft);
        emit(rt, { type: "draft", name: s.name, text: draft });
      }, 120);
    },
    thinking: (text) => {
      heard();
      thinking += text;
      thinkingTimer ??= setTimeout(() => {
        thinkingTimer = null;
        // The UI shows only the tail; a long chain of thought need not cross the wire each time.
        const tail = thinking.slice(-4000);
        rt.thinking.set(s.name, tail);
        emit(rt, { type: "thinking", name: s.name, text: tail });
      }, 200);
    },
    activity: (text) => {
      heard();
      addLog(rt, { kind: "activity", from: s.name, text });
    },
    usage: (u) => {
      s.usage = {
        input: s.usage.input + u.input,
        cached: s.usage.cached + u.cached,
        output: s.usage.output + u.output,
      };
      // At once, not when the process ends: the meter, the 80% note and the pause must agree with what is enforced.
      touchSession(rt, s);
      checkBudget(rt);
    },
    // claude sends a second result when a background subagent ends: keep the text of each, or the first one's blocks are lost.
    done: (text, error) =>
      (result = {
        text: [result?.text, text].filter(Boolean).join("\n\n"),
        error,
      }),
  });

  const onLine = (line: string) => {
    // Only text, thinking and tool calls count as progress: heartbeats such as claude's tool_progress do not.
    if (!line.startsWith("{")) return heard(line + "\n");
    try {
      parse(JSON.parse(line));
    } catch (err) {
      console.warn(`[${s.name}] unreadable stream line:`, (err as Error).message);
    }
  };
  const readLines = async () => {
    const text = new TextDecoder();
    let buf = "";
    for await (const chunk of child.stdout) {
      buf += text.decode(chunk, { stream: true });
      for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
        onLine(buf.slice(0, i).replace(/\r$/, ""));
        buf = buf.slice(i + 1);
      }
    }
    buf += text.decode();
    if (buf) onLine(buf);
  };
  const readErr = async () => {
    const text = new TextDecoder();
    for await (const chunk of child.stderr) heard(text.decode(chunk, { stream: true }));
  };
  try {
    if (cmd.stdin) void child.stdin.write(cmd.stdin);
    void Promise.resolve(child.stdin.end()).catch((err: Error) => console.warn(`[${s.name}] stdin:`, err.message));
  } catch (err) {
    console.warn(`[${s.name}] stdin:`, (err as Error).message);
  }

  let finished = false;
  const finish = (error: string | undefined) => {
    if (finished) return;
    finished = true;
    if (draftTimer) clearTimeout(draftTimer);
    if (thinkingTimer) clearTimeout(thinkingTimer);
    const r = result;
    // The CLI may not have kept a turn that failed or was stopped, so resend the shared context next time.
    if (error || r?.error || proc.stopped) {
      s.sharedRev = seenRev;
      s.boardRev = seenBoard;
      s.teamSeen = seenTeam;
    }
    finishTurn(rt, s, batch, r?.text || draft.trim(), error || r?.error, proc.stopped);
  };
  // Finished once the process has exited and both of its outputs are read to the end.
  Promise.all([child.exited, readLines(), readErr()]).then(
    ([code]) =>
      finish(
        code !== 0 && !proc.stopped ? `${cmd.bin} exited with code ${code}\n${proc.output.trim()}`.trim() : undefined,
      ),
    (err: Error) => finish(`${cmd.bin} failed: ${err.message}`),
  );
}

const MAX_TURNS = 500;

function recordTurn(rt: Runtime, stat: TurnStat) {
  rt.turns.push(stat);
  if (rt.turns.length > MAX_TURNS) rt.turns.splice(0, rt.turns.length - MAX_TURNS);
  emit(rt, { type: "turn", stat });
}

function finishTurn(
  rt: Runtime,
  s: SessionRecord,
  batch: Msg[],
  text: string,
  error: string | undefined,
  stopped: boolean,
) {
  const proc = rt.procs.get(s.name);
  // Taken before the turn's state is cleared. A turn whose process never started used nothing.
  const u0 = proc?.usage0 ?? s.usage;
  const stat: TurnStat = {
    at: Date.now(),
    session: s.name,
    agent: proc?.agent ?? s.agent,
    model: proc?.resolved || (proc?.model ?? s.turn?.model ?? s.model),
    effort: proc?.effort ?? s.turn?.effort ?? s.effort,
    // From launch: time spent reading git before it is preparation, not the CLI's turn.
    ms: proc ? Date.now() - proc.at : 0,
    input: s.usage.input - u0.input,
    cached: s.usage.cached - u0.cached,
    output: s.usage.output - u0.output,
    outcome: stopped ? "stopped" : error ? "error" : "ok",
  };
  // The outcome is settled and the turn recorded before anything of it is cleared.
  // A handoff note is plain text for the next conversation: no blocks are read from it.
  const handoff = !!batch[0]?.handoff;
  const parsed = !stopped && text && !handoff ? parseDispatches(text) : undefined;
  if (parsed) {
    const { dispatches, shared, plan, report, errors } = parsed;
    errors.push(
      ...checkMembers(rt, s, parsed.members, dispatches),
      ...checkDispatches(rt, s, dispatches, parsed.members),
    );
    if (shared !== undefined && s.role !== "orchestrator") {
      errors.push("only the orchestrator can change the shared context: send the change you want to the orchestrator");
    }
    if (plan && s.role !== "orchestrator")
      errors.push("only the orchestrator can write a <plan>: send the change you want to the orchestrator");
    if (report && s.role !== "worker") errors.push("only a worker writes a <report>: write to the user in plain text");
    // A refused reply settles nothing: its report sets no outcome, task status or alert.
    if (errors.length) parsed.report = undefined;
  }
  // A process that failed after writing a report still failed: its record and its task say so.
  if (parsed?.report && !error) stat.outcome = parsed.report.status;
  // The user moved the session while this turn ran: to another CLI, or the orchestrator to another model or effort
  // (a worker's may change per turn).
  const moved =
    !!proc &&
    (proc.agent !== s.agent || (s.role === "orchestrator" && (proc.model !== s.model || proc.effort !== s.effort)));
  const retrying = !!error && !stopped && retryLater(rt, s, batch, error, { ...stat, outcome: "retry" }, moved);
  if (retrying) stat.outcome = "retry";
  recordTurn(rt, stat);
  if (proc?.health) setHealth(rt, s.name, proc);
  if (proc) {
    // The code graph follows lines the turn moved, before git reads the folder.
    try {
      loadGraph(proc.cwd, true);
    } catch {
      // A folder that is gone or cannot be written keeps its graph as it was.
    }
    void trackFiles(rt, runningNames(rt));
  }
  if (proc) rt.lastRan.set(s.name, { at: Date.now(), cwd: proc.cwd });
  rt.procs.delete(s.name);
  rt.drafts.delete(s.name);
  emit(rt, { type: "draft", name: s.name, text: "" });
  if (rt.thinking.delete(s.name)) emit(rt, { type: "thinking", name: s.name, text: "" });
  s.turn = undefined;
  s.startedAt = undefined;
  checkBudget(rt);

  if (retrying) {
    s.status = "idle";
    s.error = undefined;
    touchSession(rt, s);
    return pumpAll(rt);
  }

  const senders = [...new Set(batch.map((m) => m.from))]
    .map((n) => rt.sessions.find((x) => x.name === n))
    .filter((x): x is SessionRecord => !!x && x !== s);

  // Every turn shows its numbers once: on its reply, or on the notice that stands for it.
  let shown = false;
  if (stopped) {
    s.status = "idle";
    note(rt, "note.stopped", { name: s.name }, stat);
    shown = true;
    if (!proc?.quiet)
      tellStopped(
        rt,
        s,
        batch.map((m) => m.from),
      );
  } else if (error) {
    s.status = "error";
    s.error = error;
    note(rt, "note.failed", { name: s.name, error }, stat);
    shown = true;
    // Named after the CLI that ran the turn, which the user may have changed since.
    const report = failureReport(s, error, stat.agent);
    for (const to of senders) enqueue(rt, to, "app", report);
  } else {
    s.status = "idle";
  }
  s.retry = undefined;
  if (!error && !stopped && s.rests?.[s.fallback]) s.rests[s.fallback] = { until: 0, strikes: 0 };
  if (!error && !stopped && proc?.gaveHandoff) s.handoff = undefined;
  // Moved meanwhile: the session already runs a new conversation, which gets no note from the old one.
  if (handoff && !error && !stopped && !moved && text.trim()) {
    s.handoff = text.trim().slice(0, HANDOFF_MAX);
    s.cliSessionId = null;
    s.sharedRev = 0;
    s.boardRev = 0;
    addLog(rt, { kind: "reply", from: s.name, agent: stat.agent, text: s.handoff, stat, handoff: true });
    shown = true;
    note(rt, "note.rotated", { name: s.name });
  }

  let back = "";
  if (parsed) {
    const { rest, dispatches, members, shared, plan, report, errors } = parsed;
    if (rest || report) {
      addLog(rt, {
        kind: "reply",
        from: s.name,
        agent: proc?.agent ?? s.agent,
        text: rest,
        ...(shown ? {} : { stat }),
        ...(report ? { report } : {}),
      });
      shown = true;
    }
    if (errors.length) {
      // All or nothing: half a plan delivered is harder to recover from than none.
      s.protocolStrikes++;
      note(rt, "note.protocolError", { name: s.name, n: errors.length });
      enqueue(rt, s, "app", protocolErrorMessage(errors));
      if (s.protocolStrikes >= MAX_PROTOCOL_STRIKES) {
        setPaused(rt, true);
        note(rt, "note.protocolPause", { name: s.name, n: s.protocolStrikes });
        s.protocolStrikes = 0;
      }
    } else {
      s.protocolStrikes = 0;
      // Not held for review: they start no work, and a dispatch held with them shows the worker as they leave it.
      applyMembers(rt, members);
      const changes = { dispatches, shared, plan };
      if (rt.workspace.review && s.role === "orchestrator" && (dispatches.length || plan || shared !== undefined))
        holdForReview(rt, changes);
      else applyChanges(rt, s, changes);
    }
    // The orchestrator speaks to the user; a worker's reply goes back to whoever messaged it.
    // The sessions that messaged a worker get only its report when it wrote one: the user sees the rest.
    back = report ? reportText(report) : rest;
    // Only a task it is doing: work given without a Goal line has none, and must not change one it finished before.
    const task =
      report && s.role === "worker"
        ? rt.board.tasks.findLast((t) => t.owner === s.name && t.status === "doing")
        : undefined;
    if (task && report && !error) {
      task.status = report.status;
      task.at = Date.now();
      boardChanged(rt, false);
    }
  }
  // Its senders wait for an answer: a turn that ends without one still tells them, or the team would wait forever.
  if (s.role === "worker" && !error && !stopped && !handoff)
    for (const to of senders) enqueue(rt, to, back ? s.name : "app", back || noReplyMessage(s.name));
  if (!shown) note(rt, "note.turn", { name: s.name }, stat);
  // Every turn re-reads the whole CLI conversation: past this size the session writes a handoff note, then starts over.
  // It goes first, so messages already queued reach the new conversation instead of the old one.
  if (
    !error &&
    !stopped &&
    !handoff &&
    !moved &&
    s.cliSessionId &&
    stat.input >= ROTATE_AT &&
    !s.inbox.some((m) => m.handoff)
  ) {
    enqueue(rt, s, "app", HANDOFF_ASK, { handoff: true });
    s.inbox.unshift(s.inbox.pop()!);
  }
  // A held batch is written at once (a restart must not lose it), together with the turn that produced it.
  if (rt.review) save(rt, true);
  if (s.after) settleMember(rt, s, s.after);
  else touchSession(rt, s);
  pumpAll(rt);
}

export function killTree(child: Subprocess) {
  if (process.platform !== "win32") return child.kill("SIGTERM");
  try {
    Bun.spawn(["taskkill", "/pid", String(child.pid), "/T", "/F"], {
      stdout: "ignore",
      stderr: "ignore",
      windowsHide: true,
    });
  } catch (err) {
    console.warn("taskkill failed:", (err as Error).message);
  }
}
