import { useState } from "react";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUp, Folder, FolderOpen, House } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";

const join = (dir: string, name: string) => {
  const sep = dir.includes("\\") ? "\\" : "/";
  return dir.endsWith(sep) ? dir + name : dir + sep + name;
};

/** A button that opens a folder browser on this computer, for people who would rather click than paste a path. */
export function FolderPicker({ value, onPick }: { value: string; onPick: (path: string) => void }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button type="button" variant="outline" className="shrink-0" onClick={() => setOpen(true)}>
        <FolderOpen /> {t("folder.browse")}
      </Button>
      {open && (
        <FolderDialog
          start={value}
          onClose={() => setOpen(false)}
          onPick={(p) => {
            onPick(p);
            setOpen(false);
          }}
        />
      )}
    </>
  );
}

function FolderDialog({
  start,
  onClose,
  onPick,
}: {
  start: string;
  onClose: () => void;
  onPick: (path: string) => void;
}) {
  const t = useT();
  const [dir, setDir] = useState(start);
  const [draft, setDraft] = useState<string | null>(null);
  const { data, error, isFetching } = useQuery({
    queryKey: ["folders", dir],
    // A start path that no longer opens (a typo, a deleted folder) falls back to the home folder.
    queryFn: () => api.folders(dir).catch((e: Error) => (dir && dir === start ? api.folders("") : Promise.reject(e))),
    placeholderData: keepPreviousData,
    retry: false,
  });
  const queryClient = useQueryClient();
  const [failed, setFailed] = useState("");
  // Only a folder that opens is moved to: a typed path that does not leaves the last one on screen, with the error.
  const go = (p: string) => {
    setFailed("");
    queryClient.fetchQuery({ queryKey: ["folders", p], queryFn: () => api.folders(p) }).then(
      () => {
        setDraft(null);
        setDir(p);
      },
      (e: Error) => setFailed(e.message),
    );
  };
  const here = data?.path ?? "";
  const root = data?.roots.find((r) => here.toLowerCase().startsWith(r.toLowerCase())) ?? "";
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-h-[85dvh] grid-cols-[minmax(0,1fr)] grid-rows-[auto_auto_minmax(0,1fr)_auto] sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t("folder.title")}</DialogTitle>
          <DialogDescription>{t("folder.desc")}</DialogDescription>
        </DialogHeader>
        <div className="flex gap-1.5">
          {data && data.roots.length > 1 && (
            <Select value={root} onValueChange={go}>
              <SelectTrigger aria-label={t("folder.drive")} className="w-20 shrink-0 font-mono text-xs">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {data.roots.map((r) => (
                  <SelectItem key={r} value={r} className="font-mono text-xs">
                    {r}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
          <Button
            type="button"
            variant="outline"
            size="icon"
            className="shrink-0"
            aria-label={t("folder.up")}
            title={t("folder.up")}
            disabled={!data?.parent}
            onClick={() => data?.parent && go(data.parent)}
          >
            <ArrowUp />
          </Button>
          <Button
            type="button"
            variant="outline"
            size="icon"
            className="shrink-0"
            aria-label={t("folder.home")}
            title={t("folder.home")}
            disabled={!data}
            onClick={() => data && go(data.home)}
          >
            <House />
          </Button>
          <Input
            aria-label={t("folder.path")}
            value={draft ?? here}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              e.preventDefault();
              if (draft !== null) go(draft.trim().replace(/^"(.*)"$/, "$1"));
            }}
            className="font-mono text-xs"
          />
        </div>
        <div className="min-h-48 overflow-y-auto rounded-lg border" aria-busy={isFetching}>
          {(failed || error) && (
            <p role="alert" className="border-b px-3 py-2 text-xs">
              {failed || error?.message}
            </p>
          )}
          {data && (
            <ul aria-label={here} className="grid p-1">
              {data.dirs.map((name) => (
                <li key={name}>
                  <button
                    type="button"
                    onClick={() => go(join(here, name))}
                    className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring"
                  >
                    <Folder className="size-4 shrink-0 text-muted-foreground" />
                    <span className="truncate">{name}</span>
                  </button>
                </li>
              ))}
              {!data.dirs.length && <li className="px-2 py-1.5 text-xs text-muted-foreground">{t("folder.empty")}</li>}
              {data.truncated && <li className="px-2 py-1.5 text-xs text-muted-foreground">{t("tree.truncated")}</li>}
            </ul>
          )}
        </div>
        <DialogFooter className="items-center gap-2 sm:justify-between">
          <p className="min-w-0 truncate font-mono text-xs text-muted-foreground" title={here}>
            {here}
          </p>
          <Button type="button" className="shrink-0 rounded-full" disabled={!data} onClick={() => onPick(here)}>
            {t("folder.use")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
