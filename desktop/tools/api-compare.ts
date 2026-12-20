// Runs one scripted conversation through the Bun api agent and the Rust one (`fstack api-turn`) against the same
// stand-in OpenAI-compatible server, then diffs the event lines, the saved history, the requests each one sent and the
// folder the tools worked in. The Bun agent reads its providers from this clone's data/, so run it where there is no
// data/providers.json (a worktree): the script writes its own and removes it, and stops at a real one.
//   bun desktop/tools/api-compare.ts [path to fstack.exe]   (desktop/target/debug/fstack.exe by default)
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
const BUN_MAIN = path.join(ROOT, "server", "agents", "api", "main.ts");
const BUN_DATA = path.join(ROOT, "data");
const EXE = path.resolve(process.argv[2] ?? path.join(ROOT, "desktop", "target", "debug", "fstack.exe"));
const SCRATCH = path.join(os.tmpdir(), "fstack-api-compare");
const WORK = path.join(SCRATCH, "work");

type Step = { sse: object[] } | { json: object } | { status: number; body: object; headers?: Record<string, string> };

/** The stand-in: answers the Nth request with the Nth step, streaming in small pieces that split lines and characters. */
function standIn(script: Step[]) {
  const seen: { body: string; auth: string | null }[] = [];
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(req) {
      seen.push({ body: await req.text(), auth: req.headers.get("authorization") });
      const step = script[seen.length - 1];
      if (!step) return Response.json({ error: { message: "the script ran out" } }, { status: 500 });
      if ("status" in step) return Response.json(step.body, { status: step.status, headers: step.headers });
      if ("json" in step) return Response.json(step.json);
      const bytes = new TextEncoder().encode(
        step.sse.map((c) => `data: ${JSON.stringify(c)}\n\n`).join("") + "data: [DONE]\n\n",
      );
      const body = new ReadableStream<Uint8Array>({
        async start(controller) {
          for (let i = 0; i < bytes.length; i += 29) {
            controller.enqueue(bytes.slice(i, i + 29));
            await Bun.sleep(1);
          }
          controller.close();
        },
      });
      return new Response(body, { headers: { "content-type": "text/event-stream" } });
    },
  });
  return { seen, url: `http://127.0.0.1:${server.port}/v1`, stop: () => void server.stop(true) };
}

const delta = (d: object) => ({ choices: [{ delta: d }] });
const call = (index: number, name: string, args: string, id?: string) =>
  delta({ tool_calls: [{ index, ...(id ? { id, type: "function" } : {}), function: { name, arguments: args } }] });
const usage = (input: number, cached: number, output: number) => ({
  choices: [],
  usage: { prompt_tokens: input, completion_tokens: output, prompt_tokens_details: { cached_tokens: cached } },
});

