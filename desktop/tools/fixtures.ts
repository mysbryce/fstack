// Writes desktop/fixtures from the page's own code: `bun desktop/tools/fixtures.ts`. A test keeps the two in step.
// Everything here is synthetic. The Rust tests read these files; they are written with the TypeScript writers
// (`serialize` in server/runtime/state.ts, the `JSON.stringify` calls of providers.ts, agent.ts and commands.ts), so
// byte equality with them is byte equality with the Bun app.
import path from "node:path";
import type { Message } from "../../server/agents/api/agent.ts";
import { hydrate, publicSession, type Saved, serialize } from "../../server/runtime/state.ts";
import { LOCALES, type MessageKey, type Params, translate } from "../../shared/i18n.ts";
import { en } from "../../shared/locales/en.ts";
import { th } from "../../shared/locales/th.ts";
import type {
  AgentKind,
  BoardEdit,
  Catalog,
  CliCommand,
  FileDiff,
  FileEntry,
  FileView,
  FolderList,
  GitOp,
  GitOverview,
  GraphNode,
  Health,
  LogEntry,
  Provider,
  ProviderInput,
  Review,
  Session,
  SkillInfo,
  StreamEvent,
  Suggestions,
  TurnStat,
  UpdateInfo,
  Usage,
  WorkspaceChanges,
  WorkspaceDefaults,
  WorkspaceState,
} from "../../shared/types.ts";
import { reportText } from "../../shared/types.ts";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
export const DIR = path.join(ROOT, "desktop", "fixtures");

const STORE = "11111111-0000-4000-8000-000000000001";
const DOCS = "22222222-0000-4000-8000-000000000002";
const LEGACY = "33333333-0000-4000-8000-000000000003";
const FEED = "44444444-0000-4000-8000-000000000004";
const HELD = "55555555-0000-4000-8000-000000000005";
const RAIL = "66666666-0000-4000-8000-000000000006";
const T0 = 1_700_000_000_000;
const usage = (input: number, cached: number, output: number): Usage => ({ input, cached, output });
const turn = (n: number, session: string, agent: AgentKind, outcome: TurnStat["outcome"]): TurnStat => ({
  at: T0 + n * 60_000,
  session,
  agent,
  model: agent === "claude" ? "sonnet" : "",
  effort: agent === "claude" ? "high" : "",
  ms: 1500 * n,
  input: 1000 * n,
  cached: 400 * n,
  output: 90 * n,
  outcome,
});

// Quotes, a backslash, a newline, a tab, a control character, DEL, U+2028, a slash, an astral character and Thai:
// everything a string escape can differ on.
const NASTY = 'say "hi" \\ back\nnew\tline \u0001 \u007f \u2028 a/b 🎉 ภาษาไทย';

const review: Review = {
  id: T0 + 5000,
  at: T0 + 5000,
  dispatches: [
    {
      to: "tester",
      agent: "codex",
      model: "gpt-5",
      effort: "medium",
      shared: "on",
      body: "Run the checkout tests.",
      effective: { agent: "codex", model: "gpt-5", effort: "medium", isNew: false, shared: true },
    },
    {
      to: "helper",
      body: "Look at the cart.",
      effective: { agent: "claude", model: "", effort: "", isNew: true, shared: false },
    },
  ],
  plan: {
    goal: "Ship the wishlist",
    items: [
      { owner: "tester", title: "Cover the wishlist" },
      { owner: "", title: "Plan" },
    ],
  },
  shared: "The wishlist lives in /src/wishlist.",
};

