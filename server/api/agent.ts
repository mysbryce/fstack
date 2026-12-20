import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { Permission, Usage } from "../../shared/types.ts";
import { frontmatter } from "../commands.ts";
import type { ApiTarget } from "../providers.ts";
import { toolSet, type Tool } from "./tools.ts";

export const SESSIONS_DIR = path.resolve(import.meta.dirname, "..", "..", "data", "api-sessions");
const MAX_ROUNDS = 300;
const MAX_AGENTS_MD = 20_000;

/** What fstack sends the API agent for one turn, on stdin. */
export interface ApiTurn {
  model: string;
  effort: string;
  permission: Permission;
  allow: string[];
  /** The conversation to go on with, or null for a new one. */
  resumeId: string | null;
  prompt: string;
}

/** One line of the API agent's output; `createParser` in agents.ts reads them. */
export type ApiEvent =
  | { type: "session"; id: string }
  | { type: "model"; id: string }
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "tool"; text: string }
  | ({ type: "usage" } & Usage)
  | { type: "done"; text: string; error?: string };

interface Call {
  id: string;
  type: "function";
  function: { name: string; arguments: string };
}

type Message =
  | { role: "system" | "user"; content: string }
  | { role: "assistant"; content: string | null; tool_calls?: Call[] }
  | { role: "tool"; tool_call_id: string; content: string };

function loadHistory(file: string): Message[] {
  const list: Message[] = JSON.parse(readFileSync(file, "utf8"));
  // A turn stopped while its tools ran leaves calls with no result, which providers refuse.
  const last = list.findLastIndex((m) => m.role === "assistant");
  const calls = last >= 0 ? ((list[last] as { tool_calls?: Call[] }).tool_calls ?? []) : [];
  const answered = new Set(list.slice(last + 1).map((m) => (m.role === "tool" ? m.tool_call_id : "")));
  for (const c of calls) {
    if (!answered.has(c.id)) list.push({ role: "tool", tool_call_id: c.id, content: "not run: the turn was stopped" });
  }
  return list;
}

function saveHistory(file: string, messages: Message[]) {
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(`${file}.tmp`, JSON.stringify(messages));
  renameSync(`${file}.tmp`, file);
}

/** A short prompt in the manner of pi's: the tools, a few rules, and where the agent is. */
export function systemPrompt(cwd: string, tools: Tool[]): string {
  const has = (name: string) => tools.some((t) => t.name === name);
  const parts = [
    "You are a coding assistant running inside fstack, a local app that runs several coding agents as one team. Help the user inspect files, run commands and change code.",
    `Available tools:\n${tools.map((t) => `- ${t.name}: ${t.summary}`).join("\n")}`,
    [
      "Guidelines:",
      "- Use read to examine files instead of shell commands such as cat.",
      ...(has("edit")
        ? [
            "- Use edit for targeted changes. Batch changes to one file in a single call.",
            "- Each edits[].oldText must match the file exactly and only once. Keep matches short and apart from each other.",
            "- Use write only for new files or complete rewrites.",
          ]
        : ["- You can read but not change anything: describe the change instead of making it."]),
      "- Be concise in your responses.",
      "- Show file paths clearly when working with files.",
    ].join("\n"),
  ];
  const agentsMd = path.join(cwd, "AGENTS.md");
  if (existsSync(agentsMd)) {
    parts.push(`Project instructions from AGENTS.md:\n${readFileSync(agentsMd, "utf8").slice(0, MAX_AGENTS_MD)}`);
  }
  const skillsDir = path.join(cwd, ".agents", "skills");
  const skills = existsSync(skillsDir)
    ? readdirSync(skillsDir, { withFileTypes: true })
        .filter((d) => d.isDirectory() && existsSync(path.join(skillsDir, d.name, "SKILL.md")))
        .map((d) => {
          const file = `.agents/skills/${d.name}/SKILL.md`;
          const meta = frontmatter(readFileSync(path.join(cwd, file), "utf8"));
          return `- ${meta.name || d.name}: ${meta.description ?? ""} (${file})`;
        })
    : [];
  if (skills.length) {
    parts.push(`Skills: when a task matches one, read its file first and follow it.\n${skills.join("\n")}`);
  }
  parts.push(
    [
      `Current date: ${new Date().toISOString().slice(0, 10)}`,
      `Current working directory: ${cwd}`,
      `Platform: ${process.platform}${process.platform === "win32" && has("shell") ? " (the shell tool runs PowerShell)" : ""}`,
    ].join("\n"),
  );
  return parts.join("\n\n");
}

const causeOf = (err: unknown) => {
  const e = err as { message?: string; cause?: { code?: string; message?: string } };
  return [e.message, e.cause?.code ?? e.cause?.message].filter(Boolean).join(": ");
};

