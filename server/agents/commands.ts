import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import type { AgentKind, CliCommand } from "../../shared/types.ts";

const HOME = homedir();
const MAX_DESC = 240;

/** Reads `key: value` frontmatter, folded and literal block values (`>-`, `|`) included. */
export function frontmatter(text: string): Record<string, string> {
  const head = /^---\r?\n([\s\S]*?)\r?\n---/.exec(text)?.[1] ?? "";
  const out: Record<string, string> = {};
  const lines = head.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const m = /^(\w[\w-]*):\s*(.*)$/.exec(lines[i]);
    if (!m) continue;
    let value = m[2];
    if (/^[>|][-+]?$/.test(value)) {
      const block: string[] = [];
      while (i + 1 < lines.length && /^(\s|$)/.test(lines[i + 1])) block.push(lines[++i].trim());
      value = block.filter(Boolean).join(" ");
    }
    out[m[1]] = value.replace(/^["']|["']$/g, "");
  }
  return out;
}

function readMeta(file: string): Record<string, string> {
  try {
    return frontmatter(readFileSync(file, "utf8"));
  } catch {
    return {};
  }
}

const dirs = (dir: string) => {
  try {
    return readdirSync(dir, { withFileTypes: true })
      .filter((d) => d.isDirectory())
      .map((d) => d.name);
  } catch {
    return [];
  }
};

const clip = (s = "") => (s.length > MAX_DESC ? `${s.slice(0, MAX_DESC - 1)}…` : s);

/** Every `<dir>/<name>/SKILL.md`. */
function skillsIn(dir: string, source: CliCommand["source"], prefix = ""): CliCommand[] {
  return dirs(dir)
    .filter((n) => !n.startsWith(".") && existsSync(path.join(dir, n, "SKILL.md")))
    .map((n) => {
      const meta = readMeta(path.join(dir, n, "SKILL.md"));
      return { name: prefix + (meta.name || n), description: clip(meta.description), kind: "skill", source };
    });
}

/** claude's `commands/*.md`; a subfolder becomes a `folder:name` namespace. */
function commandsIn(dir: string, source: CliCommand["source"], prefix = ""): CliCommand[] {
  const out: CliCommand[] = [];
  const walk = (d: string, ns: string) => {
    let entries;
    try {
      entries = readdirSync(d, { withFileTypes: true });
    } catch {
      return;
    }
    for (const e of entries) {
      if (e.isDirectory() && !ns) walk(path.join(d, e.name), `${e.name}:`);
      else if (e.isFile() && e.name.endsWith(".md")) {
        const meta = readMeta(path.join(d, e.name));
        out.push({
          name: prefix + ns + e.name.slice(0, -3),
          description: clip(meta.description),
          hint: meta["argument-hint"],
          kind: "command",
          source,
        });
      }
    }
  };
  walk(dir, "");
  return out;
}

function readJson(file: string): any {
  try {
    return JSON.parse(readFileSync(file, "utf8"));
  } catch {
    return null;
  }
}

function claude(cwd: string, seen: string[]): CliCommand[] {
  const out = [
    ...commandsIn(path.join(cwd, ".claude/commands"), "project"),
    ...skillsIn(path.join(cwd, ".claude/skills"), "project"),
    ...commandsIn(path.join(HOME, ".claude/commands"), "user"),
    ...skillsIn(path.join(HOME, ".claude/skills"), "user"),
  ];
  const enabled = readJson(path.join(HOME, ".claude/settings.json"))?.enabledPlugins ?? {};
  const installed = readJson(path.join(HOME, ".claude/plugins/installed_plugins.json"))?.plugins ?? {};
  for (const [id, copies] of Object.entries<any[]>(installed)) {
    const dir = copies?.at(-1)?.installPath;
    if (enabled[id] === false || typeof dir !== "string") continue;
    const plugin = id.split("@")[0];
    out.push(
      ...commandsIn(path.join(dir, "commands"), "plugin", `${plugin}:`),
      ...skillsIn(path.join(dir, "skills"), "plugin", `${plugin}:`),
    );
  }
  // The names claude itself reported at the start of its last turn cover its built-in commands too.
  const known = new Set(out.map((c) => c.name));
  for (const name of seen)
    if (!known.has(name)) out.push({ name, description: "", kind: "command", source: "builtin" });
  return out;
}

function codex(cwd: string): CliCommand[] {
  const out = [
    ...skillsIn(path.join(cwd, ".agents/skills"), "project"),
    ...skillsIn(path.join(HOME, ".agents/skills"), "user"),
    ...skillsIn(path.join(HOME, ".codex/skills"), "user"),
    ...skillsIn(path.join(HOME, ".codex/skills/.system"), "builtin"),
  ];
  let config = "";
  try {
    config = readFileSync(path.join(HOME, ".codex/config.toml"), "utf8");
  } catch {
    // No codex config: no plugins.
  }
  for (const m of config.matchAll(/^\[plugins\."([^"@]+)@([^"]+)"\]([^[]*)/gm)) {
    const [, plugin, market, body] = m;
    if (/^\s*enabled\s*=\s*false/m.test(body)) continue;
    const versions = dirs(path.join(HOME, ".codex/plugins/cache", market, plugin));
    if (!versions.length) continue;
    const dir = path.join(HOME, ".codex/plugins/cache", market, plugin, versions.sort().at(-1)!);
    const meta = readJson(path.join(dir, ".codex-plugin/plugin.json")) ?? {};
    out.push({
      name: plugin,
      id: `${plugin}@${market}`,
      description: clip(meta.interface?.shortDescription ?? meta.description),
      kind: "plugin",
      source: "plugin",
    });
    out.push(...skillsIn(path.join(dir, "skills"), "plugin", `${plugin}:`));
  }
  return out;
}

function agy(cwd: string): CliCommand[] {
  const out: CliCommand[] = [];
  // agy looks in these from the folder up to the drive root (it stops at the repo root; close enough here).
  for (let d = cwd; ; d = path.dirname(d)) {
    for (const sub of [".agents", ".agent", "_agents", "_agent"])
      out.push(...skillsIn(path.join(d, sub, "skills"), "project"));
    if (path.dirname(d) === d) break;
  }
  out.push(...skillsIn(path.join(HOME, ".gemini/config/skills"), "user"));
  out.push(...skillsIn(path.join(HOME, ".gemini/antigravity/builtin/skills"), "builtin"));
  for (const base of [path.join(cwd, ".agents/plugins"), path.join(HOME, ".gemini/config/plugins")]) {
    for (const plugin of dirs(base)) {
      const meta = readJson(path.join(base, plugin, "plugin.json")) ?? {};
      out.push(...skillsIn(path.join(base, plugin, "skills"), "plugin", `${meta.name || plugin}:`));
    }
  }
  return out;
}

/**
 * The command names claude's `system:init` event listed last, per folder: its built-ins are in no file, and the list
 * also holds that folder's project commands, which must not show up in another workspace. Kept across restarts.
 */
const REPORTED_FILE = path.resolve(import.meta.dirname, "..", "..", "data", "cli-commands.json");
const reported: Record<string, string[]> = readJson(REPORTED_FILE) ?? {};
const folderKey = (agent: AgentKind, cwd: string) => {
  const p = path.resolve(cwd);
  return `${agent}:${process.platform === "win32" ? p.toLowerCase() : p}`;
};
export function rememberCommands(agent: AgentKind, cwd: unknown, names: unknown) {
  if (!Array.isArray(names) || typeof cwd !== "string" || !cwd) return;
  const key = folderKey(agent, cwd);
  const list = names.filter((n): n is string => typeof n === "string").slice(0, 500);
  if (list.join() === reported[key]?.join()) return;
  reported[key] = list;
  try {
    writeFileSync(REPORTED_FILE, JSON.stringify(reported));
  } catch {
    // Only the menu loses the built-ins until the next turn.
  }
}

/** Commands, skills and plugins the CLI can use in this folder, first one of each name wins. */
export function listCommands(agent: AgentKind, cwd: string): CliCommand[] {
  if (agent === "api") return [];
  const all =
    agent === "claude"
      ? claude(cwd, reported[folderKey("claude", cwd)] ?? [])
      : agent === "codex"
        ? codex(cwd)
        : agy(cwd);
  const seen = new Set<string>();
  return all.filter((c) => !seen.has(`${c.kind}:${c.name}`) && seen.add(`${c.kind}:${c.name}`));
}
