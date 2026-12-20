import { randomUUID } from "node:crypto";
import { readFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import type { AgentKind, Catalog, Permission, Usage } from "../../shared/types.ts";
import { apiCatalog } from "./api/providers.ts";

/** fstack's own agent for OpenAI-compatible providers, run with the same Node as the server. */
const API_MAIN = path.join(import.meta.dirname, "api", "main.ts");

export interface TurnSpec {
  agent: AgentKind;
  model: string;
  effort: string;
  permission: Permission;
  /** Command prefixes allowed at the edit level. */
  allow: string[];
  /** The CLI's own session/thread/conversation id from an earlier turn, or null for a new one. */
  resumeId: string | null;
  prompt: string;
}

export interface Command {
  bin: string;
  args: string[];
  /** Prompt goes through stdin when the CLI supports it, so it is not bound by the Windows command-line limit. */
  stdin: string | null;
}

export interface TurnHandlers {
  sessionId(id: string): void;
  /** The model the CLI reports it runs. */
  model?(id: string): void;
  /** The names of the / commands claude listed at the start of its turn, raw as it sent them. */
  commands?(cwd: unknown, names: unknown): void;
  append(text: string): void;
  /** Reasoning text, for CLIs that show it. */
  thinking(text: string): void;
  activity(text: string): void;
  usage(u: Usage): void;
  done(text: string, error?: string): void;
}

// agy only takes the prompt as an argument; Windows caps a command line at 32767 chars.
export const AGY_ARG_LIMIT = 24_000;

/** The fgraph commands that only read the code graph, which a read-only session may run too. */
export const GRAPH_READS = ["fgraph find", "fgraph show", "fgraph file"];

export function buildCommand(spec: TurnSpec, writePromptFile: (text: string) => string): Command {
  const { model, effort, permission, allow, resumeId, prompt } = spec;
  const allowed = { read: GRAPH_READS, edit: [...allow, "fgraph"], full: [] }[permission];
  switch (spec.agent) {
    case "claude":
      return {
        bin: "claude",
        args: [
          "-p",
          "--output-format",
          "stream-json",
          "--verbose",
          // Streams text and thinking as it is generated instead of one block per message.
          "--include-partial-messages",
          ...(model ? ["--model", model] : []),
          ...(effort ? ["--effort", effort] : []),
          ...{ read: [], edit: ["--permission-mode", "acceptEdits"], full: ["--dangerously-skip-permissions"] }[
            permission
          ],
          // claude runs commands with Bash, or PowerShell on Windows: each has its own rules.
          ...(allowed.length
            ? ["--allowedTools", ...allowed.flatMap((p) => [`Bash(${p}:*)`, `PowerShell(${p}:*)`])]
            : []),
          ...(resumeId ? ["--resume", resumeId] : ["--session-id", randomUUID()]),
        ],
        stdin: prompt,
      };
    case "codex": {
      const flags = [
        "--json",
        "--skip-git-repo-check",
        "-c",
        "approval_policy=never",
        ...(model ? ["-m", model] : []),
        ...(effort ? ["-c", `model_reasoning_effort=${effort}`] : []),
        ...{
          read: ["-c", "sandbox_mode=read-only"],
          edit: ["-c", "sandbox_mode=workspace-write"],
          full: ["--dangerously-bypass-approvals-and-sandbox"],
        }[permission],
      ];
      return {
        bin: "codex",
        args: resumeId ? ["exec", "resume", resumeId, ...flags, "-"] : ["exec", ...flags, "-"],
        stdin: prompt,
      };
    }
    case "agy": {
      const text =
        prompt.length > AGY_ARG_LIMIT
          ? `This turn's message is too long to pass inline. Read this whole file and treat its content as the message:\n${writePromptFile(prompt)}`
          : prompt;
      return {
        bin: "agy",
        args: [
          "--output-format",
          "stream-json",
          ...(model ? ["--model", model] : []),
          ...(effort ? ["--effort", effort] : []),
          ...{ read: ["--mode", "plan"], edit: ["--mode", "accept-edits"], full: ["--dangerously-skip-permissions"] }[
            permission
          ],
          // For this session only, never saved to agy's settings.
          ...(allowed.length
            ? ["--settings", JSON.stringify({ permissions: { allow: allowed.map((p) => `command(${p})`) } })]
            : []),
          ...(resumeId ? ["--conversation", resumeId] : []),
          `--print=${text}`,
        ],
        stdin: null,
      };
    }
    case "api":
      return {
        bin: process.execPath,
        args: [API_MAIN],
        stdin: JSON.stringify({ model, effort, permission, allow: allowed, resumeId, prompt }),
      };
  }
}

function describeTool(name: string, input: unknown): string {
  const o = (input ?? {}) as Record<string, unknown>;
  const detail = ["command", "file_path", "path", "Path", "pattern", "url", "query", "description", "CommandLine"]
    .map((k) => o[k])
    .find((v): v is string => typeof v === "string" && v !== "");
  const line = detail ? `${name} ${detail}` : name;
  return line.length > 200 ? `${line.slice(0, 199)}…` : line;
}

/** Returns a function that takes one parsed JSON line of the CLI's stream output. */
export function createParser(agent: AgentKind, h: TurnHandlers): (event: any) => void {
  switch (agent) {
    case "claude": {
      // Text that already arrived as deltas must not be appended again when its full message lands.
      let streamed = false;
      return (e) => {
        if (e.type === "system" && e.subtype === "init" && e.session_id) h.sessionId(e.session_id);
        if (e.type === "system" && e.subtype === "init") h.commands?.(e.cwd, e.slash_commands);
        if (e.type === "system" && e.subtype === "init" && typeof e.model === "string" && e.model) h.model?.(e.model);
        else if (e.type === "stream_event" && !e.parent_tool_use_id) {
          const d = e.event?.type === "content_block_delta" ? e.event.delta : null;
          if (d?.type === "text_delta" && d.text) {
            streamed = true;
            h.append(d.text);
          } else if (d?.type === "thinking_delta" && d.thinking) h.thinking(d.thinking);
        } else if (e.type === "assistant") {
          for (const b of e.message?.content ?? []) {
            if (b.type === "text" && b.text) h.append(streamed && !e.parent_tool_use_id ? "\n\n" : `${b.text}\n\n`);
            else if (b.type === "tool_use") h.activity(describeTool(b.name, b.input));
          }
          if (!e.parent_tool_use_id) streamed = false;
        } else if (e.type === "result") {
          const u = e.usage ?? {};
          const cached = u.cache_read_input_tokens ?? 0;
          h.usage({
            input: (u.input_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0) + cached,
            cached,
            output: u.output_tokens ?? 0,
          });
          h.done(e.result ?? "", e.is_error ? e.result || e.subtype || "error" : undefined);
        }
      };
    }
    case "codex": {
      let last = "";
      return (e) => {
        const item = e.item ?? {};
        if (e.type === "thread.started") h.sessionId(e.thread_id);
        else if (e.type === "item.started" && item.type === "command_execution") h.activity(`$ ${item.command}`);
        else if (e.type === "item.completed") {
          if (item.type === "agent_message") {
            last = item.text ?? "";
            h.append(`${last}\n\n`);
          } else if (item.type === "file_change") {
            h.activity(`edit ${(item.changes ?? []).map((c: { path: string }) => c.path).join(", ")}`);
          } else if (item.type === "reasoning" && item.text) h.thinking(`${item.text}\n\n`);
          else if (item.type === "mcp_tool_call") h.activity(`${item.server}.${item.tool}`);
          else if (item.type === "web_search") h.activity(`web_search ${item.query ?? ""}`);
          else if (item.type === "error") h.activity(`error ${item.message}`);
        } else if (e.type === "turn.completed") {
          const u = e.usage ?? {};
          h.usage({ input: u.input_tokens ?? 0, cached: u.cached_input_tokens ?? 0, output: u.output_tokens ?? 0 });
          h.done(last);
        } else if (e.type === "turn.failed") h.done(last, e.error?.message ?? "turn failed");
        else if (e.type === "error") h.activity(`error ${e.message}`);
      };
    }
    case "agy": {
      const seenTools = new Set<number>();
      return (e) => {
        if (e.event === "init") h.sessionId(e.conversation_id);
        else if (e.event === "step_update") {
          const s = e.step_update;
          if (s.step_type === "agent_response" && s.text_delta) h.append(s.text_delta);
          else if (s.step_type === "tool" && !seenTools.has(s.step_index)) {
            seenTools.add(s.step_index);
            h.activity(describeTool(s.tool_name, s.tool_info?.parameters));
          }
        } else if (e.event === "result") {
          const r = e.result;
          const u = r.usage ?? {};
          h.usage({ input: u.input_tokens ?? 0, cached: u.cache_read_tokens ?? 0, output: u.output_tokens ?? 0 });
          h.done(r.response ?? "", r.status === "SUCCESS" ? undefined : r.error || r.status);
        }
      };
    }
    case "api":
      return (e) => {
        if (e.type === "session") h.sessionId(e.id);
        else if (e.type === "model") h.model?.(e.id);
        else if (e.type === "text") h.append(e.text);
        else if (e.type === "thinking") h.thinking(e.text);
        else if (e.type === "tool") h.activity(e.text);
        else if (e.type === "usage") h.usage({ input: e.input, cached: e.cached, output: e.output });
        else if (e.type === "done") h.done(e.text, e.error);
      };
  }
}

const CLAUDE_EFFORTS = ["low", "medium", "high", "xhigh", "max"];
const AGY_EFFORTS = ["none", "low", "medium", "high", "xhigh", "max"];

async function codexCatalog() {
  try {
    const raw = JSON.parse(await readFile(path.join(os.homedir(), ".codex", "models_cache.json"), "utf8"));
    const list: any[] = (raw.models ?? []).filter((m: any) => m.visibility === "list");
    const efforts = [
      ...new Set(list.flatMap((m) => (m.supported_reasoning_levels ?? []).map((l: any) => l.effort ?? l))),
    ];
    const levels = (m: any): string[] => (m.supported_reasoning_levels ?? []).map((l: any) => l.effort ?? l);
    return { models: list.map((m) => ({ id: m.slug, label: m.display_name ?? m.slug, efforts: levels(m) })), efforts };
  } catch (err) {
    console.warn("codex model list unavailable:", (err as Error).message);
    return { models: [], efforts: ["low", "medium", "high", "xhigh"] };
  }
}

/**
 * `agy models` lists one line per model and effort ("gemini-4-neon-high<TAB>Gemini 4 Neon (High)"), while agy takes
 * the model and the effort apart (--model gemini-4-neon --effort high). Lines that differ only by that ending become
 * one model with the efforts it was listed with; a model listed without one takes no effort.
 */
export function agyModels(stdout: string): Catalog["agy"] {
  const ending = new RegExp(`-(${AGY_EFFORTS.join("|")})$`);
  const models: Catalog["agy"]["models"] = [];
  for (const line of stdout.split(/\r?\n/).filter((l) => l.includes("\t"))) {
    const [id, label] = line.split("\t").map((s) => s.trim());
    const effort = id.match(ending)?.[1];
    const base = effort ? id.slice(0, -effort.length - 1) : id;
    const known = models.find((m) => m.id === base);
    if (known) known.efforts!.push(...(effort ? [effort] : []));
    else
      models.push({
        id: base,
        label: effort ? label.replace(/\s*\([^)]*\)$/, "") : label,
        efforts: effort ? [effort] : [],
      });
  }
  for (const m of models) m.efforts!.sort((a, b) => AGY_EFFORTS.indexOf(a) - AGY_EFFORTS.indexOf(b));
  const used = AGY_EFFORTS.filter((e) => models.some((m) => m.efforts!.includes(e)));
  return { models, efforts: used.length ? used : AGY_EFFORTS };
}

