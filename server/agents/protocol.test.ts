import assert from "node:assert/strict";
import { test } from "bun:test";
import { parseTaskLine, reportText } from "../../shared/types.ts";
import {
  boardBlock,
  formatMessages,
  interrogatePrompt,
  orchestratorPreamble,
  parseDispatches,
  sharedBlock,
  stuckMessage,
  teamBlock,
  transcript,
} from "./protocol.ts";

test("pulls dispatch blocks out and keeps the text for the user", () => {
  const reply = [
    "Plan: api first, then ui.",
    '<dispatch to="API" agent="Codex" model="gpt-6.3-astra" effort="High">',
    "Build POST /login.",
    "</dispatch>",
    "",
    "",
    "",
    "<dispatch to='db'>Add a users table.</dispatch>",
    '<dispatch   to="ui">Wire the form to <code>/login</code>.</dispatch>',
    "Waiting for both.",
  ].join("\n");

  const { rest, dispatches, errors } = parseDispatches(reply);

  assert.equal(rest, "Plan: api first, then ui.\n\nWaiting for both.");
  assert.deepEqual(errors, []);
  assert.deepEqual(dispatches, [
    {
      to: "api",
      agent: "codex",
      model: "gpt-6.3-astra",
      effort: "high",
      shared: undefined,
      body: "Build POST /login.",
    },
    {
      to: "db",
      agent: undefined,
      model: undefined,
      effort: undefined,
      shared: undefined,
      body: "Add a users table.",
    },
    {
      to: "ui",
      agent: undefined,
      model: undefined,
      effort: undefined,
      shared: undefined,
      body: "Wire the form to <code>/login</code>.",
    },
  ]);
});

test("treats code as content: inline code and fences inside a body are not protocol", () => {
  const text = 'Use `<dispatch to="x">` to message a worker.';
  assert.deepEqual(parseDispatches(text), {
    rest: text,
    dispatches: [],
    members: [],
    errors: [],
  });

  const body = "Run:\n```sh\nnpm test -- --grep '</dispatch>'\n```\nthen report.";
  const r = parseDispatches(`<dispatch to="api">${body}</dispatch>`);
  assert.deepEqual(r.errors, []);
  assert.equal(r.dispatches[0].body, body);
});

test("reports every format mistake and keeps the text readable", () => {
  const errorsOf = (text: string) => parseDispatches(text).errors;
  assert.match(errorsOf('<dispatch to="a">hi')[0], /no matching <\/dispatch>/);
  assert.match(errorsOf("hi</dispatch>")[0], /no opening/);
  assert.match(errorsOf('<dispatch to="a" modle="x">hi</dispatch>')[0], /unknown attribute "modle"/);
  assert.match(errorsOf('<dispatch to="a" to="b">hi</dispatch>')[0], /appears twice/);
  assert.match(errorsOf("<dispatch to=a>hi</dispatch>")[0], /cannot read the attributes/);
  assert.match(errorsOf("<dispatch>hi</dispatch>")[0], /missing to=/);
  assert.match(errorsOf('<dispatch to="user">hi</dispatch>')[0], /outside dispatch blocks/);
  assert.match(errorsOf('<dispatch to="App">hi</dispatch>')[0], /not a valid nickname/);
  assert.match(errorsOf('<dispatch to="Bad Name">hi</dispatch>')[0], /not a valid nickname/);
  assert.match(errorsOf('<dispatch to="a" agent="gpt">hi</dispatch>')[0], /agent must be/);
  assert.match(errorsOf('<dispatch to="a" shared="maybe">hi</dispatch>')[0], /shared must be/);
  assert.match(errorsOf('<dispatch to="a">  </dispatch>')[0], /empty/);
  assert.match(errorsOf('<dispatch to="a">x</dispatch><dispatch to="A">y</dispatch>')[0], /second block for "a"/);
  assert.match(errorsOf("<shared>a</shared><shared>b</shared>")[0], /2 <shared> blocks/);
  assert.match(errorsOf("<shared>a")[0], /no matching pair/);
  assert.ok(errorsOf('<dispatch to="a">x <dispatch to="b">y</dispatch>').length > 0);

  const fenced = 'Sending:\n```\n<dispatch to="a">x</dispatch>\n```';
  const r = parseDispatches(fenced);
  assert.match(r.errors[0], /inside a code fence/);
  assert.deepEqual(r.dispatches, []);
  assert.equal(r.rest, fenced);

  // Errors name the block they are about, and the good blocks are still parsed for the caller to hold back.
  const mixed = parseDispatches('<dispatch to="a">ok</dispatch>\n<dispatch to="b" agent="x">no</dispatch>');
  assert.deepEqual(mixed.errors, ['Block 2 (to="b"): agent must be claude, codex, agy, api']);
  assert.equal(mixed.dispatches.length, 2);
});

