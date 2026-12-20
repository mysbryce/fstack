// Writes desktop/fixtures/agents from the TypeScript: `bun desktop/tools/agents.ts`. A test keeps the two in step.
// The command lines and parsed streams are what server/agents/cli.ts gives; the real recordings in streams/*-real.jsonl
// come from record-agents.ts and are the only files here that this does not write.
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import type { AgentKind, Permission, SkillInfo, Usage } from "../../shared/types.ts";
import { agyModels, buildCommand, createParser, type TurnSpec } from "../../server/agents/cli.ts";
import { frontmatter } from "../../server/agents/commands.ts";
import { claudeItem, codexItem, fold, fstackSaid, learnPrompt, render } from "../../server/agents/learn.ts";
import { installSkill, listSkills } from "../../server/agents/skills.ts";
import { DIR } from "./fixtures.ts";

const OUT = path.join(DIR, "agents");
// A surrogate pair cut in half is a lone surrogate, which the Rust side cannot hold: it reads U+FFFD there, which is
// what a file holds when JavaScript writes the string out.
const LONE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g;
const well = (_: string, v: unknown) => (typeof v === "string" ? v.replace(LONE, "\ufffd") : v);
const json = (v: unknown) => `${JSON.stringify(v, well, 1)}\n`;
/** One entry per line, so a change shows as a short diff. */
const lines = (list: unknown[]) => `[\n${list.map((v) => ` ${JSON.stringify(v, well)}`).join(",\n")}\n]\n`;

// ---- command lines ----

/** A prompt that is too long to write out in a fixture is `{ repeat, times }`. */
type Prompt = string | { repeat: string; times: number };
const expand = (p: Prompt) => (typeof p === "string" ? p : p.repeat.repeat(p.times));

const NASTY = 'say "hi" \\ back\nnew\tline \u0001 \u007f \u2028 a/b 🎉 ภาษาไทย';
const ALLOW = ["npm test", "git status"];
const MODELS: Record<AgentKind, [string[], string[]]> = {
  claude: [
    ["", "opus"],
    ["", "low", "medium", "high", "xhigh", "max"],
  ],
  codex: [
    ["", "gpt-5"],
    ["", "low", "medium", "high", "xhigh"],
  ],
  agy: [
    ["", "gemini-4-neon"],
    ["", "none", "low", "medium", "high", "xhigh", "max"],
  ],
  api: [
    ["", "m-1"],
    ["", "high"],
  ],
};

interface Case {
  agent: AgentKind;
  model: string;
  effort: string;
  permission: Permission;
  allow: string[];
  resumeId: string | null;
  prompt: Prompt;
}

function commandCases(): Case[] {
  const cases: Case[] = [];
  for (const agent of Object.keys(MODELS) as AgentKind[])
    for (const permission of ["read", "edit", "full"] as const)
      for (const model of MODELS[agent][0])
        for (const effort of MODELS[agent][1])
          for (const [resumeId, allow] of [
            [null, []],
            ["r-1", ALLOW],
          ] as const)
            cases.push({ agent, model, effort, permission, allow: [...allow], resumeId, prompt: "hi" });
  const base = { model: "", effort: "", resumeId: null };
  for (const agent of Object.keys(MODELS) as AgentKind[]) {
    for (const permission of ["read", "edit", "full"] as const) {
      cases.push({ ...base, agent, permission, allow: [...ALLOW, NASTY], prompt: NASTY });
      cases.push({ ...base, agent, permission, allow: [], resumeId: "r-2", prompt: "again" });
    }
  }
  // agy takes the prompt as an argument up to 24,000 UTF-16 units; past that it reads a file.
  for (const prompt of [
    { repeat: "x", times: 24_000 },
    { repeat: "x", times: 24_001 },
    { repeat: "🎉", times: 12_000 },
    { repeat: "🎉", times: 12_001 },
    { repeat: "ก", times: 24_001 },
  ])
    cases.push({ ...base, agent: "agy", permission: "read", allow: [], prompt });
  return cases;
}

