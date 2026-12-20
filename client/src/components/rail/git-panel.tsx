import { useRef, useState, type ComponentProps, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowDown,
  ArrowUp,
  Archive,
  ChevronRight,
  Copy,
  GitBranch,
  GitBranchPlus,
  GitMerge,
  MessageSquarePlus,
  RefreshCw,
  Trash2,
  Undo2,
} from "lucide-react";
import { ChangesPanel, useChanges } from "@/components/rail/changes-panel";
import { BranchesDialog, ShowDialog } from "@/components/rail/git-dialogs";
import { keepComposerFocus, promptPath } from "@/components/rail/path-menu";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { Textarea } from "@/components/ui/textarea";
import { api } from "@/lib/api";
import { useFormat, useT } from "@/lib/prefs";
import type { GitOp } from "@shared/types";
import { cn } from "@/lib/utils";

/** The Git tab: branch and sync on top, then the commit box, the changed files, stashes and history. */
export function GitPanel({
  workspaceId,
  cwd,
  lastTurn,
  changes,
  onInsert,
}: {
  workspaceId: string;
  cwd: string;
  lastTurn: number;
  changes: ReturnType<typeof useChanges>;
  onInsert: (s: string) => void;
}) {
  const t = useT();
  const queryClient = useQueryClient();
  const git = useQuery({
    queryKey: ["git", workspaceId, cwd, lastTurn],
    queryFn: () => api.git(workspaceId),
    placeholderData: (prev, q) => (q?.queryKey[2] === cwd ? prev : undefined),
  });
  const [message, setMessage] = useState("");
  const [amend, setAmend] = useState(false);
  const [branches, setBranches] = useState(false);
  const [showing, setShowing] = useState<{ rev: string; title: string } | null>(null);
  const inserted = useRef(false);
  const op = useMutation({
    mutationFn: (o: GitOp) => api.gitOp(workspaceId, o),
    onSuccess: (_, o) => {
      if (o.op === "commit") {
        setMessage("");
        setAmend(false);
      }
    },
    // Even a failed merge or pull can change the folder.
    onSettled: () =>
      Promise.all(
        ["git", "changes", "tree", "diff", "file"].map((k) =>
          queryClient.invalidateQueries({ queryKey: [k, workspaceId] }),
        ),
      ),
  });
  const act = (o: GitOp) => op.mutate(o);
  const o = git.data;
  const files = changes.data?.files ?? [];
  const staged = files.some((f) => f.staged);
  const conflicts = files.filter((f) => f.conflict).length;

  if (!o) return <p className="px-4 text-xs text-muted-foreground">{git.error?.message ?? t("files.loading")}</p>;
  if (o.state === "nogit") return <p className="px-4 text-sm text-muted-foreground">{t("files.nogit")}</p>;
  if (o.state === "norepo")
    return (
      <div className="grid grid-cols-1 gap-3 px-4">
        <p className="text-sm text-muted-foreground">{t("files.norepo")}</p>
        <Button
          size="sm"
          className="justify-self-start rounded-full"
          disabled={op.isPending}
          onClick={() => act({ op: "init" })}
        >
          {t("git.init")}
        </Button>
        {op.error && (
          <p role="alert" className="text-xs">
            {op.error.message}
          </p>
        )}
      </div>
    );

  const commit = () => act({ op: "commit", message, amend, all: !staged && !amend });
  return (
    <div className="grid grid-cols-1 gap-3 pb-4">
      <div className="flex items-center gap-1 px-3">
        <Button
          variant="outline"
          size="sm"
          className="min-w-0 flex-1 justify-start rounded-full"
          onClick={() => setBranches(true)}
          title={t("git.branches")}
        >
          <GitBranch />
          <span className="truncate">{o.branch ?? t("git.detached", { head: o.head })}</span>
          {(o.ahead > 0 || o.behind > 0) && (
            <span className="ml-auto text-xs text-muted-foreground tabular-nums">
              {o.behind > 0 && `↓${o.behind}`} {o.ahead > 0 && `↑${o.ahead}`}
            </span>
          )}
        </Button>
        <SyncButton
          label={t("git.fetch")}
          disabled={op.isPending || !o.remotes.length}
          onClick={() => act({ op: "fetch" })}
        >
          <RefreshCw className={cn(op.isPending && op.variables?.op === "fetch" && "animate-spin")} />
        </SyncButton>
        <SyncButton label={t("git.pull")} disabled={op.isPending || !o.upstream} onClick={() => act({ op: "pull" })}>
          <ArrowDown />
        </SyncButton>
        <SyncButton
          label={o.upstream ? t("git.push") : t("git.publish")}
          disabled={op.isPending || !o.remotes.length || !o.branch}
          onClick={() => act({ op: "push" })}
        >
          <ArrowUp />
        </SyncButton>
      </div>

      {op.error && (
        <p role="alert" className="mx-3 rounded-lg bg-muted px-3 py-2 text-xs whitespace-pre-wrap">
          {op.error.message}
        </p>
      )}

      {o.merging && (
        <div
          className={cn(
            "mx-3 flex items-center gap-2 rounded-lg border px-3 py-2 text-xs",
            conflicts ? "border-bad/40 bg-bad/10 text-bad" : "border-warn/40 bg-warn/10 text-warn",
          )}
        >
          <GitMerge className="size-4 shrink-0" />
          <span className="flex-1">{conflicts ? t("git.mergingConflicts", { n: conflicts }) : t("git.merging")}</span>
          <Button
            size="xs"
            variant="outline"
            className="rounded-full"
            disabled={op.isPending}
            onClick={() => confirm(t("git.abortConfirm")) && act({ op: "abortMerge" })}
          >
            {t("git.abortMerge")}
          </Button>
        </div>
      )}

      <form
        className="mx-3 grid grid-cols-1 gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          commit();
        }}
      >
        <Textarea
          aria-label={t("git.message")}
          placeholder={t("git.messagePh")}
          value={message}
          rows={2}
          onChange={(e) => setMessage(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              commit();
            }
          }}
          className="min-h-14 resize-y text-xs"
        />
        <div className="flex items-center gap-2">
          <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Checkbox checked={amend} onCheckedChange={(v) => setAmend(v === true)} disabled={!o.head} />
            {t("git.amend")}
          </label>
          <Button
            type="submit"
            size="sm"
            className="ml-auto rounded-full"
            disabled={op.isPending || (!amend && (!message.trim() || !files.length))}
            title={staged || amend ? undefined : t("git.commitAllHint")}
          >
            {staged || amend ? t("git.commit") : t("git.commitAll")}
          </Button>
        </div>
      </form>

      <ChangesPanel workspaceId={workspaceId} query={changes} actions={{ cwd, onInsert, act, pending: op.isPending }} />

      <Section title={t("git.stashes")} count={o.stashes.length} open={false}>
        <div className="grid grid-cols-1 gap-1.5 px-3">
          <Button
            variant="outline"
            size="xs"
            className="justify-self-start rounded-full"
            disabled={op.isPending || !files.length}
            onClick={() => {
              const m = prompt(t("git.stashPrompt"));
              if (m !== null) act({ op: "stash", message: m });
            }}
          >
            <Archive /> {t("git.stash")}
          </Button>
          {o.stashes.map((s) => (
            <div key={s.ref} className="flex items-center gap-1 rounded-lg border bg-background px-2 py-1 text-xs">
              <button
                type="button"
                className="min-w-0 flex-1 truncate text-left hover:underline"
                title={s.subject}
                onClick={() => setShowing({ rev: s.ref, title: s.subject })}
              >
                {s.subject}
              </button>
              <Button
                variant="ghost"
                size="xs"
                disabled={op.isPending}
                onClick={() => act({ op: "stashPop", ref: s.ref })}
              >
                {t("git.stashPop")}
              </Button>
              <Button
                variant="ghost"
                size="xs"
                disabled={op.isPending}
                onClick={() => act({ op: "stashApply", ref: s.ref })}
              >
                {t("git.stashApply")}
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="size-6"
                aria-label={t("git.stashDrop")}
                title={t("git.stashDrop")}
                disabled={op.isPending}
                onClick={() => confirm(t("git.stashDropConfirm")) && act({ op: "stashDrop", ref: s.ref })}
              >
                <Trash2 className="size-3.5" />
              </Button>
            </div>
          ))}
        </div>
      </Section>

      <Section title={t("git.history")} count={o.log.length} open>
        <ul className="grid grid-cols-1 gap-0.5 px-3">
          {o.log.map((c) => (
            <li key={c.sha}>
              <ContextMenu>
                <ContextMenuTrigger asChild>
                  <button
                    type="button"
                    onClick={() => setShowing({ rev: c.sha, title: c.subject })}
                    className="grid grid-cols-1 w-full gap-0.5 rounded-md px-2 py-1.5 text-left text-xs hover:bg-accent data-[state=open]:bg-accent"
                  >
                    <span className="truncate font-medium">{c.subject}</span>
                    <CommitMeta short={c.short} author={c.author} at={c.at} refs={c.refs} />
                  </button>
                </ContextMenuTrigger>
                <ContextMenuContent onCloseAutoFocus={(e) => keepComposerFocus(e, inserted)}>
                  <ContextMenuLabel>{c.short}</ContextMenuLabel>
                  <ContextMenuItem
                    onSelect={() => {
                      inserted.current = true;
                      onInsert(promptPath(c.short));
                    }}
                  >
                    <MessageSquarePlus /> {t("git.insertCommit")}
                  </ContextMenuItem>
                  <ContextMenuItem onSelect={() => void navigator.clipboard?.writeText(c.sha)}>
                    <Copy /> {t("git.copySha")}
                  </ContextMenuItem>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    onSelect={() => {
                      const name = prompt(t("git.branchHerePrompt", { sha: c.short }));
                      if (name) act({ op: "branch", name, from: c.sha, switch: true });
                    }}
                  >
                    <GitBranchPlus /> {t("git.branchHere")}
                  </ContextMenuItem>
                  <ContextMenuItem
                    variant="destructive"
                    onSelect={() =>
                      confirm(t("git.revertConfirm", { subject: c.subject })) && act({ op: "revert", sha: c.sha })
                    }
                  >
                    <Undo2 /> {t("git.revert")}
                  </ContextMenuItem>
                </ContextMenuContent>
              </ContextMenu>
            </li>
          ))}
          {!o.log.length && <li className="px-2 text-xs text-muted-foreground">{t("git.noCommits")}</li>}
        </ul>
      </Section>

      {branches && (
        <BranchesDialog
          o={o}
          act={act}
          run={op.mutateAsync}
          pending={op.isPending}
          error={op.error}
          onClose={() => setBranches(false)}
        />
      )}
      {showing && <ShowDialog workspaceId={workspaceId} {...showing} onClose={() => setShowing(null)} />}
    </div>
  );
}