/** Sends one request and streams the reply. Errors read as `HTTP <status> ...`, which the retry rules classify. */
async function complete(target: ApiTarget, messages: Message[], tools: Tool[], emit: (e: ApiEvent) => void) {
  const body: Record<string, unknown> = {
    stream_options: { include_usage: true },
    ...target.params,
    model: target.model,
    messages,
    tools: tools.map((t) => ({ type: "function", function: { name: t.name, description: t.description, parameters: t.parameters } })),
    stream: true,
  };
  // An effort's JSON can drop a field fstack sends by setting it to null.
  for (const k of Object.keys(body)) if (body[k] === null) delete body[k];
  let res: Response;
  try {
    res = await fetch(`${target.baseUrl.replace(/\/+$/, "")}/chat/completions`, {
      method: "POST",
      headers: { "content-type": "application/json", ...(target.apiKey ? { authorization: `Bearer ${target.apiKey}` } : {}) },
      body: JSON.stringify(body),
    });
  } catch (err) {
    throw new Error(`could not reach ${target.baseUrl}: ${causeOf(err)}`);
  }
  if (!res.ok) {
    const raw = await res.text().catch(() => "");
    let msg = raw;
    try {
      const j = JSON.parse(raw);
      msg = j.error?.message ?? (typeof j.error === "string" ? j.error : j.message) ?? raw;
    } catch {}
    const after = res.headers.get("retry-after");
    throw new Error(`HTTP ${res.status} ${res.statusText}: ${String(msg).slice(0, 2000)}${after ? ` (retry-after: ${after})` : ""}`);
  }

  let content = "";
  const calls: Call[] = [];
  let usage: any = null;
  const take = (ev: any) => {
    if (ev.error) throw new Error(typeof ev.error === "string" ? ev.error : (ev.error.message ?? JSON.stringify(ev.error)));
    if (ev.usage) usage = ev.usage;
    const choice = ev.choices?.[0];
    const d = choice?.delta ?? choice?.message ?? {};
    if (typeof d.content === "string" && d.content) {
      content += d.content;
      emit({ type: "text", text: d.content });
    }
    const thought = d.reasoning_content ?? d.reasoning;
    if (typeof thought === "string" && thought) emit({ type: "thinking", text: thought });
    (d.tool_calls ?? []).forEach((tc: any, i: number) => {
      const call = (calls[tc.index ?? i] ??= { id: "", type: "function", function: { name: "", arguments: "" } });
      if (tc.id) call.id = tc.id;
      if (tc.function?.name) call.function.name = tc.function.name;
      const args = tc.function?.arguments;
      if (args) call.function.arguments += typeof args === "string" ? args : JSON.stringify(args);
    });
  };

  if (!(res.headers.get("content-type") ?? "").includes("text/event-stream")) take(await res.json());
  else {
    const decoder = new TextDecoder();
    let buf = "";
    for await (const chunk of res.body as unknown as AsyncIterable<Uint8Array>) {
      buf += decoder.decode(chunk, { stream: true });
      for (let i = buf.indexOf("\n"); i >= 0; i = buf.indexOf("\n")) {
        const line = buf.slice(0, i).trim();
        buf = buf.slice(i + 1);
        if (!line.startsWith("data:")) continue;
        const data = line.slice(5).trim();
        if (data && data !== "[DONE]") take(JSON.parse(data));
      }
    }
  }
  if (usage) {
    const input = usage.prompt_tokens ?? 0;
    emit({ type: "usage", input, cached: usage.prompt_tokens_details?.cached_tokens ?? 0, output: usage.completion_tokens ?? 0 });
  }
  const list = calls.filter(Boolean);
  return { content, calls: list };
}

/** Runs one turn: the request, the tools it asks for, and again, until a reply asks for none. */
export async function runAgent(
  turn: ApiTurn,
  cwd: string,
  target: ApiTarget | string,
  emit: (e: ApiEvent) => void,
  dir = SESSIONS_DIR,
): Promise<void> {
  let last = "";
  try {
    if (typeof target === "string") throw new Error(target);
    const id = turn.resumeId ?? randomUUID();
    const file = path.join(dir, `${id.replace(/[^\w-]/g, "")}.json`);
    if (turn.resumeId && !existsSync(file)) throw new Error(`conversation ${turn.resumeId} not found`);
    const messages = turn.resumeId ? loadHistory(file) : [];
    emit({ type: "session", id });
    emit({ type: "model", id: target.id });
    messages.push({ role: "user", content: turn.prompt });
    saveHistory(file, messages);
    const tools = toolSet(cwd, turn.permission, turn.allow);
    const system: Message = { role: "system", content: systemPrompt(cwd, tools) };
    for (let round = 0; round < MAX_ROUNDS; round++) {
      const { content, calls } = await complete(target, [system, ...messages], tools, emit);
      if (content) emit({ type: "text", text: "\n\n" });
      last = content;
      calls.forEach((c, i) => (c.id ||= `call_${round}_${i}`));
      messages.push(calls.length ? { role: "assistant", content: content || null, tool_calls: calls } : { role: "assistant", content });
      saveHistory(file, messages);
      if (!calls.length) return emit({ type: "done", text: content });
      for (const call of calls) {
        const tool = tools.find((t) => t.name === call.function.name);
        let result: string;
        try {
          if (!tool) throw new Error(`no tool named ${call.function.name}: use one of ${tools.map((t) => t.name).join(", ")}`);
          let args: any;
          try {
            args = JSON.parse(call.function.arguments || "{}");
          } catch {
            throw new Error("the arguments are not valid JSON");
          }
          emit({ type: "tool", text: tool.describe(args).slice(0, 200) });
          result = await tool.run(args ?? {});
        } catch (err) {
          result = `error: ${(err as Error).message}`;
        }
        messages.push({ role: "tool", tool_call_id: call.id, content: result });
      }
      saveHistory(file, messages);
    }
    emit({ type: "done", text: last, error: `stopped after ${MAX_ROUNDS} rounds of tool calls` });
  } catch (err) {
    emit({ type: "done", text: last, error: (err as Error).message });
  }
}