function commandLine(c: Case) {
  const spec: TurnSpec = { ...c, prompt: expand(c.prompt) };
  const cmd = buildCommand(spec, () => "<prompt file>");
  // The api agent runs this program: the TypeScript's own, which the Rust one replaces with `fstack api-turn`.
  if (c.agent === "api") return { stdin: cmd.stdin };
  // A new claude conversation gets a new id each time.
  const at = cmd.args.indexOf("--session-id");
  if (at >= 0) cmd.args[at + 1] = "<uuid>";
  return cmd;
}

// ---- streams ----

type Event = Record<string, unknown>;

/** What the TypeScript parser tells its handlers for a stream, as one list. */
export function parseStream(agent: AgentKind, text: string): Event[] {
  const events: Event[] = [];
  const parse = createParser(agent, {
    sessionId: (id) => events.push({ sessionId: id }),
    model: (id) => events.push({ model: id }),
    // The handler of turn.ts reads these raw; only a folder and a list of names mean something.
    commands: (cwd, names) => {
      if (typeof cwd === "string" && cwd && Array.isArray(names))
        events.push({ commands: { cwd, names: names.filter((n) => typeof n === "string").slice(0, 500) } });
    },
    append: (t) => events.push({ append: t }),
    thinking: (t) => events.push({ thinking: t }),
    activity: (t) => events.push({ activity: t }),
    usage: (u: Usage) => events.push({ usage: u }),
    done: (t, error) => events.push({ done: { text: t, ...(error === undefined ? {} : { error }) } }),
  });
  // As turn.ts reads it: a line that is not JSON counts as output but is not an event.
  for (const line of text.split("\n")) if (line.startsWith("{")) parse(JSON.parse(line));
  return events;
}

const ev = (type: string, rest: object = {}) => ({ type, ...rest });
const delta = (d: object, parent: string | null = null) =>
  ev("stream_event", { event: { type: "content_block_delta", index: 0, delta: d }, parent_tool_use_id: parent });
const assistant = (content: object[], parent: string | null = null) =>
  ev("assistant", { message: { content }, parent_tool_use_id: parent });
const result = (rest: object) => ev("result", rest);

const LONG = `echo ${"a".repeat(220)}`;
// A tool detail with an emoji where the 200-unit cut falls.
const ASTRAL = `${"b".repeat(189)}🎉🎉🎉🎉🎉🎉`;

