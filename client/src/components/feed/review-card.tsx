import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { ShieldCheck } from "lucide-react";
import { AgentMark } from "@/components/common/agent-mark";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { api } from "@/lib/api";
import { useT } from "@/lib/prefs";
import { AGENTS, type AgentKind, type Review } from "@shared/types";

/** The orchestrator's held batch: every dispatch with what will run, plus plan and shared-context changes. */
export function ReviewCard({ workspaceId, review }: { workspaceId: string; review: Review }) {
  const t = useT();
  const [why, setWhy] = useState("");
  const decide = useMutation({
    mutationFn: (approve: boolean) => api.review(workspaceId, review.id, approve, approve ? "" : why),
    onSuccess: () => setWhy(""),
  });
  return (
    <section aria-labelledby="review-title" className="px-6 pt-3">
      <div className="mx-auto grid max-h-[45vh] max-w-3xl gap-3 overflow-y-auto rounded-2xl border border-foreground/40 bg-surface p-4">
        <header className="flex items-start gap-2.5">
          <ShieldCheck className="mt-0.5 size-4 shrink-0" />
          <div>
            <h2 id="review-title" className="text-sm font-semibold">
              {t("review.title")}
            </h2>
            <p className="text-xs text-muted-foreground">{t("review.desc")}</p>
          </div>
        </header>
        {review.dispatches.map((d, i) => (
          <article key={i} className="grid gap-1.5 rounded-xl border bg-background p-3">
            <p className="flex flex-wrap items-center gap-1.5 text-xs">
              {AGENTS.includes(d.effective.agent as AgentKind) && (
                <AgentMark agent={d.effective.agent as AgentKind} className="size-3.5" />
              )}
              <span className="font-medium">{t("review.to", { name: d.to })}</span>
              <span className="font-mono text-muted-foreground">
                {[
                  d.effective.agent,
                  d.effective.model || t("usage.defaultModel"),
                  d.effective.effort || t("usage.defaultEffort"),
                ].join(" · ")}
              </span>
              {d.effective.isNew && (
                <span className="rounded-full border px-1.5 text-[0.6875rem]">{t("review.new")}</span>
              )}
              <span className="rounded-full border px-1.5 text-[0.6875rem] text-muted-foreground">
                {t(d.effective.shared ? "review.sees" : "review.noShared")}
              </span>
            </p>
            <p className="text-sm break-words whitespace-pre-wrap">{d.body}</p>
          </article>
        ))}
        {review.plan && (
          <article className="grid gap-1 rounded-xl border bg-background p-3 text-sm">
            <h3 className="text-xs font-medium">{t("review.plan")}</h3>
            {review.plan.goal !== undefined && <p>{t("review.planGoal", { goal: review.plan.goal })}</p>}
            <ul className="list-disc pl-5">
              {review.plan.items.map((it, i) => (
                <li key={i}>
                  {it.owner && <span className="font-mono text-xs">@{it.owner} </span>}
                  {it.title}
                </li>
              ))}
            </ul>
          </article>
        )}
        {review.shared !== undefined && (
          <article className="grid gap-1 rounded-xl border bg-background p-3 text-sm">
            <h3 className="text-xs font-medium">{review.shared ? t("review.shared") : t("review.sharedCleared")}</h3>
            {review.shared && <p className="whitespace-pre-wrap">{review.shared}</p>}
          </article>
        )}
        <Textarea
          aria-label={t("review.notePh")}
          rows={2}
          value={why}
          onChange={(e) => setWhy(e.target.value)}
          placeholder={t("review.notePh")}
          className="min-h-0 resize-none bg-background text-sm"
        />
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            variant="outline"
            size="sm"
            className="rounded-full"
            disabled={decide.isPending}
            onClick={() => decide.mutate(false)}
          >
            {t("review.reject")}
          </Button>
          <Button size="sm" className="rounded-full" disabled={decide.isPending} onClick={() => decide.mutate(true)}>
            {t("review.approve")}
          </Button>
        </div>
        {decide.error && (
          <p role="alert" className="text-xs">
            {decide.error.message}
          </p>
        )}
      </div>
    </section>
  );
}