const storefront: Saved = {
  workspace: {
    name: "Sample storefront",
    cwd: "/work/sample-storefront",
    permission: "edit",
    allow: ["git status", "npm test"],
    instructions: "Keep the tests green.\nAsk before touching the checkout flow.",
    orchestrator: { agent: "claude", model: "sonnet", effort: "high" },
    fallbacks: [
      { agent: "codex", model: "", effort: "" },
      { agent: "api", model: "local-llm/qwen2.5-coder", effort: "low" },
    ],
    roster: [
      { name: "tester", agent: "codex", model: "gpt-5", effort: "medium", shared: "" },
      { name: "designer", agent: "agy", model: "", effort: "", shared: "on" },
      { name: "scribe", agent: "api", model: "local-llm/tiny", effort: "", shared: "off" },
    ],
    agents: ["claude", "codex", "agy", "api"],
    budget: 2_000_000,
    maxWorkers: 4,
    review: true,
    id: STORE,
    createdAt: T0,
  },
  sessions: [
    {
      name: "orchestrator",
      role: "orchestrator",
      agent: "claude",
      model: "sonnet",
      effort: "high",
      cliSessionId: "00000000-0000-4000-8000-0000000000a1",
      status: "idle",
      inbox: [],
      shared: true,
      fallback: 1,
      sharedRev: 3,
      protocolStrikes: 0,
      boardRev: 2,
      usage: usage(120_000, 90_000, 8000),
      turn: { model: "opus", effort: "max" },
      briefed: true,
      teamSeen: "tester:codex:gpt-5:medium",
      rests: [
        { until: T0 + 600_000, strikes: 1 },
        { until: 0, strikes: 0 },
      ],
      handoff: "Working on the wishlist page.\nDone: the list view. Left: the add button.",
    },
    {
      name: "tester",
      role: "worker",
      agent: "codex",
      model: "gpt-5",
      effort: "medium",
      cliSessionId: "00000000-0000-4000-8000-0000000000a2",
      status: "running",
      inbox: [
        {
          id: 5,
          from: "orchestrator",
          text: "Run the checkout tests.",
          model: "gpt-5",
          effort: "medium",
          pin: { agent: "codex", shared: true },
          forAgent: "codex",
          handoff: true,
        },
        { id: 6, from: "user", text: "And the cart tests." },
      ],
      shared: true,
      fallback: 0,
      sharedRev: 3,
      protocolStrikes: 2,
      boardRev: 0,
      usage: usage(40_000, 10_000, 2500),
      startedAt: T0 + 90_000,
      briefed: false,
      retry: { at: T0 + 120_000, attempt: 2, kind: "quota" },
      after: { to: "tester", action: "reset", agent: "claude" },
    },
    {
      name: "designer",
      role: "worker",
      agent: "agy",
      model: "",
      effort: "",
      cliSessionId: null,
      status: "error",
      inbox: [],
      shared: true,
      fallback: 0,
      sharedRev: 0,
      protocolStrikes: 0,
      boardRev: 0,
      usage: usage(0, 0, 0),
      error: "agy exited with code 1",
      after: { to: "designer", action: "stop" },
    },
    {
      name: "scribe",
      role: "worker",
      agent: "api",
      model: "local-llm/tiny",
      effort: "",
      cliSessionId: "aaaaaaaa-1111-4111-8111-aaaaaaaaaaaa",
      status: "idle",
      inbox: [],
      shared: false,
      fallback: 0,
      sharedRev: 1,
      protocolStrikes: 0,
      boardRev: 0,
      usage: usage(900, 0, 120),
      after: { to: "scribe", action: "remove" },
    },
  ],
  log: [
    {
      id: 1,
      at: T0 + 1000,
      kind: "message",
      from: "user",
      to: "orchestrator",
      text: "Add a wishlist page.",
      meta: "sonnet high",
    },
    {
      id: 2,
      at: T0 + 2000,
      kind: "reply",
      from: "orchestrator",
      agent: "claude",
      text: NASTY,
      stat: turn(1, "orchestrator", "claude", "ok"),
    },
    {
      id: 3,
      at: T0 + 3000,
      kind: "message",
      from: "orchestrator",
      to: "tester",
      text: "Run the checkout tests.",
      handoff: true,
    },
    { id: 4, at: T0 + 4000, kind: "activity", from: "tester", text: "ran npm test" },
    {
      id: 5,
      at: T0 + 5000,
      kind: "reply",
      from: "tester",
      agent: "codex",
      text: "All green.",
      stat: turn(2, "tester", "codex", "done"),
      report: { status: "done", body: "changed: none\ncheck: npm test passes" },
    },
    {
      id: 6,
      at: T0 + 6000,
      kind: "notice",
      from: "app",
      text: translate("en", "note.serverStopped", { name: "tester" }),
      key: "note.serverStopped",
      params: { name: "tester" },
    },
    {
      id: 7,
      at: T0 + 7000,
      kind: "notice",
      from: "app",
      text: translate("en", "note.protocolError", { name: "scribe", n: 2 }),
      key: "note.protocolError",
      params: { name: "scribe", n: 2 },
      stat: turn(3, "scribe", "api", "error"),
    },
    { id: 8, at: T0 + 8000, kind: "message", from: "app", to: "designer", text: "Resend the mock-ups.", unsent: true },
    {
      id: 9,
      at: T0 + 9000,
      kind: "reply",
      from: "orchestrator",
      agent: "claude",
      text: "Handoff note.",
      stat: turn(4, "orchestrator", "claude", "stopped"),
      handoff: true,
    },
    {
      id: 10,
      at: T0 + 10_000,
      kind: "message",
      from: "user",
      to: "scribe",
      text: "Write the notes.",
      meta: "tiny",
      handoff: true,
      unsent: true,
    },
    {
      id: 11,
      at: T0 + 11_000,
      kind: "notice",
      from: "app",
      text: translate("en", "note.reviewChanged"),
      key: "note.reviewChanged",
    },
  ],
  paused: false,
  autoTurns: 12,
  shared: { text: "The wishlist lives in /src/wishlist.", rev: 3, by: "orchestrator", at: T0 + 2500 },
  board: {
    goal: "Ship the wishlist",
    tasks: (["todo", "doing", "done", "partial", "blocked", "failed"] as const).map((status, i) => ({
      id: i + 1,
      title: `Task ${i + 1}`,
      owner: i % 2 ? "tester" : "",
      status,
      at: T0 + i * 1000,
    })),
    rev: 2,
  },
  turns: (["ok", "error", "stopped", "retry", "done", "partial", "blocked", "failed"] as const).map((outcome, i) =>
    turn(i + 1, i % 2 ? "tester" : "orchestrator", (["claude", "codex", "agy", "api"] as const)[i % 4], outcome),
  ),
  review,
  baseline: { "src/app.ts": "9f86d081884c7d65", "README.md": "60303ae22b998861" },
  owners: {
    "src/app.ts": { hash: "2c26b46b68ffc68f", by: ["tester", "designer"] },
    "docs/notes.md": { hash: "", by: [] },
  },
  grace: 1,
  budgetWarned: true,
  retired: usage(5000, 1000, 700),
};

const docs: Saved = {
  workspace: {
    name: "Sample docs site (ภาษาไทย)",
    cwd: "/work/sample-docs",
    permission: "read",
    allow: [],
    instructions: "",
    orchestrator: { agent: "codex", model: "", effort: "" },
    fallbacks: [],
    roster: [],
    agents: ["claude", "codex"],
    budget: 0,
    maxWorkers: 0,
    review: false,
    id: DOCS,
    createdAt: T0 + 100_000,
  },
  sessions: [
    {
      name: "orchestrator",
      role: "orchestrator",
      agent: "codex",
      model: "",
      effort: "",
      cliSessionId: null,
      status: "idle",
      inbox: [],
      shared: true,
      fallback: 0,
      sharedRev: 0,
      protocolStrikes: 0,
      boardRev: 0,
      usage: usage(0, 0, 0),
    },
  ],
  log: [
    { id: 1, at: T0 + 100_500, kind: "message", from: "user", to: "orchestrator", text: "ช่วยเขียนหน้าแรกให้หน่อย" },
  ],
  paused: true,
  autoTurns: 7,
  shared: { text: "", rev: 0, by: "", at: 0 },
  board: { goal: "", tasks: [], rev: 0 },
  turns: [],
  grace: 0,
  budgetWarned: false,
  retired: usage(0, 0, 0),
};

