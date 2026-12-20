import { useState } from "react";
import { AgentMark } from "@/components/common/agent-mark";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { useFormat, useT } from "@/lib/prefs";
import type { MessageKey } from "@shared/i18n";
import type { TurnStat } from "@shared/types";
import { cn } from "@/lib/utils";

const tokens = (s: TurnStat) => s.input + s.output;

export function useTurnText() {
  const t = useT();
  const { count } = useFormat();
  const secs = (ms: number) =>
    ms < 60_000
      ? t("usage.secs", { n: Math.round(ms / 1000) })
      : t("usage.mins", { m: Math.floor(ms / 60_000), s: Math.round((ms % 60_000) / 1000) });
  return {
    tokens: (s: TurnStat) => t("usage.tokens", { n: count.format(tokens(s)) }),
    detail: (s: TurnStat) =>
      t("usage.detail", {
        input: count.format(s.input),
        cached: count.format(s.cached),
        output: count.format(s.output),
      }),
    time: (s: TurnStat) => secs(s.ms),
    config: (s: TurnStat) => `${s.model || t("usage.defaultModel")} · ${s.effort || t("usage.defaultEffort")}`,
    outcome: (s: TurnStat) => t(`usage.outcome.${s.outcome}` as MessageKey),
  };
}

/** One line under a reply: what its turn used. */
export function TurnMeta({ stat }: { stat: TurnStat }) {
  const f = useTurnText();
  return (
    <span className="tabular-nums" title={f.detail(stat)}>
      {f.tokens(stat)} · {f.time(stat)} · {f.config(stat)} · {f.outcome(stat)}
    </span>
  );
}

type Sort = "tokens" | "ms" | "at";

/** Every recorded turn, most expensive first by default. */
export function UsageDialog({
  turns,
  open,
  onOpenChange,
}: {
  turns: TurnStat[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  const { time } = useFormat();
  const f = useTurnText();
  const [sort, setSort] = useState<Sort>("tokens");
  const rows = [...turns].sort((a, b) =>
    sort === "tokens" ? tokens(b) - tokens(a) : sort === "ms" ? b.ms - a.ms : b.at - a.at,
  );
  const head = (key: Sort, label: string) => (
    <th scope="col" aria-sort={sort === key ? "descending" : "none"} className="px-2 py-2 text-right font-medium">
      <button
        type="button"
        onClick={() => setSort(key)}
        className={cn("hover:text-foreground", sort === key && "text-foreground underline underline-offset-4")}
      >
        {label}
      </button>
    </th>
  );
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle className="text-lg">{t("usage.title")}</DialogTitle>
          <DialogDescription>{t("usage.desc", { n: turns.length })}</DialogDescription>
        </DialogHeader>
        {rows.length === 0 ? (
          <p className="py-6 text-center text-sm text-muted-foreground">{t("usage.empty")}</p>
        ) : (
          <div className="max-h-[60vh] overflow-auto">
            <table className="w-full text-sm">
              <thead className="sticky top-0 bg-background text-xs text-muted-foreground">
                <tr className="border-b">
                  <th scope="col" className="px-2 py-2 text-left font-medium">
                    {t("usage.session")}
                  </th>
                  <th scope="col" className="px-2 py-2 text-left font-medium">
                    {t("usage.config")}
                  </th>
                  {head("tokens", t("usage.colTokens"))}
                  {head("ms", t("usage.colTime"))}
                  <th scope="col" className="px-2 py-2 text-left font-medium">
                    {t("usage.colOutcome")}
                  </th>
                  {head("at", t("usage.colAt"))}
                </tr>
              </thead>
              <tbody>
                {rows.map((s, i) => (
                  <tr key={`${s.at}-${s.session}-${i}`} className="border-b last:border-0">
                    <td className="px-2 py-2">
                      <span className="inline-flex items-center gap-1.5">
                        <AgentMark agent={s.agent} className="size-3.5" />
                        {s.session}
                      </span>
                    </td>
                    <td className="px-2 py-2 font-mono text-xs text-muted-foreground">{f.config(s)}</td>
                    <td className="px-2 py-2 text-right tabular-nums" title={f.detail(s)}>
                      {f.tokens(s)}
                    </td>
                    <td className="px-2 py-2 text-right tabular-nums">{f.time(s)}</td>
                    <td
                      className={cn("px-2 py-2", ["error", "failed", "blocked"].includes(s.outcome) && "font-semibold")}
                    >
                      {f.outcome(s)}
                    </td>
                    <td className="px-2 py-2 text-right text-muted-foreground tabular-nums">{time.format(s.at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