test("labels each batched message with its sender", () => {
  assert.equal(
    formatMessages([
      { from: "user", text: "hi" },
      { from: "api", text: "done" },
    ]),
    "[from user]\nhi\n\n[from api]\ndone",
  );
});

test("takes the shared block as the new shared context and reads shared= on dispatches", () => {
  const { rest, dispatches, shared } = parseDispatches(
    [
      "Plan ready.",
      "<shared>\nGoal: ship login\nOwner: api\n</shared>",
      '<dispatch to="rev" shared="no" effort="high">Review it.</dispatch>',
      '<dispatch to="api" shared="YES">Build it.</dispatch>',
      '<dispatch to="ui">Draw it.</dispatch>',
    ].join("\n"),
  );
  assert.equal(rest, "Plan ready.");
  assert.equal(shared, "Goal: ship login\nOwner: api");
  assert.deepEqual(
    dispatches.map((d) => [d.to, d.shared, d.effort]),
    [
      ["rev", "off", "high"],
      ["api", "on", undefined],
      ["ui", undefined, undefined],
    ],
  );
  assert.equal(parseDispatches("no blocks").shared, undefined);
  assert.equal(parseDispatches("<shared></shared>").shared, "");
});

test("marks a cleared shared context", () => {
  assert.match(sharedBlock({ text: "", rev: 3, by: "user", at: 0 }), /cleared/);
  assert.match(sharedBlock({ text: "Goal", rev: 3, by: "user", at: 0 }), /revision 3[\s\S]*Goal/);
});

test("transcript keeps the newest messages within the budget and skips the batch being resent", () => {
  const log = [1, 2, 3, 4].map((id) => ({
    id,
    at: 0,
    kind: "message" as const,
    from: "user",
    to: "orchestrator",
    text: "x".repeat(40),
  }));
  const out = transcript([...log, { id: 5, at: 0, kind: "notice", from: "app", text: "n" }], new Set([4]), 130);
  assert.equal(out.split("[user to orchestrator]").length - 1, 2); // ids 2 and 3; 1 is over budget, 4 is skipped
});

test("takes a worker's report out of the reply", () => {
  const r = parseDispatches(
    'Ran the suite twice.\n<report status="Done">\nchanged: server/auth.ts\ncheck: npm test 24/24 pass\n</report>',
  );
  assert.equal(r.rest, "Ran the suite twice.");
  assert.deepEqual(r.report, {
    status: "done",
    body: "changed: server/auth.ts\ncheck: npm test 24/24 pass",
  });
  assert.deepEqual(r.errors, []);
  assert.equal(reportText(r.report), "status: done\nchanged: server/auth.ts\ncheck: npm test 24/24 pass");

  // An unknown status keeps the block in the text, so the sender still gets all of it.
  const odd = parseDispatches("<report status='finished'>x</report>");
  assert.equal(odd.report, undefined);
  assert.equal(odd.rest, "<report status='finished'>x</report>");
  // A report shown in a code fence is an example, not a report.
  assert.equal(parseDispatches('```\n<report status="done">x</report>\n```').report, undefined);
});