function SyncButton({ label, ...props }: ComponentProps<typeof Button> & { label: string }) {
  return (
    <Button
      variant="ghost"
      size="icon"
      className="size-8 shrink-0 rounded-full"
      aria-label={label}
      title={label}
      {...props}
    />
  );
}

function Section({
  title,
  count,
  open,
  children,
}: {
  title: string;
  count: number;
  open: boolean;
  children: ReactNode;
}) {
  return (
    <details open={open} className="group grid grid-cols-1 gap-1.5">
      <summary className="flex cursor-pointer items-center gap-1.5 px-4 text-xs font-medium text-muted-foreground select-none hover:text-foreground [&::-webkit-details-marker]:hidden">
        <ChevronRight className="size-3 transition-transform group-open:rotate-90" />
        {title} <span className="tabular-nums">{count}</span>
      </summary>
      <div className="pt-1.5">{children}</div>
    </details>
  );
}

function CommitMeta({ short, author, at, refs }: { short: string; author: string; at: number; refs?: string }) {
  const { date } = useFormat();
  return (
    <span className="flex min-w-0 gap-1.5 text-[0.6875rem] text-muted-foreground">
      <span className="shrink-0 font-mono">{short}</span>
      <span className="truncate">
        {author} · {date.format(at)}
      </span>
      {refs && <span className="ml-auto shrink-0 truncate font-mono">{refs.replace(/^HEAD -> /, "")}</span>}
    </span>
  );
}
