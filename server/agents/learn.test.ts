import { describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import type { LogEntry } from "../../shared/types.ts";
import { claudeItem, codexItem, fold, fstackSaid, HISTORY_FILE, render, writeHistory } from "./learn.ts";

const claude = (o: object) => JSON.stringify({ cwd: "/p", entrypoint: "cli", ...o });
const codex = (type: string, payload: object) => JSON.stringify({ type, payload });

describe("claudeItem", () => {
  test("keeps typed text, commands and answers to questions, after the reply they answer", () => {
    const lines = [
      claude({ type: "assistant", message: { content: [{ type: "text", text: "Which one?" }, { type: "tool_use" }] } }),
      claude({ type: "user", message: { content: "the first" } }),
      claude({
        type: "user",
        message: { content: "<command-name>/ponytail</command-name><command-args>full</command-args>" },
      }),
      claude({ type: "user", message: { content: "<task-notification>done</task-notification>" } }),
      claude({ type: "user", isMeta: true, message: { content: "skill text" } }),
      claude({ type: "user", isCompactSummary: true, message: { content: "This session is being continued" } }),
      claude({ type: "user", message: { content: [{ type: "tool_result", content: "file text" }] } }),
      claude({
        type: "user",
        message: {
          content: [
            { type: "tool_result", content: [{ type: "text", text: 'Your questions have been answered: "Q"="A"' }] },
          ],
        },
      }),
    ];
    expect(fold(lines.map(claudeItem))).toEqual({
      where: "/p",
      said: [
        { text: "the first", reply: "Which one?" },
        { text: "/ponytail full" },
        { text: 'Your questions have been answered: "Q"="A"' },
      ],
    });
  });

  test("skips a conversation a program ran with claude -p", () => {
    const lines = [claude({ type: "user", entrypoint: "sdk-cli", message: { content: "You are the orchestrator" } })];
    expect(fold(lines.map(claudeItem))).toBeNull();
  });
});

describe("codexItem", () => {
  const meta = (o: object) =>
    codex("session_meta", { cwd: "/c", originator: "Codex Desktop", thread_source: "user", ...o });
  const msg = (role: string, text: string) =>
    codex("response_item", {
      type: "message",
      role,
      content: [{ type: `${role === "user" ? "input" : "output"}_text`, text }],
    });

  test("keeps what the user typed, not the instructions the CLI sends itself", () => {
    const lines = [meta({}), msg("user", "# AGENTS.md instructions"), msg("user", "fix it"), msg("assistant", "Done.")];
    expect(fold(lines.map(codexItem))).toEqual({ where: "/c", said: [{ text: "fix it" }] });
  });

  test("skips codex exec and subagent threads", () => {
    expect(fold([meta({ originator: "codex_exec" }), msg("user", "x")].map(codexItem))).toBeNull();
    expect(fold([meta({ thread_source: "subagent" }), msg("user", "x")].map(codexItem))).toBeNull();
  });
});

test("fstackSaid keeps the user's messages after the replies they answer", () => {
  const log = [
    { kind: "message", from: "user", text: "build it" },
    { kind: "message", from: "app", text: "learn" },
    { kind: "reply", from: "orchestrator", text: "Which colour?" },
    { kind: "reply", from: "orchestrator", text: "handoff", handoff: true },
    { kind: "message", from: "user", text: "black" },
  ] as LogEntry[];
  expect(fstackSaid(log)).toEqual([{ text: "build it" }, { text: "black", reply: "Which colour?" }]);
});

test("render keeps the newest messages and masks keys", () => {
  const said = Array.from({ length: 20 }, (_, i) => ({ text: `${i} ${"x".repeat(1500)}` }));
  said.push({ text: "key sk-abcdefghijklmnopqrstuvwxyz123" });
  const text = render({ source: "claude", where: "/p", at: 0, said });
  expect(text.startsWith("## claude · /p · 1970-01-01")).toBe(true);
  expect(text).toContain("key [secret]");
  expect(text).not.toContain("user: 0 ");
});

test("writeHistory writes the history and keeps its folder out of git", () => {
  const dir = mkdtempSync(path.join(tmpdir(), "learn-"));
  try {
    expect(writeHistory(dir, "# history")).toBe(true);
    expect(readFileSync(path.join(dir, HISTORY_FILE), "utf8")).toBe("# history");
    expect(readFileSync(path.join(dir, ".fstack/learned/.gitignore"), "utf8")).toBe("*\n");
    expect(writeHistory(dir, "# again")).toBe(true);
    expect(readFileSync(path.join(dir, HISTORY_FILE), "utf8")).toBe("# again");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