/** Fences and other backticks inside the replies below. */
const FENCE = "`".repeat(3);

const feedSession = (
  name: string,
  agent: AgentKind,
  role: "orchestrator" | "worker",
  model: string,
  effort: string,
  used: Usage,
): Saved["sessions"][number] => ({
  name,
  role,
  agent,
  model,
  effort,
  cliSessionId: null,
  status: "idle",
  inbox: [],
  shared: true,
  fallback: 0,
  sharedRev: 0,
  protocolStrikes: 0,
  boardRev: 0,
  usage: used,
});

const lines = (n: number, text: (i: number) => string) => Array.from({ length: n }, (_, i) => text(i + 1)).join("\n");

const forward = (
  id: number,
  at: number,
  from: string,
  to: string,
  report: NonNullable<LogEntry["report"]>,
): LogEntry => ({
  id,
  at,
  kind: "message",
  from,
  to,
  text: reportText(report),
  handoff: true,
});

const testerReport = {
  status: "done",
  body: "changed: src/wishlist.ts, tests/wishlist.test.ts\ncheck: npm test passes (42 tests)\nnote: the cart tests were left alone",
} as const;
const designerReport = {
  status: "partial",
  body: "changed: assets/heart.svg\nleft: the pressed state\nneed: the brand red\nPlease tell me which red.",
} as const;
const scribeReport = {
  status: "blocked",
  body: "need: a decision on the wording\nwhy: the brief has two versions of the empty state",
} as const;
const failedReport = {
  status: "failed",
  body: "check: npm test fails in tests/cart.test.ts\nwhy: the price helper returns a string",
} as const;

const note = (id: number, at: number, key: MessageKey, params?: Params, stat?: TurnStat): LogEntry => ({
  id,
  at,
  kind: "notice",
  from: "app",
  text: translate("en", key, params),
  key,
  ...(params ? { params } : {}),
  ...(stat ? { stat } : {}),
});

