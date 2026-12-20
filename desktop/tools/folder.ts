// Writes desktop/fixtures/folder from the TypeScript in server/folder: `bun desktop/tools/folder.ts`. A test keeps the two
// in step, and the Rust tests in crates/folder/src/golden.rs read the same files and must give the same results.
// Where the repository is needed, the fixture lists the steps that build it, and the Rust test replays them: git
// makes the same commits from the same files, dates and names, so hashes, logs and diffs are the same on both sides.
import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import {
  current,
  fileDiff,
  inside,
  listChanges,
  takeBaseline,
  track,
  chunks,
  type Baseline,
  type Owners,
} from "../../server/folder/changes.ts";
import { listDir, listFolders, readView, within } from "../../server/folder/files.ts";
import { GitError, overview, parseOp, show } from "../../server/folder/git.ts";
import { anchor, findNodes, loadGraph, makeSpan } from "../../server/folder/graph.ts";
import { plain, readMessages, toSuggestions } from "../../server/folder/lsp.ts";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
export const DIR = path.join(ROOT, "desktop", "fixtures", "folder");

const pretty = (v: unknown) => `${JSON.stringify(v, null, 2)}\n`;
/** The result of `f`, or the error it threw as a git error names it. */
const outcome = <T>(f: () => T) => {
  try {
    return { out: f() };
  } catch (e) {
    if (e instanceof GitError) return { error: { key: e.key, params: e.params ?? {} } };
    return { error: { message: (e as Error).message } };
  }
};
const outcomeAsync = async <T>(f: () => Promise<T>) => {
  try {
    return { out: await f() };
  } catch (e) {
    if (e instanceof GitError) return { error: { key: e.key, params: e.params ?? {} } };
    return { error: { message: (e as Error).message } };
  }
};

function chunkCases() {
  const many = Array.from({ length: 60 }, (_, i) => `${"x".repeat(30 + (i % 7))}${i}.txt`);
  return [
    { paths: ["a", "b", "c"], max: 8 },
    { paths: [], max: 8 },
    { paths: ["a"], max: 1 },
    { paths: ["ภาษาไทย", "😀😀", "b", "c"], max: 14 },
    { paths: many, max: 16_000 },
    { paths: many, max: 400 },
  ].map((c) => ({ ...c, out: chunks(c.paths, c.max) }));
}

function parseOpCases() {
  const bodies: unknown[] = [
    { op: "init" },
    { op: "stageAll" },
    { op: "unstageAll" },
    { op: "abortMerge" },
    { op: "fetch" },
    { op: "pull" },
    { op: "push" },
    { op: "stage", paths: ["a.txt", 3, null, "b.txt"] },
    { op: "unstage", paths: ["a"] },
    { op: "discard", paths: [] },
    { op: "discard" },
    { op: "stage", paths: "a.txt" },
    { op: "commit", message: "x".repeat(20_005), amend: true },
    { op: "commit", message: 5, amend: "true", all: true },
    { op: "commit" },
    { op: "switch", branch: "x".repeat(305) },
    { op: "merge", branch: "feature" },
    { op: "merge", branch: 4 },
    { op: "branch", name: "n", from: "main", switch: true },
    { op: "branch", name: "n", from: null },
    { op: "branch", name: "n" },
    { op: "branch", name: "n", from: 7 },
    { op: "deleteBranch", branch: "old", force: true },
    { op: "deleteBranch", branch: "old", force: "yes" },
    { op: "renameBranch", branch: "a", name: "b" },
    { op: "stash", message: "m".repeat(600) },
    { op: "stash" },
    { op: "stashApply", ref: "stash@{0}" },
    { op: "stashPop", ref: "r".repeat(60) },
    { op: "stashDrop" },
    { op: "revert", sha: "abc1234" },
    { op: "gc" },
    { op: "" },
    { op: 7 },
    { op: null },
    { op: "STAGE", paths: ["a"] },
    {},
    { op: "stage", paths: ["a"], extra: 1 },
  ];
  return bodies.map((body) => ({ body, ...outcome(() => parseOp(body)) }));
}

