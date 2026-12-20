import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronRight, Minus, Plus, RefreshCw, Undo2 } from "lucide-react";
import { PathMenu } from "@/components/rail/path-menu";
import { Button } from "@/components/ui/button";
import { ContextMenuItem } from "@/components/ui/context-menu";
import { api } from "@/lib/api";
import { useFormat, useT } from "@/lib/prefs";
import type { FileChange, GitOp, WorkspaceChanges } from "@shared/types";
import { cn } from "@/lib/utils";

export const LETTER: Record<FileChange["kind"], string> = {
  modified: "M",
  added: "A",
  deleted: "D",
  renamed: "R",
  untracked: "U",
};
/** Git's usual colors, so a change reads at a glance: changed amber, new green, gone red, moved blue. */
export const TONE: Record<FileChange["kind"], string> = {
  modified: "text-warn",
  added: "text-ok",
  deleted: "text-bad",
  renamed: "text-info",
  untracked: "text-ok",
};

/** Changed files, read again after every finished turn (`lastTurn`) and when the folder changes. */
export function useChanges(workspaceId: string, cwd: string, lastTurn: number) {
  return useQuery({
    queryKey: ["changes", workspaceId, cwd, lastTurn],
    queryFn: () => api.changes(workspaceId),
    // The last list stays up while the next loads, but never another folder's.
    placeholderData: (prev, prevQuery) => (prevQuery?.queryKey[2] === cwd ? prev : undefined),
  });
}

function Diff({ workspaceId, file, at }: { workspaceId: string; file: string; at: number }) {
  const t = useT();
  const { data, error, isPending } = useQuery({
    queryKey: ["diff", workspaceId, file, at],
    queryFn: () => api.diff(workspaceId, file),
  });
  if (isPending) return <p className="px-3 py-2 text-xs text-muted-foreground">{t("files.loading")}</p>;
  if (error) return <p className="px-3 py-2 text-xs">{error.message}</p>;
  // Staged and unstaged changes are diffed separately, so one cannot hide the other; a single layer needs no heading.
  const headed = data.parts.length > 1;
  return (
    <div className="border-t">
      <pre className="max-h-80 overflow-auto py-1 font-mono text-[0.6875rem] leading-relaxed">
        {data.parts.map((part, n) => (
          <div key={n}>
            {headed && (
              <div className="px-3 pt-1.5 pb-0.5 font-sans font-medium text-muted-foreground">
                {t(`files.layer.${part.layer}`)}
              </div>
            )}
            {part.binary && <div className="px-3 font-sans text-muted-foreground">{t("files.binary")}</div>}
            {diffLines(part.text).map((l, i) => (
              <div
                key={i}
                className={cn(
                  "px-3 whitespace-pre",
                  l.startsWith("+") && "bg-ok/15",
                  l.startsWith("-") && "bg-bad/15",
                  l.startsWith("@@") && "pt-1 text-info",
                )}
              >
                {l || " "}
              </div>
            ))}
          </div>
        ))}
      </pre>
      {data.truncated && <p className="px-3 py-1.5 text-xs text-muted-foreground">{t("files.truncated")}</p>}
    </div>
  );
}

/** A diff without its file headers. Headers only come before the first hunk: after it, "--- " is a removed "-- " line. */
function diffLines(text: string): string[] {
  const lines = text.split("\n");
  const body = lines.findIndex((l) => l.startsWith("@@"));
  const head = /^(diff --git|index |--- |\+\+\+ |new file mode|deleted file mode|similarity index|rename (from|to) )/;
  return lines.filter((l, i) => (body >= 0 && i >= body) || !head.test(l));
}

/** What the Git tab adds to each changed file: its path for the message, and stage, unstage and discard. */
export interface FileActions {
  cwd: string;
  onInsert: (s: string) => void;
  act: (op: GitOp) => void;
  pending: boolean;
}