/** A workspace with one of every kind of feed entry, for the side-by-side check of the feed. */
const feed: Saved = {
  workspace: {
    name: "Sample feed",
    cwd: "/work/sample-feed",
    permission: "full",
    allow: [],
    instructions: "",
    orchestrator: { agent: "claude", model: "sonnet", effort: "high" },
    fallbacks: [],
    roster: [
      { name: "tester", agent: "codex", model: "gpt-5", effort: "medium", shared: "" },
      { name: "designer", agent: "agy", model: "", effort: "", shared: "" },
      { name: "scribe", agent: "api", model: "local-llm/tiny", effort: "", shared: "" },
    ],
    agents: ["claude", "codex", "agy", "api"],
    budget: 400_000,
    maxWorkers: 0,
    review: false,
    id: FEED,
    createdAt: T0 - 100_000,
  },
  sessions: [
    feedSession("orchestrator", "claude", "orchestrator", "sonnet", "high", usage(210_000, 150_000, 18_000)),
    feedSession("tester", "codex", "worker", "gpt-5", "medium", usage(60_000, 20_000, 4000)),
    feedSession("designer", "agy", "worker", "", "", usage(15_000, 0, 2500)),
    feedSession("scribe", "api", "worker", "local-llm/tiny", "", usage(9000, 0, 1200)),
  ],
  log: [
    // Turn 1: a question to the orchestrator, its markdown answer, and what it handed to the workers.
    {
      id: 1,
      at: T0 + 1000,
      kind: "message",
      from: "user",
      to: "orchestrator",
      text: "Add a wishlist page with a heart button on each product card.",
      meta: "sonnet high",
    },
    {
      id: 2,
      at: T0 + 2000,
      kind: "reply",
      from: "orchestrator",
      agent: "claude",
      text: [
        "## Wishlist plan",
        "",
        "I added a **heart button** to every product card and a `/wishlist` page. The *list view* is done and the ~~old banner~~ is gone. See the [design notes](https://example.com/notes) for the details.",
        "",
        "1. Store the ids in `localStorage` under `wishlist`.",
        "2. Draw the heart in `ProductCard`:",
        "   - filled when the id is saved",
        "   - an outline otherwise",
        "3. Add the page at `/wishlist`.",
        "",
        "> The cart count must not change when a heart is pressed.",
        "",
        `${FENCE}ts`,
        "// src/wishlist.ts",
        "export function toggle(ids: string[], id: string): string[] {",
        "  return ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]; // add or remove",
        "}",
        FENCE,
        "",
        "| File | Change | Lines |",
        "| --- | --- | ---: |",
        "| `src/wishlist.ts` | new | 42 |",
        "| `src/ProductCard.tsx` | heart button | 18 |",
        "| `README.md` | usage note | 6 |",
        "",
        "---",
        "",
        "สรุปเป็นภาษาไทย: เพิ่มปุ่มหัวใจในการ์ดสินค้าทุกใบ และหน้ารายการโปรดใหม่ใช้งานได้แล้ว ลองกดดูได้เลย",
      ].join("\n"),
      stat: turn(1, "orchestrator", "claude", "ok"),
    },
    {
      id: 3,
      at: T0 + 3000,
      kind: "message",
      from: "orchestrator",
      to: "tester",
      text: "Run the checkout tests and add tests for the wishlist.",
      meta: "gpt-5 medium",
      handoff: true,
    },
    {
      id: 4,
      at: T0 + 3100,
      kind: "message",
      from: "orchestrator",
      to: "designer",
      text: "Draw the heart in three states: empty, filled and pressed.\nKeep it 24px.",
      handoff: true,
    },
    { id: 5, at: T0 + 4000, kind: "activity", from: "tester", text: "read src/wishlist.ts" },
    { id: 6, at: T0 + 4100, kind: "activity", from: "tester", text: "edited tests/wishlist.test.ts" },
    { id: 7, at: T0 + 4200, kind: "activity", from: "tester", text: "ran npm test" },
    { id: 8, at: T0 + 4300, kind: "activity", from: "designer", text: "wrote assets/heart.svg" },
    {
      id: 9,
      at: T0 + 5000,
      kind: "reply",
      from: "tester",
      agent: "codex",
      text: "All green. I added three tests for the wishlist and ran the whole suite once more.",
      stat: turn(2, "tester", "codex", "done"),
      report: testerReport,
    },
    forward(10, T0 + 5100, "tester", "orchestrator", testerReport),
    forward(11, T0 + 5200, "tester", "designer", testerReport),
    {
      id: 12,
      at: T0 + 6000,
      kind: "reply",
      from: "designer",
      agent: "agy",
      text: "",
      stat: turn(3, "designer", "agy", "partial"),
      report: designerReport,
    },
    forward(13, T0 + 6100, "designer", "orchestrator", designerReport),
    {
      id: 14,
      at: T0 + 7000,
      kind: "reply",
      from: "scribe",
      agent: "api",
      text: "I could not pick between the two empty states.",
      stat: turn(4, "scribe", "api", "blocked"),
      report: scribeReport,
    },
    forward(15, T0 + 7100, "scribe", "orchestrator", scribeReport),
    // Turn 2: a message to one worker that is long enough to be folded, and its long reply.
    {
      id: 16,
      at: T0 + 60_000,
      kind: "message",
      from: "user",
      to: "tester",
      text: `Please also check the cart. Things to look at:\n${lines(24, (i) => `${i}. The cart total after ${i} heart presses stays the same.`)}`,
    },
    { id: 17, at: T0 + 60_500, kind: "activity", from: "tester", text: "ran npm test -- cart" },
    {
      id: 18,
      at: T0 + 61_000,
      kind: "reply",
      from: "tester",
      agent: "codex",
      text: `Findings:\n\n${lines(26, (i) => `- case ${i}: the total is **${i * 10}** and matches the price list`)}`,
      stat: turn(5, "tester", "codex", "failed"),
      report: failedReport,
    },
    forward(19, T0 + 61_100, "tester", "orchestrator", failedReport),
    // Notices of every tone.
    note(20, T0 + 62_000, "note.failed", { name: "scribe", error: "the provider answered 502" }),
    note(
      21,
      T0 + 62_100,
      "note.retry",
      { name: "scribe", n: 2, time: "17:30", error: "rate limited" },
      turn(6, "scribe", "api", "retry"),
    ),
    note(22, T0 + 62_200, "note.budgetWarn", { used: "340K", budget: "400K" }),
    note(23, T0 + 62_300, "note.reviewWaiting", { n: 2 }),
    note(24, T0 + 62_400, "note.reviewApproved", { n: 2 }),
    note(25, T0 + 62_500, "note.primary", { agent: "claude" }),
    note(26, T0 + 62_600, "note.sharedByUser", { rev: 2 }),
    note(27, T0 + 62_700, "note.serverStopped", { name: "tester" }),
    // A message the app held back.
    {
      id: 28,
      at: T0 + 62_800,
      kind: "message",
      from: "app",
      to: "designer",
      text: "Resend the mock-ups.",
      unsent: true,
    },
    // Turn 3: Thai, to the orchestrator.
    {
      id: 29,
      at: T0 + 120_000,
      kind: "message",
      from: "user",
      to: "orchestrator",
      text: "ช่วยสรุปผลการทดสอบทั้งหมดให้หน่อย แล้วบอกด้วยว่าอะไรที่ยังเหลือ",
    },
    {
      id: 30,
      at: T0 + 121_000,
      kind: "reply",
      from: "orchestrator",
      agent: "claude",
      text: "ผลการทดสอบมีดังนี้:\n\n- การทดสอบรายการโปรดผ่านทั้งหมด **42 รายการ**\n- การทดสอบตะกร้าสินค้าล้มเหลว 1 รายการ เพราะฟังก์ชันราคาคืนค่าเป็นข้อความ\n- ภาพหัวใจยังเหลือสถานะ `pressed`\n\nถ้าเห็นด้วย ฉันจะให้ผู้ทดสอบแก้ฟังก์ชันราคาก่อน",
      stat: turn(7, "orchestrator", "claude", "ok"),
    },
  ],
  paused: false,
  autoTurns: 3,
  shared: {
    text: "Goal: ship the wishlist.\nDecided: ids live in localStorage.\ntester owns tests/, designer owns assets/.\nOpen: the brand red and the empty state wording.",
    rev: 2,
    by: "user",
    at: T0 + 62_600,
  },
  board: {
    goal: "Ship the wishlist",
    tasks: [
      { id: 1, title: "Add the heart button", owner: "orchestrator", status: "done", at: T0 + 2000 },
      { id: 2, title: "Draw the three heart states", owner: "designer", status: "partial", at: T0 + 6000 },
      { id: 3, title: "Fix the cart price helper", owner: "tester", status: "doing", at: T0 + 61_000 },
      { id: 4, title: "Write the empty state", owner: "", status: "todo", at: T0 + 7000 },
    ],
    rev: 3,
  },
  turns: (
    ["ok", "done", "partial", "blocked", "failed", "retry", "ok", "stopped", "error", "done", "ok", "done"] as const
  ).map((outcome, i) =>
    turn(
      i + 1,
      ["orchestrator", "tester", "designer", "scribe"][i % 4],
      (["claude", "codex", "agy", "api"] as const)[i % 4],
      outcome,
    ),
  ),
  grace: 0,
  budgetWarned: true,
  retired: usage(4000, 0, 300),
};