test("transcript includes reports", () => {
  const log = [
    {
      id: 1,
      at: 0,
      kind: "reply" as const,
      from: "api",
      text: "",
      report: { status: "blocked" as const, body: "need: db schema" },
    },
  ];
  assert.equal(transcript(log, new Set()), "[api]\nstatus: blocked\nneed: db schema");
});

test("reads a plan and its task lines", () => {
  const r = parseDispatches(
    'Plan set.\n<plan goal="Ship login">\n- @api POST /login endpoint\n2. [ ] Login form\n\n</plan>',
  );
  assert.deepEqual(r.errors, []);
  assert.equal(r.rest, "Plan set.");
  assert.deepEqual(r.plan, {
    goal: "Ship login",
    items: [
      { owner: "api", title: "POST /login endpoint" },
      { owner: "", title: "Login form" },
    ],
  });
  assert.match(parseDispatches('<plan owner="x">a</plan>').errors[0], /unknown attribute "owner"/);
  assert.match(parseDispatches("<plan>a</plan><plan>b</plan>").errors[0], /2 <plan> blocks/);
  assert.match(parseDispatches("<plan>a").errors[0], /<plan> tag has no matching pair/);
  assert.equal(parseTaskLine("   "), null);
  assert.deepEqual(parseTaskLine("* [x] @UI_2 fix nav"), {
    owner: "ui_2",
    title: "fix nav",
  });
});

test("board block lists the goal and tasks", () => {
  const text = boardBlock({
    goal: "",
    rev: 2,
    tasks: [{ id: 1, title: "API", owner: "api", status: "doing", at: 0 }],
  });
  assert.equal(
    text,
    "[task board, revision 2. The user or the app changed it; it replaces any earlier version.]\ngoal: (none)\n- [doing] @api API\n[end of task board]",
  );
});

test("refuses protocol tags inside another block", () => {
  const lone = parseDispatches('<dispatch to="api">Do it.\n<shared>half a block</dispatch>');
  assert.equal(lone.errors.length > 0, true);
  const quoted = parseDispatches('<dispatch to="api">Do it.\n<shared>new goal</shared></dispatch>');
  assert.match(quoted.errors.join("\n"), /contains another protocol tag/);
  const inShared = parseDispatches('<shared>goal <dispatch to="api">x</dispatch></shared>');
  assert.match(inShared.errors.join("\n"), /contains another protocol tag/);
  // In code it is content.
  assert.deepEqual(parseDispatches('<dispatch to="api">Write `<shared>` blocks.</dispatch>').errors, []);
});

test("a report cannot swallow other protocol tags", () => {
  const r = parseDispatches('<report status="done"><shared>oops</report>\n<dispatch to="api">Go.</dispatch>');
  assert.match(r.errors.join("\n"), /contains another protocol tag/);
});

test("an unclosed report or a malformed closing tag is refused", () => {
  const r = parseDispatches('<report status="done">unclosed <dispatch to="api" agent="claude">Build.</dispatch>');
  assert.match(r.errors.join("\n"), /<report> tag has no matching/);
  assert.match(
    parseDispatches('<dispatch to="api">Go.</dispatch>\n</ dispatch>').errors.join("\n"),
    /not written exactly/,
  );
});

test("a stray closing tag inside a complete block is refused", () => {
  const r = parseDispatches('<shared>hello</report></shared><dispatch to="api" agent="claude">Build.</dispatch>');
  assert.match(r.errors.join("\n"), /contains another protocol tag/);
});

test("any report tag inside a block, and inline code in a plan goal", () => {
  assert.match(
    parseDispatches('<shared>text<report></shared><dispatch to="api" agent="claude">Build.</dispatch>').errors.join(
      "\n",
    ),
    /another protocol tag/,
  );
  const r = parseDispatches('<plan goal="Fix `api`">\n- [ ] @api Patch\n</plan>');
  assert.deepEqual(r.errors, []);
  assert.equal(r.plan?.goal, "Fix `api`");
});

