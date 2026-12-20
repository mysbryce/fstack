import { statSync } from "node:fs";
import {
  AGENTS,
  PERMISSIONS,
  TASK_STATUSES,
  type AgentConfig,
  type AgentKind,
  type BoardEdit,
  type ProviderInput,
  type WorkspaceConfig,
} from "../shared/types.ts";
import { translate, type MessageKey, type Params } from "../shared/i18n.ts";
import { NAME_RE, RESERVED_NAMES } from "./agents/protocol.ts";

export class HttpError extends Error {
  status: number;
  key: MessageKey;
  params?: Params;
  constructor(status: number, key: MessageKey, params?: Params) {
    super(translate("en", key, params));
    this.status = status;
    this.key = key;
    this.params = params;
  }
}

export function str(v: unknown, field: string, max = 20_000): string {
  if (typeof v !== "string" || v.length > max) throw new HttpError(400, "err.text", { field });
  return v;
}

export function agentConfig(v: any, field: string): AgentConfig {
  if (!AGENTS.includes(v?.agent)) throw new HttpError(400, "err.agent", { field });
  return {
    agent: v.agent,
    model: str(v.model ?? "", `${field}.model`, 200).trim(),
    effort: str(v.effort ?? "", `${field}.effort`, 40).trim(),
  };
}

export function parseConfig(body: any): WorkspaceConfig {
  const name = str(body?.name, "name", 120).trim();
  if (!name) throw new HttpError(400, "err.name");
  const cwd = str(body.cwd, "cwd", 1000).trim();
  if (!statSync(cwd, { throwIfNoEntry: false })?.isDirectory()) throw new HttpError(400, "err.folder", { path: cwd });
  if (!PERMISSIONS.includes(body.permission)) throw new HttpError(400, "err.permission");
  if (!Array.isArray(body.roster)) throw new HttpError(400, "err.list", { field: "roster" });
  const roster = body.roster.map((r: any, i: number) => {
    const rname = str(r?.name, `roster[${i}].name`, 32).trim().toLowerCase();
    if (!NAME_RE.test(rname) || RESERVED_NAMES.has(rname)) {
      throw new HttpError(400, "err.nick", { name: rname });
    }
    const shared = r.shared ?? "";
    if (!["", "on", "off"].includes(shared)) throw new HttpError(400, "err.shared", { field: `roster[${i}].shared` });
    return { name: rname, ...agentConfig(r, `roster[${i}]`), shared };
  });
  if (new Set(roster.map((r: { name: string }) => r.name)).size !== roster.length)
    throw new HttpError(400, "err.dupNick");
  const orchestrator = agentConfig(body.orchestrator, "orchestrator");
  const fallbacks = (Array.isArray(body.fallbacks) ? body.fallbacks : []).map((f: unknown, i: number) =>
    agentConfig(f, `fallbacks[${i}]`),
  );
  // Older clients send no list: every CLI, as before.
  const agents: AgentKind[] =
    body.agents === undefined
      ? [...AGENTS]
      : AGENTS.filter((a) => Array.isArray(body.agents) && body.agents.includes(a));
  for (const a of [orchestrator, ...fallbacks, ...roster].map((c: AgentConfig) => c.agent))
    if (!agents.includes(a)) throw new HttpError(400, "err.agentOff", { agent: a });
  return {
    name,
    cwd,
    permission: body.permission,
    allow: allowList(body.allow),
    instructions: str(body.instructions ?? "", "instructions"),
    orchestrator,
    fallbacks,
    roster,
    agents,
    budget: budget(body.budget),
    maxWorkers: maxWorkers(body.maxWorkers),
    review: body.review === true,
  };
}