/** A workspace waiting on the user's review of a batch, for the review card. */
const held: Saved = {
  workspace: {
    ...feed.workspace,
    name: "Sample review",
    cwd: "/work/sample-review",
    orchestrator: { agent: "claude", model: "", effort: "" },
    roster: [{ name: "tester", agent: "codex", model: "gpt-5", effort: "medium", shared: "" }],
    agents: ["claude", "codex"],
    budget: 0,
    review: true,
    id: HELD,
    createdAt: T0 - 200_000,
  },
  sessions: [
    feedSession("orchestrator", "claude", "orchestrator", "", "", usage(1000, 0, 200)),
    feedSession("tester", "codex", "worker", "gpt-5", "medium", usage(0, 0, 0)),
  ],
  log: [
    { id: 1, at: T0 + 1000, kind: "message", from: "user", to: "orchestrator", text: "Add a wishlist and test it." },
    {
      id: 2,
      at: T0 + 2000,
      kind: "reply",
      from: "orchestrator",
      agent: "claude",
      text: "I split the work in two. Check it before I send it out.",
      stat: turn(1, "orchestrator", "claude", "ok"),
    },
    note(3, T0 + 3000, "note.reviewWaiting", { n: 2 }),
  ],
  paused: false,
  autoTurns: 0,
  shared: { text: "", rev: 0, by: "", at: 0 },
  board: { goal: "", tasks: [], rev: 0 },
  turns: [turn(1, "orchestrator", "claude", "ok")],
  review,
  grace: 0,
  budgetWarned: false,
  retired: usage(0, 0, 0),
};

/** A team in every state a card of the right rail has, over a folder the parity tool makes a git repository of. */
const rail: Saved = {
  workspace: {
    ...feed.workspace,
    name: "Sample rail",
    // The parity tool and the tests put a real folder here: the Files and Git tabs read it.
    cwd: "/work/sample-rail",
    orchestrator: { agent: "claude", model: "sonnet", effort: "high" },
    fallbacks: [{ agent: "codex", model: "gpt-5", effort: "medium" }],
    roster: [
      { name: "tester", agent: "codex", model: "gpt-5", effort: "medium", shared: "" },
      { name: "designer", agent: "agy", model: "", effort: "", shared: "" },
      { name: "scribe", agent: "api", model: "local-llm/tiny", effort: "", shared: "" },
      { name: "writer", agent: "codex", model: "", effort: "", shared: "" },
    ],
    budget: 0,
    id: RAIL,
    createdAt: T0 - 300_000,
  },
  sessions: [
    {
      ...feedSession("orchestrator", "claude", "orchestrator", "sonnet", "high", usage(210_000, 150_000, 18_000)),
      fallback: 1,
    },
    {
      ...feedSession("tester", "codex", "worker", "gpt-5", "medium", usage(60_000, 20_000, 4000)),
      status: "error",
      error: "codex exited with code 1: the usage limit was reached, try again at 9:30 AM.",
    },
    {
      ...feedSession("designer", "agy", "worker", "", "", usage(15_000, 0, 2500)),
      // The parity tool moves this to tomorrow morning: a timer past 24 days would fire at once.
      retry: { at: T0 + 3600_000 * 24 * 365 * 5, attempt: 2, kind: "transient" },
    },
    { ...feedSession("scribe", "api", "worker", "local-llm/tiny", "", usage(9000, 0, 1200)), shared: false },
  ],
  log: [
    { id: 1, at: T0 + 1000, kind: "message", from: "user", to: "orchestrator", text: "Ship the wishlist." },
    {
      id: 2,
      at: T0 + 2000,
      kind: "reply",
      from: "orchestrator",
      agent: "claude",
      text: "I split the work between the testers and the designer.",
      stat: turn(1, "orchestrator", "claude", "ok"),
    },
  ],
  paused: false,
  autoTurns: 0,
  shared: { text: "", rev: 0, by: "", at: 0 },
  board: {
    goal: "Ship the wishlist",
    tasks: [
      { id: 1, title: "Add the heart button", owner: "orchestrator", status: "done", at: T0 + 2000 },
      { id: 2, title: "Draw the three heart states", owner: "designer", status: "partial", at: T0 + 6000 },
      { id: 3, title: "Fix the cart price helper", owner: "tester", status: "doing", at: T0 + 61_000 },
      { id: 4, title: "Write the empty state", owner: "", status: "todo", at: T0 + 7000 },
      { id: 5, title: "Pick the brand red", owner: "scribe", status: "blocked", at: T0 + 8000 },
      { id: 6, title: "Run the checkout tests", owner: "tester", status: "failed", at: T0 + 9000 },
    ],
    rev: 6,
  },
  turns: [turn(1, "orchestrator", "claude", "ok")],
  grace: 0,
  budgetWarned: false,
  retired: usage(0, 0, 0),
};

/** A file from before the shared context, the board, fallbacks, the budget and the rest existed. */
const legacy = {
  workspace: {
    id: LEGACY,
    createdAt: T0 + 200_000,
    name: "Sample legacy",
    cwd: "/work/sample-legacy",
    permission: "full",
    instructions: "Old file.",
    orchestrator: { agent: "claude", model: "", effort: "" },
    roster: [{ name: "helper", agent: "codex", model: "", effort: "" }],
  },
  sessions: [
    {
      name: "orchestrator",
      role: "orchestrator",
      agent: "claude",
      model: "",
      effort: "",
      cliSessionId: null,
      status: "idle",
      inbox: [{ id: 1, from: "user", text: "Hello" }],
    },
  ],
  log: [{ id: 1, at: T0 + 200_100, kind: "message", from: "user", to: "orchestrator", text: "Hello" }],
  paused: false,
  autoTurns: 0,
};

