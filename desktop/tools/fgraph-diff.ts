// Runs the Bun fgraph (server/folder/fgraph.ts) and the Rust one (`fstack fgraph`) on the same queries over this
// repository's files, and diffs what each prints: stdout, stderr, the exit code, and the graph files they leave.
// `cargo build -p fstack-app` in desktop/ first; then `bun desktop/tools/fgraph-diff.ts [path to fstack]`.
// The queries run in two scratch copies of the repository's tracked files, so nothing here touches the repository.
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
const RUST = path.resolve(
  process.argv[2] ??
    path.join(ROOT, "desktop", "target", "debug", process.platform === "win32" ? "fstack.exe" : "fstack"),
);
const BUN_FGRAPH = path.join(ROOT, "server", "folder", "fgraph.ts");
if (!existsSync(RUST)) throw new Error(`${RUST} is not built: run cargo build -p fstack-app in desktop/`);

/** The tracked files of the repository, copied to a new folder. */
function copy(): string {
  const dest = mkdtempSync(path.join(tmpdir(), "fgraph-diff-"));
  const listed = Bun.spawnSync(["git", "ls-files", "-z"], { cwd: ROOT }).stdout.toString().split("\0").filter(Boolean);
  for (const f of listed) {
    const from = path.join(ROOT, f);
    if (!existsSync(from) || !statSync(from).isFile() || statSync(from).size > 2_000_000) continue;
    mkdirSync(path.dirname(path.join(dest, f)), { recursive: true });
    cpSync(from, path.join(dest, f));
  }
  return dest;
}

type Step =
  | { args: string[]; cwd?: string; discover?: boolean }
  | { write: string; content: string }
  | { replaceLine: string; line: number; text: string };

