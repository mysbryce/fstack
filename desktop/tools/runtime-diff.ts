// Runs the scenarios of desktop/fixtures/runtime through the Bun runtime and the Rust one, on the same stand-in CLIs, and
// diffs what each leaves behind: every event of the workspace stream, and the saved workspace file, with times, ids,
// durations and the stand-ins' own session ids left out.
//   bun desktop/tools/runtime-diff.ts [scenario...]
// The Bun side is a scratch copy of the repo with its own data/, on a free port, driven over its HTTP API. The Rust side is
// `cargo test -p fstack-runtime --test scenarios`. Nothing touches this clone's data/ or the port the app uses.
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
const DESKTOP = path.join(ROOT, "desktop");
const SCENARIOS = path.join(DESKTOP, "fixtures", "runtime");
const SCRATCH = path.join(os.tmpdir(), "fstack-runtime-diff");
const REPO = path.join(SCRATCH, "repo");
const CARGO = process.env.CARGO_HOME ? path.join(process.env.CARGO_HOME, "bin") : "F:/Dev/Rust/cargo/bin";
const EXE = process.platform === "win32" ? ".exe" : "";
const PORT = 45000 + Math.floor(Math.random() * 1000);

type Step =
  | { send: [string, string] }
  | { settle: true }
  | { waitReview: true }
  | { review: boolean }
  | { waitStarted: number }
  | { waitPaused: true }
  | { resume: true }
  | { stop: string | null };
type Scenario = { config: object; script: object[]; steps: Step[] };
type Capture = { events: any[]; file: any; work: string };

/** This process's environment with `extra` added, and `extra.PATH` put in front of the PATH. */
const env = (extra: Record<string, string>) => {
  const out: Record<string, string | undefined> = { ...process.env };
  // Windows keeps the PATH under whichever case it was given: set the one that is there.
  const key = Object.keys(out).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
  const { PATH, ...rest } = extra;
  out[key] = [PATH, out[key]].filter(Boolean).join(path.delimiter);
  return { ...out, ...rest };
};