// What the page and server pass each other, one list per type: every variant, and each optional field once.
// publicSession lets `briefed` through its rest spread; the page's Session type does not have it.
const sessions = storefront.sessions.map((s) => {
  const { briefed: _, ...session } = publicSession(s) as Session & { briefed?: boolean };
  return session;
});
const health = (state: Health["state"], extra: Partial<Health>): Health => ({
  state,
  lastOutputAt: T0 + 1000,
  cpu: 0.5,
  procs: [{ pid: 4242, name: "node", cmd: "node server.js" }],
  output: "",
  checkedAt: T0 + 2000,
  ...extra,
});
const healths: Health[] = [
  health("quiet", {}),
  health("busy", { cpu: 2.25, output: "compiling" }),
  health("waiting", { cpu: null, hint: "Proceed? (y/n)", procs: [] }),
  health("stalled", { cpu: 0.125 }),
];
const state: WorkspaceState = {
  workspace: storefront.workspace,
  sessions,
  log: storefront.log,
  paused: false,
  drafts: { orchestrator: "half-typed" },
  thinking: { tester: "Reading the cart tests..." },
  health: { tester: healths[1] },
  shared: storefront.shared,
  board: storefront.board,
  turns: storefront.turns,
  review,
  retired: usage(5000, 1000, 700),
};
const idle: WorkspaceState = { ...state, sessions: [], log: [], drafts: {}, thinking: {}, health: {}, review: null };

const events: StreamEvent[] = [
  { type: "snapshot", state },
  { type: "log", entry: storefront.log[1] },
  { type: "session", session: sessions[1] },
  { type: "removed", name: "scribe", retired: usage(900, 0, 120) },
  { type: "draft", name: "orchestrator", text: "half-typed" },
  { type: "thinking", name: "tester", text: "Reading..." },
  { type: "health", name: "tester", health: healths[2] },
  { type: "health", name: "tester", health: null },
  { type: "paused", paused: true },
  { type: "shared", shared: storefront.shared },
  { type: "board", board: storefront.board },
  { type: "turn", stat: storefront.turns[0] },
  { type: "review", review },
  { type: "review", review: null },
  { type: "workspace", workspace: storefront.workspace },
];

const gitOps: GitOp[] = [
  { op: "init" },
  { op: "stageAll" },
  { op: "unstageAll" },
  { op: "abortMerge" },
  { op: "fetch" },
  { op: "pull" },
  { op: "push" },
  { op: "stage", paths: ["a.ts"] },
  { op: "unstage", paths: ["a.ts", "b/c.ts"] },
  { op: "discard", paths: ["d.md"] },
  { op: "commit", message: "feat: x" },
  { op: "commit", message: "fix: y", amend: true, all: true },
  { op: "switch", branch: "main" },
  { op: "merge", branch: "dev" },
  { op: "branch", name: "topic" },
  { op: "branch", name: "topic", from: "main", switch: true },
  { op: "deleteBranch", branch: "old" },
  { op: "deleteBranch", branch: "old", force: true },
  { op: "renameBranch", branch: "a", name: "b" },
  { op: "stash" },
  { op: "stash", message: "wip" },
  { op: "stashApply", ref: "stash@{0}" },
  { op: "stashPop", ref: "stash@{1}" },
  { op: "stashDrop", ref: "stash@{2}" },
  { op: "revert", sha: "abc1234" },
];

const overviews: GitOverview[] = [
  {
    state: "ok",
    branch: "main",
    head: "abc1234",
    upstream: "origin/main",
    ahead: 1,
    behind: 2,
    merging: true,
    branches: [
      {
        name: "main",
        remote: false,
        current: true,
        sha: "abc1234",
        subject: "feat: x",
        at: T0,
        upstream: "origin/main",
        ahead: 1,
        behind: 2,
      },
      { name: "origin/main", remote: true, current: false, sha: "def5678", subject: "fix: y", at: T0 - 1000 },
      {
        name: "old",
        remote: false,
        current: false,
        sha: "0123abc",
        subject: "wip",
        at: T0 - 2000,
        upstream: "origin/old",
        gone: true,
      },
    ],
    remotes: ["origin"],
    stashes: [{ ref: "stash@{0}", subject: "WIP on main" }],
    log: [
      {
        sha: "abc1234abc1234abc1234abc1234abc1234abc12",
        short: "abc1234",
        author: "Sam",
        at: T0,
        refs: "HEAD -> main, origin/main",
        subject: "feat: x",
      },
    ],
  },
  {
    state: "ok",
    branch: null,
    head: "",
    ahead: 0,
    behind: 0,
    merging: false,
    branches: [],
    remotes: [],
    stashes: [],
    log: [],
  },
  {
    state: "nogit",
    branch: null,
    head: "",
    ahead: 0,
    behind: 0,
    merging: false,
    branches: [],
    remotes: [],
    stashes: [],
    log: [],
  },
];

const changes: WorkspaceChanges[] = [
  {
    state: "ok",
    files: [
      { path: "src/a.ts", kind: "modified", staged: true, unstaged: true, by: ["tester"] },
      { path: "src/b.ts", kind: "added", staged: true, unstaged: false, by: [] },
      { path: "src/c.ts", kind: "deleted", staged: false, unstaged: true },
      { path: "src/new.ts", from: "src/old.ts", kind: "renamed", staged: true, unstaged: false },
      { path: "notes.md", kind: "untracked", staged: false, unstaged: true, conflict: true },
    ],
    baselined: true,
    at: T0,
  },
  { state: "norepo", files: [], baselined: false, at: T0 },
];