/** Hand-made streams that reach what a tiny real turn does not: tools, subagents, errors, malformed events. */
const SYNTHETIC: Record<string, { agent: AgentKind; events: object[]; extra?: string[] }> = {
  "claude-tools": {
    agent: "claude",
    events: [
      ev("system", {
        subtype: "init",
        session_id: "s-1",
        cwd: "C:\\proj",
        model: "claude-opus-5-5",
        slash_commands: ["compact", "init", 3, "review"],
      }),
      ev("system", { subtype: "status", status: "requesting" }),
      delta({ type: "thinking_delta", thinking: "Let me look." }),
      delta({ type: "text_delta", text: "Hel" }),
      delta({ type: "text_delta", text: "lo" }),
      delta({ type: "text_delta", text: "" }),
      delta({ type: "input_json_delta", partial_json: "{" }),
      assistant([
        { type: "text", text: "Hello" },
        { type: "tool_use", name: "Read", input: { file_path: "a.ts" } },
        { type: "tool_use", name: "Bash", input: { command: LONG } },
        { type: "tool_use", name: "Grep", input: { pattern: ASTRAL } },
        { type: "tool_use", name: "TodoWrite", input: { todos: [] } },
        { type: "tool_use", name: "Fetch", input: { url: "", query: "q" } },
        { type: "tool_use", name: "Odd" },
        { type: "thinking", thinking: "x" },
        { type: "text", text: "" },
      ]),
      // A subagent's own deltas and messages: its text shows in full, and it does not end the main message's streaming.
      delta({ type: "text_delta", text: "ignored" }, "toolu_1"),
      assistant(
        [
          { type: "text", text: "Sub says hi" },
          { type: "tool_use", name: "Glob", input: { pattern: "*.rs" } },
        ],
        "toolu_1",
      ),
      delta({ type: "text_delta", text: "More" }),
      assistant([{ type: "text", text: "More" }]),
      // Without deltas first, the text shows as it is.
      assistant([{ type: "text", text: "Last" }]),
      result({
        subtype: "success",
        is_error: false,
        result: "Last",
        usage: { input_tokens: 10, cache_creation_input_tokens: 5, cache_read_input_tokens: 100, output_tokens: 7 },
      }),
      result({ subtype: "success", is_error: false, result: "Second", usage: {} }),
    ],
  },
  "claude-errors": {
    agent: "claude",
    events: [
      ev("system", { subtype: "init", cwd: "", slash_commands: ["a"] }),
      ev("system", { subtype: "init", session_id: "s-2", cwd: "/p", slash_commands: "none", model: "" }),
      ev("system", { subtype: "other" }),
      ev("user", { message: { content: [] } }),
      result({
        subtype: "success",
        is_error: true,
        result: "Claude AI usage limit reached|1734567890",
        usage: { input_tokens: 1, output_tokens: 2 },
      }),
      result({ subtype: "error_max_turns", is_error: true }),
      result({ is_error: true, result: "" }),
      result({ is_error: false }),
    ],
    extra: ["not json at all", "[1, 2]"],
  },
  "codex-tools": {
    agent: "codex",
    events: [
      ev("thread.started", { thread_id: "t-1" }),
      ev("turn.started"),
      ev("item.started", { item: { id: "i0", type: "command_execution", command: "ls -la", status: "in_progress" } }),
      ev("item.started", { item: { id: "i1", type: "agent_message" } }),
      ev("item.completed", {
        item: { id: "i0", type: "command_execution", command: "ls -la", aggregated_output: "x", exit_code: 0 },
      }),
      ev("item.completed", { item: { id: "i2", type: "reasoning", text: "Plan the fix" } }),
      ev("item.completed", { item: { id: "i3", type: "reasoning", text: "" } }),
      ev("item.completed", {
        item: { id: "i4", type: "file_change", changes: [{ path: "a.ts", kind: "update" }, { path: "b.ts" }, {}] },
      }),
      ev("item.completed", { item: { id: "i5", type: "file_change" } }),
      ev("item.completed", { item: { id: "i6", type: "mcp_tool_call", server: "docs", tool: "search" } }),
      ev("item.completed", { item: { id: "i7", type: "web_search", query: "rust gpui" } }),
      ev("item.completed", { item: { id: "i8", type: "web_search" } }),
      ev("item.completed", { item: { id: "i9", type: "error", message: "bad" } }),
      ev("item.completed", { item: { id: "i10", type: "agent_message", text: "Fixed." } }),
      ev("item.completed", { item: { id: "i11", type: "agent_message" } }),
      ev("item.completed", { item: { id: "i12", type: "todo_list" } }),
      ev("error", { message: "stream dropped" }),
      ev("turn.completed", { usage: { input_tokens: 200, cached_input_tokens: 150, output_tokens: 20 } }),
      ev("turn.completed"),
    ],
  },
  "codex-failed": {
    agent: "codex",
    events: [
      ev("thread.started", { thread_id: "t-2" }),
      ev("item.completed", { item: { type: "agent_message", text: "Half done." } }),
      ev("turn.failed", { error: { message: "You've hit your usage limit. Try again in 2 hours." } }),
      ev("turn.failed"),
    ],
  },
  "agy-tools": {
    agent: "agy",
    events: [
      { event: "init", conversation_id: "c-1" },
      { event: "step_update", step_update: { step_index: 0, step_type: "user_input" } },
      { event: "step_update", step_update: { step_index: 1, step_type: "agent_response", text_delta: "Looking. " } },
      {
        event: "step_update",
        step_update: {
          step_index: 2,
          step_type: "tool",
          state: "ACTIVE",
          tool_name: "view_file",
          tool_info: { parameters: { Path: "a.ts" } },
        },
      },
      {
        event: "step_update",
        step_update: {
          step_index: 2,
          step_type: "tool",
          state: "DONE",
          tool_name: "view_file",
          tool_info: { parameters: { Path: "a.ts" } },
        },
      },
      {
        event: "step_update",
        step_update: {
          step_index: 3,
          step_type: "tool",
          tool_name: "run_command",
          tool_info: { parameters: { CommandLine: "npm test" } },
        },
      },
      { event: "step_update", step_update: { step_index: 4, step_type: "tool", tool_name: "think" } },
      { event: "step_update", step_update: { step_type: "tool", tool_name: "no_index" } },
      { event: "step_update", step_update: { step_type: "tool", tool_name: "no_index_again" } },
      { event: "step_update", step_update: { step_index: 5, step_type: "agent_response", text_delta: "" } },
      { event: "step_update", step_update: { step_index: 5, step_type: "agent_response", text_delta: "Done." } },
      {
        event: "result",
        result: {
          status: "SUCCESS",
          response: "Looking. Done.",
          usage: { input_tokens: 10894, output_tokens: 161, cache_read_tokens: 12 },
        },
      },
    ],
  },
  "agy-failed": {
    agent: "agy",
    events: [
      { event: "init", conversation_id: "c-2" },
      { event: "result", result: { status: "FAILURE", response: "", error: "RESOURCE_EXHAUSTED: quota exceeded" } },
      { event: "result", result: { status: "CANCELLED", response: "x" } },
      { event: "result", result: { response: "no status" } },
    ],
  },
  "api-events": {
    agent: "api",
    events: [
      { type: "session", id: "api-1" },
      { type: "model", id: "gpt-x" },
      { type: "thinking", text: "hmm" },
      { type: "text", text: "Hi" },
      { type: "tool", text: "read_file a.ts" },
      { type: "usage", input: 5, cached: 2, output: 3 },
      { type: "done", text: "Hi" },
      { type: "done", text: "", error: "HTTP 429 Too Many Requests" },
    ],
  },
};