test("a longer closing fence still closes, and custom tags that only start with a protocol name are text", () => {
  const fenced = parseDispatches('Example:\n```\n<dispatch to="api">Build.</dispatch>\n````\nDone.');
  assert.equal(fenced.dispatches.length, 0);
  const custom = parseDispatches(
    '<dispatch to="api" agent="claude">Render a <report-table> and a <plan-view>.</dispatch>',
  );
  assert.deepEqual(custom.errors, []);
  assert.equal(custom.dispatches.length, 1);
});

test("transcript leaves out skipped messages and user slash commands", () => {
  const log = [
    {
      id: 1,
      at: 0,
      kind: "message" as const,
      from: "user",
      to: "orchestrator",
      text: "Plan the work",
    },
    {
      id: 2,
      at: 0,
      kind: "message" as const,
      from: "user",
      to: "orchestrator",
      text: "/stop",
    },
    {
      id: 3,
      at: 0,
      kind: "message" as const,
      from: "user",
      to: "orchestrator",
      text: "still queued",
    },
  ];
  const t = transcript(log, new Set([3]));
  assert.match(t, /Plan the work/);
  assert.doesNotMatch(t, /\/stop|still queued/);
});

test("blocks in a blockquoted fence or multi-line inline code are not sent", () => {
  const quoted = parseDispatches('> ```\n> <dispatch to="api" agent="claude">Build.</dispatch>\n> ```');
  assert.equal(quoted.dispatches.length, 0);
  assert.match(quoted.errors.join("\n"), /inside a code fence/);
  const inline = parseDispatches('See `<dispatch to="api">\nBuild.</dispatch>` for the form.');
  assert.equal(inline.dispatches.length, 0);
  assert.match(inline.errors.join("\n"), /inline code/);
  assert.deepEqual(parseDispatches("Run ``a ` b`` and `npm test`.").errors, []);
});

test("blocks in list fences or indented code are not sent; empty settings are refused", () => {
  const listed = parseDispatches(
    'Steps:\n\n- Example:\n  ~~~xml\n  <dispatch to="api" agent="claude">Build.</dispatch>\n  ~~~',
  );
  assert.equal(listed.dispatches.length, 0);
  const indented = parseDispatches(
    'Example:\n\n    <dispatch to="api" agent="claude">\n    Build.\n    </dispatch>\n\nDone.',
  );
  assert.equal(indented.dispatches.length, 0);
  assert.match(parseDispatches('<dispatch to="api" model="">Build.</dispatch>').errors.join("\n"), /model is empty/);
  assert.match(parseDispatches('<dispatch to="api" effort=" ">Build.</dispatch>').errors.join("\n"), /effort is empty/);
});

test("code as the Markdown renderer sees it: nested, quoted indented and unclosed fences are not sent", () => {
  for (const text of [
    '- > ~~~xml\n  > <dispatch to="api" agent="claude">Build.</dispatch>\n  > ~~~',
    '>     <dispatch to="api" agent="claude">do it</dispatch>',
    'Example:\n\n~~~\n<dispatch to="api" agent="claude">Build.</dispatch>\n',
  ]) {
    const r = parseDispatches(text);
    assert.equal(r.dispatches.length, 0, text);
    assert.match(r.errors.join("\n"), /code fence or inline code/, text);
  }
  // A dispatch inside a list item is still a dispatch.
  assert.equal(
    parseDispatches('1. Send:\n\n    <dispatch to="api" agent="claude">Build.</dispatch>').dispatches.length,
    1,
  );
});