const sh = async (cmd: string[], cwd: string, extra: Record<string, string> = {}) => {
  const p = Bun.spawn(cmd, { cwd, env: env({ PATH: CARGO, ...extra }), stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
  if ((await p.exited) !== 0) throw new Error(`${cmd.join(" ")} failed:\n${out}\n${err}`);
};

/** A copy of the Bun app with a data/ of its own: what git tracks, and the installed packages of this or the main clone. */
function copyRepo() {
  rmSync(REPO, { recursive: true, force: true });
  mkdirSync(REPO, { recursive: true });
  const tracked = Bun.spawnSync(
    ["git", "ls-files", "server", "shared", "client", "package.json", "bunfig.toml", "tsconfig.json"],
    { cwd: ROOT },
  );
  for (const f of tracked.stdout.toString().split("\n").filter(Boolean)) {
    if (!existsSync(path.join(ROOT, f))) continue;
    mkdirSync(path.dirname(path.join(REPO, f)), { recursive: true });
    cpSync(path.join(ROOT, f), path.join(REPO, f));
  }
  let dir = ROOT;
  while (!existsSync(path.join(dir, "node_modules", "react")) && path.dirname(dir) !== dir) dir = path.dirname(dir);
  symlinkSync(path.join(dir, "node_modules"), path.join(REPO, "node_modules"), "junction");
}

/** One lab for one run: stand-ins named claude, codex and agy, answering `script`, and a folder to work in. */
function lab(name: string, side: string, script: object[]) {
  const dir = path.join(SCRATCH, `${side}-${name}`);
  rmSync(dir, { recursive: true, force: true });
  const [bin, work] = [path.join(dir, "bin"), path.join(dir, "work")];
  mkdirSync(bin, { recursive: true });
  mkdirSync(work, { recursive: true });
  for (const a of ["claude", "codex", "agy"])
    cpSync(path.join(DESKTOP, "target", "debug", `standin${EXE}`), path.join(bin, a + EXE));
  writeFileSync(path.join(bin, "standin.json"), JSON.stringify({ rules: script }));
  return { bin, work };
}

const baseConfig = (work: string) => ({
  name: "team",
  cwd: work,
  permission: "edit",
  orchestrator: { agent: "claude", model: "", effort: "" },
  roster: [
    { name: "alpha", agent: "codex", model: "", effort: "" },
    { name: "beta", agent: "agy", model: "", effort: "" },
  ],
});

async function waitFor(what: string, until: () => boolean | Promise<boolean>, ms = 30_000) {
  const start = Date.now();
  while (!(await until())) {
    if (Date.now() - start > ms) throw new Error(`waited ${ms} ms for ${what}`);
    await Bun.sleep(20);
  }
}

/** The scenario through the Bun server, over HTTP. */
async function runBun(name: string, s: Scenario): Promise<Capture> {
  const { bin, work } = lab(name, "bun", s.script);
  rmSync(path.join(REPO, "data"), { recursive: true, force: true });
  const server = Bun.spawn([process.execPath, "server/main.ts", "--prod"], {
    cwd: REPO,
    env: env({ PATH: bin, PORT: String(PORT) }),
    stdout: "ignore",
    stderr: "ignore",
  });
  const base = `http://127.0.0.1:${PORT}/api`;
  const call = async (method: string, url: string, body?: object) => {
    const res = await fetch(base + url, {
      method,
      headers: { "content-type": "application/json" },
      body: body && JSON.stringify(body),
    });
    if (!res.ok) throw new Error(`${method} ${url}: ${res.status} ${await res.text()}`);
    return res.json();
  };
  try {
    await waitFor(
      "the server",
      async () =>
        fetch(`${base}/workspaces`).then(
          (r) => r.ok,
          () => false,
        ),
      60_000,
    );
    const ws = await call("POST", "/workspaces", { ...baseConfig(work), ...s.config });
    // The stream, read for as long as the scenario runs; what the page keeps of it is mirrored to know when the team is idle.
    const events: any[] = [];
    let review: any = null;
    let paused = false;
    const sessions = new Map<string, any>();
    const take = (e: any) => {
      events.push(e);
      if (e.type === "snapshot") {
        sessions.clear();
        for (const x of e.state.sessions) sessions.set(x.name, x);
        review = e.state.review;
        paused = e.state.paused;
      }
      if (e.type === "paused") paused = e.paused;
      if (e.type === "session") sessions.set(e.session.name, e.session);
      if (e.type === "review") review = e.review;
    };
    const res = await fetch(`${base}/workspaces/${ws.id}/stream`);
    void (async () => {
      let rest = "";
      try {
        for await (const chunk of res.body as any) {
          rest += new TextDecoder().decode(chunk);
          const parts = rest.split("\n\n");
          rest = parts.pop() ?? "";
          for (const p of parts) if (p.startsWith("data: ")) take(JSON.parse(p.slice(6)));
        }
      } catch {
        // The server is stopped when the scenario is over.
      }
    })();
    await waitFor("the snapshot", () => events.length > 0);
    const idle = () => [...sessions.values()].every((x) => x.status !== "running" && x.queued === 0);
    for (const step of s.steps) {
      if ("send" in step) await call("POST", `/workspaces/${ws.id}/messages`, { to: step.send[0], text: step.send[1] });
      else if ("settle" in step) {
        await Bun.sleep(100);
        await waitFor("the team to settle", idle);
      } else if ("waitReview" in step) await waitFor("a batch held for review", () => review !== null);
      else if ("waitPaused" in step) {
        // Paused with every session at rest: the workers that were running have all answered.
        await waitFor(
          "the workspace to pause",
          () => paused && [...sessions.values()].every((x) => x.status !== "running"),
        );
      } else if ("resume" in step) await call("POST", `/workspaces/${ws.id}/resume`, {});
      else if ("review" in step)
        await call("POST", `/workspaces/${ws.id}/review`, { id: review.id, approve: step.review });
      else if ("waitStarted" in step) {
        const file = path.join(bin, `standin-${step.waitStarted}.used`);
        await waitFor("a stand-in to start", () => existsSync(file), 10_000);
      } else await call("POST", `/workspaces/${ws.id}/stop`, { name: step.stop ?? undefined });
    }
    await Bun.sleep(600);
    const file = JSON.parse(readFileSync(path.join(REPO, "data", "workspaces", `${ws.id}.json`), "utf8"));
    return { events, file, work };
  } finally {
    if (process.platform === "win32") Bun.spawnSync(["taskkill", "/pid", String(server.pid), "/T", "/F"]);
    else server.kill();
    await server.exited;
  }
}

/** What differs between the two, as `path: bun | rust`, without what no two runs share. */
function normalize(c: Capture) {
  const slash = (p: string) => p.replaceAll("\\", "/");
  const clean = (v: any, key = ""): any => {
    if (Array.isArray(v)) return v.map((x) => clean(x));
    if (v && typeof v === "object") {
      const out: any = {};
      for (const [k, x] of Object.entries(v)) {
        // Times, durations and the flag the Bun runtime leaks to the page; null and absent are the same.
        if (["at", "ms", "startedAt", "checkedAt", "lastOutputAt", "createdAt", "briefed"].includes(k) || x == null)
          continue;
        // A held batch is numbered by the time it was made.
        if (k === "id" && Array.isArray(v.dispatches)) continue;
        out[k] = clean(x, k);
      }
      return out;
    }
    if (typeof v !== "string") return v;
    if (key === "cliSessionId" && v) return "<cli>";
    return slash(v)
      .replaceAll(slash(c.work), "<work>")
      .replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, "<uuid>");
  };
  // What the Bun side shows as it goes depends on timers: a draft of the reply so far.
  const events = c.events.filter((e) => !((e.type === "draft" || e.type === "thinking") && e.text));
  return { events: clean(events), file: clean(c.file) };
}

/** `inOrder`: also report objects whose keys come in another order, as the saved file shows them byte for byte. */
function diff(a: any, b: any, at = "", out: string[] = [], inOrder = false) {
  if (JSON.stringify(a) === JSON.stringify(b)) return out;
  if (a && b && typeof a === "object" && typeof b === "object" && Array.isArray(a) === Array.isArray(b)) {
    if (inOrder && !Array.isArray(a)) {
      // The keys both have, in the order each wrote them.
      const [x, y] = [Object.keys(a).filter((k) => k in b), Object.keys(b).filter((k) => k in a)];
      if (x.join() !== y.join()) out.push(`${at}: key order ${x.join()} | ${y.join()}`);
    }
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)]))
      diff(a[k], b[k], `${at}${Array.isArray(a) ? `[${k}]` : `.${k}`}`, out, inOrder);
  } else out.push(`${at}: ${JSON.stringify(a)} | ${JSON.stringify(b)}`);
  return out;
}

