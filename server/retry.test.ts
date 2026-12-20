import assert from "node:assert/strict";
import { test } from "bun:test";
import { classifyFailure, FOREVER, pickConfig, resetTime, restUntil, retryDelay } from "./retry.ts";

test("sorts failures into what retrying can and cannot fix", () => {
  assert.equal(classifyFailure("Claude AI usage limit reached|1734567890"), "quota");
  assert.equal(classifyFailure("You've hit your usage limit. Try again in 2 hours."), "quota");
  assert.equal(classifyFailure("429 Too Many Requests"), "quota");
  assert.equal(classifyFailure("RESOURCE_EXHAUSTED: quota exceeded"), "quota");
  assert.equal(classifyFailure('unknown model "gpt-9"'), "fatal");
  // What claude, codex and agy print for a model that does not exist.
  assert.equal(
    classifyFailure(
      "There's an issue with the selected model (claude-bogus-9). It may not exist or you may not have access to it.",
    ),
    "fatal",
  );
  assert.equal(
    classifyFailure("The 'gpt-bogus-9' model is not supported when using Codex with a ChatGPT account."),
    "fatal",
  );
  assert.equal(
    classifyFailure(
      'invalid model selection (--model "bogus-9" --effort ""): model bogus-9 is not recognized as a known model',
    ),
    "fatal",
  );
  assert.equal(classifyFailure("Invalid API key · Please run /login"), "fatal");
  assert.equal(classifyFailure("could not start agy: spawn agy ENOENT"), "fatal");
  assert.equal(classifyFailure("API Error: 529 Overloaded"), "transient");
  assert.equal(classifyFailure("stream disconnected before completion"), "transient");
  assert.equal(classifyFailure("read ECONNRESET"), "transient");
  assert.equal(classifyFailure("codex exited with code 1"), "unknown");
});

test("reads when a limit lifts", () => {
  const now = new Date(2026, 11, 17, 13, 0, 0).getTime();
  assert.equal(resetTime("usage limit reached|1734567890", now), 1734567890000);
  assert.equal(resetTime("Retry-After: 20", now), now + 20_000);
  assert.equal(resetTime("Try again in 2 hours 5 minutes.", now), now + 2 * 3_600_000 + 5 * 60_000);
  assert.equal(resetTime("Your limit resets 3pm", now), new Date(2026, 11, 17, 15, 0).getTime());
  assert.equal(resetTime("available at 09:30", now), new Date(2026, 11, 18, 9, 30).getTime());
  assert.equal(resetTime("limit reached, sorry", now), null);
  // A bare number is not a time.
  assert.equal(resetTime("resets 3 things", now), null);
});

test("retries in place only what a short wait can fix", () => {
  const now = 1_000_000;
  assert.equal(retryDelay("transient", "", 0, now), 10_000);
  assert.equal(retryDelay("transient", "", 1, now), 30_000);
  assert.equal(retryDelay("transient", "", 2, now), null);
  assert.equal(retryDelay("unknown", "", 0, now), 10_000);
  assert.equal(retryDelay("unknown", "", 1, now), null);
  assert.equal(retryDelay("fatal", "", 0, now), null);
  assert.equal(retryDelay("quota", "rate limit, retry after 30s", 0, now), 30_000);
  assert.equal(retryDelay("quota", "rate limit, retry after 30s", 2, now), null);
  assert.equal(retryDelay("quota", "usage limit, try again in 3 hours", 0, now), null);
  assert.equal(retryDelay("quota", "usage limit", 0, now), null);
});

test("rests a failing config longer with each strike, and a fatal one for good", () => {
  const now = 0;
  assert.equal(restUntil("fatal", "", 0, now), FOREVER);
  assert.equal(restUntil("quota", "try again in 2 hours", 0, now), 2 * 3_600_000);
  assert.equal(restUntil("quota", "usage limit", 0, now), 30 * 60_000);
  assert.equal(restUntil("quota", "usage limit", 1, now), 60 * 60_000);
  assert.equal(restUntil("quota", "usage limit", 9, now), 4 * 3_600_000);
  assert.equal(restUntil("transient", "", 0, now), 5 * 60_000);
  assert.equal(restUntil("unknown", "", 9, now), 3_600_000);
});

test("prefers the primary as soon as it is rested", () => {
  assert.equal(pickConfig([], 3, 10), 0);
  assert.equal(pickConfig([{ until: 20 }], 3, 10), 1);
  assert.equal(pickConfig([{ until: 20 }, { until: 20 }], 3, 10), 2);
  assert.equal(pickConfig([{ until: 20 }, { until: 5 }, { until: 20 }], 3, 10), 1);
  assert.equal(pickConfig([{ until: 20 }, { until: 20 }, { until: 20 }], 3, 10), -1);
  assert.equal(pickConfig([{ until: 20 }, { until: 20 }], 3, 30), 0);
});
