import { useState, type ReactNode } from "react";
import { EyeOff, RotateCw, Square, Undo2, UserMinus } from "lucide-react";
import { AgentAvatar } from "@/components/agent-mark";
import { TASK_ICON, TaskBoard } from "@/components/task-board";
import { useChanges } from "@/components/changes-panel";
import { FileExplorer } from "@/components/file-explorer";
import { GitPanel } from "@/components/git-panel";
import { Button } from "@/components/ui/button";
import { useFormat, useT, type T } from "@/lib/prefs";
import type { Board, Health, RosterEntry, Session } from "@shared/types";
import { cn } from "@/lib/utils";

function statusText(s: Session, t: T) {
  if (s.status === "running") return s.queued ? t("rail.runningQueued", { n: s.queued }) : t("rail.running");
  if (s.status === "error") return t("rail.error");
  return s.queued ? t("rail.queued", { n: s.queued }) : t("rail.idle");
}

function Chips({ items }: { items: string[] }) {
  return (
    <span className="flex flex-wrap gap-1">
      {items.filter(Boolean).map((x, i) => (
        <span key={i} className="rounded-full bg-muted px-2 py-0.5 font-mono text-[0.6875rem] text-muted-foreground">
          {x}
        </span>
      ))}
    </span>
  );
}