// ---- the folders of / commands and skills ----

/** A folder tree for listing / commands. `@ROOT@` in a JSON file is the folder the tree is written to. */
export const TREE: Record<string, string> = {
  "home/.claude/commands/fx-greet.md": "---\ndescription: Say hello to someone.\nargument-hint: [name]\n---\nHello",
  "home/.claude/commands/fx-team/fx-review.md": "---\ndescription: >-\n  Review the diff.\n  Be brief.\n---\nbody",
  "home/.claude/commands/fx-team/fx-deep/fx-deeper.md": "---\ndescription: Two levels down, not listed.\n---\n",
  "home/.claude/commands/fx-plain.md": "No frontmatter here.",
  "home/.claude/skills/fx-tidy/SKILL.md": '---\nname: "fx-tidy-up"\ndescription: Tidy things up.\n---\n',
  "home/.claude/skills/.fx-hidden/SKILL.md": "---\ndescription: Hidden.\n---\n",
  "home/.claude/skills/fx-nofile/readme.md": "not a skill",
  "home/.claude/skills/fx-long/SKILL.md": `---\ndescription: ${"word ".repeat(60)}\n---\n`,
  "home/.claude/settings.json": JSON.stringify({
    enabledPlugins: { "fx-helper@market": true, "fx-off@market": false },
  }),
  "home/.claude/plugins/installed_plugins.json": JSON.stringify({
    plugins: {
      "fx-helper@market": [{ installPath: "@ROOT@/plugins/fx-old" }, { installPath: "@ROOT@/plugins/fx-helper" }],
      "fx-off@market": [{ installPath: "@ROOT@/plugins/fx-off" }],
      "fx-bad@market": [{}],
    },
  }),
  "plugins/fx-old/commands/fx-old.md": "---\ndescription: An old copy.\n---\n",
  "plugins/fx-helper/commands/fx-ping.md": "---\ndescription: Ping.\n---\n",
  "plugins/fx-helper/skills/fx-plug/SKILL.md": "---\ndescription: From a plugin.\n---\n",
  "plugins/fx-off/commands/fx-off.md": "---\ndescription: Off.\n---\n",
  "project/.claude/commands/fx-greet.md": "---\ndescription: The project's greeting.\n---\n",
  "project/.claude/skills/fx-proj/SKILL.md": "---\ndescription: A project skill.\n---\n",
  "project/.agents/skills/fx-cx/SKILL.md": "---\ndescription: A project skill for codex and agy.\n---\n",
  "home/.agents/skills/fx-ux/SKILL.md": "---\ndescription: User skill.\n---\n",
  "home/.codex/skills/fx-cxu/SKILL.md": "---\ndescription: Codex user skill.\n---\n",
  "home/.codex/skills/.system/fx-sys/SKILL.md": "---\ndescription: Built in.\n---\n",
  "home/.codex/config.toml":
    '[plugins."fx-demo@market"]\nenabled = true\n\n[plugins."fx-gone@market"]\nenabled = false\n\n[plugins."fx-nocache@market"]\n[plugins."fx-two@market"]\nenabled=true\n',
  "home/.codex/plugins/cache/market/fx-demo/1.0.0/.codex-plugin/plugin.json": JSON.stringify({ description: "Old." }),
  "home/.codex/plugins/cache/market/fx-demo/2.0.0/.codex-plugin/plugin.json": JSON.stringify({
    description: "Plain.",
    interface: { shortDescription: "Demo plugin." },
  }),
  "home/.codex/plugins/cache/market/fx-demo/2.0.0/skills/fx-ds/SKILL.md": "---\ndescription: Plugin skill.\n---\n",
  "home/.codex/plugins/cache/market/fx-two/9/skills/fx-ts/SKILL.md": "---\ndescription: Another.\n---\n",
  "project/_agent/skills/fx-ag/SKILL.md": "---\ndescription: agy project skill.\n---\n",
  ".agents/skills/fx-up/SKILL.md": "---\ndescription: In a folder above the project.\n---\n",
  "home/.gemini/config/skills/fx-gu/SKILL.md": "---\ndescription: agy user skill.\n---\n",
  "home/.gemini/antigravity/builtin/skills/fx-gb/SKILL.md": "---\ndescription: agy built in.\n---\n",
  "project/.agents/plugins/fx-pl/plugin.json": JSON.stringify({ name: "fx-named" }),
  "project/.agents/plugins/fx-pl/skills/fx-ps/SKILL.md": "---\ndescription: Plugin skill.\n---\n",
  "home/.gemini/config/plugins/fx-hp/skills/fx-hs/SKILL.md": "---\ndescription: Plugin without a plugin.json.\n---\n",
};

