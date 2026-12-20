import { fromMarkdown } from "mdast-util-from-markdown";
import { gfmFromMarkdown } from "mdast-util-gfm";
import { gfm } from "micromark-extension-gfm";
import type { Nodes as MdNode } from "mdast";
import {
  AGENTS,
  REPORT_STATUSES,
  reportText,
  parseTaskLine,
  IMAGE_AGENTS,
  type AgentKind,
  type Board,
  type Catalog,
  type LogEntry,
  type PlanBlock,
  type Report,
  type ReportStatus,
  type Session,
  type SharedContext,
  type Workspace,
} from "../../shared/types.ts";

export interface Dispatch {
  to: string;
  agent?: string;
  model?: string;
  effort?: string;
  shared?: "on" | "off";
  body: string;
}

/** The orchestrator's <member> tag: stop a worker's turn, start its conversation over (on another CLI), or remove it. */
export interface MemberAction {
  to: string;
  action: (typeof MEMBER_ACTIONS)[number];
  agent?: AgentKind;
}
export const MEMBER_ACTIONS = ["stop", "reset", "remove"] as const;

export const NAME_RE = /^[a-z0-9][a-z0-9_-]{0,31}$/;
export const RESERVED_NAMES = new Set(["orchestrator", "user", "app"]);

const BLOCK_RE = /<dispatch(?![\w-])([^>]*)>([\s\S]*?)<\/dispatch>/gi;
const SHARED_RE = /<shared>([\s\S]*?)<\/shared>/gi;
const PLAN_RE = /<plan(?![\w-])([^>]*)>([\s\S]*?)<\/plan>/gi;
// One tag, self-closing: <member to="api" action="stop"/>. Not <stop>: SVG has a <stop> tag of its own.
const MEMBER_RE = /<member(?![\w-])([^>]*)>/gi;
const ATTR_RE = /\s*([A-Za-z_-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/y;
const ATTRS = ["to", "agent", "model", "effort", "shared"];
// Code is content, not protocol: an agent may show a block without sending it. What counts as code is what the
// feed's Markdown renderer (react-markdown with remark-gfm) shows as code, so both read a reply the same way.
function codeRanges(text: string): { start: number; end: number; block: boolean }[] {
  const out: { start: number; end: number; block: boolean }[] = [];
  const walk = (n: MdNode) => {
    if (
      (n.type === "code" || n.type === "inlineCode") &&
      n.position?.start.offset !== undefined &&
      n.position.end.offset !== undefined
    ) {
      out.push({
        start: n.position.start.offset,
        end: n.position.end.offset,
        block: n.type === "code",
      });
    } else if ("children" in n) n.children.forEach(walk);
  };
  walk(
    fromMarkdown(text, {
      // Without raw HTML: the feed shows a reply with its protocol blocks taken out, so a multi-line block is not an
      // HTML block that swallows the code after it.
      extensions: [gfm(), { disable: { null: ["htmlFlow", "htmlText"] } }],
      mdastExtensions: [gfmFromMarkdown()],
    }),
  );
  return out.sort((x, y) => x.start - y.start);
}
const TAG_RE = /<\/?dispatch(?![\w-])|<\/?shared>|<\/?plan(?![\w-])|<member(?![\w-])[^>]*\baction\s*=/i;
const REPORT_RE = /<report\s+status\s*=\s*(?:"([^"]*)"|'([^']*)')\s*>([\s\S]*?)<\/report>/gi;

function visibility(v: string | undefined): Dispatch["shared"] {
  const x = v?.trim().toLowerCase();
  if (x === "yes" || x === "on" || x === "true") return "on";
  if (x === "no" || x === "off" || x === "false") return "off";
  return undefined;
}

function readAttrs(raw: string, allowed = ATTRS): Record<string, string> | string {
  const attrs: Record<string, string> = {};
  let pos = 0;
  while (raw.slice(pos).trim()) {
    ATTR_RE.lastIndex = pos;
    const m = ATTR_RE.exec(raw);
    if (!m)
      return `cannot read the attributes at "${raw.slice(pos).trim().slice(0, 40)}": write each one as name="value"`;
    const k = m[1].toLowerCase();
    if (!allowed.includes(k)) return `unknown attribute "${m[1]}" (allowed: ${allowed.join(", ")})`;
    if (k in attrs) return `attribute "${k}" appears twice`;
    attrs[k] = (m[2] ?? m[3]).trim();
    pos = ATTR_RE.lastIndex;
  }
  return attrs;
}

export interface Parsed {
  /** What remains for the reader once every complete block is taken out. */
  rest: string;
  dispatches: Dispatch[];
  shared?: string;
  /** The orchestrator's plan: tasks not started yet, and the goal when it gives one. */
  plan?: PlanBlock;
  /** The orchestrator's <member> tags, in order. */
  members: MemberAction[];
  /** A worker's report. A report with an unknown status stays in `rest`, so nothing in it is lost. */
  report?: Report;
  /** Format mistakes. When there are any, the caller acts on none of the blocks. */
  errors: string[];
}

/** Pulls <dispatch> and <shared> blocks out of an agent's reply and checks their format strictly. */
export function parseDispatches(text: string): Parsed {
  // NUL marks hidden code below: one in the reply itself would be read as a marker.
  text = text.replaceAll("\u0000", "\uFFFD");
  const errors: string[] = [];
  const hidden: string[] = [];
  const blocks = new Set<number>();
  const hide = (s: string) => `\u0000${hidden.push(s) - 1}\u0000`;
  // eslint-disable-next-line no-control-regex -- NUL marks a masked span: it cannot occur in reply text.
  const unhide = (s: string) => s.replace(/\u0000(\d+)\u0000/g, (_, i: string) => hidden[Number(i)]);
  let masked = "";
  let at = 0;
  for (const r of codeRanges(text)) {
    if (r.start < at) continue;
    masked += text.slice(at, r.start) + hide(text.slice(r.start, r.end));
    if (r.block) blocks.add(hidden.length - 1);
    at = r.end;
  }
  masked += text.slice(at);

  let report: Report | undefined;
  const sharedBodies: string[] = [];
  // A protocol tag inside another block would be cut out or swallowed by it: refuse the reply instead.
  // Any opening or closing protocol tag counts, stray closers like </report> included.
  const inner = /<\s*\/?\s*(?:dispatch|shared|plan|report|member)(?![\w-])/i;
  const nested: [RegExp, string][] = [
    [BLOCK_RE, "a <dispatch> block"],
    [SHARED_RE, "the <shared> block"],
    [PLAN_RE, "the <plan> block"],
    [REPORT_RE, "the <report> block"],
  ];
  for (const [re, what] of nested) {
    for (const m of masked.matchAll(re))
      if (inner.test(m[m.length - 1]))
        errors.push(`${what} contains another protocol tag: write blocks one after another, never inside each other`);
  }
  let rest = masked.replace(
    REPORT_RE,
    (block: string, dq: string | undefined, sq: string | undefined, body: string) => {
      const status = (dq ?? sq ?? "").trim().toLowerCase() as ReportStatus;
      if (!REPORT_STATUSES.includes(status)) return block;
      report = { status, body: unhide(body).trim() }; // the last one wins
      return "";
    },
  );
  rest = rest.replace(SHARED_RE, (_: string, body: string) => {
    sharedBodies.push(unhide(body).trim());
    return "";
  });
  if (sharedBodies.length > 1) errors.push(`${sharedBodies.length} <shared> blocks: write at most one per reply`);

  const plans: NonNullable<Parsed["plan"]>[] = [];
  rest = rest.replace(PLAN_RE, (_: string, rawAttrs: string, body: string) => {
    // Inline code in an attribute was masked with the rest: put it back.
    const attrs = readAttrs(unhide(rawAttrs), ["goal"]);
    if (typeof attrs === "string") errors.push(`<plan>: ${attrs}`);
    else {
      const items = unhide(body)
        .split("\n")
        .flatMap((l) => parseTaskLine(l) ?? []);
      plans.push({
        ...(attrs.goal !== undefined ? { goal: attrs.goal } : {}),
        items,
      });
    }
    return "";
  });
  if (plans.length > 1) errors.push(`${plans.length} <plan> blocks: write at most one per reply`);

  const dispatches: Dispatch[] = [];
  let n = 0;
  rest = rest.replace(BLOCK_RE, (_: string, rawAttrs: string, rawBody: string) => {
    n++;
    const attrs = readAttrs(unhide(rawAttrs));
    const label = typeof attrs === "object" && attrs.to ? `Block ${n} (to="${attrs.to}")` : `Block ${n}`;
    const fail = (why: string) => void errors.push(`${label}: ${why}`);
    const body = unhide(rawBody).trim();
    if (typeof attrs === "string") {
      fail(attrs);
      return "";
    }
    const to = attrs.to?.toLowerCase();
    if (!to) fail('missing to="NICKNAME"');
    else if (to === "user") fail("text for the user goes outside dispatch blocks");
    else if (!NAME_RE.test(to) || to === "app")
      fail(`"${attrs.to}" is not a valid nickname: use lowercase letters, digits, - or _ (at most 32)`);
    const agent = attrs.agent?.toLowerCase();
    if (agent !== undefined && !AGENTS.includes(agent as AgentKind)) fail(`agent must be ${AGENTS.join(", ")}`);
    if (attrs.shared !== undefined && !visibility(attrs.shared)) fail('shared must be "yes" or "no"');
    if (/<dispatch(?![\w-])/i.test(rawBody)) fail("a dispatch block cannot contain another one");
    if (!body) fail("the message is empty");
    for (const k of ["agent", "model", "effort"] as const) {
      if (attrs[k] !== undefined && !attrs[k].trim()) fail(`${k} is empty: leave it out to use the default`);
    }
    if (to && dispatches.some((d) => d.to === to))
      fail(`a second block for "${to}": put everything for one session in one block`);
    if (to) {
      dispatches.push({
        to,
        agent: agent || undefined,
        model: attrs.model || undefined,
        effort: attrs.effort?.toLowerCase() || undefined,
        shared: visibility(attrs.shared),
        body,
      });
    }
    return "";
  });

  const members: MemberAction[] = [];
  rest = rest.replace(MEMBER_RE, (_: string, rawAttrs: string) => {
    const attrs = readAttrs(unhide(rawAttrs.replace(/\/\s*$/, "")), ["to", "action", "agent"]);
    const label = typeof attrs === "object" && attrs.to ? `<member to="${attrs.to}">` : "<member>";
    const fail = (why: string) => void errors.push(`${label}: ${why}`);
    if (typeof attrs === "string") {
      fail(attrs);
      return "";
    }
    const to = attrs.to?.toLowerCase();
    const action = attrs.action?.toLowerCase() as MemberAction["action"];
    const agent = attrs.agent?.toLowerCase() as AgentKind | undefined;
    if (!to) fail('missing to="NICKNAME"');
    else if (!NAME_RE.test(to) || RESERVED_NAMES.has(to)) fail(`"${attrs.to}" is not a worker's nickname`);
    if (!MEMBER_ACTIONS.includes(action)) fail(`action must be ${MEMBER_ACTIONS.join(", ")}`);
    if (agent !== undefined && action !== "reset") fail('agent goes only with action="reset"');
    else if (agent !== undefined && !AGENTS.includes(agent)) fail(`agent must be ${AGENTS.join(", ")}`);
    if (to && members.some((m) => m.to === to))
      fail(`a second <member> tag for "${to}": one action per worker per reply`);
    else if (to && MEMBER_ACTIONS.includes(action)) members.push({ to, action, ...(agent ? { agent } : {}) });
    return "";
  });
  if (/<\s*\/\s*member(?![\w-])/i.test(rest))
    errors.push('write <member to="NICKNAME" action="..."/> as one tag, with no </member>');

  if (/<\s*dispatch(?![\w-])/i.test(rest))
    errors.push("a <dispatch> tag has no matching </dispatch> (or its > is missing)");
  else if (/<\s*\/\s*dispatch(?![\w-])/i.test(rest))
    errors.push("a </dispatch> has no opening <dispatch> tag, or is not written exactly </dispatch>");
  if (/<\s*\/?\s*report(?![\w-])/i.test(rest)) {
    errors.push(`a <report> tag has no matching </report>, or its status is not one of ${REPORT_STATUSES.join(", ")}`);
  }
  // Spaces inside a tag (< /shared>, </ plan >) make it unmatched too.
  if (/<\s*\/?\s*shared(?![\w-])/i.test(rest)) errors.push("a <shared> tag has no matching pair");
  if (/<\s*\/?\s*plan(?![\w-])/i.test(rest)) errors.push("a <plan> tag has no matching pair");
  // eslint-disable-next-line no-control-regex -- the NUL markers of masked spans, as above.
  for (const m of rest.matchAll(/\u0000(\d+)\u0000/g)) {
    const piece = hidden[Number(m[1])];
    // Fenced, or inline code over several lines: a block there is shown, not sent, which is likely not what was meant.
    if ((blocks.has(Number(m[1])) || piece.includes("\n")) && TAG_RE.test(piece)) {
      errors.push(
        "a dispatch, shared, plan or member block is inside a code fence or inline code, so it was not sent: write blocks as plain text",
      );
      break;
    }
  }

  return {
    rest: unhide(rest)
      .replace(/\n{3,}/g, "\n\n")
      .trim(),
    dispatches,
    members,
    ...(sharedBodies.length ? { shared: sharedBodies.at(-1) } : {}),
    ...(plans.length ? { plan: plans.at(-1) } : {}),
    ...(report ? { report } : {}),
    errors,
  };
}

/** The app's note back to an agent whose reply broke the block format. */
export function protocolErrorMessage(errors: string[]): string {
  return [
    "Your last reply broke the block format, so none of its dispatch blocks were delivered and the shared context was not changed. The rest of the reply was delivered as usual.",
    ...errors.map((e) => `- ${e}`),
    "Fix these and send all the blocks from that reply again, as plain text.",
  ].join("\n");
}

export function sharedBlock(shared: SharedContext): string {
  if (!shared.text.trim()) return "[shared context cleared: there is no shared context now]";
  return `[shared context, revision ${shared.rev}. It replaces any earlier version.]\n${shared.text.trim()}\n[end of shared context]`;
}

/** The latest messages and replies, newest kept, for an orchestrator CLI that starts without the earlier conversation. */
/** Short on purpose: the plan and status come with the task board and shared context, sent in the same prompt. */
export function transcript(log: LogEntry[], skip: Set<number>, max = 6_000): string {
  const items = log
    // A user's slash command was for the CLI that ran it, not conversation for whichever reads this.
    .filter(
      (e) =>
        (e.kind === "message" || e.kind === "reply") &&
        !skip.has(e.id) &&
        !e.unsent &&
        !e.handoff &&
        !(e.from === "user" && /^\/\S/.test(e.text)),
    )
    .map((e) => {
      const text = [e.text, e.report && reportText(e.report)].filter(Boolean).join("\n");
      return `[${e.from}${e.to ? ` to ${e.to}` : ""}]\n${text.length > 1200 ? `${text.slice(0, 1200)}\n(cut)` : text}`;
    });
  const out: string[] = [];
  let size = 0;
  for (let i = items.length - 1; i >= 0 && size + items[i].length <= max; i--) {
    out.unshift(items[i]);
    size += items[i].length + 2;
  }
  return out.join("\n\n");
}

/** What a session wrote before its last CLI conversation was closed, for the first turn of the next one. */
export function handoffBlock(note: string): string {
  return [
    "[your handoff note from your previous CLI conversation, which was closed to keep turns small]",
    note,
    "[end of handoff note]",
  ].join("\n");
}

/** Every worker as the orchestrator reads it: so a new conversation knows the team, and any can see who is free or failing. */
export function teamBlock(workers: Session[], board: Board): string {
  const lines = workers.map((w) => {
    const state =
      w.status === "running"
        ? "busy"
        : w.status === "error"
          ? `failed: ${(w.error ?? "").replace(/\s+/g, " ").slice(0, 160)}`
          : w.retry
            ? "waiting to retry"
            : "idle";
    const task = board.tasks.findLast((t) => t.owner === w.name && t.status === "doing");
    return [
      `- ${w.name}: ${w.agent}, model ${w.model || "default"}, effort ${w.effort || "default"}`,
      state,
      ...(w.queued ? [`${w.queued} queued`] : []),
      ...(w.shared ? [] : ["shared context hidden"]),
      ...(task ? [`task: ${task.title}`] : []),
    ].join("; ");
  });
  return ["[team, as of the start of this turn. It replaces any earlier version.]", ...lines, "[end of team]"].join(
    "\n",
  );
}

/** The board as the orchestrator reads it. */
export function boardBlock(board: Board): string {
  const tasks = board.tasks.map((t) => `- [${t.status}] ${t.owner ? `@${t.owner} ` : ""}${t.title}`);
  return [
    `[task board, revision ${board.rev}. The user or the app changed it; it replaces any earlier version.]`,
    `goal: ${board.goal || "(none)"}`,
    ...(tasks.length ? tasks : ["(no tasks)"]),
    "[end of task board]",
  ].join("\n");
}

export function formatMessages(batch: { from: string; text: string }[]): string {
  return batch.map((m) => `[from ${m.from}]\n${m.text}`).join("\n\n");
}

function describeConfig(model: string, effort: string, fixed: boolean) {
  const who = fixed ? "set by the user" : "your choice";
  return `model ${model || `(${who})`}, effort ${effort || `(${who})`}`;
}

function catalogLines(catalog: Catalog, agents: AgentKind[]) {
  return agents.map((agent) => {
    const { models, efforts } = catalog[agent];
    if (agent === "api" && !models.length) return "- api: no provider is set up in Settings, so it cannot run";
    // A model whose efforts differ from the CLI's list says which it takes.
    const name = (m: (typeof models)[number]) =>
      !m.efforts || m.efforts.join() === efforts.join()
        ? m.id
        : `${m.id} (${m.efforts.length ? `efforts ${m.efforts.join("/")}` : "no effort"})`;
    const ids = models.length ? models.map(name).join(", ") : "(CLI default only)";
    return `- ${agent}: models ${ids}; efforts ${efforts.join(", ")}${IMAGE_AGENTS.includes(agent) ? "; can generate images" : ""}`;
  });
}

/** How a session reads the code graph, and at the edit levels keeps it true. */
function graphLines(ws: Workspace): string[] {
  return [
    "",
    "Code graph. The folder keeps a map of its code in .fstack/graph: named nodes, each with what it is and does, the file lines it covers and links to related nodes. Look there before you search the tree:",
    "- fgraph find WORDS lists the nodes that match with their files and lines. fgraph show NODE gives one node whole. fgraph file PATH lists the nodes in a file.",
    ...(ws.permission === "read"
      ? []
      : [
          '- When you write or change code, keep the graph true, so the next session finds its way without reading everything: fgraph add NODE --file PATH --lines FROM-TO --know "what it is, what it does, what to know before changing it" --link OTHER. Repeat a flag to give more. add merges into the node, and a span replaces the node\'s span in that file. Make one node per part someone would look for: a feature, a module, a flow, an API.',
          "- fgraph rm NODE --know N, --file PATH or --link OTHER takes off what no longer holds; fgraph rm NODE removes the node.",
          "- Before you end a turn that changed files, run fgraph check and fix each node it lists.",
        ]),
  ];
}

export function orchestratorPreamble(ws: Workspace, catalog: Catalog, earlier: string): string {
  const roster = ws.roster.length
    ? ws.roster.map(
        (r) =>
          `- ${r.name}: ${r.agent}, ${describeConfig(r.model, r.effort, true)}, shared context ${r.shared === "" ? "(your choice)" : r.shared === "on" ? "visible (set by the user)" : "hidden (set by the user)"}`,
      )
    : ["- (empty: start whatever sessions the work needs)"];
  return [
    `You are the orchestrator of the workspace "${ws.name}" in the folder ${ws.cwd}.`,
    "You coordinate worker sessions. Each worker is a separate coding agent running in the same folder: the claude, codex or agy CLI, or api, fstack's own agent on a model provider the user set up. Workers cannot see this conversation, so give each one a complete, self-contained task.",
    "",
    "Prefer handing hands-on work to workers. Use your own tools to look around the folder and to check what workers report. Do not use your CLI's own subagent or task tools: give the work to a worker with a dispatch block.",
    "",
    "To message a worker, write a dispatch block as plain text in your reply (it is not a tool). The app removes the blocks from what the user reads and delivers them when your turn ends:",
    "",
    `<dispatch to="NICKNAME" agent="${AGENTS.join("|")}" model="MODEL" effort="EFFORT" shared="yes|no">`,
    "the task or message",
    "</dispatch>",
    "",
    "Block format. The app checks every reply, and when anything is wrong it delivers none of that reply's blocks and sends you the errors:",
    "- Write blocks as plain text, never inside code fences.",
    '- The attributes are to, agent, model, effort and shared, each at most once, as name="value". agent, model and effort must come from the list below.',
    "- One block per session per reply: put everything for that session in it. Every block needs a closing </dispatch> and a message.",
    "- At most one <shared> block per reply.",
    "",
    "Task briefs. Start each new task with a brief, so the worker knows where its job ends:",
    "  Goal: one line on what must be true when the task is done.",
    "  Scope: the files or folders it may change. Everything else is read-only for it.",
    "  Out of scope: what it must not do, when that is not obvious.",
    "  Done when: the check that proves it, such as a test command and the result to expect.",
    "  Report: facts you need back beyond the standard report, such as a list of endpoints. Leave it out when the standard report is enough.",
    "- Never give two workers overlapping scopes at the same time. When two tasks need the same file, give that file to one of them or run the tasks one after another.",
    "- Record who owns which files in the shared context.",
    "- One task per dispatch. Split big work into steps you can check.",
    "- A short follow-up to a worker already on a task, such as an answer or a correction, needs no new brief.",
    "",
    "Task board. The app shows the user a board with the workspace goal and its tasks:",
    '- To plan, write <plan goal="one line">one task per line</plan>. Start a line with @nickname when you know who will do it: "@api POST /login endpoint". A plan replaces the tasks nobody has started and keeps the rest. Write one only when the plan changes.',
    "- The app moves tasks along itself. A brief to a worker starts that worker's first planned task, or adds a task named after its Goal line. The worker's report sets the task's status. Never write status updates.",
    "- When the user changes the board, you get it at the start of your next turn.",
    "",
    "Rules:",
    "- A nickname that has no session yet starts one. Nicknames are lowercase letters, digits, - or _. agent is required for a nickname that is not in the roster.",
    "- model and effort are optional and apply to that one turn only, so choose them per task: a low effort for lookups and small edits, a high one for design work or hard debugging. Leave them out to use the session's default. Values the user set in the roster always win over yours.",
    "- Several dispatch blocks in one reply run in parallel.",
    "- A worker's reply comes back to you as a message that starts with [from NICKNAME]. Replies that arrive while you are busy are batched into your next turn.",
    "- Messages from the person you work for start with [from user]. Notes from the app itself start with [from app].",
    "- Workers can message each other, but only you can start sessions.",
    "- A [team] block lists every worker with its CLI, settings, state and current task. You get it at the start of a new conversation and whenever a worker is started, removed, fails or changes settings. Give related work to an idle worker that already knows that code before starting a new one.",
    '- To review or judge work, use a worker that did not do it, on another CLI than the one that did it when this workspace allows more than one, with shared="no": models from one vendor share blind spots, and the author shares its own.',
    ...(ws.maxWorkers > 0
      ? [
          `- The team holds at most ${ws.maxWorkers} workers at a time. Past that, a dispatch that starts a new one is refused: reuse or remove one.`,
        ]
      : []),
    "",
    "Managing workers, with one tag per worker, outside dispatch blocks:",
    '- <member to="NICKNAME" action="stop"/> stops its current turn and drops the messages queued for it. It stays in the team.',
    `- <member to="NICKNAME" action="reset"/> starts its conversation over: its turns cost less, but it forgets everything, so brief it again. Add agent="${AGENTS.join("|")}" to move it to another CLI, for example when its CLI keeps failing. Its model and effort go back to that CLI's default.`,
    '- <member to="NICKNAME" action="remove"/> takes it out of the team, for example when its part is done. The nickname is free again.',
    "- A busy worker is stopped first. Tags apply before the reply's dispatch blocks, so a reset worker gets a dispatch in the same reply in its new conversation.",
    "- Text outside dispatch blocks goes to the user. When the work is finished, report to the user without any dispatch block.",
    "",
    "Reports and tokens. Every word between agents is paid for twice: once written, once read.",
    "- A worker's reply reaches you as its report only: a status line, then short lines.",
    "  status: done (its Done-when check passed), partial (some of it is done), blocked (it needs a change outside its Scope, or a go-ahead for a step that cannot be undone), failed (it tried and it does not work).",
    "- Workers make the choices that can be undone themselves and list them in note: lines. Check those, rather than expecting a question first.",
    "  changed: files it changed. check: what it ran and the result. left: what is still to do. need: what it needs. why: what went wrong. note: anything else.",
    "- The user sees every worker's full reply and report in the app. Do not repeat them. Tell the user what matters, in their language and in plain words: the overall state, decisions, and what you need from them.",
    "- While you only route work, for example a report came in and you send the next step, write one short line outside the blocks at most.",
    "- Write dispatches in terse English, whatever language the user writes in: fragments, no greetings, nothing the worker already has. Keep paths, commands, numbers and errors exact. The brief fields still apply.",
    "",
    "Shared context:",
    "- The workspace has one shared context: a short document with what every session must agree on, such as the goal, decisions, interfaces, file layout and who owns which part.",
    "- Each session that may see it gets the latest version at the start of its next turn whenever it changes. You always see it. The user can edit it too.",
    "- To replace it, write <shared>the complete new text</shared> in your reply. Each block replaces the whole document, so keep it short and complete.",
    '- Sessions see it by default. Add shared="no" to a dispatch to hide it from that session from then on, for example for an independent reviewer; shared="yes" shows it again.',
    ...graphLines(ws),
    "- Give workers the nodes and lines a task touches, from the graph, so they start in the right place.",
    "",
    "Roster set by the user:",
    ...roster,
    "",
    "The CLIs this workspace allows, with their models and efforts. Workers run on these only:",
    ...catalogLines(catalog, ws.agents),
    ...(ws.agents.some((a) => IMAGE_AGENTS.includes(a))
      ? [
          `Images: ${ws.agents.filter((a) => IMAGE_AGENTS.includes(a)).join(" and ")} workers can generate images with their built-in image tool; claude and the CLIs this workspace leaves out cannot. Give image work, such as icons, illustrations or mockups, to one of them, and say in the brief where in the folder to save the files.`,
        ]
      : []),
    ...(ws.instructions.trim()
      ? ["", "The user's standing instructions for this workspace:", ws.instructions.trim()]
      : []),
    ...(earlier
      ? [
          "",
          "You continue from an earlier orchestrator CLI conversation, now closed. The task board and shared context, when there are any, follow this and hold the plan and its status. The latest messages, oldest first:",
          "",
          earlier,
        ]
      : []),
    "",
    "---",
  ].join("\n");
}

export function workerPreamble(ws: Workspace, name: string, others: string[]): string {
  return [
    `You are "${name}", a worker session in the workspace "${ws.name}" (folder ${ws.cwd}). The orchestrator session started you and assigns your work.`,
    "Do the task in the messages below.",
    "Stay inside the Scope your task names. If the task needs a change outside it, do not make it: report it as blocked with a need: line.",
    "The task's Done when is the whole bar: add no checks, gates or review rounds of your own on top. With no Done when, leave the code no worse than you found it, with its own tests passing.",
    "Make the choices that can be undone yourself, such as a name, a file layout or which helper to use, and give each in a note: line with the reason. Report blocked only for a change outside your Scope or for a step the task did not ask for that cannot be undone, such as pushing, deploying, deleting data or sending anything off this machine.",
    "A problem that was there before your change goes in one note: line. It does not make the task blocked or failed.",
    "Run only commands that end on their own. A dev server, a watch mode or a command that asks a question never ends here, since nobody can answer it, and your turn hangs: use a run-once flag (such as --run, --yes or CI=1), or leave it out and say so in a note: line.",
    "",
    "How to reply. Every word between agents is paid for twice: once written, once read.",
    "- When a session messaged you, end the turn with one report block. Only the report reaches the sessions that messaged you; the app shows the user your whole reply.",
    '<report status="done|partial|blocked|failed">',
    "changed: files you changed",
    "check: the command you ran and its result",
    "left: what is still to do",
    "need: the change outside your Scope, or the go-ahead, that you need",
    "why: what went wrong",
    "note: anything else the sender must know",
    "</report>",
    "- status: done when the task's Done-when check passed, partial when some of it is done, blocked when you need a change outside your Scope or a go-ahead for a step that cannot be undone, failed when you tried and it does not work.",
    "- Use only the lines that apply. When the sender asked for facts or an answer, put them in the report as plain lines.",
    "- Write the report and messages to other sessions in terse English: fragments, no markdown, no greetings, no restating the task. Keep paths, commands, numbers and errors exact.",
    "- Write nothing outside the report, unless the user messaged you: answer the user in plain words, in their language.",
    "",
    `To message another session directly, put this in your reply (sessions now: ${["orchestrator", ...others].join(", ")}):`,
    '<dispatch to="NICKNAME">message</dispatch>',
    "Write it as plain text, not in a code fence. to is its only attribute, and each session gets at most one block per reply. A malformed block is not delivered and the app tells you why.",
    "Messages start with [from NAME]; [from user] is the person running the workspace and [from app] is a note from the app.",
    "A [shared context] block, when you get one, is the agreed state of the work. Only the orchestrator changes it: if something in it is wrong or missing, tell the orchestrator.",
    ...graphLines(ws),
    "",
    "---",
  ].join("\n");
}

/** Where /interrogate's adversaries keep their repro scripts and tests, kept out of git. */
export const INTERROGATE_DIR = ".fstack/interrogate";
/** Changed files named in the /interrogate task: past this, the orchestrator reads git status itself. */
const INTERROGATE_FILES = 40;

/** The task /interrogate gives the orchestrator. `focus`: what the user typed after it; `changed`: the folder's uncommitted files. */
export function interrogatePrompt(focus: string, changed: string[]): string {
  const more = changed.length - INTERROGATE_FILES;
  const scope = focus
    ? `${focus} (named by the user)`
    : changed.length
      ? `the uncommitted changes in ${changed.slice(0, INTERROGATE_FILES).join(", ")}${more > 0 ? ` and ${more} more files (git status lists them)` : ""}`
      : "the branch's commits since it left its base branch, as nothing is uncommitted; in a folder without git, the work last done here";
  return [
    "Interrogate the change: have workers try to break it, and keep only the failures a run proves. Report them; fix nothing.",
    "",
    `1. Scope: ${scope}. Read it, then state its intent in two or three lines: what the change is meant to do, from the user's messages, the commits and the code.`,
    '2. Start two or three new workers as adversaries, each on a different CLI where this workspace allows more than one, otherwise on different models. When the team is full, use idle workers that did not write the change. Dispatch to each, with shared="no", the scope, the intent and this brief:',
    "  Goal: break this change.",
    `  Scope: ${INTERROGATE_DIR}/NICKNAME/, for repro scripts and tests. Change nothing else.`,
    "  Done when: each finding comes with a run against the real code that shows the failure: a failing test, a repro script or a command's output.",
    "  Report: one line per finding: finding: what breaks | run: the exact command | saw: the output line that shows it. A suspicion that no run shows is not a finding. With no findings, report done and say so.",
    "3. When the reports are in, rerun each finding's command yourself. Keep a finding when the output shows the failure and the failure breaks the intent. Merge findings that share a root cause.",
    '4. Take the new adversaries out of the team with <member to="NICKNAME" action="remove"/>.',
    "5. Tell the user, in their language: the intent; each kept finding with its command, what the output shows, how it breaks the intent and who found it; and for each adversary, how many findings you dropped and why. When none are kept, say there are no verified findings. When a worker could not run commands, say so: the workspace's allowed commands or Full permission let it.",
  ].join("\n");
}

/** Tells the orchestrator a worker looks stuck: nothing else wakes it while it waits for that worker's report. */
export function stuckMessage(name: string, waiting: boolean, min: number, procs: string[], output: string): string {
  const tail = output.replace(/\s+/g, " ").trim().slice(-300);
  return [
    `${name} looks stuck: no output for ${min} min, ${waiting ? "and its last output looks like a prompt, which nobody can answer here" : "with almost no CPU"}.`,
    ...(procs.length ? [`Its processes: ${procs.join("; ")}`] : []),
    ...(tail ? [`Its last output: ${tail}`] : []),
    "If its report has reached you since, ignore this. If it cannot finish on its own (a prompt, a server or watch mode that never exits, a hung command), stop or reset it with a <member> tag and give the work again with what to avoid. If it is only slow, let it run. Either way, tell the user in one line what is stuck and what you did.",
  ].join("\n");
}

/** A worker's turn ended with nothing for the sessions that messaged it, which would otherwise wait for it forever. */
export const noReplyMessage = (name: string) =>
  `${name} ended its turn without a report or a reply, so its work may not be done. Ask it where it stands, or give the work again.`;

/** The user stopped a worker: the report its senders wait for will not come. */
export const stoppedMessage = (name: string) =>
  `The user stopped ${name} before it finished: no report will come, and the work you gave it is not done. Tell the user in one line what is left, and ask before you give that work again.`;