/** Every request the conversation makes, in order, whichever turn makes it. */
const SCRIPT: Step[] = [
  // Turn 1: every tool, a refusal of each kind, and a name or arguments that are no good.
  {
    sse: [
      delta({ reasoning_content: "ลองคิดดู" }),
      delta({ content: "เริ่มงาน" }),
      call(0, "write", '{"path":"out.txt",', "c1"),
      delta({ tool_calls: [{ index: 0, function: { arguments: '"content":"hi\\nthere\\n"}' } }] }),
      call(1, "edit", '{"path":"crlf.txt","edits":[{"oldText":"b\\nc","newText":"B\\nC"}]}', "c2"),
      call(2, "ls", "{}"),
      call(3, "grep", '{"pattern":"two","glob":"*.ts","context":1}', "c4"),
      call(4, "find", '{"pattern":"*.md"}', "c5"),
      call(5, "nope", "{}", "c6"),
      call(6, "read", "{oops", "c7"),
      call(7, "shell", '{"command":"echo hi"}', "c8"),
      call(8, "shell", '{"command":"echo a; echo b"}', "c9"),
      call(9, "read", '{"path":"missing.txt"}', "c10"),
      call(10, "read", '{"path":"../outside.txt"}', "c11"),
      call(11, "read", '{"path":"src/a.ts","offset":2,"limit":1}', "c12"),
      call(12, "edit", '{"path":"crlf.txt","edits":[{"oldText":"zzz","newText":"x"}]}', "c13"),
      call(13, "read", '{"path":"src"}', "c14"),
      call(14, "grep", '{"pattern":"(","literal":true}', "c15"),
      usage(100, 30, 20),
    ],
  },
  { sse: [call(0, "read", '{"path":"pic.png"}', "i1")] },
  { status: 400, body: { error: { message: "image input is not supported" } } },
  { sse: [call(0, "read", '{"path":"pic.png"}', "i2")] },
  { sse: [delta({ content: "เสร็จแล้ว ✓ " }), delta({ content: "done" }), usage(200, 50, 8)] },
  // Turn 2: resumes it at the read level, where only a read-only command may run.
  { sse: [delta({ content: "checking" }), call(0, "shell", '{"command":"fgraph find x"}', "r1")] },
  { sse: [delta({ content: "ok" })] },
  // Turn 3: an effort's JSON in the request, and a provider that says to wait.
  { status: 429, body: { error: { message: "Rate limit reached" } }, headers: { "retry-after": "7" } },
  // Turn 4: a provider that does not stream.
  {
    json: {
      choices: [
        {
          message: {
            content: null,
            tool_calls: [{ id: "j1", type: "function", function: { name: "ls", arguments: { path: "src" } } }],
          },
        },
      ],
      usage: { prompt_tokens: 7 },
    },
  },
  { sse: [delta({ content: "listed" })] },
  // Turn 5: an error event in the middle of a stream, and an error body that is a plain message.
  { sse: [delta({ content: "par" }), { error: { message: "boom" } }] },
  { status: 503, body: { message: "overloaded" } },
];

interface Turn {
  name: string;
  body: Record<string, unknown>;
  /** Resumes the conversation of the turn at this index. */
  resume?: number;
}

const BASE = { model: "stand-in/m", effort: "", permission: "edit", allow: ["echo"], prompt: "go" };
const TURNS: Turn[] = [
  { name: "tools", body: { ...BASE, prompt: "ลองทำงาน ✓" } },
  { name: "read level", body: { ...BASE, permission: "read", allow: ["fgraph find"], prompt: "more" }, resume: 0 },
  { name: "effort and 429", body: { ...BASE, effort: "deep", permission: "full", allow: [] } },
  { name: "no stream", body: { ...BASE, model: "", permission: "read", allow: [] } },
  { name: "error event", body: { ...BASE, permission: "read", allow: [] } },
  { name: "plain message", body: { ...BASE, permission: "read", allow: [] } },
  { name: "unknown model", body: { ...BASE, model: "nope/x" } },
  { name: "unknown effort", body: { ...BASE, effort: "zzz" } },
  { name: "no such conversation", body: { ...BASE }, resume: -1 },
];

const PROVIDERS = (url: string) =>
  JSON.stringify(
    [
      {
        id: "stand-in",
        name: "Stand In",
        baseUrl: url,
        apiKey: "sk-stand-in",
        models: [
          {
            id: "m",
            label: "",
            efforts: [{ name: "deep", params: { reasoning_effort: "high", temperature: 0.2, stream_options: null } }],
          },
        ],
      },
    ],
    null,
    2,
  );

function seedWork() {
  rmSync(SCRATCH, { recursive: true, force: true });
  const put = (file: string, content: string | Uint8Array, dir = WORK) => {
    mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
    writeFileSync(path.join(dir, file), content);
  };
  put("outside.txt", "outside\n", SCRATCH);
  put("AGENTS.md", "Be kind.\n");
  put(".agents/skills/tidy/SKILL.md", "---\nname: tidy\ndescription: >-\n  Tidies up\n  the folder\n---\nbody\n");
  put("src/a.ts", "one\ntwo\nthree\n");
  put("src/b.md", "two words\n");
  put("crlf.txt", "a\r\nb\r\nc\r\nb2\r\n");
  put("pic.png", Buffer.from("89504e470d0a1a0a0000000d49484452", "hex"));
}

/** The folder as the tools left it: every file, with its bytes. */
function tree(dir: string, rel = ""): Record<string, string> {
  const out: Record<string, string> = {};
  for (const name of readdirSync(path.join(dir, rel)).sort()) {
    const r = rel ? `${rel}/${name}` : name;
    if (statSync(path.join(dir, r)).isDirectory()) Object.assign(out, tree(dir, r));
    else out[r] = readFileSync(path.join(dir, r)).toString("base64");
  }
  return out;
}

