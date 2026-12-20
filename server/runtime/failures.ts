import type { AgentKind, TurnStat } from "../../shared/types.ts";
import { classifyFailure, FOREVER, pickConfig, resetTime, restUntil, retryDelay } from "../retry.ts";
import { balance, dropBound } from "./routing.ts";
import { type Msg, note, orchestratorConfigs, type Runtime, type SessionRecord } from "./state.ts";

/** Local clock time for notes. Server and browser run on the same machine. */
function clock(at: number): string {
  const d = new Date(at);
  const opts: Intl.DateTimeFormatOptions = {
    hour: "2-digit",
    minute: "2-digit",
  };
  if (d.toDateString() !== new Date().toDateString()) opts.weekday = "short";
  return d.toLocaleString("en-GB", opts);
}

/**
 * Puts a failed batch back to run again: on the same CLI after a pause, or for the orchestrator on the next
 * config while the failed one rests. False when nothing is left to try, so the failure is reported.
 */
export function retryLater(
  rt: Runtime,
  s: SessionRecord,
  batch: Msg[],
  error: string,
  stat: TurnStat,
  moved: boolean,
): boolean {
  const now = Date.now();
  const boundTo = (m: Msg) => m.pin?.agent ?? m.forAgent;
  // The user moved the session while this turn ran: the failure is the old config's and says nothing about the new
  // one, so nothing rests or waits. Messages bound to the old CLI cannot go on; the rest run now.
  if (moved) {
    const keep = batch.filter((m) => !boundTo(m) || boundTo(m) === s.agent);
    for (const m of batch) if (!keep.includes(m)) dropBound(rt, s, m, boundTo(m)!);
    if (!keep.length) return false;
    s.retry = undefined;
    s.inbox.unshift(...keep);
    note(rt, "note.retry", { name: s.name, n: 1, time: clock(now), error: error.slice(0, 300) }, stat);
    return true;
  }
  const kind = classifyFailure(error);
  const attempt = s.retry?.attempt ?? 0;
  const delay = retryDelay(kind, error, attempt, now);
  if (delay !== null) {
    // Jitter keeps sessions that failed together from all retrying in the same second.
    const at = now + Math.round(delay * (0.8 + Math.random() * 0.4));
    s.retry = { at, attempt: attempt + 1, kind };
    s.inbox.unshift(...batch);
    note(
      rt,
      "note.retry",
      {
        name: s.name,
        n: attempt + 1,
        time: clock(at),
        error: error.slice(0, 300),
      },
      stat,
    );
    return true;
  }
  if (s.role !== "orchestrator") return false;

  const configs = orchestratorConfigs(rt.workspace);
  const rests = (s.rests ??= []);
  while (rests.length < configs.length) rests.push({ until: 0, strikes: 0 });
  const strikes = rests[s.fallback].strikes;
  const until = restUntil(kind, error, strikes, now);
  rests[s.fallback] = { until, strikes: strikes + 1 };
  const next = pickConfig(rests, configs.length, now);
  const earliest = Math.min(...rests.slice(0, configs.length).map((r) => r.until));
  // Messages bound to a CLI the fallback does not run cannot go along: only the rest is retried.
  // When every one rests, the first to come back (pickConfig prefers the lowest index) is the one that will run.
  const nextAgent =
    configs[
      next !== -1
        ? next
        : Math.max(
            0,
            rests.slice(0, configs.length).findIndex((r) => r.until === earliest),
          )
    ].agent;
  const keep = batch.filter((m) => !boundTo(m) || boundTo(m) === nextAgent);
  // The turn's numbers go on this notice only when a retry or fallback follows; otherwise the failure notice has them.
  const shown = keep.length && (next !== -1 || earliest < FOREVER) ? stat : undefined;
  if (kind === "fatal") note(rt, "note.disabled", { agent: s.agent, n: s.fallback, error: error.slice(0, 300) }, shown);
  else
    note(
      rt,
      "note.limited",
      {
        agent: s.agent,
        n: s.fallback,
        time: clock(until),
        error: error.slice(0, 300),
      },
      shown,
    );

  if (next === -1) {
    if (earliest >= FOREVER || !keep.length) return false;
    s.retry = { at: earliest, attempt: 0, kind };
    note(rt, "note.allLimited", { time: clock(earliest) });
  } else {
    s.retry = undefined;
    // Switched now, not at the next pump, so the dropped messages are reported with the CLI that took over.
    balance(rt, s, now);
  }
  for (const m of batch) if (!keep.includes(m)) dropBound(rt, s, m, boundTo(m)!, nextAgent);
  if (!keep.length) return false;
  s.inbox.unshift(...keep);
  return true;
}

/** What the sessions that messaged a failed session are told, so they can route around it. */
export function failureReport(s: SessionRecord, error: string, agent: AgentKind): string {
  const kind = classifyFailure(error);
  if (kind === "quota") {
    const at = resetTime(error, Date.now());
    return `Session "${s.name}" (${agent}) hit a usage limit${at ? ` that resets at ${clock(at)}` : ""}. Its task was not done. Give it to a session on another CLI, or send it again after the reset.\n${error}`;
  }
  if (kind === "fatal")
    return `Session "${s.name}" (${agent}) failed, and sending the same task again will not help until the cause is fixed:\n${error}`;
  return `Session "${s.name}" (${agent}) failed after ${(s.retry?.attempt ?? 0) + 1} attempts:\n${error}`;
}