test("a multi-line block does not hide the code or the inline code next to it", () => {
  // An example right after a block is code, as the feed shows it.
  const shared = parseDispatches(
    '<shared>\nUse pnpm.\n</shared>\n```xml\n<dispatch to="api" agent="claude">Build.</dispatch>\n```',
  );
  assert.equal(shared.dispatches.length, 0);
  assert.match(shared.errors.join("\n"), /code fence or inline code/);
  // Inline code naming a tag inside a block's message is fine.
  const brief = parseDispatches('<dispatch to="api" agent="claude">\nTell me what `<shared>` means.\n</dispatch>');
  assert.deepEqual(brief.errors, []);
  assert.equal(brief.dispatches[0].body, "Tell me what `<shared>` means.");
  // A quoted report after a real one is an example: the real status stands.
  const report = parseDispatches(
    '<report status="blocked">\nneeds a key\n</report>\nA finished one reads `<report status="done">ok</report>`.',
  );
  assert.equal(report.report?.status, "blocked");
  // A NUL in the reply is text, not a marker of hidden code.
  assert.doesNotThrow(() => parseDispatches("odd \u00007\u0000 bytes `x`"));
});

test("the transcript leaves out handoff requests and notes, and stays short", () => {
  const at = 0;
  const log = [
    { id: 1, at, kind: "message" as const, from: "user", to: "lead", text: "build the login page" },
    { id: 2, at, kind: "message" as const, from: "app", to: "lead", text: "write a handoff note", handoff: true },
    { id: 3, at, kind: "reply" as const, from: "lead", text: "working on login", handoff: true },
    { id: 4, at, kind: "reply" as const, from: "lead", text: "x".repeat(5000) },
  ];
  const out = transcript(log, new Set());
  assert.ok(out.includes("build the login page"));
  assert.ok(!out.includes("handoff note") && !out.includes("working on login"));
  assert.ok(out.includes("(cut)") && out.length < 2000);
});

test("the team block shows each worker's settings, state and current task", () => {
  const usage = { input: 0, cached: 0, output: 0 };
  const base = { role: "worker" as const, cliSessionId: null, queued: 0, shared: true, fallback: 0, usage };
  const workers = [
    {
      ...base,
      name: "api",
      agent: "codex" as const,
      model: "gpt-x",
      effort: "high",
      status: "running" as const,
      queued: 2,
    },
    {
      ...base,
      name: "ui",
      agent: "agy" as const,
      model: "",
      effort: "",
      status: "error" as const,
      error: "usage\nlimit",
      shared: false,
    },
    {
      ...base,
      name: "qa",
      agent: "claude" as const,
      model: "",
      effort: "",
      status: "idle" as const,
      retry: { at: 1, attempt: 1, kind: "transient" as const },
    },
  ];
  const board = {
    rev: 1,
    goal: "",
    tasks: [{ id: 1, title: "POST /login", owner: "api", status: "doing" as const, at: 0 }],
  };
  const lines = teamBlock(workers, board).split("\n");
  assert.equal(lines[1], "- api: codex, model gpt-x, effort high; busy; 2 queued; task: POST /login");
  assert.equal(lines[2], "- ui: agy, model default, effort default; failed: usage limit; shared context hidden");
  assert.equal(lines[3], "- qa: claude, model default, effort default; waiting to retry");
});

