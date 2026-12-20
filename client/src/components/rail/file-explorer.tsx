import { useMemo, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { all, createLowlight } from "lowlight";
import { ChevronRight, Eye, File, FileImage, Folder, FolderOpen, MessageSquarePlus, RefreshCw } from "lucide-react";
import { LETTER, TONE } from "@/components/rail/changes-panel";
import { keepComposerFocus, PathMenu, promptPath } from "@/components/rail/path-menu";
import { Button } from "@/components/ui/button";
import { ContextMenuItem } from "@/components/ui/context-menu";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { api } from "@/lib/api";
import { useFormat, useT } from "@/lib/prefs";
import type { FileChange, FileEntry } from "@shared/types";
import { cn } from "@/lib/utils";

const IMAGE = /\.(png|jpe?g|gif|webp|avif|bmp|ico|svg)$/i;
const lowlight = createLowlight(all);

/** A file's grammar by extension, then by whole name (Dockerfile, Makefile); none for kinds highlight.js lacks. */
function grammar(file: string): string | undefined {
  const name = (file.split("/").at(-1) ?? "").toLowerCase();
  return [name.split(".").at(-1), name].find((x) => x && lowlight.registered(x));
}

type Hast = ReturnType<typeof lowlight.highlight>["children"][number];
/** lowlight's tree holds only spans with classes and text. */
function render(nodes: readonly Hast[]): ReactNode[] {
  return nodes.map((n, i) =>
    n.type === "text" ? (
      n.value
    ) : n.type === "element" ? (
      <span key={i} className={n.properties.className?.join(" ")}>
        {render(n.children)}
      </span>
    ) : null,
  );
}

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
  const [viewing, setViewing] = useState<string | null>(null);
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
    onView: setViewing,
  };
  return (
    <div className="grid grid-cols-1 gap-2 px-3 pb-4">
      <div className="flex items-center gap-1 px-1 text-xs text-muted-foreground">
        <span className="min-w-0 flex-1 truncate">{t("tree.hint")}</span>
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
      {viewing !== null && (
        <FilePreview
          workspaceId={workspaceId}
          file={viewing}
          at={lastTurn}
          onInsert={onInsert}
          onClose={() => setViewing(null)}
        />
      )}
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
  const Icon = e.dir ? (isOpen ? FolderOpen : Folder) : IMAGE.test(e.name) ? FileImage : File;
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
          onClick={() => (e.dir ? ctx.toggle(rel) : ctx.onView(rel))}
          title={rel}
          style={{ paddingLeft: `${depth * 0.75 + 0.25}rem` }}
          className={cn(
            "flex w-full items-center gap-1.5 rounded-md py-1 pr-1.5 text-left outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring data-[state=open]:bg-accent",
            e.ignored && "text-muted-foreground/70",
          )}
        >
          <ChevronRight
            className={cn("size-3 shrink-0 text-muted-foreground", !e.dir && "invisible", isOpen && "rotate-90")}
          />
          <Icon className="size-3.5 shrink-0 text-muted-foreground" />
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

function FilePreview({
  workspaceId,
  file,
  at,
  onInsert,
  onClose,
}: {
  workspaceId: string;
  file: string;
  at: number;
  onInsert: (s: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const inserted = useRef(false);
  const { count } = useFormat();
  const { data, error, isPending } = useQuery({
    queryKey: ["file", workspaceId, file, at],
    queryFn: () => api.file(workspaceId, file),
  });
  const text = data?.text?.replace(/\n$/, "") ?? "";
  const lines = text.split("\n").length;
  const code = useMemo(() => {
    const lang = grammar(file);
    return lang ? render(lowlight.highlight(lang, text).children) : text;
  }, [file, text]);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-h-[85dvh] grid-rows-[auto_minmax(0,1fr)_auto] sm:max-w-4xl"
        onCloseAutoFocus={(e) => keepComposerFocus(e, inserted)}
      >
        <DialogHeader>
          <DialogTitle className="truncate font-mono text-sm">{file}</DialogTitle>
          <DialogDescription>
            {data ? t("tree.size", { size: count.format(data.size) }) : t("files.loading")}
          </DialogDescription>
        </DialogHeader>
        <div className="min-h-0 overflow-auto rounded-lg border bg-background">
          {isPending && <p className="p-3 text-xs text-muted-foreground">{t("files.loading")}</p>}
          {error && <p className="p-3 text-xs">{error.message}</p>}
          {data?.binary && <p className="p-3 text-xs text-muted-foreground">{t("files.binary")}</p>}
          {data?.image && (
            <img
              src={api.rawUrl(workspaceId, file, at)}
              alt={file}
              className="mx-auto max-h-[60dvh] max-w-full object-contain p-3"
            />
          )}
          {data?.text !== undefined && (
            <pre className="flex w-fit min-w-full py-2 font-mono text-[0.6875rem] leading-relaxed">
              <span aria-hidden className="w-12 shrink-0 pr-3 text-right text-muted-foreground select-none">
                {Array.from({ length: lines }, (_, i) => i + 1).join("\n")}
              </span>
              <code className="hljs pr-3">{code}</code>
            </pre>
          )}
          {data?.truncated && <p className="px-3 pb-2 text-xs text-muted-foreground">{t("files.truncated")}</p>}
        </div>
        <div className="flex justify-end">
          <Button
            size="sm"
            className="rounded-full"
            onClick={() => {
              inserted.current = true;
              onInsert(promptPath(file));
              onClose();
            }}
          >
            <MessageSquarePlus /> {t("path.insert")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