async function agyCatalog(): Promise<Catalog["agy"]> {
  let out = "";
  try {
    const child = Bun.spawn(["agy", "models"], {
      stdin: "ignore",
      stderr: "ignore",
      timeout: 30_000,
      windowsHide: true,
    });
    [out] = await Promise.all([new Response(child.stdout).text(), child.exited]);
    if (child.exitCode !== 0)
      console.warn(`agy model list unavailable: agy models ended with ${child.signalCode ?? child.exitCode}`);
  } catch (err) {
    console.warn("agy model list unavailable:", (err as Error).message);
  }
  return agyModels(out);
}

type CliCatalog = Omit<Catalog, "api">;
let catalog: Promise<CliCatalog> | null = null;
let loaded: CliCatalog | null = null;

/** The catalog once it has loaded, for checks that cannot wait for it. */
export const catalogNow = (): Catalog | null => loaded && { ...loaded, api: apiCatalog() };

/** The CLIs' lists load once; the API agent's follow Settings. */
export async function getCatalog(): Promise<Catalog> {
  catalog ??= Promise.all([codexCatalog(), agyCatalog()])
    .then(([codex, agy]) => ({
      claude: {
        models: [
          { id: "fable", label: "Fable (latest)" },
          { id: "opus", label: "Opus (latest)" },
          { id: "sonnet", label: "Sonnet (latest)" },
          { id: "haiku", label: "Haiku (latest)" },
        ],
        efforts: CLAUDE_EFFORTS,
      },
      codex,
      agy,
    }))
    .then((c) => (loaded = c));
  return { ...(await catalog), api: apiCatalog() };
}