// `<root>` stands for the folder the command runs in.
const q = (...args: string[]): Step => ({ args });
const long = "Long note about how the folder tools check every path against realpath before they read it. ".repeat(3);
const steps: Step[] = [
  // Nothing yet, and what the usage says.
  q(),
  q("-h"),
  q("--help"),
  q("find", "-h"),
  q("find"),
  q("check"),
  q("find", "git"),
  q("show", "x"),
  q("file", "server/folder/git.ts"),
  // Complaints.
  q("bogus"),
  q("show"),
  q("show", "Bad Name"),
  q("show", "nope"),
  q("file"),
  q("add", "a"),
  q("add", "a", "--file", "server/folder/git.ts"),
  q("add", "a", "--file", "server/folder/git.ts", "--lines", "9999"),
  q("add", "a", "--file", "server/folder/git.ts", "--lines", "0"),
  q("add", "a", "--file", "server/folder/git.ts", "--lines", "5-3"),
  q("add", "a", "--file", "server/folder/git.ts", "--lines", "x"),
  q("add", "a", "--file", "server/folder/git.ts", "--lines", "1.5"),
  q("add", "a", "--file", "server/folder/git.ts", "--lines", ""),
  q("add", "a", "--file", "nope.ts", "--lines", "1"),
  q("add", "a", "--file", "../x", "--lines", "1"),
  q("add", "a", "--file", "<root>/..", "--lines", "1"),
  q("add", "a", "--file", "server", "--lines", "1"),
  q("add", "a", "--link", "a"),
  q("add", "a", "--link", "B"),
  q("add", "a", "--lines=1-2"),
  q("--foo"),
  q("-x"),
  q("-hx"),
  q("add", "a", "--file"),
  q("add", "a", "--file", "-b"),
  q("add", "a", "--know"),
  q("add", "a", "--know", ""),
  q("add", "a", "--know", "   "),
  q("find", "--no-help"),
  q("add", "UPPER", "--know", "x"),
  q("add", "-", "--know", "x"),
  q("rm"),
  q("rm", "nope"),
  // Building a graph.
  q(
    "add",
    "folder-git",
    "--file",
    "server/folder/git.ts",
    "--lines",
    "1-40",
    "--file",
    "server/folder/git.test.ts",
    "--lines",
    "10-20",
    "--know",
    "Runs git ops",
    "--know",
    "Parses the overview",
    "--link",
    "folder-changes",
  ),
  q("add", "folder-changes", "--file", "server/folder/changes.ts", "--lines", "1-30", "--know", "Status and baseline"),
  q(
    "add",
    "folder-graph",
    "--file",
    "server/folder/graph.ts",
    "--lines",
    "1-12",
    "--file",
    "server/folder/fgraph.ts",
    "--lines",
    "8",
    "--know",
    "The code graph",
    "--link",
    "folder-git",
    "--link",
    "nowhere",
  ),
  q("add", "lsp.client", "--file", "server/folder/lsp.ts", "--lines", "35-71", "--know", "Language servers"),
  q("add", "Zed"),
  q("add", "z_node", "--know", "underscore"),
  q("add", "a1", "--know", "ten"),
  q("add", "a10", "--know", "x"),
  q("add", "a2", "--know", "y"),
  q("add", "a-b", "--know", "dash"),
  q("add", "a.b", "--know", "dot"),
  q("add", "ab", "--know", "plain"),
  q("add", "0lead", "--know", "digit first"),
  q("add", "long", "--know", long, "--know", "second", "--know", "third"),
  q(
    "add",
    "thai",
    "--know",
    "ภาษาไทย ยาวมาก ".repeat(20),
    "--know",
    "😀 emoji",
    "--file",
    "<root>/server/folder/files.ts",
    "--lines",
    "1-5",
  ),
  { write: "crlf.txt", content: "first\r\n\r\n  second  \r\nthird\r\n\r\n" },
  { write: "bom.txt", content: "\uFEFFone\n\ntwo" },
  { write: "ไฟล์.txt", content: "ก\nข\n" },
  { write: "empty.txt", content: "" },
  q("add", "crlf", "--file", "crlf.txt", "--lines", "1-5", "--know", "crlf file"),
  q("add", "bom", "--file", "bom.txt", "--lines", "1-3"),
  q("add", "thai-file", "--file", "ไฟล์.txt", "--lines", "1-2"),
  q("add", "empty", "--file", "empty.txt", "--lines", "1"),
  q("add", "folder-git", "--file", "server/folder/git.ts", "--lines", "4-6"),
  q(
    "add",
    "folder-git",
    "--link",
    "folder-changes",
    "--link",
    "folder-graph",
    "--know",
    "Runs git ops",
    "--know",
    "  trimmed  ",
  ),
  q(
    "add",
    "folder-git",
    "--file",
    "server/folder/git.ts",
    "--lines",
    "5-25",
    "--file",
    "server/folder/git.ts",
    "--lines",
    "6-8",
  ),
  // Reading it.
  q("find"),
  q("find", "git"),
  q("find", "GIT"),
  q("find", "folder"),
  q("find", "folder", "graph"),
  q("find", "folder graph"),
  q("find", "server/folder"),
  q("find", "code", "graph"),
  q("find", "nothing-matches-this"),
  q("find", "", "git"),
  q("find", "files.ts"),
  q("find", "ภาษา"),
  q("show", "folder-git"),
  q("show", "folder-changes"),
  q("show", "folder-graph"),
  q("show", "lsp.client"),
  q("show", "long"),
  q("show", "thai"),
  q("show", "a10"),
  q("show", "empty"),
  q("file", "server/folder/git.ts"),
  q("file", "server/folder/git.ts", "5"),
  q("file", "server/folder/git.ts", "100"),
  q("file", "server/folder/git.ts", "9999"),
  q("file", "server/folder/git.ts", "abc"),
  q("file", "server/folder/git.ts", "0"),
  q("file", "server/folder/git.ts", "1.5"),
  q("file", "server/folder/git.ts", "-1"),
  q("file", "./server/folder/../folder/git.ts", "10"),
  q("file", "<root>/server/folder/git.ts", "10"),
  q("file", "nope.ts"),
  q("file", "../x"),
  q("file", "server"),
  q("check"),
  // Lines move: two lines go in above, and check saves where the spans are now.
  { replaceLine: "server/folder/git.ts", line: 1, text: "// one\n// two\n" },
  q("check"),
  q("show", "folder-git"),
  q("file", "server/folder/git.ts", "7"),
  // A span's first line is gone.
  { replaceLine: "server/folder/lsp.ts", line: 35, text: "export const GONE = [];" },
  q("check"),
  q("find", "lsp"),
  q("show", "lsp.client"),
  q("file", "server/folder/lsp.ts"),
  q("rm", "lsp.client", "--file", "server/folder/lsp.ts"),
  q("check"),
  // Taking things off.
  q("rm", "folder-git", "--know", "1"),
  q("rm", "folder-git", "--know", "9"),
  q("rm", "folder-git", "--know", "0"),
  q("rm", "folder-git", "--know", "abc"),
  q("rm", "folder-git", "--know", "1.5"),
  q("rm", "folder-git", "--know", "1", "--know", "1"),
  q("rm", "folder-graph", "--link", "nowhere"),
  q("rm", "folder-graph", "--file", "server/folder/fgraph.ts"),
  q("rm", "folder-graph", "--file", "../x"),
  q("rm", "folder-graph", "--file", "never/added.ts"),
  q("rm", "folder-changes"),
  q("show", "folder-git"),
  q("rm", "a1"),
  q("rm", "a1"),
  q("find"),
  q("check"),
  // From a folder inside, with no FSTACK_CWD: the nearest graph up is the workspace.
  { args: ["find", "git"], cwd: "server/folder", discover: true },
  { args: ["file", "git.ts", "7"], cwd: "server/folder", discover: true },
  { args: ["add", "from-inside", "--file", "../../shared/types.ts", "--lines", "1-3"], cwd: "server", discover: true },
  { args: ["show", "from-inside"], cwd: "client", discover: true },
  // Outside any graph: its own folder.
  { args: ["find"], cwd: "..", discover: true },
];

