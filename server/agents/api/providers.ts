import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { AgentCatalog, Provider, ProviderInput } from "../../../shared/types.ts";

/** Keys are saved in plain text: data/ stays on this machine and out of git. */
const FILE = path.resolve(import.meta.dirname, "..", "..", "..", "data", "providers.json");

type Saved = Omit<Provider, "hasKey"> & { apiKey: string };

function load(): Saved[] {
  try {
    const list = JSON.parse(readFileSync(FILE, "utf8"));
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}

let saved = load();

function persist() {
  mkdirSync(path.dirname(FILE), { recursive: true });
  writeFileSync(`${FILE}.tmp`, JSON.stringify(saved, null, 2));
  renameSync(`${FILE}.tmp`, FILE);
}

const shown = ({ apiKey, ...p }: Saved): Provider => ({ ...p, hasKey: !!apiKey });

export const listProviders = (): Provider[] => saved.map(shown);

function newId(name: string): string {
  const base =
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 32) || "provider";
  let id = base;
  for (let n = 2; saved.some((p) => p.id === id); n++) id = `${base}-${n}`;
  return id;
}

export function addProvider(input: ProviderInput): Provider {
  const { name, baseUrl, apiKey = "", models } = input;
  const p: Saved = { id: newId(name), name, baseUrl, apiKey, models };
  saved.push(p);
  persist();
  return shown(p);
}

export function updateProvider(id: string, input: ProviderInput): Provider | null {
  const p = saved.find((x) => x.id === id);
  if (!p) return null;
  Object.assign(p, { name: input.name, baseUrl: input.baseUrl, models: input.models });
  if (input.apiKey !== undefined) p.apiKey = input.apiKey;
  persist();
  return shown(p);
}

export function deleteProvider(id: string): boolean {
  const before = saved.length;
  saved = saved.filter((p) => p.id !== id);
  if (saved.length === before) return false;
  persist();
  return true;
}

/** The API agent's models, named "<provider id>/<model id>", each with the efforts set up for it. */
export function apiCatalog(): AgentCatalog {
  const models = saved.flatMap((p) =>
    p.models.map((m) => ({
      id: `${p.id}/${m.id}`,
      label: `${p.name} · ${m.label || m.id}`,
      efforts: m.efforts.map((e) => e.name),
    })),
  );
  return { models, efforts: [...new Set(models.flatMap((m) => m.efforts))] };
}

export interface ApiTarget {
  /** "<provider id>/<model id>", as the catalog lists it. */
  id: string;
  baseUrl: string;
  apiKey: string;
  /** The id the provider knows the model by. */
  model: string;
  params: Record<string, unknown>;
}

/** Where one turn of the API agent goes; an empty model is the first one set up. A string is the reason it cannot go. */
export function resolveApi(model: string, effort: string): ApiTarget | string {
  // Provider ids hold no "/", so the first one splits them from a model id that may hold more ("openai/gpt-x").
  const cut = model.indexOf("/");
  const p = !model
    ? saved.find((x) => x.models.length)
    : cut > 0
      ? saved.find((x) => x.id === model.slice(0, cut))
      : undefined;
  const m = model ? p?.models.find((x) => x.id === model.slice(cut + 1)) : p?.models[0];
  if (!p || !m)
    return model
      ? `unknown model ${model}: no API provider in Settings has it`
      : "unknown model: add an API provider in Settings";
  const e = effort ? m.efforts.find((x) => x.name === effort) : undefined;
  if (effort && !e) return `invalid model effort ${effort} for ${p.id}/${m.id}`;
  return { id: `${p.id}/${m.id}`, baseUrl: p.baseUrl, apiKey: p.apiKey, model: m.id, params: e?.params ?? {} };
}