const files: FileEntry[] = [
  { name: "src", dir: true },
  { name: "link", dir: true, link: true },
  { name: "dist", dir: true, ignored: true },
  { name: "README.md", dir: false, size: 1234 },
];
const folders: FolderList[] = [
  {
    path: "C:\\work",
    parent: "C:\\",
    home: "C:\\Users\\sam",
    roots: ["C:\\", "D:\\"],
    dirs: ["a", "b"],
    truncated: false,
  },
  { path: "/", parent: null, home: "/home/sam", roots: ["/"], dirs: [], truncated: true },
];
const suggestions: Suggestions[] = [
  {
    items: [
      { label: "map", insert: "map", kind: 2, detail: "(fn) => T[]", from: 3 },
      { label: "length", insert: "length" },
    ],
    incomplete: true,
  },
  { items: [], incomplete: false },
];
const graph: GraphNode[] = [
  {
    name: "wishlist",
    knowledge: ["Lists saved items.", "Keyed by user id."],
    spans: [
      { file: "src/wishlist.ts", from: 10, to: 40, head: "export function wishlist() {", tail: "}" },
      { file: "src/gone.ts", from: 1, to: 2, head: "x", tail: "y", stale: true },
    ],
    links: ["cart"],
  },
  { name: "cart", knowledge: [], spans: [], links: [] },
];
const views: FileView[] = [
  { path: "src/a.ts", size: 10, mtime: 1_700_000_000_123.5, text: "const a = 1;\n" },
  { path: "big.log", size: 900_000, mtime: 1_700_000_000_000.25, text: "...", truncated: true },
  { path: "app.exe", size: 5_000_000, mtime: 1_700_000_000_000.75, binary: true },
  { path: "logo.png", size: 4096, mtime: 1_700_000_000_001.5, image: true },
];
const diffs: FileDiff[] = [
  {
    path: "src/a.ts",
    parts: [
      { layer: "staged", text: "@@ -1 +1 @@\n-a\n+b\n" },
      { layer: "unstaged", text: "" },
      { layer: "new", text: "", binary: true },
    ],
    truncated: true,
  },
];
const commands: CliCommand[] = [
  { name: "compact", description: "Free up context", kind: "command", source: "builtin", hint: "[instructions]" },
  { name: "tdd", description: "Test first", kind: "skill", source: "project" },
  { name: "caveman", description: "Short replies", kind: "skill", source: "user" },
  { name: "figma", description: "Figma", kind: "plugin", source: "plugin", id: "figma@openai-curated" },
];
const updates: UpdateInfo[] = [
  {
    current: "0.1.0",
    latest: "0.2.0",
    available: true,
    notes: "## 0.2.0\n- a fix",
    url: "https://example.test/r/0.2.0",
    canUpdate: true,
    reason: "",
    phase: "install",
  },
  {
    current: "0.1.0",
    latest: null,
    available: false,
    notes: "",
    url: "",
    canUpdate: false,
    reason: "Not a git clone.",
    phase: null,
  },
  ...(["fetch", "merge", "submodules", "restart"] as const).map<UpdateInfo>((phase) => ({
    current: "0.1.0",
    latest: "0.1.1",
    available: true,
    notes: "",
    url: "u",
    canUpdate: true,
    reason: "",
    phase,
  })),
];
const skills: SkillInfo[] = [
  { name: "tdd", description: "Test first", installed: ["claude", "codex"], everywhere: false },
  { name: "my-flow", description: "Drafted here", installed: [], learned: true, everywhere: true },
];
const catalog: Catalog = {
  claude: {
    models: [
      { id: "sonnet", label: "Sonnet", efforts: ["low", "high"] },
      { id: "haiku", label: "Haiku", efforts: [] },
      { id: "opus", label: "Opus" },
    ],
    efforts: ["low", "high", "max"],
  },
  codex: { models: [{ id: "gpt-5", label: "GPT-5" }], efforts: ["low", "medium", "high"] },
  agy: { models: [], efforts: [] },
  api: { models: [{ id: "local-llm/tiny", label: "Local LLM · Tiny", efforts: [] }], efforts: [] },
};
const providers: Provider[] = [
  {
    id: "local-llm",
    name: "Local LLM",
    baseUrl: "http://127.0.0.1:11434/v1",
    models: [{ id: "tiny", label: "", efforts: [] }],
    hasKey: false,
  },
  { id: "cloud", name: "Cloud", baseUrl: "https://api.example.test/v1", models: [], hasKey: true },
];
const providerInputs: ProviderInput[] = [
  {
    name: "Local LLM",
    baseUrl: "http://127.0.0.1:11434/v1",
    models: [{ id: "tiny", label: "Tiny", efforts: [{ name: "low", params: { reasoning_effort: "low" } }] }],
  },
  { name: "Cloud", baseUrl: "https://api.example.test/v1", apiKey: "", models: [] },
];
const defaults: WorkspaceDefaults[] = [
  {
    orchestrator: { agent: "claude", model: "", effort: "" },
    agents: ["claude", "codex", "agy", "api"],
    permission: "edit",
    budget: 0,
    maxWorkers: 6,
    review: false,
  },
];
const boardEdits: BoardEdit[] = [
  { op: "goal", goal: "Ship it" },
  { op: "add", title: "Write tests", owner: "tester" },
  { op: "status", id: 3, status: "blocked" },
  { op: "remove", id: 3 },
];

/** The synthetic data folder: each file as the Bun app writes it. */
const providerList = [
  {
    id: "local-llm",
    name: "Local LLM",
    baseUrl: "http://127.0.0.1:11434/v1",
    apiKey: "",
    models: [
      {
        id: "qwen2.5-coder",
        label: "Qwen Coder",
        efforts: [
          { name: "low", params: { reasoning_effort: "low" } },
          {
            name: "high",
            params: {
              reasoning_effort: "high",
              temperature: 0.2,
              extra_body: { think: true, budget: 4096, tags: [] },
              stop: ["###", "\n\n"],
              seed: null,
              // Whole-number keys: JSON.stringify writes them first, smallest first, whatever order they were added in.
              logit_bias: { "50256": -100, "7": 1 },
            },
          },
          { name: "plain", params: {} },
        ],
      },
      { id: "tiny", label: "", efforts: [] },
    ],
  },
  { id: "cloud", name: "Cloud", baseUrl: "https://api.example.test/v1", apiKey: "sk-synthetic-not-a-key", models: [] },
];

