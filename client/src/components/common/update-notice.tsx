import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, CircleArrowUp, Loader2, X } from "lucide-react";
import { Md } from "@/components/common/markdown";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { api } from "@/lib/api";
import { setPrefs, usePrefs, useT } from "@/lib/prefs";
import { cn } from "@/lib/utils";
import { UPDATE_PHASES, type UpdateInfo, type UpdatePhase } from "@shared/types";

const DAY = 24 * 3_600_000;
/** How long the page waits for the restarted server before it gives up. */
const RESTART_WAIT = 120_000;

/** The steps of a running update: done ones ticked, the current one spinning. */
function UpdateRun({ info, onClose }: { info: UpdateInfo; onClose: () => void }) {
  const t = useT();
  const queryClient = useQueryClient();
  const [lost, setLost] = useState(false);
  const apply = useMutation({ mutationFn: api.applyUpdate });
  const version = info.latest ?? "";
  // The server reports the step it is on; once it answered the request, only the restart is left.
  const polling = apply.isPending || apply.isSuccess;
  const progress = useQuery({
    queryKey: ["update", "progress"],
    queryFn: api.checkUpdate,
    enabled: polling,
    refetchInterval: 1000,
    retry: false,
    gcTime: 0,
  });
  const phase: UpdatePhase = apply.isSuccess ? "restart" : (progress.data?.phase ?? "fetch");

  // The page asks again until the server answers with the new version, then loads that version's page.
  useEffect(() => {
    if (apply.isSuccess && progress.data?.current === apply.data.version) location.reload();
  }, [apply.isSuccess, apply.data, progress.data]);
  useEffect(() => {
    if (!apply.isSuccess) return;
    const timer = setTimeout(() => setLost(true), RESTART_WAIT);
    return () => clearTimeout(timer);
  }, [apply.isSuccess]);
  // Started from here, a tick late: development mounts twice, and the first mount's start is cancelled.
  const start = apply.mutate;
  useEffect(() => {
    const timer = setTimeout(() => start(), 0);
    return () => clearTimeout(timer);
  }, [start]);

  const failed = apply.isError || lost;
  const close = () => {
    void queryClient.invalidateQueries({ queryKey: ["update"] });
    onClose();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && failed && close()}>
      <DialogContent
        showCloseButton={false}
        aria-describedby={undefined}
        onEscapeKeyDown={(e) => !failed && e.preventDefault()}
        onInteractOutside={(e) => e.preventDefault()}
      >
        <DialogHeader>
          <DialogTitle className="text-lg">{failed ? t("update.failed") : t("update.title", { version })}</DialogTitle>
        </DialogHeader>
        {failed ? (
          <>
            <p className="text-sm leading-relaxed break-words whitespace-pre-line text-bad">
              {lost ? t("update.lost") : apply.error?.message}
            </p>
            <Button variant="outline" className="w-fit justify-self-end rounded-full" onClick={close}>
              {t("update.close")}
            </Button>
          </>
        ) : (
          <>
            <ol className="grid gap-2">
              {UPDATE_PHASES.map((p, i) => {
                const at = UPDATE_PHASES.indexOf(phase);
                return (
                  <li
                    key={p}
                    aria-current={p === phase ? "step" : undefined}
                    className={cn("flex items-center gap-2.5 text-sm", i > at && "text-muted-foreground")}
                  >
                    {i < at ? (
                      <Check className="size-4" />
                    ) : i === at ? (
                      <Loader2 className="size-4 animate-spin" />
                    ) : (
                      <span className="grid size-4 place-items-center" aria-hidden>
                        <span className="size-1.5 rounded-full bg-current opacity-50" />
                      </span>
                    )}
                    {t(`update.phase.${p}`, { version })}
                  </li>
                );
              })}
            </ol>
            <p className="text-xs leading-relaxed text-muted-foreground">{t("update.keepOpen")}</p>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}

function Notes({ info, onClose }: { info: UpdateInfo; onClose: () => void }) {
  const t = useT();
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent aria-describedby={undefined} className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle className="text-lg">{t("update.notesTitle", { version: info.latest ?? "" })}</DialogTitle>
        </DialogHeader>
        <div className="max-h-[60vh] overflow-y-auto pr-1">
          {info.notes.trim() ? (
            <Md text={info.notes} />
          ) : (
            <p className="text-sm text-muted-foreground">{t("update.notesEmpty")}</p>
          )}
        </div>
        <a
          href={info.url}
          target="_blank"
          rel="noreferrer"
          className="w-fit text-sm underline underline-offset-4 hover:text-muted-foreground"
        >
          {t("update.release")}
        </a>
      </DialogContent>
    </Dialog>
  );
}

/** A slim bar at the top of the page when a newer fstack release is out. Asks the server only while the pref is on. */
export function UpdateNotice() {
  const t = useT();
  const { updates, dismissedUpdate } = usePrefs();
  const [notes, setNotes] = useState(false);
  const [running, setRunning] = useState(false);
  // A failed check is silent: the server answers with no release, and the query never retries.
  const { data: info } = useQuery({
    queryKey: ["update"],
    queryFn: api.checkUpdate,
    enabled: updates,
    refetchInterval: DAY,
    refetchIntervalInBackground: true,
    staleTime: DAY,
    retry: false,
  });
  const show = updates && info?.available && info.latest && info.latest !== dismissedUpdate;
  return (
    <>
      {show && (
        <div role="status" className="flex shrink-0 items-center gap-3 border-b bg-muted px-4 py-1.5 text-sm">
          <CircleArrowUp className="size-4 shrink-0" aria-hidden />
          <span className="shrink-0 font-medium">{t("update.out", { version: info.latest! })}</span>
          <Button variant="link" size="sm" className="shrink-0 px-1" onClick={() => setNotes(true)}>
            {t("update.notes")}
          </Button>
          {info.canUpdate ? (
            <Button size="sm" className="shrink-0 rounded-full px-3" onClick={() => setRunning(true)}>
              {t("update.go")}
            </Button>
          ) : (
            <span className="min-w-0 truncate text-xs text-muted-foreground" title={info.reason}>
              {info.reason}
            </span>
          )}
          <Button
            variant="ghost"
            size="icon-sm"
            className="ml-auto shrink-0"
            aria-label={t("update.dismiss", { version: info.latest! })}
            onClick={() => setPrefs({ dismissedUpdate: info.latest! })}
          >
            <X />
          </Button>
        </div>
      )}
      {notes && info && <Notes info={info} onClose={() => setNotes(false)} />}
      {running && info && <UpdateRun info={info} onClose={() => setRunning(false)} />}
    </>
  );
}
