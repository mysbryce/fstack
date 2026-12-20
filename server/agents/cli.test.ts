import assert from "node:assert/strict";
import { test } from "bun:test";
import { translate } from "../../shared/i18n.ts";
import type { Usage } from "../../shared/types.ts";
import { agyModels, buildCommand, createParser } from "./cli.ts";

function collect(agent: "claude" | "codex" | "agy", events: unknown[]) {
  const out = {
    text: "",
    thinking: "",
    activity: [] as string[],
    commands: [] as unknown[],
    usage: [] as Usage[],
    done: null as null | { text: string; error?: string },
  };
  const parse = createParser(agent, {
    sessionId: () => {},
    append: (t) => (out.text += t),
    thinking: (t) => (out.thinking += t),
    activity: (t) => out.activity.push(t),
    commands: (cwd, names) => out.commands.push({ cwd, names }),
    usage: (u) => out.usage.push(u),
    done: (text, error) => (out.done = { text, error }),
  });
  for (const e of events) parse(e);
  return out;
}

test("claude: streamed text is not appended twice when the full message arrives", () => {
  const delta = (d: object) => ({ type: "stream_event", event: { type: "content_block_delta", delta: d } });
  const out = collect("claude", [
    delta({ type: "thinking_delta", thinking: "Let me check." }),
    delta({ type: "text_delta", text: "Hel" }),
    delta({ type: "text_delta", text: "lo" }),
    {
      type: "assistant",
      message: {
        content: [
          { type: "text", text: "Hello" },
          { type: "tool_use", name: "Read", input: { file_path: "a.ts" } },
        ],
      },
    },
    // A later message that arrived without deltas still shows.
    { type: "assistant", message: { content: [{ type: "text", text: "Done" }] } },
    {
      type: "result",
      result: "Done",
      usage: { input_tokens: 10, cache_creation_input_tokens: 5, cache_read_input_tokens: 100, output_tokens: 7 },
    },
  ]);
  assert.equal(out.text, "Hello\n\nDone\n\n");
  assert.equal(out.thinking, "Let me check.");
  assert.deepEqual(out.activity, ["Read a.ts"]);
  assert.deepEqual(out.usage, [{ input: 115, cached: 100, output: 7 }]);
  assert.deepEqual(out.done, { text: "Done", error: undefined });
});

test("claude: the init event hands over the / command names it lists for its folder", () => {
  const out = collect("claude", [
    { type: "system", subtype: "init", session_id: "s", cwd: "/p", slash_commands: ["compact", "init"] },
  ]);
  assert.deepEqual(out.commands, [{ cwd: "/p", names: ["compact", "init"] }]);
});

test("codex: reasoning items become thinking and usage is read from turn.completed", () => {
  const out = collect("codex", [
    { type: "item.completed", item: { type: "reasoning", text: "Plan the fix" } },
    { type: "item.completed", item: { type: "agent_message", text: "Fixed." } },
    { type: "turn.completed", usage: { input_tokens: 200, cached_input_tokens: 150, output_tokens: 20 } },
  ]);
  assert.equal(out.thinking, "Plan the fix\n\n");
  assert.deepEqual(out.usage, [{ input: 200, cached: 150, output: 20 }]);
  assert.deepEqual(out.done, { text: "Fixed.", error: undefined });
});

test("agy: usage comes with the result", () => {
  const out = collect("agy", [
    { event: "step_update", step_update: { step_type: "agent_response", text_delta: "391" } },
    {
      event: "result",
      result: {
        status: "SUCCESS",
        response: "391",
        usage: { input_tokens: 10894, output_tokens: 161, cache_read_tokens: 0 },
      },
    },
  ]);
  assert.equal(out.text, "391");
  assert.deepEqual(out.usage, [{ input: 10894, cached: 0, output: 161 }]);
});

test("translate fills params and keeps unknown placeholders", () => {
  assert.equal(translate("en", "note.stopped", { name: "api" }), "Stopped api");
  assert.equal(translate("th", "note.stopped", { name: "api" }), "หยุด api แล้ว");
  assert.equal(translate("en", "note.stopped"), "Stopped {name}");
});

test("allowed commands and fgraph reach claude and agy; read only gets fgraph's reads alone", () => {
  const spec = { model: "", effort: "", allow: ["npm test", "git status"], resumeId: null, prompt: "hi" };
  const claude = buildCommand({ ...spec, agent: "claude", permission: "edit" }, () => "").args;
  const at = claude.indexOf("--allowedTools");
  assert.deepEqual(claude.slice(at + 1, at + 7), [
    "Bash(npm test:*)",
    "PowerShell(npm test:*)",
    "Bash(git status:*)",
    "PowerShell(git status:*)",
    "Bash(fgraph:*)",
    "PowerShell(fgraph:*)",
  ]);
  const agy = buildCommand({ ...spec, agent: "agy", permission: "edit" }, () => "").args;
  assert.deepEqual(JSON.parse(agy[agy.indexOf("--settings") + 1]), {
    permissions: { allow: ["command(npm test)", "command(git status)", "command(fgraph)"] },
  });
  const read = buildCommand({ ...spec, agent: "claude", permission: "read" }, () => "").args;
  assert.deepEqual(read.slice(read.indexOf("--allowedTools") + 1, read.indexOf("--allowedTools") + 3), [
    "Bash(fgraph find:*)",
    "PowerShell(fgraph find:*)",
  ]);
  assert.ok(!read.includes("Bash(npm test:*)"));
  // Full needs no list.
  assert.ok(!buildCommand({ ...spec, agent: "claude", permission: "full" }, () => "").args.includes("--allowedTools"));
  assert.ok(!buildCommand({ ...spec, agent: "agy", permission: "full" }, () => "").args.includes("--settings"));
});

test("agy's per-effort model lines become one model with the efforts it takes", () => {
  const out = [
    "Fetching available models...",
    "gemini-4-neon-high\tGemini 4 Neon (High)",
    "gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)",
    "gemini-4-neon-low\tGemini 4 Neon (Low)",
    "gemini-4-carbon-medium\tGemini 4 Carbon (Medium)",
    "gemini-pro-orchestrator-neon\tOrchestrator (Neon)",
    "claude-opus-5-5-low\tClaude Opus 5.5 (Low)",
    "",
  ].join("\r\n");
  const { models, efforts } = agyModels(out);
  assert.deepEqual(models, [
    { id: "gemini-4-neon", label: "Gemini 4 Neon", efforts: ["low", "high", "xhigh"] },
    { id: "gemini-4-carbon", label: "Gemini 4 Carbon", efforts: ["medium"] },
    { id: "gemini-pro-orchestrator-neon", label: "Orchestrator (Neon)", efforts: [] },
    { id: "claude-opus-5-5", label: "Claude Opus 5.5", efforts: ["low"] },
  ]);
  assert.deepEqual(efforts, ["low", "medium", "high", "xhigh"]);
  // No list (agy missing or offline): no models, every effort agy knows.
  assert.deepEqual(agyModels(""), { models: [], efforts: ["none", "low", "medium", "high", "xhigh", "max"] });
});
