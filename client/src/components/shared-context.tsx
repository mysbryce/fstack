import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { Pencil } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Textarea } from "@/components/ui/textarea";
import { api } from "@/lib/api";
import { useFormat, useT } from "@/lib/prefs";
import type { SharedContext } from "@shared/types";

/** The workspace's shared context: what every session that can see it agrees on. */
export function SharedPanel({ workspaceId, shared }: { workspaceId: string; shared: SharedContext }) {
  const t = useT();
  const { time } = useFormat();
  const [draft, setDraft] = useState<string | null>(null);
  const save = useMutation({
    mutationFn: (text: string) => api.setShared(workspaceId, text),
    onSuccess: () => setDraft(null),
  });

  return (
    <section aria-labelledby="shared-title" className="shrink-0 border-t px-5 py-4">
      <div className="flex items-center gap-2">
        <h2 id="shared-title" className="text-sm font-semibold">
          {t("shared.title")}
        </h2>
        {shared.rev > 0 && (
          <span className="min-w-0 truncate text-xs text-muted-foreground">
            {t("shared.meta", {
              rev: shared.rev,
              by: shared.by === "user" ? t("common.you") : shared.by,
              time: time.format(shared.at),
            })}
          </span>
        )}
        <Button
          variant="ghost"
          size="icon-sm"
          className="ml-auto rounded-full"
          aria-label={t("shared.edit")}
          title={t("shared.edit")}
          onClick={() => setDraft(shared.text)}
        >
          <Pencil />
        </Button>
      </div>
      <p className="mt-1.5 line-clamp-5 text-xs whitespace-pre-wrap text-muted-foreground">
        {shared.text || t("shared.empty")}
      </p>

      <Dialog open={draft !== null} onOpenChange={(open) => !open && setDraft(null)}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle className="text-lg">{t("shared.title")}</DialogTitle>
            <DialogDescription>{t("shared.desc")}</DialogDescription>
          </DialogHeader>
          <form
            id="shared-form"
            onSubmit={(e) => {
              e.preventDefault();
              if (draft !== null) save.mutate(draft);
            }}
          >
            <Textarea
              aria-label={t("shared.title")}
              rows={14}
              value={draft ?? ""}
              onChange={(e) => setDraft(e.target.value)}
              className="font-mono text-xs"
              placeholder={t("shared.placeholder")}
            />
          </form>
          {save.error && <p className="rounded-xl bg-muted px-3 py-2 text-sm">{save.error.message}</p>}
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={() => setDraft(null)}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" form="shared-form" disabled={save.isPending || draft === shared.text}>
              {t("common.save")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}