function Group({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  return (
    <li>
      <h3 className="flex items-center gap-1.5 px-2 pt-2 pb-1.5 text-xs font-medium text-muted-foreground">
        {title} <span className="tabular-nums">{count}</span>
      </h3>
      <ul className="space-y-2">{children}</ul>
    </li>
  );
}

export function SessionRail({
  workspaceId,
  lastTurn,
  cwd,
  onInsert,
  board,
  sessions,
  health,
  roster,
  focus,
  onFocus,
  onStop,
  onRemove,
  onUsePrimary,
  children,
}: {
  workspaceId: string;
  /** When the latest turn finished: the files tab reads git again after each. */
  lastTurn: number;
  cwd: string;
  /** Puts text (a file path, a commit) into the message box. */
  onInsert: (s: string) => void;
  board: Board;
  sessions: Session[];
  /** Running sessions that have gone quiet. */
  health: Record<string, Health>;
  roster: RosterEntry[];
  focus: string | null;
  onFocus: (name: string | null) => void;
  onStop: (name: string) => void;
  onRemove: (name: string) => void;
  onUsePrimary: () => void;
  /** Pinned below the list. */
  children?: ReactNode;
}) {
  const t = useT();
  const { count, time } = useFormat();
  const [tab, setTab] = useState<"team" | "tasks" | "files" | "git">("team");
  const changes = useChanges(workspaceId, cwd, lastTurn);
  const waiting = roster.filter((r) => !sessions.some((s) => s.name === r.name));
  const leads = sessions.filter((s) => s.role === "orchestrator");
  const workers = sessions.filter((s) => s.role === "worker");
  const done = board.tasks.filter((x) => x.status === "done").length;
  const tabs = [
    { id: "team", label: t("rail.title"), extra: String(sessions.length + waiting.length) },
    { id: "tasks", label: t("rail.tabTasks"), extra: board.tasks.length ? `${done}/${board.tasks.length}` : "" },
    { id: "files", label: t("rail.tabFiles"), extra: "" },
    { id: "git", label: t("rail.tabGit"), extra: changes.data?.files.length ? String(changes.data.files.length) : "" },
  ] as const;

  const card = (s: Session) => {
          const selected = focus === s.name;
          const running = s.status === "running";
          const cfg = s.turn ?? s;
          const alarm = running && (health[s.name]?.state === "waiting" || health[s.name]?.state === "stalled") ? health[s.name].state : null;
          const retryAt = !running && s.retry ? s.retry.at : null;
          const current = board.tasks.findLast((x) => x.owner === s.name && x.status !== "todo" && x.status !== "done");
          const CurrentIcon = current ? TASK_ICON[current.status] : null;
          return (
            <li key={s.name} className="relative">
              <button
                type="button"
                aria-pressed={selected}
                onClick={() => onFocus(selected ? null : s.name)}
                className="grid w-full gap-2.5 overflow-hidden rounded-xl border bg-background p-3 text-left transition-colors outline-none hover:border-foreground/25 focus-visible:ring-2 focus-visible:ring-ring aria-pressed:border-foreground"
              >
                <span className="flex items-center gap-2.5 pr-8">
                  <AgentAvatar agent={s.agent} ringed={s.role === "orchestrator"} />
                  <span className="min-w-0">
                    <span className="block truncate text-[0.9375rem] leading-tight font-semibold">{s.name}</span>
                    <span className="text-xs text-muted-foreground">
                      {s.agent}
                      {s.role === "orchestrator" && `, ${s.fallback ? t("rail.leadFallback", { n: s.fallback }) : t("rail.lead")}`}
                    </span>
                  </span>
                </span>
                <span className="flex items-center gap-2 text-xs">
                  <span
                    aria-hidden
                    className={cn(
                      "size-2 rounded-full",
                      running ? "bg-foreground" : s.status === "error" ? "border border-foreground" : "bg-muted-foreground/40",
                    )}
                  />
                  {statusText(s, t)}
                  {alarm && <span className="font-semibold">, {t(`health.${alarm}`)}</span>}
                  {s.usage.input + s.usage.output > 0 && (
                    <span className="ml-auto text-muted-foreground tabular-nums" title={`${s.usage.input} / ${s.usage.output}`}>
                      {t("rail.tokens", { input: count.format(s.usage.input), output: count.format(s.usage.output) })}
                    </span>
                  )}
                </span>
                <span className="flex flex-wrap items-center gap-1.5" title={s.turn ? t("rail.thisTurnTitle") : undefined}>
                  {s.turn && <span className="text-[0.6875rem] text-muted-foreground">{t("rail.thisTurn")}</span>}
                  <Chips items={[cfg.model || t("rail.defaultModel"), cfg.effort]} />
                </span>
                {current && CurrentIcon && (
                  <span className="flex items-center gap-1.5 text-xs text-muted-foreground" title={t("rail.current", { title: current.title })}>
                    <CurrentIcon className="size-3.5 shrink-0" />
                    <span className="truncate">{current.title}</span>
                  </span>
                )}
                {!s.shared && s.role === "worker" && (
                  <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <EyeOff className="size-3.5" /> {t("rail.noShared")}
                  </span>
                )}
                {retryAt !== null && (
                  <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <RotateCw className="size-3.5" /> {t("rail.retryAt", { time: time.format(retryAt) })}
                  </span>
                )}
                {s.status === "error" && s.error && (
                  <span className="line-clamp-2 rounded-lg bg-muted px-2 py-1.5 text-xs" title={s.error}>
                    {s.error}
                  </span>
                )}
                {running && (
                  <span aria-hidden className="absolute inset-x-3 bottom-0 h-px overflow-hidden">
                    <span className="run-line block h-full w-1/4 bg-foreground" />
                  </span>
                )}
              </button>
              {running && (
                <Button
                  variant="ghost"
                  size="icon-sm"
                  className="absolute top-3 right-3 rounded-full"
                  aria-label={t("rail.stop", { name: s.name })}
                  title={t("rail.stop", { name: s.name })}
                  onClick={() => onStop(s.name)}
                >
                  <Square />
                </Button>
              )}
              {!running && s.role === "worker" && (
                <Button
                  variant="ghost"
                  size="icon-sm"
                  className="absolute top-3 right-3 rounded-full text-muted-foreground"
                  aria-label={t("rail.remove", { name: s.name })}
                  title={t("rail.remove", { name: s.name })}
                  onClick={() => confirm(t("rail.removeConfirm", { name: s.name })) && onRemove(s.name)}
                >
                  <UserMinus />
                </Button>
              )}
              {s.role === "orchestrator" && !running && (s.fallback > 0 || retryAt !== null) && (
                <Button variant="ghost" size="xs" className="mt-1 rounded-full text-muted-foreground" onClick={onUsePrimary}>
                  {s.fallback > 0 ? <Undo2 /> : <RotateCw />} {t(s.fallback > 0 ? "rail.usePrimary" : "rail.retryNow")}
                </Button>
              )}
            </li>
          );
  };

  return (
    <aside aria-label={t("rail.title")} className="hidden min-h-0 flex-col border-l bg-surface lg:flex">
      <div className="flex h-16 shrink-0 items-center gap-1 px-3">
        <div role="tablist" aria-label={t("rail.title")} className="flex gap-1">
          {tabs.map((x) => (
            <button
              key={x.id}
              type="button"
              role="tab"
              aria-selected={tab === x.id}
              onClick={() => setTab(x.id)}
              className="flex items-center gap-1.5 rounded-full px-3 py-1.5 text-sm text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring aria-selected:bg-background aria-selected:font-semibold aria-selected:text-foreground aria-selected:shadow-sm"
            >
              {x.label}
              {x.extra && <span className="text-xs font-normal text-muted-foreground tabular-nums">{x.extra}</span>}
            </button>
          ))}
        </div>
        {focus && tab === "team" && (
          <Button variant="ghost" size="xs" className="ml-auto rounded-full" onClick={() => onFocus(null)}>
            {t("rail.showAll")}
          </Button>
        )}
      </div>
      {tab === "git" ? (
        <div role="tabpanel" className="min-h-0 flex-1 overflow-y-auto">
          <GitPanel workspaceId={workspaceId} cwd={cwd} lastTurn={lastTurn} changes={changes} onInsert={onInsert} />
        </div>
      ) : tab === "files" ? (
        <div role="tabpanel" className="min-h-0 flex-1 overflow-y-auto">
          <FileExplorer
            workspaceId={workspaceId}
            cwd={cwd}
            lastTurn={lastTurn}
            changes={changes.data?.files ?? []}
            onInsert={onInsert}
          />
        </div>
      ) : tab === "tasks" ? (
        <div role="tabpanel" className="min-h-0 flex-1 overflow-y-auto">
          <TaskBoard workspaceId={workspaceId} board={board} sessions={sessions} />
        </div>
      ) : (
        <div role="tabpanel" className="flex min-h-0 flex-1 flex-col">
          <p className="px-5 pb-1 text-xs leading-relaxed text-muted-foreground">{t("rail.hint")}</p>
          <ul className="min-h-0 flex-1 space-y-2 overflow-y-auto px-3 pb-3">
            <Group title={t("rail.groupLead")} count={leads.length}>
              {leads.map(card)}
            </Group>
            {(workers.length > 0 || waiting.length > 0) && (
              <Group title={t("rail.groupWorkers")} count={workers.length + waiting.length}>
                {workers.map(card)}
                {waiting.map((r) => (
                  <li key={r.name} className="grid gap-2.5 rounded-xl border border-dashed p-3 text-muted-foreground">
                    <span className="flex items-center gap-2.5">
                      <AgentAvatar agent={r.agent} className="opacity-60" />
                      <span className="min-w-0">
                        <span className="block truncate text-[0.9375rem] leading-tight font-semibold">{r.name}</span>
                        <span className="text-xs">{t("rail.notStarted", { agent: r.agent })}</span>
                      </span>
                    </span>
                    <Chips items={[r.model || t("common.auto"), r.effort]} />
                  </li>
                ))}
              </Group>
            )}
          </ul>
        </div>
      )}
      {children}
    </aside>
  );
}