interface Seen {
  out: string;
  err: string;
  code: number;
}

function run(command: string[], dir: string, step: { args: string[]; cwd?: string; discover?: boolean }): Seen {
  const cwd = path.join(dir, step.cwd ?? ".");
  const env = { ...process.env } as Record<string, string>;
  delete env.FSTACK_CWD;
  if (!step.discover) env.FSTACK_CWD = dir;
  const args = step.args.map((a) => a.replaceAll("<root>", dir));
  // "..": the folder above the copy, which has no graph.
  const r = Bun.spawnSync([...command, ...args], {
    cwd: step.cwd === ".." ? path.dirname(dir) : cwd,
    env,
    stdout: "pipe",
    stderr: "pipe",
  });
  const norm = (s: string) =>
    s
      .replaceAll(dir, "<root>")
      .replaceAll(dir.replaceAll("\\", "/"), "<root>")
      .replaceAll(path.dirname(dir), "<parent>");
  return { out: norm(r.stdout.toString()), err: norm(r.stderr.toString()), code: r.exitCode ?? -1 };
}

function files(dir: string): Record<string, string> {
  const out: Record<string, string> = {};
  const base = path.join(dir, ".fstack");
  const walk = (d: string) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else out[path.relative(base, p).replaceAll("\\", "/")] = readFileSync(p, "utf8");
    }
  };
  if (existsSync(base)) walk(base);
  return out;
}

const dirs = { bun: copy(), rust: copy() };
let differ = 0;
let ran = 0;
try {
  for (const [i, step] of steps.entries()) {
    if ("write" in step) {
      for (const d of Object.values(dirs)) writeFileSync(path.join(d, step.write), step.content);
      continue;
    }
    if ("replaceLine" in step) {
      for (const d of Object.values(dirs)) {
        const f = path.join(d, step.replaceLine);
        const lines = readFileSync(f, "utf8").split("\n");
        // The line's text is replaced, or added to when the text ends with a newline.
        lines.splice(step.line - 1, step.text.endsWith("\n") ? 0 : 1, ...step.text.replace(/\n$/, "").split("\n"));
        writeFileSync(f, lines.join("\n"));
      }
      continue;
    }
    ran++;
    const a = run(["bun", BUN_FGRAPH], dirs.bun, step);
    const b = run([RUST, "fgraph"], dirs.rust, step);
    if (a.out === b.out && a.err === b.err && a.code === b.code) continue;
    differ++;
    console.log(
      `#${i} fgraph ${step.args.join(" ")}\n  bun : code ${a.code}\n${JSON.stringify(a.out)}\n${JSON.stringify(a.err)}\n  rust: code ${b.code}\n${JSON.stringify(b.out)}\n${JSON.stringify(b.err)}\n`,
    );
  }
  const [x, y] = [files(dirs.bun), files(dirs.rust)];
  for (const name of new Set([...Object.keys(x), ...Object.keys(y)])) {
    if (x[name] === y[name]) continue;
    differ++;
    console.log(`.fstack/${name} differs\n  bun : ${JSON.stringify(x[name])}\n  rust: ${JSON.stringify(y[name])}\n`);
  }
  console.log(
    `${ran} queries, ${Object.keys(x).length} graph files compared: ${differ ? `${differ} DIFFER` : "no difference"}`,
  );
  process.exitCode = differ ? 1 : 0;
} finally {
  for (const d of Object.values(dirs)) rmSync(d, { recursive: true, force: true });
}
