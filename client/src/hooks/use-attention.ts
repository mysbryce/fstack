import { useEffect, useRef, useState } from "react";
import { usePrefs, useT } from "@/lib/prefs";
import type { WorkspaceState } from "@shared/types";

interface Seen {
  logId: number;
  review: number;
  busy: boolean;
  paused: boolean;
  /** Something was raised and not yet seen while the team was busy: its finishing is then no news of its own. */
  raised: boolean;
  /** "name:state:startedAt" for health alerts: one fires when it appears, again only after it went away. */
  keys: Set<string>;
}

const isBusy = (s: WorkspaceState) => s.sessions.some((x) => x.status === "running" || x.queued > 0 || x.retry);

/**
 * Counts what needs the user while this tab is in the background: the team finished, a worker is blocked or failed,
 * a CLI waits for input or stalled, a session errored, the workspace paused. Returns the unseen count for the title.
 * Alerts carry names and statuses only, never prompts, code or CLI output.
 */
export function useAttention(state: WorkspaceState | null): number {
  const t = useT();
  const { notify } = usePrefs();
  const [count, setCount] = useState(0);
  const seen = useRef<Seen | null>(null);
  const shown = useRef<Notification[]>([]);

  useEffect(() => {
    const clear = () => {
      if (document.hidden || !document.hasFocus()) return;
      setCount(0);
      // Seen: the team finishing after this is news again.
      if (seen.current) seen.current.raised = false;
      // Seen here, so the desktop ones are done too.
      for (const n of shown.current.splice(0)) n.close();
    };
    window.addEventListener("focus", clear);
    document.addEventListener("visibilitychange", clear);
    return () => {
      window.removeEventListener("focus", clear);
      document.removeEventListener("visibilitychange", clear);
    };
  }, []);

  useEffect(() => {
    if (!state) return;
    const busy = isBusy(state);
    const keys = new Set<string>();
    for (const [name, h] of Object.entries(state.health)) {
      if (h.state === "waiting" || h.state === "stalled")
        keys.add(`${name}:${h.state}:${state.sessions.find((s) => s.name === name)?.startedAt}`);
    }
    const prev = seen.current;
    const logId = state.log.at(-1)?.id ?? 0;
    // The first snapshot, and the one after a reconnect for anything already alerted, raises nothing.
    if (!prev) {
      seen.current = { logId, review: state.review?.id ?? 0, busy, paused: state.paused, raised: false, keys };
      return;
    }

    const alerts: string[] = [];
    for (let i = state.log.length - 1; i >= 0 && state.log[i].id > prev.logId; i--) {
      const e = state.log[i];
      const r = e.report;
      if (e.kind === "reply" && r && (r.status === "blocked" || r.status === "failed")) {
        alerts.push(t("alert.report", { name: e.from, status: t(`task.${r.status}`) }));
      }
      // From the log, not session state: each failure is its own entry, also ones that happened while disconnected.
      if (e.key === "note.failed") alerts.push(t("alert.error", { name: String(e.params?.name ?? "") }));
    }
    for (const k of keys) {
      if (prev.keys.has(k)) continue;
      const [name, kind] = k.split(":");
      alerts.push(t(`alert.${kind as "waiting" | "stalled"}`, { name }));
    }
    if (state.review && state.review.id !== prev.review) alerts.push(t("alert.review"));
    if (state.paused && !prev.paused) alerts.push(t("alert.paused"));
    // "Finished" only when nothing else waits on the user: no review, and nothing raised while the team was busy.
    else if (prev.busy && !busy && !state.paused && !state.review && !alerts.length && !prev.raised)
      alerts.push(t("alert.done"));
    // Only what holds now: a health state that cleared and comes back alerts again. Alerts on a tab in view are seen.
    const looking = !document.hidden && document.hasFocus();
    seen.current = {
      logId,
      review: state.review?.id ?? 0,
      busy,
      paused: state.paused,
      raised: busy && (prev.raised || (alerts.length > 0 && !looking)),
      keys,
    };

    if (!alerts.length || looking) return;
    setCount((c) => c + alerts.length);
    if (notify && "Notification" in window && Notification.permission === "granted") {
      const n = new Notification(state.workspace.name, { body: alerts.join("\n"), tag: state.workspace.id });
      n.onclick = () => window.focus();
      shown.current.push(n);
    }
  }, [state, t, notify]);

  return count;
}
