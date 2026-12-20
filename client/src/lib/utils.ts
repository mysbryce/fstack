import type { TaskStatus, TurnStat } from "@shared/types";

export { cn } from "cn";

/** One color per outcome wherever it shows: done green, partial and blocked amber, failed red, in progress blue. A plain reply stays uncolored. */
export const OUTCOME_TONE: Partial<Record<TaskStatus | TurnStat["outcome"], string>> = {
  done: "text-ok",
  partial: "text-warn",
  blocked: "text-warn",
  retry: "text-warn",
  failed: "text-bad",
  error: "text-bad",
  doing: "text-info",
};
