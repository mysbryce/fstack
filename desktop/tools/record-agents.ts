// Records one tiny real turn of each CLI into desktop/fixtures/agents/streams/<agent>-real.jsonl:
// `bun desktop/tools/record-agents.ts claude codex agy`. It runs the CLIs as fstack does (the TypeScript command line,
// read-only), hidden, in an empty scratch folder, and it spends a little of the user's quota, so run it by hand and only
// when a CLI's output changes. What it writes is scrubbed of the user's name, home path, email addresses and account
// ids, and of the lists of their own skills, plugins and servers a CLI prints at the start.
import { mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { buildCommand, type TurnSpec } from "../../server/agents/cli.ts";
import { DIR } from "./fixtures.ts";

export const PROMPT = "Reply with the word ok.";
const STREAMS = path.join(DIR, "agents", "streams");

type Json = Record<string, any>;
const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Only what claude lists by itself: its own commands, tools and agents. */
const KEEP = {
  slash_commands: ["compact", "clear", "context", "init", "model", "config", "usage", "security-review"],
  agents: ["Explore", "general-purpose", "Plan", "statusline-setup"],
};

/** The same stream without anything personal. `scratch` is the folder the CLI ran in. */
export function scrub(agent: string, text: string, scratch: string): string {
  const user = os.userInfo().username;
  const where = new RegExp(escape(scratch).replace(/(\\\\|\/)/g, "[\\\\/]+"), "gi");
  const clean = (v: unknown): unknown =>
    typeof v === "string"
      ? v
          .replace(where, "C:\\scratch")
          .replace(new RegExp(escape(user), "gi"), "user")
          .replace(/[\w.+-]+@[\w-]+(\.[\w-]+)+/g, "user@example.com")
      : Array.isArray(v)
        ? v.map(clean)
        : v && typeof v === "object"
          ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, clean(x)]))
          : v;
  const lines: string[] = [];
  for (const line of text.split(/\r?\n/).filter(Boolean)) {
    const e: Json = JSON.parse(line);
    if (agent === "claude") {
      if (e.subtype === "init") {
        e.tools = e.tools.filter((t: string) => !t.startsWith("mcp__"));
        e.slash_commands = e.slash_commands.filter((n: string) => KEEP.slash_commands.includes(n));
        e.agents = e.agents.filter((n: string) => KEEP.agents.includes(n));
        Object.assign(e, { mcp_servers: [], skills: [], plugins: [], memory_paths: {} });
        delete e.messaging_socket_path;
      }
      // What a user's own hooks printed, and the account's usage.
      if (e.type === "system" && e.subtype?.startsWith("hook_"))
        for (const key of ["output", "stdout", "stderr"]) if (key in e) e[key] = "";
      if (e.type === "system" && e.subtype === "ui_status") e.plugin = "example";
      if (e.type === "rate_limit_event") delete e.rate_limit_info.usageScopes;
      if (e.type === "result") delete e.credential_expires_at;
    }
    lines.push(JSON.stringify(clean(e)));
  }
  const out = `${lines.join("\n")}\n`;
  for (const secret of [user, os.homedir(), os.hostname(), path.basename(scratch)])
    if (out.toLowerCase().includes(secret.toLowerCase().replaceAll("\\", "\\\\")))
      throw new Error(`${agent}: ${secret} is left`);
  if (/[\w.+-]+@[\w-]+\.\w+/.test(out.replaceAll("user@example.com", "")))
    throw new Error(`${agent}: an email is left`);
  return out;
}

async function record(agent: "claude" | "codex" | "agy") {
  const scratch = mkdtempSync(path.join(os.tmpdir(), "fstack-rec-"));
  try {
    const spec: TurnSpec = {
      agent,
      model: "",
      effort: "",
      permission: "read",
      allow: [],
      resumeId: null,
      prompt: PROMPT,
    };
    const cmd = buildCommand(spec, () => "");
    const child = Bun.spawn([cmd.bin, ...cmd.args], {
      cwd: scratch,
      stdin: "pipe",
      stdout: "pipe",
      stderr: "ignore",
      windowsHide: true,
    });
    if (cmd.stdin) void child.stdin.write(cmd.stdin);
    void child.stdin.end();
    const [out] = await Promise.all([new Response(child.stdout).text(), child.exited]);
    await Bun.write(path.join(STREAMS, `${agent}-real.jsonl`), scrub(agent, out, scratch));
    console.log(`${agent}: exit ${child.exitCode}, ${out.split("\n").filter(Boolean).length} lines`);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

if (import.meta.main) {
  const wanted = process.argv.slice(2) as ("claude" | "codex" | "agy")[];
  for (const agent of wanted.length ? wanted : (["claude", "codex", "agy"] as const)) await record(agent);
}