export function writeTree(root: string) {
  for (const [file, text] of Object.entries(TREE)) {
    const to = path.join(root, file);
    mkdirSync(path.dirname(to), { recursive: true });
    writeFileSync(to, text.replaceAll("@ROOT@", root.replaceAll("\\", "\\\\")));
  }
}

function listings(): unknown {
  const root = mkdtempSync(path.join(os.tmpdir(), "fstack-tree-"));
  try {
    writeTree(root);
    const home = path.join(root, "home");
    const child = Bun.spawnSync([process.execPath, path.join(import.meta.dirname, "agents-home.ts"), root], {
      env: { ...process.env, USERPROFILE: home, HOME: home },
      stderr: "inherit",
      windowsHide: true,
    });
    if (child.exitCode !== 0) throw new Error("agents-home.ts failed");
    return JSON.parse(child.stdout.toString());
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const FRONTMATTER = [
  '---\nname: "theme"\ndescription: >-\n  Create themes.\n  Use for /theme.\nargument-hint: [file]\n---\nbody',
  "---\r\nname: crlf\r\ndescription: Two\r\n---\r\nbody",
  "---\nliteral: |\n  one\n  two\n\n  three\nnext: 1\n---",
  "---\nkeep: |+\n  a\nstrip: >-\n  b\n---",
  '---\nq: \'single\'\nr: "double"\ns: "half\nt:   spaced  \n---',
  "---\nkebab-case: yes\nsnake_case: no\n 9bad: x\nindented: x\n---",
  "---\nname: first\nname: second\n---",
  "---\n---\nbody",
  "no frontmatter",
  "",
  "---\nname: unclosed",
  "text before\n---\nname: x\n---",
  "---\nurl: http://a.b/c:d\nempty:\n---",
  "---\ndescription: ภาษาไทย 🎉\n---",
];

// ---- /learn-my-flow ----

const claude = (o: object) => JSON.stringify({ cwd: "/p", entrypoint: "cli", ...o });
const codex = (type: string, payload: object) => JSON.stringify({ type, payload });
const cmsg = (role: string, text: string) =>
  codex("response_item", {
    type: "message",
    role,
    content: [{ type: `${role === "user" ? "input" : "output"}_text`, text }],
  });
const cmeta = (o: object) =>
  codex("session_meta", { cwd: "/c", originator: "Codex Desktop", thread_source: "user", ...o });

const CLAUDE_LINES = [
  claude({ type: "assistant", message: { content: [{ type: "text", text: "Which one?" }, { type: "tool_use" }] } }),
  claude({ type: "user", message: { content: "the first" } }),
  claude({ type: "user", message: { content: "  padded \n" } }),
  claude({
    type: "user",
    message: { content: "<command-name>/ponytail</command-name><command-args>full</command-args>" },
  }),
  claude({ type: "user", message: { content: "<command-name>/clear</command-name><command-args></command-args>" } }),
  claude({ type: "user", message: { content: "<command-name>/bare</command-name>" } }),
  claude({ type: "user", message: { content: "<task-notification>done</task-notification>" } }),
  claude({ type: "user", message: { content: "[Request interrupted by user]" } }),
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
  claude({
    type: "user",
    message: { content: [{ type: "tool_result", content: 'User has answered your questions: "Q"="B"' }] },
  }),
  claude({
    type: "user",
    message: { content: [{ type: "text", text: "two" }, { type: "image" }, { type: "text", text: "parts" }] },
  }),
  claude({ type: "user", isSidechain: true, message: { content: "from a subagent" } }),
  claude({ type: "assistant", isSidechain: true, message: { content: [{ type: "text", text: "sub reply" }] } }),
  claude({ type: "assistant", message: { content: [{ type: "tool_use" }] } }),
  claude({ type: "assistant", message: { content: "plain string" } }),
  claude({ type: "user", cwd: undefined, message: { content: "no folder" } }),
  claude({ type: "user", entrypoint: "sdk-cli", message: { content: "You are the orchestrator" } }),
  claude({ type: "system" }),
  '{"type":"user" broken',
  "",
  "plain text line",
];

const CODEX_LINES = [
  cmeta({}),
  cmeta({ originator: "codex_exec" }),
  cmeta({ parent_thread_id: "p-1" }),
  cmeta({ thread_source: "subagent" }),
  cmeta({ thread_source: "" }),
  cmeta({ cwd: undefined }),
  cmsg("user", "# AGENTS.md instructions for /c"),
  cmsg("user", "fix it"),
  cmsg("user", "<environment_context>x</environment_context>"),
  cmsg("assistant", "Done."),
  cmsg("developer", "rules"),
  cmsg("user", ""),
  codex("response_item", { type: "function_call", name: "shell" }),
  codex("response_item", { type: "message", role: "user", content: "plain string content" }),
  codex("event_msg", { type: "user_message" }),
  "null",
  "{broken",
  "",
];

/** Items of each line, then the conversations they fold into. */
function learnGolden() {
  const item = (f: (l: string) => unknown, list: string[]) => list.map((line) => ({ line, item: f(line) ?? null }));
  const folds = (name: string, agent: string, f: (l: string) => any, list: string[]) => ({
    name,
    agent,
    lines: list,
    said: fold(list.map(f)),
  });
  const secrets = [
    "sk-abcdefghijklmnopqrstuvwxyz123",
    "ghp_abcdefghijklmnopqrstuvwxyz",
    "github_pat_abcdefghijklmnopqrstuvwxyz",
    "AKIAABCDEFGHIJKLMNOP",
    "xoxb-1234567890-abcdef",
    "AIzaSyA-abcdefghijklmnopqrstuvwxyz012345",
    "sk-short",
    "ask-abcdefghijklmnopqrstuvwxyz123",
  ];
  const long = (n: number, c = "x") => c.repeat(n);
  const chats = [
    { source: "claude", where: "/p", at: 0, said: [{ text: "hi" }] },
    { source: "codex", where: "", at: 1_700_000_000_123.9, said: [{ text: "a", reply: "b" }] },
    {
      source: "claude",
      where: "/p",
      at: 86_399_999,
      said: Array.from({ length: 20 }, (_, i) => ({ text: `${i} ${long(1500)}` })),
    },
    { source: "fstack", where: "w (/w)", at: 951_782_400_000, said: [{ text: long(2000) }, { text: long(2001) }] },
    {
      source: "claude",
      where: "/p",
      at: 4_102_444_800_000,
      said: [{ text: `${long(1999)}🎉🎉`, reply: `${long(299)}🎉🎉${long(2)}` }],
    },
    {
      source: "claude",
      where: "/p",
      at: 1,
      said: [{ text: secrets.join(" ") }, { text: "a", reply: long(400) + secrets[0] }],
    },
    { source: "claude", where: "/p", at: 1, said: [{ text: long(12_001, "y") }, { text: "newest" }] },
    { source: "claude", where: "/p", at: 1, said: [] },
  ];
  const log = [
    { kind: "message", from: "user", text: "build it" },
    { kind: "message", from: "app", text: "learn" },
    { kind: "reply", from: "orchestrator", text: "Which colour?" },
    { kind: "reply", from: "orchestrator", text: "handoff", handoff: true },
    { kind: "message", from: "user", text: "black" },
    { kind: "message", from: "user", text: "handoff request", handoff: true },
    { kind: "activity", from: "worker", text: "Read a.ts" },
    { kind: "reply", from: "orchestrator", text: "Done." },
    { kind: "message", from: "user", text: "thanks" },
    { kind: "message", from: "user", text: "" },
  ] as never;
  return {
    claudeItems: item(claudeItem, CLAUDE_LINES),
    codexItems: item(codexItem, CODEX_LINES),
    folds: [
      folds("claude", "claude", claudeItem, CLAUDE_LINES.slice(0, 19)),
      folds("claude sdk", "claude", claudeItem, CLAUDE_LINES),
      folds("codex", "codex", codexItem, [CODEX_LINES[0], ...CODEX_LINES.slice(6)]),
      folds("codex exec", "codex", codexItem, CODEX_LINES.slice(1, 3)),
    ],
    fstack: { log, said: fstackSaid(log) },
    renders: chats.map((chat) => ({ chat, text: render(chat) })),
    prompts: ["", "only tests"].map((focus) => ({ focus, text: learnPrompt(focus) })),
  };
}

// ---- skills ----

export const LEARNED: Record<string, string> = {
  ".fstack/learned/fx-learned/SKILL.md":
    "---\nname: fx-learned\ndescription: >-\n  Drafted by /learn-my-flow.\n  Second line.\n---\nRules.",
  ".fstack/learned/fx-learned/notes/a.md": "notes",
  ".fstack/learned/fx-learned/.git": "gitdir: elsewhere",
  ".fstack/learned/fx-learned/vendor/pkg/src/ok.py": "print('ok')",
  ".fstack/learned/fx-learned/vendor/pkg/tests/t.py": "assert 1",
  ".fstack/learned/fx-learned/vendor/pkg/build/b.bin": "b",
  ".fstack/learned/fx-learned/vendor/pkg/pkg.egg-info/PKG-INFO": "meta",
  ".fstack/learned/fx-learned/vendor/pkg/benchmark/x.py": "x",
  ".fstack/learned/fx-learned/vendor/pkg/docker/Dockerfile": "FROM x",
  ".fstack/learned/fx-learned/tests/kept.md": "a tests folder outside vendor stays",
  ".fstack/learned/cost-saver/SKILL.md": "---\ndescription: A learned skill named like a shipped one.\n---\n",
  ".fstack/learned/fx-nofile/readme.md": "no SKILL.md",
};

function files(dir: string, base = dir): { path: string; size: number }[] {
  return readdirSync(dir, { withFileTypes: true })
    .flatMap((d) =>
      d.isDirectory()
        ? files(path.join(dir, d.name), base)
        : [
            {
              path: path.relative(base, path.join(dir, d.name)).replaceAll("\\", "/"),
              size: statSync(path.join(dir, d.name)).size,
            },
          ],
    )
    .sort((a, b) => (a.path < b.path ? -1 : 1));
}

/** The shipped skills' bundled projects (git submodules) are not always checked out, so they are left out of what is compared. */
const bundled = (f: { path: string }) => !f.path.includes("/vendor/");
const noHome = ({ everywhere: _, ...rest }: SkillInfo) => rest;

function skillsGolden() {
  const cwd = mkdtempSync(path.join(os.tmpdir(), "fstack-skills-"));
  try {
    for (const [file, text] of Object.entries(LEARNED)) {
      mkdirSync(path.dirname(path.join(cwd, file)), { recursive: true });
      writeFileSync(path.join(cwd, file), text);
    }
    const before = listSkills(cwd).map(noHome);
    const installs: Record<string, unknown> = {};
    for (const { name } of listSkills(cwd)) {
      const done = installSkill(cwd, name)!;
      installs[name] = { skill: noHome(done.skill), paths: done.paths.map((p) => p.replaceAll("\\", "/")) };
    }
    const installed = files(cwd).filter((f) => !f.path.startsWith(".fstack/") && bundled(f));
    return { before, installs, after: listSkills(cwd).map(noHome), installed, unknown: installSkill(cwd, "nope") };
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
}

// ---- everything ----

export function generate(): Record<string, string> {
  const out: Record<string, string> = {};
  out["agents/commands.json"] = lines(commandCases().map((input) => ({ input, command: commandLine(input) })));

  const streams = new Map<string, AgentKind>();
  for (const name of readdirSync(path.join(OUT, "streams")).filter((f) => f.endsWith("-real.jsonl")))
    streams.set(name.replace(/\.jsonl$/, ""), name.split("-")[0] as AgentKind);
  for (const [name, { agent, events, extra }] of Object.entries(SYNTHETIC)) {
    out[`agents/streams/${name}.jsonl`] = `${[...events.map((e) => JSON.stringify(e)), ...(extra ?? [])].join("\n")}\n`;
    streams.set(name, agent);
  }
  for (const [name, agent] of streams) {
    const text =
      out[`agents/streams/${name}.jsonl`] ?? readFileSync(path.join(OUT, "streams", `${name}.jsonl`), "utf8");
    out[`agents/streams/${name}.events.json`] =
      `{ "agent": "${agent}", "events": ${lines(parseStream(agent, text))}}\n`;
  }

  const models = readFileSync(path.join(OUT, "agy-models.txt"), "utf8");
  out["agents/agy-models.json"] = json(
    [
      models,
      "",
      "Fetching available models...\r\nm-low\tM (Low)\r\nm-high\tM (High)\r\nm-max\tM (Max)\r\nsolo\tSolo (Beta)\r\nbad line\r\nx-none\tX\r\n",
      "a-low\tA (x) (Low)\r\na-low\tA (x) (Low)\ta-medium",
    ].map((stdout) => ({
      stdout,
      catalog: agyModels(stdout),
    })),
  );

  out["agents/tree.json"] = json(TREE);
  out["agents/listing.json"] = json(listings());
  out["agents/frontmatter.json"] = lines(FRONTMATTER.map((text) => ({ text, fields: frontmatter(text) })));
  out["agents/learn.json"] = json(learnGolden());
  out["agents/learned.json"] = json(LEARNED);
  out["agents/skills.json"] = json(skillsGolden());
  return out;
}

if (import.meta.main) {
  for (const [file, text] of Object.entries(generate())) {
    mkdirSync(path.dirname(path.join(DIR, file)), { recursive: true });
    writeFileSync(path.join(DIR, file), text);
  }
  console.log("wrote desktop/fixtures/agents");
}