const commandNames = {
  "claude:f:\\work\\sample-storefront": ["compact", "review", "init"],
  "claude:/work/sample-docs": [],
};

const conversations: Record<string, Message[]> = {
  "aaaaaaaa-1111-4111-8111-aaaaaaaaaaaa": [
    { role: "user", content: "Read package.json and tell me the name." },
    {
      role: "assistant",
      content: null,
      tool_calls: [
        { id: "call_0_0", type: "function", function: { name: "read", arguments: '{"path":"package.json"}' } },
        { id: "call_0_1", type: "function", function: { name: "read", arguments: "{" } },
      ],
    },
    { role: "tool", tool_call_id: "call_0_0", content: '{ "name": "sample" }' },
    { role: "tool", tool_call_id: "call_0_1", content: "error: the arguments are not valid JSON" },
    {
      role: "user",
      content: [
        { type: "text", text: "Screenshot of the page:" },
        { type: "image_url", image_url: { url: "data:image/png;base64,iVBORw0KGgo=" } },
      ],
    },
    { role: "assistant", content: `The name is "sample". ${NASTY}` },
  ],
  "bbbbbbbb-2222-4222-8222-bbbbbbbbbbbb": [
    { role: "system", content: "You are a coding assistant." },
    { role: "user", content: "Run the tests." },
    {
      role: "assistant",
      content: "Running them.",
      tool_calls: [
        { id: "call_0_0", type: "function", function: { name: "shell", arguments: '{"command":"npm test"}' } },
      ],
    },
    { role: "tool", tool_call_id: "call_0_0", content: "not run: the turn was stopped" },
    { role: "assistant", content: "" },
  ],
};

/** The cases `translate` is checked on: every message with a `{name}` in it, filled with words; a few with more. */
function translations() {
  const cases: { locale: string; key: string; params?: Params; text: string }[] = [];
  const add = (locale: (typeof LOCALES)[number], key: string, params?: Params) =>
    cases.push({ locale, key, ...(params ? { params } : {}), text: translate(locale, key as MessageKey, params) });
  for (const locale of LOCALES) {
    let more = 0;
    for (const [key, text] of Object.entries(locale === "th" ? th : en)) {
      const names = [...new Set([...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]))];
      if (!names.length) continue;
      add(locale, key, Object.fromEntries(names.map((n) => [n, `<${n}>`])));
      if (more++ < 12) {
        add(locale, key, Object.fromEntries(names.map((n, i) => [n, 7 + i])));
        add(locale, key, Object.fromEntries(names.slice(1).map((n) => [n, n.toUpperCase()])));
      }
    }
    for (const key of ["app.tagline", "common.cancel", "common.save", "nav.empty", "prov.editName"]) {
      add(locale, key);
      add(locale, key, {});
      add(locale, key, { name: "ann", extra: 1 });
    }
    add(locale, "no.such.key");
    add(locale, "no.such.key", { name: "ann" });
  }
  return `[\n${cases.map((c) => `  ${JSON.stringify(c)}`).join(",\n")}\n]\n`;
}

/** Every file under desktop/fixtures, by path, as text. */
export function generate(): Record<string, string> {
  const out: Record<string, string> = {
    [`data/workspaces/${STORE}.json`]: serialize(storefront),
    [`data/workspaces/${DOCS}.json`]: serialize(docs),
    [`data/workspaces/${FEED}.json`]: serialize(feed),
    [`data/workspaces/${HELD}.json`]: serialize(held),
    [`data/workspaces/${RAIL}.json`]: serialize(rail),
    "data/workspaces/notes.txt": "not a workspace\n",
    "data/providers.json": JSON.stringify(providerList, null, 2),
    "data/cli-commands.json": JSON.stringify(commandNames),
    "legacy/workspace.json": JSON.stringify(legacy),
    // What the TypeScript makes of it: hydrate fills the missing fields in, as it does when the server starts.
    "golden/legacy-workspace.json": serialize(hydrate(structuredClone(legacy) as unknown as Saved)),
    "golden/translate.json": translations(),
    "wire.json": `${JSON.stringify(
      {
        WorkspaceState: [state, idle],
        StreamEvent: events,
        Session: [
          ...sessions,
          ...(["transient", "fatal", "unknown"] as const).map((kind) => ({
            ...sessions[1],
            retry: { at: T0, attempt: 0, kind },
          })),
        ],
        Health: healths,
        Review: [review],
        BoardEdit: boardEdits,
        GitOp: gitOps,
        GitOverview: overviews,
        WorkspaceChanges: changes,
        FileEntry: files,
        FolderList: folders,
        Suggestions: suggestions,
        GraphNode: graph,
        FileView: views,
        FileDiff: diffs,
        CliCommand: commands,
        UpdateInfo: updates,
        SkillInfo: skills,
        Catalog: [catalog],
        Provider: providers,
        ProviderInput: providerInputs,
        WorkspaceDefaults: defaults,
      },
      null,
      1,
    )}\n`,
  };
  for (const [id, messages] of Object.entries(conversations))
    out[`data/api-sessions/${id}.json`] = JSON.stringify(messages);
  return out;
}

if (import.meta.main) {
  for (const [file, text] of Object.entries(generate())) await Bun.write(path.join(DIR, file), text);
  console.log(`wrote desktop/fixtures`);
}
