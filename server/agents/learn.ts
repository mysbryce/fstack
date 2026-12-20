import { createReadStream, mkdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import type { LogEntry } from "../../shared/types.ts";
import { inside } from "../folder/changes.ts";

const HOME = homedir();

/** Where /learn-my-flow keeps the history it gathered and the skills the agent drafts from it, kept out of git. */
export const LEARNED_DIR = ".fstack/learned";
export const HISTORY_FILE = `${LEARNED_DIR}/history.md`;

/** Characters of one message, of the reply end before it, of one conversation, and of the whole history. */
const MESSAGE_MAX = 2000;
const REPLY_MAX = 300;
const CHAT_MAX = 12_000;
const HISTORY_MAX = 150_000;

/** Keys people paste by mistake: the history goes to a model, so they are masked. */
const SECRET =
  /\b(sk-[\w-]{20,}|gh[pousr]_\w{20,}|github_pat_\w{20,}|AKIA[0-9A-Z]{16}|xox[abpr]-[\w-]{10,}|AIza[\w-]{35})/g;

/** One message the user typed, with the end of the agent's reply it answered. */
export interface Said {
  text: string;
  reply?: string;
}

/** What one line of a transcript adds. `skip`: a program ran this conversation, not a person. */
export interface Item {
  user?: string;
  reply?: string;
  cwd?: string;
  skip?: boolean;
}

interface Chat {
  source: string;
  where: string;
  at: number;
  said: Said[];
}

const texts = (blocks: unknown, kinds: string[]) =>
  Array.isArray(blocks)
    ? blocks
        .filter((b) => kinds.includes(b?.type) && typeof b.text === "string")
        .map((b) => b.text as string)
        .join("\n")
        .trim()
    : typeof blocks === "string"
      ? blocks.trim()
      : "";

/** A typed message as the user wrote it: a / command keeps its name and arguments, harness notes are dropped. */
function typed(text: string): string | undefined {
  const command = /<command-name>([^<]*)<\/command-name>/.exec(text);
  if (command) return `${command[1]} ${/<command-args>([^<]*)<\/command-args>/.exec(text)?.[1] ?? ""}`.trim();
  if (!text || text.startsWith("<") || text.startsWith("[Request interrupted")) return undefined;
  return text;
}

/** A line of a Claude Code transcript. `claude -p` (how fstack and other programs run it) marks its lines "sdk-cli". */
export function claudeItem(line: string): Item | null {
  if (!line.includes('"type":"user"') && !line.includes('"type":"assistant"')) return null;
  let d: any;
  try {
    d = JSON.parse(line);
  } catch {
    return null;
  }
  if (d.isSidechain) return null;
  if (d.entrypoint === "sdk-cli") return { skip: true };
  const content = d.message?.content;
  if (d.type === "assistant") {
    const reply = texts(content, ["text"]);
    return reply ? { reply, cwd: d.cwd } : null;
  }
  if (d.type !== "user" || d.isMeta || d.isCompactSummary) return null;
  if (Array.isArray(content) && content.some((b) => b?.type === "tool_result")) {
    // The one tool result the user wrote: their answers to the agent's multiple-choice questions.
    const answer = content
      .map((b) => texts(b?.content, ["text"]))
      .find((t) => /questions have been answered|has answered your questions/.test(t));
    return answer ? { user: answer, cwd: d.cwd } : null;
  }
  const user = typed(texts(content, ["text"]));
  return user ? { user, cwd: d.cwd } : null;
}

/** A line of a Codex session. `codex exec` (how fstack runs it) and subagent threads are not the user typing. */
export function codexItem(line: string): Item | null {
  let d: any;
  try {
    d = JSON.parse(line);
  } catch {
    return null;
  }
  const p = d?.payload ?? {};
  if (d?.type === "session_meta")
    return p.originator === "codex_exec" || p.parent_thread_id || (p.thread_source && p.thread_source !== "user")
      ? { skip: true }
      : { cwd: p.cwd };
  if (d?.type !== "response_item" || p.type !== "message") return null;
  const text = texts(p.content, ["input_text", "output_text"]);
  if (p.role === "assistant") return text ? { reply: text } : null;
  // The first user item is the AGENTS.md and environment the CLI sends itself.
  if (p.role !== "user" || text.startsWith("# AGENTS.md")) return null;
  const user = typed(text);
  return user ? { user } : null;
}

/** Folds a conversation's items into what the user said; null for one a program ran. */
export function fold(items: Iterable<Item | null>): { where: string; said: Said[] } | null {
  let where = "";
  let reply = "";
  const said: Said[] = [];
  for (const it of items) {
    if (!it) continue;
    if (it.skip) return null;
    where ||= it.cwd ?? "";
    if (it.reply) reply = it.reply;
    if (it.user) {
      said.push({ text: it.user, ...(reply ? { reply } : {}) });
      reply = "";
    }
  }
  return { where, said };
}

/** The user's messages in an fstack workspace's log, each after the reply it answered. */
export function fstackSaid(log: LogEntry[]): Said[] {
  return fold(
    log.map((e) =>
      e.handoff
        ? null
        : e.kind === "reply"
          ? { reply: e.text }
          : e.kind === "message" && e.from === "user"
            ? { user: e.text }
            : null,
    ),
  )!.said;
}

async function readChat(file: string, item: (line: string) => Item | null) {
  const input = createReadStream(file, "utf8");
  const lines = createInterface({ input, crlfDelay: Infinity });
  try {
    const items: Item[] = [];
    for await (const line of lines) {
      const it = item(line);
      if (it?.skip) return null;
      if (it) items.push(it);
    }
    return fold(items);
  } catch {
    return null;
  } finally {
    lines.close();
    input.destroy();
  }
}

const one = (s: string, max: number, end = false) =>
  (s.length > max ? (end ? `…${s.slice(-max)}` : `${s.slice(0, max)}…`) : s).replace(SECRET, "[secret]");

/** A conversation as the agent reads it: its newest messages, up to CHAT_MAX characters. */
export function render(chat: Chat): string {
  const blocks: string[] = [];
  let size = 0;
  for (const s of [...chat.said].reverse()) {
    const block = [
      ...(s.reply ? [`agent: ${one(s.reply, REPLY_MAX, true)}`] : []),
      `user: ${one(s.text, MESSAGE_MAX)}`,
    ].join("\n");
    if (blocks.length && size + block.length > CHAT_MAX) break;
    blocks.unshift(block);
    size += block.length;
  }
  const day = new Date(chat.at).toISOString().slice(0, 10);
  return `## ${chat.source} · ${chat.where || "?"} · ${day}\n\n${blocks.join("\n\n")}\n`;
}

const files = (dir: string, glob: string) => {
  try {
    return [...new Bun.Glob(glob).scanSync({ cwd: dir, absolute: true })].map((f) => ({ f, at: statSync(f).mtimeMs }));
  } catch {
    return [];
  }
};

/**
 * Everything the user typed to coding agents on this machine, newest conversation first, up to HISTORY_MAX characters:
 * fstack's workspaces, Claude Code and Codex. agy keeps its history in a binary format and is left out.
 */
export async function gatherHistory(workspaces: { name: string; cwd: string; log: LogEntry[] }[]): Promise<string> {
  type Source = { source: string; at: number; read: () => Promise<{ where: string; said: Said[] } | null> };
  const sources: Source[] = [
    ...workspaces.map((w) => ({
      source: "fstack",
      at: w.log.at(-1)?.at ?? 0,
      read: () => Promise.resolve({ where: `${w.name} (${w.cwd})`, said: fstackSaid(w.log) }),
    })),
    ...files(path.join(HOME, ".claude/projects"), "*/*.jsonl").map(({ f, at }) => ({
      source: "claude",
      at,
      read: () => readChat(f, claudeItem),
    })),
    ...files(path.join(HOME, ".codex/sessions"), "**/*.jsonl").map(({ f, at }) => ({
      source: "codex",
      at,
      read: () => readChat(f, codexItem),
    })),
  ].sort((a, b) => b.at - a.at);
  const chats: string[] = [];
  let size = 0;
  for (const s of sources) {
    const chat = await s.read();
    if (!chat?.said.length) continue;
    const text = render({ ...chat, source: s.source, at: s.at });
    if (size + text.length > HISTORY_MAX) break;
    chats.push(text);
    size += text.length;
  }
  return [
    "# What the user typed to coding agents",
    "",
    'Newest conversation first. In each, "agent:" is the end of the reply the user answered and "user:" is what they typed.',
    "",
    ...chats,
  ].join("\n");
}

/** Writes the history into the workspace folder, in a folder git ignores. Returns false when that folder leads outside. */
export function writeHistory(cwd: string, history: string): boolean {
  for (const dir of [".fstack", LEARNED_DIR]) {
    if (!inside(cwd, dir)) return false;
    mkdirSync(path.join(cwd, dir), { recursive: true });
  }
  for (const [rel, text] of [
    [`${LEARNED_DIR}/.gitignore`, "*\n"],
    [HISTORY_FILE, history],
  ]) {
    if (!inside(cwd, rel)) return false;
    // A link left in its place is removed, not followed: "wx" writes only a new file.
    rmSync(path.join(cwd, rel), { force: true });
    writeFileSync(path.join(cwd, rel), text, { flag: "wx" });
  }
  return true;
}

/** The task /learn-my-flow gives a session. `focus`: what the user typed after the command. */
export function learnPrompt(focus: string): string {
  return [
    `Learn how the user works. ${HISTORY_FILE} holds what they typed to coding agents across their projects, newest first, each after the end of the reply it answered. Read all of it, then write skills that let an agent work the way they do and decide as they would when they are not there.`,
    "",
    `- my-flow: their general workflow, for every task. Cover how they start and scope work, what they decide themselves and what they hand over, the checks they want before work counts as done, how they review, commit and ship, how they want replies (language, length, format), and the corrections they repeat. Add a "Deciding for them" section: the choices they make again and again, so an agent can make them without asking.`,
    "- One more skill for each kind of work with habits of its own (a stack, a kind of project, a task such as reviews or releases), only where the history shows enough of it. Its description says when it applies.",
    `- Write each one as ${LEARNED_DIR}/<name>/SKILL.md: frontmatter with name (lowercase letters, digits and -) and description (what it does and when to use it, so a CLI loads it at the right moment), then steps and rules an agent follows. State rules as what to do, with the reason when the history shows one. Write in English and quote the user's own words where they say it best.`,
    "- Keep only patterns that show up more than once. Leave out one-off requests, facts about a single project, names, paths, secrets and personal details.",
    `- Write only inside ${LEARNED_DIR}/, and replace skills you wrote there before.`,
    "",
    "When done, list the skills with one line each. The user reviews them in the workspace settings, under Skills, and installs each for this workspace or for every project.",
    ...(focus ? ["", `The user adds: ${focus}`] : []),
  ].join("\n");
}