function Row({
  workspaceId,
  f,
  at,
  actions,
}: {
  workspaceId: string;
  f: FileChange;
  at: number;
  actions?: FileActions;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const name = f.path.split("/").at(-1);
  const dir = f.path.slice(0, f.path.length - (name?.length ?? 0));
  const discard = () => {
    if (actions && confirm(t("git.discardConfirm", { path: f.path }))) actions.act({ op: "discard", paths: [f.path] });
  };
  const canStage = f.unstaged || f.kind === "untracked";
  const row = (
    <li className="overflow-hidden rounded-lg border bg-background">
      <div className="group flex items-center">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          title={f.from ? `${f.from} → ${f.path}` : f.path}
          className="flex min-w-0 flex-1 items-center gap-2 px-2.5 py-1.5 text-left text-xs hover:bg-accent"
        >
          <ChevronRight className={cn("size-3 shrink-0 transition-transform", open && "rotate-90")} />
          <span
            aria-label={t(f.conflict ? "git.conflict" : `files.kind.${f.kind}`)}
            className={cn("w-3 shrink-0 font-mono font-semibold", f.conflict ? "text-bad" : TONE[f.kind])}
          >
            {f.conflict ? "!" : LETTER[f.kind]}
          </span>
          <span className="min-w-0 flex-1 truncate">
            <span className="font-medium">{name}</span>
            {dir && <span className="ml-1.5 text-muted-foreground">{dir}</span>}
          </span>
          <span className="shrink-0 text-[0.6875rem] text-muted-foreground">
            {[
              f.by?.join(", "),
              f.kind === "untracked"
                ? ""
                : f.staged && f.unstaged
                  ? t("files.both")
                  : f.staged
                    ? t("files.staged")
                    : "",
            ]
              .filter(Boolean)
              .join(" · ")}
          </span>
        </button>
        {actions && (
          <span className="flex shrink-0 pr-1">
            {canStage && (
              <Button
                variant="ghost"
                size="icon"
                className="size-6"
                title={t("git.stage")}
                aria-label={`${t("git.stage")} ${f.path}`}
                disabled={actions.pending}
                onClick={() => actions.act({ op: "stage", paths: [f.path] })}
              >
                <Plus className="size-3.5" />
              </Button>
            )}
            {f.staged && (
              <Button
                variant="ghost"
                size="icon"
                className="size-6"
                title={t("git.unstage")}
                aria-label={`${t("git.unstage")} ${f.path}`}
                disabled={actions.pending}
                onClick={() => actions.act({ op: "unstage", paths: [f.path] })}
              >
                <Minus className="size-3.5" />
              </Button>
            )}
            <Button
              variant="ghost"
              size="icon"
              className="size-6"
              title={t("git.discard")}
              aria-label={`${t("git.discard")} ${f.path}`}
              disabled={actions.pending}
              onClick={discard}
            >
              <Undo2 className="size-3.5" />
            </Button>
          </span>
        )}
      </div>
      {open && <Diff workspaceId={workspaceId} file={f.path} at={at} />}
    </li>
  );
  if (!actions) return row;
  return (
    <PathMenu
      cwd={actions.cwd}
      path={f.path}
      onInsert={actions.onInsert}
      extra={
        <>
          {canStage && (
            <ContextMenuItem onSelect={() => actions.act({ op: "stage", paths: [f.path] })}>
              <Plus /> {t("git.stage")}
            </ContextMenuItem>
          )}
          {f.staged && (
            <ContextMenuItem onSelect={() => actions.act({ op: "unstage", paths: [f.path] })}>
              <Minus /> {t("git.unstage")}
            </ContextMenuItem>
          )}
          <ContextMenuItem variant="destructive" onSelect={discard}>
            <Undo2 /> {t("git.discard")}
          </ContextMenuItem>
        </>
      }
    >
      {row}
    </PathMenu>
  );
}

export function ChangesPanel({
  workspaceId,
  query,
  actions,
}: {
  workspaceId: string;
  query: ReturnType<typeof useChanges>;
  actions?: FileActions;
}) {
  const t = useT();
  const { time } = useFormat();
  const queryClient = useQueryClient();
  const seen = useMutation({
    mutationFn: () => api.resetBaseline(workspaceId),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["changes", workspaceId] }),
  });
  const data: WorkspaceChanges | undefined = query.data;
  const team = data?.files.filter((f) => f.by?.length) ?? [];
  const outside = data?.files.filter((f) => f.by?.length === 0) ?? [];
  const before = data?.files.filter((f) => !f.by) ?? [];
  const group = (title: string, files: FileChange[], hint?: string) =>
    files.length > 0 && (
      <section className="grid grid-cols-1 gap-1.5">
        <h3 className="flex items-baseline gap-1.5 px-1 text-xs font-medium text-muted-foreground">
          {title} <span className="tabular-nums">{files.length}</span>
        </h3>
        {hint && <p className="px-1 text-[0.6875rem] leading-relaxed text-muted-foreground">{hint}</p>}
        <ul className="grid grid-cols-1 gap-1.5">
          {files.map((f) => (
            <Row key={`${f.kind}:${f.path}`} workspaceId={workspaceId} f={f} at={data!.at} actions={actions} />
          ))}
        </ul>
      </section>
    );
  return (
    <div className="grid grid-cols-1 gap-4 px-3 pb-4">
      <div className="flex items-center gap-2 px-1 text-xs text-muted-foreground">
        <span className="min-w-0 truncate">
          {data ? t("files.checked", { time: time.format(data.at) }) : t("files.loading")}
        </span>
        {actions && !!data?.files.length && (
          <>
            <Button
              variant="ghost"
              size="xs"
              className="ml-auto rounded-full"
              disabled={actions.pending}
              onClick={() => actions.act({ op: "stageAll" })}
            >
              <Plus /> {t("git.stageAll")}
            </Button>
            {data.files.some((f) => f.staged) && (
              <Button
                variant="ghost"
                size="xs"
                className="rounded-full"
                disabled={actions.pending}
                onClick={() => actions.act({ op: "unstageAll" })}
              >
                <Minus /> {t("git.unstageAll")}
              </Button>
            )}
          </>
        )}
        <Button
          variant="ghost"
          size="icon"
          className={cn("size-7 shrink-0 rounded-full", !(actions && data?.files.length) && "ml-auto")}
          aria-label={t("files.refresh")}
          title={t("files.refresh")}
          onClick={() => query.refetch()}
          disabled={query.isFetching}
        >
          <RefreshCw className={cn("size-3.5", query.isFetching && "animate-spin")} />
        </Button>
      </div>
      {query.error && (
        <p role="alert" className="px-1 text-xs">
          {query.error.message}
        </p>
      )}
      {data?.state === "nogit" && <p className="px-1 text-sm text-muted-foreground">{t("files.nogit")}</p>}
      {data?.state === "norepo" && <p className="px-1 text-sm text-muted-foreground">{t("files.norepo")}</p>}
      {data?.state === "ok" && data.files.length === 0 && (
        <p className="px-1 text-sm text-muted-foreground">{t("files.clean")}</p>
      )}
      {data?.state === "ok" &&
        (data.baselined ? (
          <>
            {group(t("files.byTeam"), team)}
            {group(t("files.outside"), outside, t("files.outsideHint"))}
            {team.length + outside.length > 0 && (
              <Button
                variant="outline"
                size="xs"
                className="justify-self-start rounded-full"
                onClick={() => seen.mutate()}
                disabled={seen.isPending}
              >
                {t("files.markSeen")}
              </Button>
            )}
            {group(t("files.before"), before, t("files.beforeHint"))}
          </>
        ) : (
          group(t("files.all"), data.files, t("files.notStarted"))
        ))}
    </div>
  );
}
