import type { FailureKind } from "../../shared/types.ts";

/** Stands for "until the user changes something": a config that cannot work as set. */
export const FOREVER = 8.64e15;

// Order matters: a quota message often also says "try again", and a bad model name is not a network fault.
const QUOTA_RE =
  /usage limit|hit your (usage )?limit|limit reached|limit exceeded|quota|resource_exhausted|rate.?limit|too many requests|\b429\b|insufficient (credit|balance|funds)|credit balance|out of credits/i;
const FATAL_RE =
  /unrecognized_model|unknown model|invalid model|issue with the selected model|not recognized as a known model|model .*(not found|not supported|not available|does not exist)|invalid api key|api key|unauthori[sz]ed|\b40[13]\b|authenticat|not logged in|please (run )?\/?login|log ?in again|could not start/i;
const TRANSIENT_RE =
  /overloaded|\b(500|502|503|504|529)\b|unavailable|timed? ?out|deadline_exceeded|econnreset|econnrefused|etimedout|eai_again|enotfound|socket hang up|network|connection (error|reset|closed|refused)|stream (disconnected|error)|temporar|internal (server )?error|try again/i;

export function classifyFailure(error: string): FailureKind {
  if (QUOTA_RE.test(error)) return "quota";
  if (FATAL_RE.test(error)) return "fatal";
  if (TRANSIENT_RE.test(error)) return "transient";
  return "unknown";
}

const UNIT_MS: Record<string, number> = { d: 86_400_000, h: 3_600_000, m: 60_000, s: 1000 };

/** When a limit message says it lifts, as a timestamp. Clock times are read in this machine's time zone. */
export function resetTime(error: string, now: number): number | null {
  // Older claude format: "Claude AI usage limit reached|1734567890".
  const epoch = /limit reached\|(\d{10})\b/i.exec(error);
  if (epoch) return Number(epoch[1]) * 1000;

  const after = /retry[- ]after:?\s*(\d+)\s*(?:s|sec|seconds?)?\b/i.exec(error);
  if (after) return now + Number(after[1]) * 1000;

  const span =
    /(?:try again|retry|resets?|available|wait)\s+(?:in|after)\s+((?:\d+\s*(?:days?|d|hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)\b[\s,]*(?:and\s+)?)+)/i.exec(
      error,
    );
  if (span) {
    let ms = 0;
    for (const [, n, unit] of span[1].matchAll(/(\d+)\s*([a-z]+)/gi))
      ms += Number(n) * (UNIT_MS[unit[0].toLowerCase()] ?? 0);
    if (ms > 0) return now + ms;
  }

  const clock = /(?:resets?|try again|available)\s+(?:at\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?\b/i.exec(error);
  if (clock && (clock[2] || clock[3])) {
    let hour = Number(clock[1]) % 12;
    if (!clock[3]) hour = Number(clock[1]);
    else if (clock[3].toLowerCase() === "pm") hour += 12;
    const at = new Date(now);
    at.setHours(hour, Number(clock[2] ?? 0), 0, 0);
    if (at.getTime() <= now) at.setDate(at.getDate() + 1);
    return at.getTime();
  }
  return null;
}

/** Waits before retrying the same CLI, by attempt. Quota and fatal failures are not retried in place. */
const RETRY_DELAYS: Record<FailureKind, number[]> = {
  transient: [10_000, 30_000],
  unknown: [10_000],
  quota: [],
  fatal: [],
};

/** How long to wait before running the same turn again on the same CLI, or null to stop trying it. */
export function retryDelay(kind: FailureKind, error: string, attempt: number, now: number): number | null {
  if (kind === "quota") {
    // A limit that lifts within two minutes is cheaper to wait out than to hand over.
    const at = resetTime(error, now);
    return at !== null && at - now <= 120_000 && attempt < 2 ? Math.max(at - now, 5000) : null;
  }
  return RETRY_DELAYS[kind][attempt] ?? null;
}

/** Until when an orchestrator config rests after it gave up. Each strike in a row doubles the rest. */
export function restUntil(kind: FailureKind, error: string, strikes: number, now: number): number {
  if (kind === "fatal") return FOREVER;
  if (kind === "quota") return resetTime(error, now) ?? now + Math.min(30 * 60_000 * 2 ** strikes, 4 * 3_600_000);
  return now + Math.min(5 * 60_000 * 2 ** strikes, 3_600_000);
}

/** The first config that is not resting, so the primary is used again as soon as it can be. -1 when all rest. */
export function pickConfig(rests: { until: number }[], count: number, now: number): number {
  for (let i = 0; i < count; i++) if ((rests[i]?.until ?? 0) <= now) return i;
  return -1;
}