interface Result {
  /** Each turn's stdout lines, with its conversation's id made generic. */
  events: string[][];
  requests: string[];
  history: string[];
  files: Record<string, string>;
  stderr: string;
}

async function runAll(command: string[], env: Record<string, string>, dataDir: string): Promise<Result> {
  seedWork();
  const stand = standIn(SCRIPT);
  try {
    mkdirSync(dataDir, { recursive: true });
    writeFileSync(path.join(dataDir, "providers.json"), PROVIDERS(stand.url));
    const ids: (string | null)[] = [];
    const events: string[][] = [];
    let stderr = "";
    for (const turn of TURNS) {
      const resumeId = turn.resume === undefined ? null : turn.resume < 0 ? "nope" : ids[turn.resume];
      const proc = Bun.spawn(command, {
        cwd: WORK,
        env: { ...process.env, ...env },
        stdin: new Blob([JSON.stringify({ ...turn.body, resumeId })]),
        stdout: "pipe",
        stderr: "pipe",
        windowsHide: true,
      });
      const [out, err, code] = await Promise.all([
        new Response(proc.stdout).text(),
        new Response(proc.stderr).text(),
        proc.exited,
      ]);
      stderr += err + (code ? `exit ${code} in ${turn.name}\n` : "");
      const lines = out.split("\n").filter(Boolean);
      const id =
        (JSON.parse(lines[0] ?? "{}") as { type?: string; id?: string }).type === "session"
          ? JSON.parse(lines[0]).id
          : null;
      ids.push(id);
      events.push(lines.map((l) => (id ? l.replaceAll(id, "<session>") : l)));
    }
    const history = [...new Set(ids.filter((id): id is string => !!id))].map((id) =>
      readFileSync(path.join(dataDir, "api-sessions", `${id}.json`), "utf8"),
    );
    return {
      events,
      requests: stand.seen.map((r) => `${r.auth}\n${r.body}`),
      history,
      files: tree(WORK),
      stderr,
    };
  } finally {
    stand.stop();
  }
}

function diff(label: string, a: string[], b: string[]): number {
  let n = 0;
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    if (a[i] === b[i]) continue;
    if (n++ === 0)
      console.log(`${label}[${i}] differs:\n  bun : ${a[i]?.slice(0, 600)}\n  rust: ${b[i]?.slice(0, 600)}`);
  }
  if (n) console.log(`${label}: ${n} of ${Math.max(a.length, b.length)} differ`);
  return n;
}

if (!existsSync(EXE)) throw new Error(`${EXE} is not built: run cargo build -p fstack-app in desktop/`);
if (existsSync(path.join(BUN_DATA, "providers.json"))) {
  throw new Error(`${BUN_DATA}/providers.json exists: run this in a clone with no providers of its own`);
}
const rustData = path.join(SCRATCH, "rust-data");
let bun: Result;
try {
  bun = await runAll([process.execPath, BUN_MAIN], {}, BUN_DATA);
} finally {
  rmSync(path.join(BUN_DATA, "providers.json"), { force: true });
  rmSync(path.join(BUN_DATA, "api-sessions"), { recursive: true, force: true });
}
const rust = await runAll([EXE, "api-turn"], { FSTACK_DATA: rustData }, rustData);

let bad = 0;
bun.events.forEach((lines, i) => (bad += diff(`events of turn ${TURNS[i].name}`, lines, rust.events[i])));
bad += diff("requests", bun.requests, rust.requests);
bad += diff("history files", bun.history, rust.history);
bad += diff("work folder", Object.entries(bun.files).map(String), Object.entries(rust.files).map(String));
if (bun.stderr || rust.stderr)
  console.log(`stderr bun: ${bun.stderr || "(none)"}\nstderr rust: ${rust.stderr || "(none)"}`);
const count = (r: Result) =>
  `${r.events.flat().length} event lines, ${r.requests.length} requests, ${r.history.length} history files (${r.history.join("").length} chars), ${Object.keys(r.files).length} files`;
console.log(`bun : ${count(bun)}\nrust: ${count(rust)}\n${bad ? `${bad} DIFFER` : "IDENTICAL"}`);
process.exit(bad ? 1 : 0);
