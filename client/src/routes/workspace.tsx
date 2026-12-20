import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Gauge, Settings2, Square, WifiOff } from "lucide-react";
import { Composer, type ComposerHandle } from "@/components/feed/composer";
import { Feed } from "@/components/feed/feed";
import { SessionRail } from "@/components/rail/session-rail";
import { SharedPanel } from "@/components/feed/shared-context";
import { Button } from "@/components/ui/button";
import { PERMISSION_TEXT } from "@/components/settings/workspace-fields";
import { WorkspaceDialog } from "@/components/settings/workspace-form";
import { UsageDialog } from "@/components/feed/usage";
import { ReviewCard } from "@/components/feed/review-card";
import { FileView } from "@/components/tabs/file-view";
import { GraphView } from "@/components/tabs/graph-view";
import { TabStrip } from "@/components/tabs/tab-strip";
import { useAttention } from "@/hooks/use-attention";
import { useWorkspaceStream } from "@/hooks/use-workspace-stream";
import { api } from "@/lib/api";
import { useFormat, useT } from "@/lib/prefs";
import { openTab } from "@/lib/tabs";
import { cn } from "@/lib/utils";
import { NotFound, useTitle } from "@/components/common/page";

export function WorkspaceView({ id, file, line, graph }: { id: string; file?: string; line?: number; graph?: true }) {
  const t = useT();
  const { count } = useFormat();
  const { state, connected } = useWorkspaceStream(id);
  const { data: workspaces } = useQuery({ queryKey: ["workspaces"], queryFn: api.workspaces });
  const [focused, setFocus] = useState<string | null>(null);
  const [writeTo, setTo] = useState("orchestrator");
  const [editing, setEditing] = useState(false);
  const [usageOpen, setUsageOpen] = useState(false);
  const composer = useRef<ComposerHandle>(null);
  const stop = useMutation({ mutationFn: (name?: string) => api.stop(id, name) });
  const resume = useMutation({ mutationFn: () => api.resume(id) });
  const usePrimary = useMutation({ mutationFn: () => api.usePrimary(id) });
  const remove = useMutation({ mutationFn: (name: string) => api.removeWorker(id, name) });
  const navigate = useNavigate();
  useEffect(() => openTab(graph ? { ws: id, graph } : { ws: id, file }), [id, file, graph]);

  const unseen = useAttention(state);
  useTitle(state?.workspace.name, unseen);

  if (workspaces && !workspaces.some((w) => w.id === id)) return <NotFound body={t("page.notFoundBody")} />;
  if (!state) return <main className="grid place-items-center text-sm text-muted-foreground">{t("ws.loading")}</main>;
  const { workspace, sessions, log, drafts, thinking, health, paused, shared, board } = state;
  // A worker removed from the team is no longer a place to look at or write to.
  const focus = focused && sessions.some((s) => s.name === focused) ? focused : null;
  const to = sessions.some((s) => s.name === writeTo) ? writeTo : "orchestrator";
  const running = sessions.some((s) => s.status === "running");
  const usage = sessions.reduce(
    (sum, s) => ({
      input: sum.input + s.usage.input,
      cached: sum.cached + s.usage.cached,
      output: sum.output + s.usage.output,
    }),
    state.retired,
  );
  const used = usage.input + usage.output;
  const lastTurn = state.turns.at(-1)?.at ?? 0;
  // A path goes into the message box on the workspace's own tab, which a file or graph tab covers.
  const insert = (s: string) =>
    file || graph
      ? void navigate({ to: "/w/$id", params: { id } }).then(() => composer.current?.insert(s))
      : composer.current?.insert(s);

  return (
    <div className="grid min-h-0 grid-cols-1 grid-rows-[minmax(0,1fr)] lg:grid-cols-[1fr_20rem] xl:grid-cols-[1fr_24rem] 2xl:grid-cols-[1fr_28rem]">
      <main className="flex min-h-0 min-w-0 flex-col">
        <TabStrip active={{ ws: id, file, graph }} />
        <div className="relative flex min-h-0 flex-1 flex-col">
          {/* Hidden, not unmounted, so the feed keeps its place and the message box its text. */}
          <div className={cn("flex min-h-0 flex-1 flex-col", (file || graph) && "invisible")}>
            <header className="flex h-16 shrink-0 items-center gap-3 border-b px-6">
              <div className="min-w-0">
                <h1 className="truncate text-base leading-tight font-semibold">{workspace.name}</h1>
                <p className="truncate font-mono text-[0.6875rem] text-muted-foreground" title={workspace.cwd}>
                  {workspace.cwd}
                </p>
              </div>
              <span
                className="hidden shrink-0 rounded-full bg-muted px-2.5 py-0.5 text-xs text-muted-foreground md:inline"
                title={t(PERMISSION_TEXT[workspace.permission].detail)}
              >
                {t(PERMISSION_TEXT[workspace.permission].label)}
              </span>
              {workspace.budget > 0 ? (
                <button
                  type="button"
                  onClick={() => setUsageOpen(true)}
                  className="flex shrink-0 items-center gap-2 rounded-md text-xs text-muted-foreground tabular-nums hover:text-foreground"
                  title={`${t("ws.budgetTitle", { left: count.format(Math.max(0, workspace.budget - used)) })}. ${t("usage.open")}`}
                  aria-label={t("usage.open")}
                >
                  <span className="h-1 w-16 overflow-hidden rounded-full bg-muted" aria-hidden>
                    <span
                      className={cn(
                        "block h-full rounded-full",
                        used >= workspace.budget
                          ? "bg-bad"
                          : used >= workspace.budget * 0.8
                            ? "bg-warn"
                            : "bg-foreground",
                      )}
                      style={{ width: `${Math.min(100, (used / workspace.budget) * 100)}%` }}
                    />
                  </span>
                  <span className={cn("hidden md:inline", used >= workspace.budget && "font-semibold text-bad")}>
                    {t("ws.budget", { used: count.format(used), budget: count.format(workspace.budget) })}
                  </span>
                </button>
              ) : (
                // Always there, so the turn history opens at any width and before any tokens were counted.
                <button
                  type="button"
                  onClick={() => setUsageOpen(true)}
                  className="flex shrink-0 items-center gap-1.5 rounded-md text-xs text-muted-foreground tabular-nums hover:text-foreground"
                  title={`${t("ws.tokensTitle", { cached: count.format(usage.cached) })}. ${t("usage.open")}`}
                  aria-label={t("usage.open")}
                >
                  <Gauge className="size-3.5" />
                  <span className="hidden xl:inline">
                    {t("ws.tokens", { input: count.format(usage.input), output: count.format(usage.output) })}
                  </span>
                </button>
              )}
              <UsageDialog turns={state.turns} open={usageOpen} onOpenChange={setUsageOpen} />
              {!connected && (
                <span
                  role="status"
                  className="flex shrink-0 items-center gap-1.5 rounded-full bg-muted px-2.5 py-0.5 text-xs"
                >
                  <WifiOff className="size-3.5" /> {t("ws.offline")}
                </span>
              )}
              <div className="ml-auto flex shrink-0 gap-1.5">
                {running && !paused && (
                  <Button
                    size="sm"
                    variant="outline"
                    className="rounded-full"
                    onClick={() => stop.mutate(undefined)}
                    disabled={stop.isPending}
                  >
                    <Square /> {t("ws.stopAll")}
                  </Button>
                )}
                <Button size="sm" variant="ghost" className="rounded-full" onClick={() => setEditing(true)}>
                  <Settings2 /> {t("ws.settings")}
                </Button>
              </div>
            </header>
            <Feed log={log} sessions={sessions} drafts={drafts} thinking={thinking} health={health} focus={focus} />
            {paused && (
              <div className="px-6">
                <div className="mx-auto flex max-w-3xl items-center gap-3 rounded-2xl bg-muted px-4 py-3">
                  <p className="text-sm">
                    {workspace.budget > 0 && used >= workspace.budget ? (
                      <>
                        {t("ws.pausedBudget")} <span className="text-muted-foreground">{t("ws.pausedBudgetHint")}</span>
                      </>
                    ) : (
                      <>
                        {t("ws.paused")} <span className="text-muted-foreground">{t("ws.pausedHint")}</span>
                      </>
                    )}
                  </p>
                  <Button
                    size="sm"
                    className="ml-auto shrink-0 rounded-full"
                    onClick={() => resume.mutate()}
                    disabled={resume.isPending}
                  >
                    {t("ws.resume")}
                  </Button>
                </div>
              </div>
            )}
            {state.review && <ReviewCard workspaceId={id} review={state.review} />}
            <Composer
              ref={composer}
              workspaceId={id}
              cwd={workspace.cwd}
              sessions={sessions}
              to={to}
              onToChange={setTo}
            />
          </div>
          {file && (
            <FileView
              key={file}
              workspaceId={id}
              cwd={workspace.cwd}
              file={file}
              line={line}
              at={lastTurn}
              onInsert={insert}
            />
          )}
          {graph && <GraphView workspaceId={id} at={lastTurn} />}
        </div>
      </main>
      <SessionRail
        workspaceId={id}
        lastTurn={lastTurn}
        cwd={workspace.cwd}
        onInsert={insert}
        board={board}
        sessions={sessions}
        health={health}
        roster={workspace.roster}
        focus={focus}
        onFocus={(name) => {
          setFocus(name);
          setTo(name ?? "orchestrator");
        }}
        onStop={(name) => stop.mutate(name)}
        onRemove={(name) => remove.mutate(name)}
        onUsePrimary={() => usePrimary.mutate()}
      >
        <SharedPanel workspaceId={id} shared={shared} />
      </SessionRail>
      {editing && <WorkspaceDialog open onOpenChange={setEditing} workspace={workspace} />}
    </div>
  );
}
