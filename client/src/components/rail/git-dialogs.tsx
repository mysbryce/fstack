import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { GitBranchPlus, GitMerge, Pencil, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import type { GitBranch as Branch, GitOp, GitOverview } from "@shared/types";
import { cn } from "@/lib/utils";

export function BranchesDialog({
  o,
  act,
  run,
  pending,
  error,
  onClose,
}: {
  o: GitOverview;
  act: (op: GitOp) => void;
  run: (op: GitOp) => Promise<void>;
  pending: boolean;
  error: Error | null;
  onClose: () => void;
}) {
  const t = useT();
  const [name, setName] = useState("");
  const local = o.branches.filter((b) => !b.remote);
  const remote = o.branches.filter((b) => b.remote);
  const row = (b: Branch) => (
    <li key={b.name} className="flex items-center gap-2 rounded-lg px-2 py-1.5 hover:bg-accent">
      <span className={cn("min-w-0 flex-1", b.current && "font-semibold")}>
        <span className="block truncate font-mono text-xs">
          {b.current && "● "}
          {b.name}
          {b.gone && <span className="ml-1.5 font-sans text-muted-foreground">{t("git.gone")}</span>}
          {(b.ahead || b.behind) && (
            <span className="ml-1.5 font-sans text-muted-foreground tabular-nums">
              {b.behind ? `↓${b.behind}` : ""} {b.ahead ? `↑${b.ahead}` : ""}
            </span>
          )}
        </span>
        <span className="block truncate text-[0.6875rem] text-muted-foreground">{b.subject}</span>
      </span>
      {!b.current && (
        <>
          <Button
            size="xs"
            variant="outline"
            className="rounded-full"
            disabled={pending}
            onClick={() => act({ op: "switch", branch: b.name })}
          >
            {t("git.switch")}
          </Button>
          <Button
            size="icon"
            variant="ghost"
            className="size-7"
            aria-label={t("git.merge", { branch: b.name, into: o.branch ?? "HEAD" })}
            title={t("git.merge", { branch: b.name, into: o.branch ?? "HEAD" })}
            disabled={pending}
            onClick={() =>
              confirm(t("git.mergeConfirm", { branch: b.name, into: o.branch ?? "HEAD" })) &&
              act({ op: "merge", branch: b.name })
            }
          >
            <GitMerge className="size-3.5" />
          </Button>
        </>
      )}
      {!b.remote && (
        <Button
          size="icon"
          variant="ghost"
          className="size-7"
          aria-label={t("git.rename")}
          title={t("git.rename")}
          disabled={pending}
          onClick={() => {
            const to = prompt(t("git.renamePrompt", { name: b.name }), b.name);
            if (to && to !== b.name) act({ op: "renameBranch", branch: b.name, name: to });
          }}
        >
          <Pencil className="size-3.5" />
        </Button>
      )}
      {!b.remote && !b.current && (
        <Button
          size="icon"
          variant="ghost"
          className="size-7"
          aria-label={t("git.deleteBranch")}
          title={t("git.deleteBranch")}
          disabled={pending}
          onClick={() => {
            if (!confirm(t("git.deleteConfirm", { name: b.name }))) return;
            // Git refuses a branch with unmerged work and names -D; deleting it anyway is a second, explicit choice.
            run({ op: "deleteBranch", branch: b.name }).catch((e: Error) => {
              if (/branch -D/.test(e.message) && confirm(t("git.deleteForce", { name: b.name })))
                act({ op: "deleteBranch", branch: b.name, force: true });
            });
          }}
        >
          <Trash2 className="size-3.5" />
        </Button>
      )}
    </li>
  );
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[85dvh] grid-rows-[auto_auto_minmax(0,1fr)] sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t("git.branches")}</DialogTitle>
          <DialogDescription>{t("git.branchesDesc")}</DialogDescription>
        </DialogHeader>
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (!name.trim()) return;
            act({ op: "branch", name: name.trim(), switch: true });
            setName("");
          }}
        >
          <Input
            aria-label={t("git.newBranch")}
            placeholder={t("git.newBranchPh")}
            value={name}
            onChange={(e) => setName(e.target.value)}
            className="font-mono text-xs"
          />
          <Button type="submit" size="sm" className="shrink-0 rounded-full" disabled={pending || !name.trim()}>
            <GitBranchPlus /> {t("git.newBranch")}
          </Button>
        </form>
        <div className="min-h-0 overflow-y-auto">
          {error && (
            <p role="alert" className="mb-2 rounded-lg bg-muted px-3 py-2 text-xs whitespace-pre-wrap">
              {error.message}
            </p>
          )}
          <h3 className="px-2 pb-1 text-xs font-medium text-muted-foreground">{t("git.local")}</h3>
          <ul className="grid">{local.map(row)}</ul>
          {remote.length > 0 && (
            <>
              <h3 className="px-2 pt-3 pb-1 text-xs font-medium text-muted-foreground">{t("git.remote")}</h3>
              <ul className="grid">{remote.map(row)}</ul>
            </>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}

/** A commit's or a stash's patch, with each file's header set apart. */
export function ShowDialog({
  workspaceId,
  rev,
  title,
  onClose,
}: {
  workspaceId: string;
  rev: string;
  title: string;
  onClose: () => void;
}) {
  const t = useT();
  const { data, error, isPending } = useQuery({
    queryKey: ["show", workspaceId, rev],
    queryFn: () => api.gitShow(workspaceId, rev),
  });
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[85dvh] grid-rows-[auto_minmax(0,1fr)] sm:max-w-4xl">
        <DialogHeader>
          <DialogTitle className="truncate">{title}</DialogTitle>
          <DialogDescription className="font-mono">{rev}</DialogDescription>
        </DialogHeader>
        <div className="min-h-0 overflow-auto rounded-lg border bg-background">
          {isPending && <p className="p-3 text-xs text-muted-foreground">{t("files.loading")}</p>}
          {error && <p className="p-3 text-xs">{error.message}</p>}
          {data && (
            <pre className="py-2 font-mono text-[0.6875rem] leading-relaxed">
              {data.text.split("\n").map((l, i) => (
                <div
                  key={i}
                  className={cn(
                    "px-3 whitespace-pre",
                    l.startsWith("diff --git") && "mt-2 border-t pt-2 font-semibold",
                    l.startsWith("+") && !l.startsWith("+++") && "bg-foreground/10",
                    l.startsWith("-") &&
                      !l.startsWith("---") &&
                      "text-muted-foreground line-through decoration-foreground/30",
                    l.startsWith("@@") && "text-muted-foreground",
                  )}
                >
                  {l || " "}
                </div>
              ))}
            </pre>
          )}
          {data?.truncated && <p className="px-3 pb-2 text-xs text-muted-foreground">{t("files.truncated")}</p>}
        </div>
      </DialogContent>
    </Dialog>
  );
}