const only = process.argv.slice(2);
const names = readdirSync(SCENARIOS)
  .filter((f) => f.endsWith(".json"))
  .map((f) => f.slice(0, -5))
  .filter((n) => !only.length || only.includes(n));
mkdirSync(SCRATCH, { recursive: true });
copyRepo();
await sh(["cargo", "build", "-p", "fstack-runtime", "--bin", "standin"], DESKTOP);
const rustOut = path.join(SCRATCH, "rust");
rmSync(rustOut, { recursive: true, force: true });
await sh(["cargo", "test", "-p", "fstack-runtime", "--test", "scenarios"], DESKTOP, { RUNTIME_DIFF_OUT: rustOut });

let different = 0;
for (const name of names) {
  const scenario: Scenario = JSON.parse(readFileSync(path.join(SCENARIOS, `${name}.json`), "utf8"));
  const bun = normalize(await runBun(name, scenario));
  const rust = normalize(JSON.parse(readFileSync(path.join(rustOut, `${name}.json`), "utf8")));
  writeFileSync(path.join(SCRATCH, `${name}.bun.json`), JSON.stringify(bun, null, 2));
  writeFileSync(path.join(SCRATCH, `${name}.rust.json`), JSON.stringify(rust, null, 2));
  const found = [...diff(bun.events, rust.events, "events"), ...diff(bun.file, rust.file, "file", [], true)];
  console.log(
    `${found.length ? "DIFFERENT" : "same     "} ${name}: ${bun.events.length} | ${rust.events.length} events`,
  );
  for (const line of found.slice(0, 25)) console.log(`  ${line.slice(0, 400)}`);
  if (found.length > 25) console.log(`  ... and ${found.length - 25} more`);
  different += found.length ? 1 : 0;
}
process.exit(different ? 1 : 0);