test("reads member tags and refuses malformed ones", () => {
  const ok = parseDispatches(
    'Done.\n<member to="api" action="reset" agent="codex"/>\n<member to="ui" action="remove" />',
  );
  assert.deepEqual(ok.members, [
    { to: "api", action: "reset", agent: "codex" },
    { to: "ui", action: "remove" },
  ]);
  assert.deepEqual(ok.errors, []);
  assert.equal(ok.rest, "Done.");
  const bad = parseDispatches(
    '<member to="a" action="stop" agent="codex"/> <member to="b" action="kill"/> <member to="orchestrator" action="stop"/> <member to="c" action="stop"></member>',
  );
  assert.equal(bad.errors.length, 4);
  assert.match(bad.errors.join("\n"), /agent goes only with action="reset"/);
  assert.match(bad.errors.join("\n"), /action must be stop, reset, remove/);
  assert.match(bad.errors.join("\n"), /not a worker's nickname/);
  assert.match(bad.errors.join("\n"), /no <\/member>/);
  // SVG has a <stop> tag, and code is content: neither is a member action.
  const svg = parseDispatches('```svg\n<stop offset="0"/>\n<member name="x"/>\n```');
  assert.deepEqual([svg.members, svg.errors], [[], []]);
});

test("the preamble lists only the allowed CLIs and which of them make images", () => {
  const ws = {
    id: "w",
    createdAt: 0,
    name: "w",
    cwd: "C:/w",
    permission: "edit" as const,
    allow: [],
    instructions: "",
    orchestrator: { agent: "claude" as const, model: "", effort: "" },
    fallbacks: [],
    roster: [],
    agents: ["claude" as const, "codex" as const],
    budget: 0,
    maxWorkers: 0,
    review: false,
  };
  const one = { models: [{ id: "m1", label: "M1" }], efforts: ["low"] };
  const none = { models: [], efforts: [] };
  const text = orchestratorPreamble(ws, { claude: one, codex: one, agy: one, api: none }, "");
  assert.match(text, /^- claude: models m1; efforts low$/m);
  assert.match(text, /^- codex: models m1; efforts low; can generate images$/m);
  assert.doesNotMatch(text, /^- agy:/m);
  assert.match(text, /^Images: codex workers can generate images/m);
  assert.doesNotMatch(
    orchestratorPreamble({ ...ws, agents: ["claude"] }, { claude: one, codex: one, agy: one, api: none }, ""),
    /^Images:/m,
  );
  // The API agent with no provider set up is listed as one that cannot run.
  const api = orchestratorPreamble(
    { ...ws, agents: ["claude", "api"] },
    { claude: one, codex: one, agy: one, api: none },
    "",
  );
  assert.match(api, /^- api: no provider is set up in Settings, so it cannot run$/m);
  // A model that takes fewer efforts than its CLI, or none, says so.
  const agy = {
    models: [
      { id: "neon", label: "Neon", efforts: ["low", "high"] },
      { id: "carbon", label: "Carbon", efforts: ["low"] },
      { id: "orch", label: "Orch", efforts: [] },
    ],
    efforts: ["low", "high"],
  };
  const mixed = orchestratorPreamble(
    { ...ws, agents: ["claude", "agy"] },
    { claude: one, codex: one, agy, api: none },
    "",
  );
  assert.match(
    mixed,
    /^- agy: models neon, carbon \(efforts low\), orch \(no effort\); efforts low, high; can generate images$/m,
  );
});

test("/interrogate scopes to what the user names, else the changed files, else the branch", () => {
  assert.match(interrogatePrompt("the login flow", ["a.ts"]), /Scope: the login flow \(named by the user\)/);
  const files = Array.from({ length: 42 }, (_, i) => `f${i}.ts`);
  const listed = interrogatePrompt("", files);
  assert.match(listed, /f39\.ts and 2 more files/);
  assert.doesNotMatch(listed, /f40\.ts/);
  assert.match(interrogatePrompt("", []), /the branch's commits since it left its base branch/);
});

test("a stuck worker's message names what holds it and asks the orchestrator to act and tell the user", () => {
  const m = stuckMessage("coder", true, 5, ["npm run dev"], "...\nOk to proceed? (y)  ");
  assert.match(m, /^coder looks stuck: no output for 5 min, and its last output looks like a prompt/);
  assert.match(m, /Its processes: npm run dev/);
  assert.match(m, /Its last output: \.\.\. Ok to proceed\? \(y\)$/m);
  assert.match(m, /tell the user in one line/);
  assert.doesNotMatch(stuckMessage("coder", false, 4, [], ""), /Its processes|Its last output/);
});