const COLLATION = [
  "a",
  "A",
  "b",
  "B",
  "_x",
  "-x",
  ".x",
  "1",
  "2",
  "10",
  "a-b",
  "ab",
  "a_b",
  "a.b",
  "é",
  "e",
  "E",
  "f",
  "ภ",
  "ก",
  "File10",
  "file2",
  "file1",
  "Zed",
  "zed",
  "readme",
  "README",
  "Readme.md",
  "a b",
  "a  b",
  "résumé",
  "resume",
  "Ärger",
  "arger",
  "ä",
  "z",
  "Z",
  "0",
  "00",
  "01",
  "a1",
  "a01",
  "a10",
  "a2",
  "node_modules",
  "node-modules",
  "src",
  "Src",
  ".git",
  ".gitignore",
  "$x",
  "~x",
  "é1",
  "e1",
  "ǆ",
  "dz",
];

function collationCases() {
  const sorted = (cmp: (a: string, b: string) => number) => [...COLLATION].sort(cmp);
  // One character a pair: "<", "=" or ">".
  const sign = (n: number) => (n < 0 ? "<" : n > 0 ? ">" : "=");
  return {
    names: COLLATION,
    plain: sorted((a, b) => a.localeCompare(b)),
    numeric: sorted((a, b) => a.localeCompare(b, undefined, { numeric: true })),
    baseNumeric: sorted((a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" })),
    // Every pair, so a difference of one comparison shows even where the sorted lists agree.
    pairs: COLLATION.map((a) => COLLATION.map((b) => sign(a.localeCompare(b))).join("")),
    pairsNumeric: COLLATION.map((a) =>
      COLLATION.map((b) => sign(a.localeCompare(b, undefined, { numeric: true }))).join(""),
    ),
  };
}

function graphCases() {
  const lines = (s: string) => s.split("\n");
  const file = lines("a\n\nfunction total() {\n  return 1;\n}\n\nb\n  \n\tindented  \n}");
  const spanCases = [
    [2, 6],
    [1, 1],
    [3, 5],
    [7, 7],
    [8, 9],
    [3, 10],
    [0, 2],
    [5, 3],
    [1.5, 2],
    [1, 2.5],
    [-1, 3],
    [1, 10],
    [4, 4],
    [6, 8],
  ].map(([from, to]) => ({ file: "x.ts", lines: file, from, to, ...outcome(() => makeSpan("x.ts", file, from, to)) }));
  const span = makeSpan("x.ts", lines("function total() {\n  return 1;\n}"), 1, 3);
  const anchors = [
    ["// a\n// b\nfunction total() {\n  const n = 1;\n  return n;\n}", span],
    ["function total() {\n}\nx\nx\nx\nfunction total() {\n}", { ...span, from: 5, to: 6 }],
    ["function sum() {\n}", span],
    ["function total() {\n}", { ...span, stale: true }],
    ["function total() {\n  return 1;\n", span],
    ["function total() {\n  return 1;\n}\n}\n}", { ...span, to: 2 }],
    ["x\nfunction total() {\n", { ...span, from: 40, to: 42 }],
    ["function total() {\r\n  return 1;\r\n}\r\n", span],
    ["\uFEFFfunction total() {\n}", span],
    ["", span],
  ].map(([text, s]) => ({ span: s, lines: lines(text as string), out: anchor(s as any, lines(text as string)) }));
  anchors.push({ span, lines: null as any, out: anchor(span, undefined) });
  const node = (name: string, file: string, know: string[], links: string[] = []) => ({
    name,
    knowledge: know,
    spans: [{ file, from: 1, to: 1, head: "", tail: "" }],
    links,
  });
  const nodes = [
    node("checkout", "src/pay.ts", ["charges the cart"]),
    node("cart-total", "src/cart.ts", ["sums the cart with discounts"]),
    node("discount", "src/cart.ts", ["percent off"]),
    node("a10", "src/Z.ts", ["Ten  words"]),
    node("a2", "SRC/z.ts", ["two"]),
    node("ab", "x", ["ภาษาไทย"]),
  ];
  const queries = [
    "",
    "cart",
    "cart discounts",
    "nothing",
    "CART",
    "src",
    "src/z.ts",
    "a",
    "a a",
    "  cart   total ",
    "ภาษา",
    "\tx",
    "10 two",
    "z",
  ];
  return {
    spans: spanCases,
    anchors,
    nodes,
    finds: queries.map((q) => ({ query: q, out: findNodes(nodes, q).map((n) => n.name) })),
  };
}

/** The graph folder of a workspace as a loader meets it: odd files too. */
function graphTree(): Record<string, string> {
  const node = (o: unknown) => JSON.stringify(o);
  const span = (file: string, from: number, to: number, head: string, tail: string) => ({ file, from, to, head, tail });
  return {
    "src/a.ts": "// top\n\nexport function total() {\n  return 1;\n}\n\nexport const x = 1;\n",
    "src/crlf.ts": "function f() {\r\n  return 1;\r\n}\r\n",
    "src/bom.ts": "\uFEFFconst a = 1;\nconst b = 2;\n",
    ".fstack/graph/ok.json": node({
      knowledge: ["fine", 3, "also fine"],
      spans: [span("src/a.ts", 3, 5, "export function total() {", "}")],
      links: ["other", "BAD NAME", 7],
    }),
    ".fstack/graph/moved.json": node({
      knowledge: [],
      spans: [span("src/a.ts", 1, 3, "export function total() {", "}")],
      links: [],
    }),
    ".fstack/graph/stale.json": node({
      knowledge: ["gone"],
      spans: [span("src/a.ts", 1, 2, "function missing() {", "}"), span("src/nope.ts", 1, 2, "a", "b")],
      links: [],
    }),
    ".fstack/graph/spans.json": node({
      knowledge: [],
      spans: [
        span("src/a.ts", 7, 7, "export const x = 1;", "export const x = 1;"),
        { file: "src/a.ts", from: 3.0, to: 5.0, head: "export function total() {", tail: "}" },
        { file: "src/a.ts", from: 5, to: 3, head: "a", tail: "b" },
        { file: "src/a.ts", from: 0, to: 3, head: "a", tail: "b" },
        { file: "src/a.ts", from: "3", to: 5, head: "a", tail: "b" },
        { file: "src/a.ts", from: 1.5, to: 5, head: "a", tail: "b" },
        { file: "src/a.ts", from: 1, to: 2, tail: "b" },
        { file: 4, from: 1, to: 2, head: "a", tail: "b" },
        null,
        "span",
      ],
      links: [],
    }),
    ".fstack/graph/crlf.json": node({
      knowledge: [],
      spans: [span("src/crlf.ts", 1, 3, "function f() {", "}")],
      links: [],
    }),
    ".fstack/graph/bom.json": node({
      knowledge: [],
      spans: [span("src/bom.ts", 1, 2, "const a = 1;", "const b = 2;")],
      links: [],
    }),
    ".fstack/graph/a10.json": node({ knowledge: ["ten"] }),
    ".fstack/graph/a2.json": node({ knowledge: ["two"] }),
    ".fstack/graph/a1.json": node({ spans: [] }),
    ".fstack/graph/bad.json": "{not json",
    ".fstack/graph/null.json": "null",
    ".fstack/graph/number.json": "5",
    ".fstack/graph/array.json": "[1,2]",
    ".fstack/graph/Upper.json": node({ knowledge: ["skipped"] }),
    ".fstack/graph/notes.txt": "not a node",
    ".fstack/graph/-dash.json": node({ knowledge: ["skipped"] }),
    ".fstack/graph/x.y_z.json": node({ knowledge: ["dots and underscores"] }),
  };
}

function loaderCases() {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-golden-graph-"));
  try {
    const tree = graphTree();
    for (const [name, text] of Object.entries(tree)) {
      mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
      writeFileSync(path.join(dir, name), text);
    }
    const loaded = loadGraph(dir);
    loadGraph(dir, true);
    const saved: Record<string, string> = {};
    for (const f of readdirSync(path.join(dir, ".fstack/graph")).sort()) {
      saved[f] = readFileSync(path.join(dir, ".fstack/graph", f), "utf8");
    }
    return { tree, loaded, saved };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function lspCases() {
  const snippets = [
    "log(${1:message}, ${2:args})$0",
    "${1:a${2:b}}c",
    "${1|one,two|} \\$x",
    "$1 $12 ${3} ${4:}",
    "\\${1:x} \\} \\\\",
    "${1:a\nb}",
    "plain",
    "${1:${2:${3:deep}}}",
    "${1|a|}${2|b,c,d|}",
    "$a ${a:b} ${1:$}",
  ];
  const result = (items: unknown[], extra: object = {}) => ({ items, isIncomplete: false, ...extra });
  const suggestions: { result: unknown; line: string; character: number }[] = [
    {
      result: result([
        { label: "toString", kind: 2, sortText: "1" },
        { label: "TOP", sortText: "0" },
        { label: "other" },
        {
          label: "toFixed",
          sortText: "3",
          insertText: "toFixed(${1:digits})",
          insertTextFormat: 2,
          detail: "(digits?: number)\nmore",
        },
        {
          label: "to-do",
          sortText: "2",
          textEdit: {
            range: { start: { line: 0, character: 1 }, end: { line: 0, character: 4 } },
            newText: '["to-do"]',
          },
        },
      ]),
      line: "n.to",
      character: 4,
    },
    { result: Array.from({ length: 250 }, (_, i) => ({ label: `a${i}` })), line: "a", character: 1 },
    { result: null, line: "", character: 0 },
    { result: result([], { isIncomplete: true }), line: "x", character: 1 },
    {
      result: result([{ label: "alpha" }, { label: "Alpha" }, { label: "ALPHA" }, { label: "beta" }]),
      line: "al",
      character: 2,
    },
    { result: result([{ label: "alpha" }, { label: "Alpha" }, { label: "ALPHA" }]), line: "Al", character: 2 },
    {
      result: result([
        { label: "x", filterText: "?.foo" },
        { label: "y", filterText: "foo" },
        { label: "foo", filterText: "$foo" },
      ]),
      line: "a.fo",
      character: 4,
    },
    { result: result([{ label: "ภาษา" }, { label: "ภาษาไทย" }, { label: "other" }]), line: "ภาษา", character: 4 },
    {
      result: result([
        {
          label: "m",
          textEdit: { range: { start: { line: 0, character: 2 }, end: { line: 0, character: 6 } }, newText: "m()" },
        },
      ]),
      line: "😀😀m",
      character: 5,
    },
    {
      result: result([
        {
          label: "m",
          textEdit: { replace: { start: { line: 0, character: 1 }, end: { line: 1, character: 2 } }, newText: "m" },
        },
      ]),
      line: "a.m",
      character: 3,
    },
    {
      result: result([
        {
          label: "m",
          textEdit: { replace: { start: { line: 0, character: 1 }, end: { line: 0, character: 3 } }, newText: "m" },
        },
      ]),
      line: "a.m",
      character: 3,
    },
    {
      result: result([
        { label: "m", labelDetails: { description: "from lib\nmore" }, detail: "ignored", kind: 3 },
        { label: "n", labelDetails: {}, detail: "x".repeat(300) },
        { label: "o", detail: "" },
        { label: "p", kind: "2" },
        { label: "q", labelDetails: { description: 5 }, detail: "seen?" },
      ]),
      line: "",
      character: 0,
    },
    { result: result([{ label: 5 }, null, "x", { label: "ok" }, { notlabel: 1 }]), line: "", character: 0 },
    {
      result: result([
        { label: "a", sortText: "b" },
        { label: "b", sortText: "a" },
        { label: "c" },
        { label: "A1", sortText: "10" },
        { label: "A2", sortText: "9" },
      ]),
      line: "",
      character: 0,
    },
    {
      result: result([
        { label: "snip", insertText: "snip(${1:a}, ${2|x,y|})$0", insertTextFormat: 2 },
        { label: "raw", insertText: "raw(${1:a})", insertTextFormat: 1 },
      ]),
      line: "s",
      character: 1,
    },
    { result: result([{ label: "abc" }]), line: "abc", character: 99 },
    { result: result([{ label: "abc" }]), line: "xx abc", character: 0 },
  ];
  const frame = (m: unknown) => {
    const body = JSON.stringify(m);
    return `Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`;
  };
  const all = Buffer.from(frame({ id: 1, result: "ไทย" }) + "Bad: 1\r\n\r\n" + frame({ id: 2 }) + frame({ id: 3 }));
  const raw = [
    all,
    all.subarray(0, all.length - 5),
    Buffer.from("Content-Length: 3\r\n\r\nnop" + frame({ id: 4 })),
    Buffer.from('content-length:   7\r\n\r\n{"a":1}' + "CONTENT-LENGTH: 2\r\nX: y\r\n\r\n[]"),
    Buffer.from("no header at all"),
    Buffer.from(""),
    Buffer.from('Content-Length: 5\r\n\r\n{"a"'),
    Buffer.from(frame({ id: 5, error: { message: "boom" } }) + "Content-Length: 2\r\n\r\n{}"),
  ];
  return {
    plain: snippets.map((s) => ({ in: s, out: plain(s) })),
    suggestions: suggestions.map((s) => ({ ...s, out: toSuggestions(s.result, s.line, s.character) })),
    messages: raw.map((b) => {
      const [messages, rest] = readMessages(b);
      return { input: b.toString("utf8"), messages, rest: rest.toString("utf8") };
    }),
  };
}

/** A folder to try paths on: files, a text, a binary, an image, and folder links that stay in or lead out. */
const TREE = {
  files: {
    "a.txt": "hello\n",
    "src/app.ts": "export {};\n",
    "src/deep/x.txt": "x\n",
    "real/in.txt": "in\n",
    "dist/out.js": "1\n",
    "build.log": "log\n",
    ".gitignore": "dist/\n*.log\n",
    "ไทย.txt": "สวัสดี\n",
    "blob.bin": "\u0000\u0001\u0002",
    "pic.svg": "<svg/>",
    "empty.txt": "",
    "file10.txt": "10",
    "file2.txt": "2",
    "File3.txt": "3",
    "..notes/todo.txt": "todo\n",
    "$hidden/x": "x",
    ".dot/x": "x",
  } as Record<string, string>,
  outside: { "x.txt": "secret\n" } as Record<string, string>,
  // name -> where it points, relative to the workspace folder
  links: { good: "real", bad: "../out" } as Record<string, string>,
};

const WITHIN = [
  "a.txt",
  "src/app.ts",
  "src",
  ".",
  "",
  "src/../a.txt",
  "../out/x.txt",
  "good/in.txt",
  "good",
  "bad/x.txt",
  "bad",
  ".git/config",
  ".git",
  "src/.git/x",
  "nope.txt",
  "real/../../out/x.txt",
  "good/../../out/x.txt",
  "src/./app.ts",
  "src//app.ts",
  "ไทย.txt",
  "..notes/todo.txt",
  "..notes",
  "<ws>/a.txt",
  "<out>/x.txt",
  "<ws>/../out/x.txt",
  "a.txt/",
  "src/",
  "src/deep/../../a.txt",
  "..",
  "../ws/a.txt",
];

async function pathCases() {
  const top = mkdtempSync(path.join(tmpdir(), "fstack-golden-paths-"));
  const ws = path.join(top, "ws");
  const out = path.join(top, "out");
  try {
    for (const [name, text] of Object.entries(TREE.files)) {
      mkdirSync(path.dirname(path.join(ws, name)), { recursive: true });
      writeFileSync(path.join(ws, name), text);
    }
    mkdirSync(out);
    for (const [name, text] of Object.entries(TREE.outside)) writeFileSync(path.join(out, name), text);
    for (const [name, to] of Object.entries(TREE.links)) {
      try {
        symlinkSync(path.resolve(ws, to), path.join(ws, name), "junction");
      } catch {
        // Not made: the listing shows it, and the Rust test makes none either.
      }
    }
    execFileSync("git", ["init", "-q"], { cwd: ws });
    const base = realpathSync.native(top);
    const rel = (p: string | null) => (p === null ? null : path.relative(base, p).split(path.sep).join("/"));
    const sub = (s: string) => s.replace("<ws>", ws).replace("<out>", out);
    const dirs = ["", "src", "good", "bad", "..", ".git", "nope", "src/deep", "a.txt", "$hidden"];
    const views = WITHIN.filter((r) => !r.startsWith("<") && !r.endsWith("/")).concat([
      "blob.bin",
      "pic.svg",
      "empty.txt",
    ]);
    const folders = listFolders(ws);
    return {
      tree: TREE,
      within: WITHIN.map((r) => ({ rel: r, out: rel(within(ws, sub(r))) })),
      inside: WITHIN.concat(["deep/new/a.txt", "good/new.txt", "bad/new.txt", "newdir/x"]).map((r) => ({
        rel: r,
        out: inside(ws, sub(r)),
      })),
      listDir: await Promise.all(dirs.map(async (r) => ({ rel: r, out: await listDir(ws, r) }))),
      readView: views.map((r) => {
        const v = readView(ws, r);
        return { rel: r, out: v && { ...v, mtime: 0 } };
      }),
      listFolders: folders && { dirs: folders.dirs, truncated: folders.truncated },
    };
  } finally {
    rmSync(top, { recursive: true, force: true });
  }
}

type Step =
  | ["git", ...string[]]
  | ["try", ...string[]]
  | ["write", string, string]
  | ["delete", string]
  | ["date", string]
  | ["baseline"]
  | ["track", string[]]
  | ["snap", string, { diff?: string[]; running?: string[] }?];

const REPO: Step[] = [
  ["git", "init", "-q", "-b", "main"],
  ["git", "config", "core.autocrlf", "false"],
  ["git", "config", "commit.gpgsign", "false"],
  ["snap", "empty"],
  ["write", "readme.md", "# Title\n\nSome text.\n"],
  ["write", "src/app.ts", "export {};\n"],
  ["write", "ไทย.txt", "สวัสดี\nภาษาไทย\n"],
  ["write", "bin.dat", "\u0000\u0001\u0002"],
  ["snap", "untracked", { diff: ["readme.md", "bin.dat", "nope.txt", "src/app.ts"] }],
  ["git", "add", "."],
  ["snap", "staged-new", { diff: ["readme.md", "bin.dat", "ไทย.txt"] }],
  ["date", "2024-01-02T03:04:05Z"],
  ["git", "commit", "-qm", "first commit"],
  ["write", "src/app.ts", "export const a = 1;\nexport const b = 2;\n"],
  ["write", "bin.dat", "\u0000\u0001\u0002\u0003"],
  ["date", "2024-02-03T04:05:06Z"],
  ["git", "commit", "-qam", "second: edit app\n\nWith a body that has more than one line."],
  ["git", "tag", "v1"],
  ["git", "tag", "-a", "v1.1", "-m", "annotated"],
  ["git", "branch", "feature"],
  ["git", "init", "-q", "--bare", "-b", "main", "../remote.git"],
  ["git", "remote", "add", "origin", "../remote.git"],
  ["git", "push", "-q", "-u", "origin", "main"],
  ["git", "push", "-q", "origin", "feature"],
  ["snap", "pushed"],
  ["write", "src/more.ts", "export const m = 3;\n"],
  ["git", "add", "."],
  ["date", "2024-03-04T05:06:07Z"],
  ["git", "commit", "-qm", "ahead of origin"],
  ["snap", "ahead"],
  ["git", "push", "-q"],
  ["git", "reset", "-q", "--hard", "HEAD~1"],
  ["snap", "behind"],
  ["git", "pull", "-q", "--ff-only"],
  ["git", "switch", "-q", "-c", "gone-soon"],
  ["git", "push", "-q", "-u", "origin", "gone-soon"],
  ["git", "push", "-q", "origin", "--delete", "gone-soon"],
  ["git", "fetch", "-q", "--prune"],
  ["git", "switch", "-q", "main"],
  ["snap", "gone"],
  // A merge that stops on a conflict.
  ["git", "switch", "-q", "-c", "c1"],
  ["write", "conflict.txt", "base\n"],
  ["git", "add", "."],
  ["date", "2024-04-05T06:07:08Z"],
  ["git", "commit", "-qm", "base"],
  ["git", "switch", "-q", "-c", "c2"],
  ["write", "conflict.txt", "two\n"],
  ["git", "commit", "-qam", "two"],
  ["git", "switch", "-q", "c1"],
  ["write", "conflict.txt", "one\n"],
  ["git", "commit", "-qam", "one"],
  ["try", "merge", "-q", "c2"],
  ["snap", "merging", { diff: ["conflict.txt"] }],
  ["git", "merge", "--abort"],
  ["git", "switch", "-q", "main"],
  // Work that was there before the baseline: it is not anyone's, until it changes again.
  ["write", "pre.txt", "was here\n"],
  ["write", "readme.md", "# Title\n\nEdited before.\n"],
  ["write", "src/app.ts", "export const a = 5;\n"],
  ["baseline"],
  ["write", "readme.md", "# Title\n\nSome more text.\n"],
  ["track", ["api"]],
  ["write", "src/app.ts", "export const a = 9;\n"],
  ["git", "add", "src/app.ts"],
  ["write", "src/app.ts", "export const a = 10;\n"],
  ["git", "mv", "src/more.ts", "src/moved.ts"],
  ["delete", "ไทย.txt"],
  ["write", "fresh.txt", "new\n"],
  ["write", "staged.txt", "staged\n"],
  ["git", "add", "staged.txt"],
  ["track", ["api", "web"]],
  [
    "snap",
    "owned",
    { diff: ["readme.md", "src/app.ts", "src/moved.ts", "ไทย.txt", "fresh.txt", "staged.txt"], running: ["ui"] },
  ],
  ["git", "rm", "-q", "-f", "--cached", "bin.dat"],
  ["write", "bin.dat", "again\n"],
  ["track", []],
  ["snap", "two-entries", { diff: ["bin.dat", "src/moved.ts"], running: [] }],
  ["git", "stash", "push", "--include-untracked", "-m", "work in progress"],
  ["snap", "stashed"],
  ["git", "stash", "drop", "-q"],
  ["git", "checkout", "-q", "--detach", "HEAD"],
  ["snap", "detached"],
];

function git(dir: string, args: string[], env: Record<string, string>, tolerate = false) {
  try {
    return execFileSync("git", ["-c", "core.autocrlf=false", ...args], {
      cwd: dir,
      env: { ...process.env, ...env },
      stdio: "pipe",
    }).toString();
  } catch (e) {
    if (!tolerate) throw e;
    return "";
  }
}

async function repoCases() {
  const top = mkdtempSync(path.join(tmpdir(), "fstack-golden-repo-"));
  const dir = path.join(top, "ws");
  mkdirSync(dir);
  const snaps: unknown[] = [];
  try {
    let date = "2024-01-01T00:00:00Z";
    const env = () => ({
      GIT_AUTHOR_NAME: "Test User",
      GIT_AUTHOR_EMAIL: "test@example.com",
      GIT_COMMITTER_NAME: "Test User",
      GIT_COMMITTER_EMAIL: "test@example.com",
      GIT_AUTHOR_DATE: date,
      GIT_COMMITTER_DATE: date,
    });
    let baseline: Baseline | undefined;
    let owners: Owners = {};
    for (const step of REPO) {
      const [kind, ...rest] = step;
      if (kind === "git" || kind === "try") git(dir, rest as string[], env(), kind === "try");
      else if (kind === "write") {
        mkdirSync(path.dirname(path.join(dir, rest[0] as string)), { recursive: true });
        writeFileSync(path.join(dir, rest[0] as string), rest[1] as string);
      } else if (kind === "delete") rmSync(path.join(dir, rest[0] as string));
      else if (kind === "date") date = rest[0] as string;
      else if (kind === "baseline") baseline = await takeBaseline(dir);
      else if (kind === "track") {
        if (!baseline) throw new Error("track needs a baseline");
        owners = await track(dir, baseline, owners, rest[0] as string[]);
      } else {
        const [label, opts] = rest as [string, { diff?: string[]; running?: string[] }?];
        const o = await overview(dir);
        const refs = [
          ...o.log.slice(0, 2).map((c) => c.sha),
          ...o.stashes.map((s) => s.ref),
          "--output=x",
          "stash@{9}",
          "abc1234567",
        ];
        const shows: Record<string, unknown> = {};
        for (const r of refs) shows[r] = await outcomeAsync(() => show(dir, r));
        const diffs: Record<string, unknown> = {};
        for (const p of opts?.diff ?? []) diffs[p] = await fileDiff(dir, p);
        const listed = await listChanges("golden", dir, () => ({ baseline, owners, running: opts?.running ?? [] }));
        snaps.push({
          label,
          overview: o,
          current: await current(dir),
          changes: { state: listed.state, files: listed.files, baselined: listed.baselined },
          baseline: baseline ?? null,
          owners,
          diffs,
          shows,
        });
      }
    }
    const plain = path.join(top, "plain");
    mkdirSync(plain);
    return { steps: REPO, snaps, norepo: { overview: await overview(plain), current: await current(plain) } };
  } finally {
    rmSync(top, { recursive: true, force: true });
  }
}

export async function generate(): Promise<Record<string, string>> {
  return {
    "chunks.json": pretty(chunkCases()),
    "parse-op.json": pretty(parseOpCases()),
    "collation.json": pretty(collationCases()),
    "graph.json": pretty({ ...graphCases(), loader: loaderCases() }),
    "lsp.json": pretty(lspCases()),
    "paths.json": pretty(await pathCases()),
    "repo.json": pretty(await repoCases()),
  };
}

if (import.meta.main) {
  mkdirSync(DIR, { recursive: true });
  for (const [file, text] of Object.entries(await generate())) writeFileSync(path.join(DIR, file), text);
}
