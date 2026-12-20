import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { ChevronRight, Eye, Network, RefreshCw } from "lucide-react";
import { FileIcon } from "@/components/common/file-icon";
import { LETTER, TONE } from "@/components/rail/changes-panel";
import { PathMenu } from "@/components/rail/path-menu";
import { Button } from "@/components/ui/button";
import { ContextMenuItem } from "@/components/ui/context-menu";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import type { FileChange, FileEntry } from "@shared/types";
import { cn } from "@/lib/utils";

interface Ctx {
  workspaceId: string;
  cwd: string;
  lastTurn: number;
  open: Set<string>;
  toggle: (rel: string) => void;
  changed: Map<string, FileChange>;
  /** Folders holding a change, at any depth. */
  dirty: Set<string>;
  onInsert: (s: string) => void;
  onView: (rel: string) => void;
  /** The file open in the current tab. */
  viewing?: string;
}

const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name);

/** The workspace folder as a tree, read one folder at a time. Right-click a row for its path. */
export function FileExplorer({
  workspaceId,
  cwd,
  lastTurn,
  changes,
  onInsert,
}: {
  workspaceId: string;
  cwd: string;
  lastTurn: number;
  changes: FileChange[];
  onInsert: (s: string) => void;
}) {
  const t = useT();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState<Set<string>>(new Set());
  const navigate = useNavigate();
  const viewing = useSearch({ strict: false, select: (s) => s.file });
  const dirty = new Set<string>();
  for (const f of changes) {
    const parts = f.path.split("/");
    for (let i = 1; i < parts.length; i++) dirty.add(parts.slice(0, i).join("/"));
  }
  const ctx: Ctx = {
    workspaceId,
    cwd,
    lastTurn,
    open,
    toggle: (rel) =>
      setOpen((s) => {
        const next = new Set(s);
        if (!next.delete(rel)) next.add(rel);
        return next;
      }),
    changed: new Map(changes.map((f) => [f.path, f])),
    dirty,
    onInsert,
    onView: (rel) => void navigate({ to: "/w/$id", params: { id: workspaceId }, search: { file: rel } }),
    viewing,
  };
  return (
    <div className="grid grid-cols-1 gap-2 px-3 pb-4">
      <div className="flex items-center gap-1 px-1 text-xs text-muted-foreground">
        <span className="min-w-0 flex-1 truncate">{t("tree.hint")}</span>
        <Button
          variant="ghost"
          size="icon"
          className="size-7 shrink-0 rounded-full"
          aria-label={t("graph.open")}
          title={t("graph.open")}
          onClick={() => void navigate({ to: "/w/$id", params: { id: workspaceId }, search: { graph: true } })}
        >
          <Network className="size-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          className="size-7 shrink-0 rounded-full"
          aria-label={t("files.refresh")}
          title={t("files.refresh")}
          onClick={() => queryClient.invalidateQueries({ queryKey: ["tree", workspaceId] })}
        >
          <RefreshCw className="size-3.5" />
        </Button>
      </div>
      <PathMenu cwd={cwd} path="" dir onInsert={onInsert}>
        <div className="min-h-24 font-mono text-xs">
          <Dir ctx={ctx} rel="" depth={0} />
        </div>
      </PathMenu>
    </div>
  );
}

function Dir({ ctx, rel, depth }: { ctx: Ctx; rel: string; depth: number }) {
  const t = useT();
  const { data, error, isPending } = useQuery({
    queryKey: ["tree", ctx.workspaceId, ctx.cwd, rel, ctx.lastTurn],
    queryFn: () => api.tree(ctx.workspaceId, rel),
    // The old listing stays while a turn's new one loads.
    placeholderData: (prev, q) => (q?.queryKey[2] === ctx.cwd && q?.queryKey[3] === rel ? prev : undefined),
  });
  const pad = { paddingLeft: `${depth * 0.75 + 0.25}rem` };
  if (isPending)
    return (
      <p style={pad} className="py-1 font-sans text-muted-foreground">
        {t("files.loading")}
      </p>
    );
  if (error)
    return (
      <p style={pad} className="py-1 font-sans">
        {error.message}
      </p>
    );
  if (!data.entries.length)
    return (
      <p style={pad} className="py-1 font-sans text-muted-foreground">
        {t("tree.empty")}
      </p>
    );
  return (
    <ul>
      {data.entries.map((e) => (
        <Row key={e.name} ctx={ctx} e={e} rel={join(rel, e.name)} depth={depth} />
      ))}
      {data.truncated && (
        <li style={pad} className="py-1 font-sans text-muted-foreground">
          {t("tree.truncated")}
        </li>
      )}
    </ul>
  );
}

function Row({ ctx, e, rel, depth }: { ctx: Ctx; e: FileEntry; rel: string; depth: number }) {
  const t = useT();
  const isOpen = ctx.open.has(rel);
  const change = ctx.changed.get(rel);
  const extra = e.dir ? null : (
    <ContextMenuItem onSelect={() => ctx.onView(rel)}>
      <Eye /> {t("tree.view")}
    </ContextMenuItem>
  );
  return (
    <li>
      <PathMenu cwd={ctx.cwd} path={rel} dir={e.dir} onInsert={ctx.onInsert} extra={extra}>
        <button
          type="button"
          aria-expanded={e.dir ? isOpen : undefined}
          aria-current={!e.dir && ctx.viewing === rel ? "page" : undefined}
          onClick={() => (e.dir ? ctx.toggle(rel) : ctx.onView(rel))}
          title={rel}
          style={{ paddingLeft: `${depth * 0.75 + 0.25}rem` }}
          className={cn(
            "flex w-full items-center gap-1.5 rounded-md py-1 pr-1.5 text-left outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring aria-[current=page]:bg-accent data-[state=open]:bg-accent",
            e.ignored && "text-muted-foreground/70",
          )}
        >
          <ChevronRight
            className={cn("size-3 shrink-0 text-muted-foreground", !e.dir && "invisible", isOpen && "rotate-90")}
          />
          <FileIcon name={e.name} dir={e.dir} open={isOpen} />
          <span className={cn("min-w-0 flex-1 truncate", e.link && "italic")}>{e.name}</span>
          {change ? (
            <span
              className={cn("shrink-0 font-semibold", TONE[change.kind])}
              aria-label={t(`files.kind.${change.kind}`)}
              title={t(`files.kind.${change.kind}`)}
            >
              {LETTER[change.kind]}
            </span>
          ) : (
            e.dir &&
            ctx.dirty.has(rel) && (
              <span className="size-1.5 shrink-0 rounded-full bg-warn" aria-label={t("tree.hasChanges")} />
            )
          )}
        </button>
      </PathMenu>
      {e.dir && isOpen && <Dir ctx={ctx} rel={rel} depth={depth + 1} />}
    </li>
  );
}