/** Command prefixes: plain words only, since each goes inside a CLI's own rule syntax, e.g. `Bash(npm test:*)`. */
export function allowList(v: unknown): string[] {
  if (v === undefined || v === null) return [];
  if (!Array.isArray(v) || v.length > 100) throw new HttpError(400, "err.list", { field: "allow" });
  const list = v.map((x, i) => str(x, `allow[${i}]`, 200).trim().replace(/\s+/g, " ")).filter(Boolean);
  const bad = list.find((p) => /[()*;&|<>`$"'\\]/.test(p));
  if (bad) throw new HttpError(400, "err.allow", { command: bad });
  return [...new Set(list)];
}

export function maxWorkers(v: unknown): number {
  if (v === undefined) return 6;
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > 50) throw new HttpError(400, "err.maxWorkers");
  return v;
}

export function budget(v: unknown): number {
  if (v === undefined || v === null || v === "") return 0;
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > 1e12) throw new HttpError(400, "err.budget");
  return v;
}

const EFFORT_RE = /^[A-Za-z0-9._-]{1,32}$/;

/** A provider from Settings: each model names its own efforts, each with the JSON object it adds to a request. */
export function parseProvider(b: any): ProviderInput {
  const name = str(b?.name, "name", 80).trim();
  if (!name) throw new HttpError(400, "err.providerName");
  const baseUrl = str(b.baseUrl, "baseUrl", 500).trim();
  if (!/^https?:\/\/\S+$/i.test(baseUrl) || !URL.canParse(baseUrl)) throw new HttpError(400, "err.baseUrl");
  const apiKey = b.apiKey === undefined ? undefined : str(b.apiKey, "apiKey", 4000).trim();
  if (!Array.isArray(b.models) || b.models.length > 200) throw new HttpError(400, "err.list", { field: "models" });
  const models = b.models.map((m: any, i: number) => {
    const id = str(m?.id, `models[${i}].id`, 200).trim();
    if (!id || /\s/.test(id)) throw new HttpError(400, "err.modelId", { field: `models[${i}].id` });
    if (!Array.isArray(m.efforts) || m.efforts.length > 20)
      throw new HttpError(400, "err.list", { field: `models[${i}].efforts` });
    const efforts = m.efforts.map((e: any, j: number) => {
      const effort = str(e?.name, `models[${i}].efforts[${j}].name`, 32).trim();
      if (!EFFORT_RE.test(effort)) throw new HttpError(400, "err.effortName", { name: effort });
      if (!e.params || typeof e.params !== "object" || Array.isArray(e.params))
        throw new HttpError(400, "err.effortParams", { name: effort });
      return { name: effort, params: e.params };
    });
    const dup = efforts.find(
      (e: { name: string }, j: number) => efforts.findIndex((x: { name: string }) => x.name === e.name) !== j,
    );
    if (dup) throw new HttpError(400, "err.duplicate", { name: dup.name });
    return { id, label: str(m.label ?? "", `models[${i}].label`, 120).trim(), efforts };
  });
  const dup = models.find(
    (m: { id: string }, i: number) => models.findIndex((x: { id: string }) => x.id === m.id) !== i,
  );
  if (dup) throw new HttpError(400, "err.duplicate", { name: dup.id });
  return { name, baseUrl, ...(apiKey === undefined ? {} : { apiKey }), models };
}

export function parseBoardEdit(b: any): BoardEdit {
  const id = () => {
    if (!Number.isInteger(b.id)) throw new HttpError(400, "err.text", { field: "id" });
    return b.id as number;
  };
  if (b.op === "goal") return { op: "goal", goal: str(b.goal, "goal", 500) };
  if (b.op === "remove") return { op: "remove", id: id() };
  if (b.op === "status") {
    if (!TASK_STATUSES.includes(b.status)) throw new HttpError(400, "err.text", { field: "status" });
    return { op: "status", id: id(), status: b.status };
  }
  if (b.op === "add") {
    const title = str(b.title, "title", 300).trim();
    if (!title) throw new HttpError(400, "err.emptyMessage");
    const owner = str(b.owner ?? "", "owner", 32).toLowerCase();
    if (owner && (!NAME_RE.test(owner) || owner === "user" || owner === "app"))
      throw new HttpError(400, "err.nick", { name: owner });
    return { op: "add", title, owner };
  }
  throw new HttpError(400, "err.text", { field: "op" });
}

export async function readJson(req: Request, limit = 1_000_000): Promise<any> {
  let raw = "";
  const text = new TextDecoder();
  for await (const chunk of req.body ?? []) {
    raw += text.decode(chunk, { stream: true });
    if (raw.length > limit) throw new HttpError(413, "err.tooLarge");
  }
  raw += text.decode();
  try {
    return raw ? JSON.parse(raw) : {};
  } catch {
    throw new HttpError(400, "err.json");
  }
}
