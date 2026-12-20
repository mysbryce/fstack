// Writes what the api agent's tools and `parseProvider` answer, for the Rust port to match:
// `bun desktop/tools/api-goldens.ts`. The tool calls run on a seed folder in this order, so a write can show in a later read.
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { toolSet } from "../../server/agents/api/tools.ts";
import { parseProvider } from "../../server/validate.ts";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
export const OUT = path.join(ROOT, "desktop", "fixtures", "golden", "api-tools.json");

const FILES: Record<string, string> = {
  "src/a.ts": "one\ntwo\nthree\nfoo bar\n",
  "src/b.md": "two words\nFOO\n",
  "src/deep/c.ts": "x\ny\nTwo\n",
  "a.ts": "root a\n",
  "b.ts": "root b\n",
  "ab.ts": "root ab\n",
  ".hidden.ts": "h\n",
  "notes.txt": "line1\r\nline2\r\n\r\nline4",
  "nums.txt": "1\n22\n333\nabc 12\nfoo(bar)\n",
  "long.txt": `${"x".repeat(600)}\ntail\n`,
  "big.txt": Array.from({ length: 2500 }, (_, i) => `row ${i + 1}`).join("\n"),
  "edit.txt": "alpha\nbeta\nalpha beta\ngamma\n",
  "crlf.txt": "a\r\nb\r\nc\r\n",
  "names/Zed.md": "",
  "names/apple.md": "",
  "names/Apple2.txt": "",
  "names/banana.txt": "",
  "names/_u.txt": "",
  "names/1.txt": "",
  "names/10.txt": "",
  "names/2.txt": "",
  "names/é.txt": "",
  "names/e.txt": "",
  "names/f.txt": "",
  "names/a b.txt": "",
  "names/a_b.txt": "",
  "names/a-b.txt": "",
  "names/a.b.txt": "",
  "names/ab.txt": "",
  "names/sub/x.txt": "",
};
const DIRS = ["empty", "names/zdir"];
/** Files that are not text, as base64. */
const BINARY: Record<string, string> = {
  "bin.dat": Buffer.from([1, 0, 2]).toString("base64"),
  "pic.png": Buffer.from("89504e470d0a1a0a0000000d49484452", "hex").toString("base64"),
  "pic.JPG": Buffer.from("ffd8ffe000104a46", "hex").toString("base64"),
};

type Call = { tool: string; args: Record<string, unknown>; permission?: "read" | "edit" | "full" };
const call = (tool: string, args: Record<string, unknown> = {}, permission?: Call["permission"]): Call => ({
  tool,
  args,
  ...(permission ? { permission } : {}),
});
const CALLS: Call[] = [
  call("ls"),
  call("ls", { path: "names" }),
  call("ls", { path: "names", limit: 4 }),
  call("ls", { path: "empty" }),
  call("ls", { path: "nope" }),
  call("ls", { path: "../" }),
  call("ls", { path: 5 }),
  ...["*.ts", "**/*.ts", "src/*.ts", "src/**", "src/**/*.ts", "*.{ts,md}", "?.ts", "[ab].ts", ".*", "**/a.ts", "*"].map(
    (pattern) => call("find", { pattern }),
  ),
  call("find", { pattern: "*.ts", path: "src" }),
  call("find", { pattern: "*.ts", limit: 2 }),
  call("find", { pattern: "nothing-matches" }),
  call("find", {}),
  call("grep", { pattern: "two" }),
  call("grep", { pattern: "TWO", ignoreCase: true }),
  call("grep", { pattern: "two", glob: "*.ts", context: 1 }),
  call("grep", { pattern: "two", glob: "src/*.ts" }),
  call("grep", { pattern: "^\\d+$", path: "nums.txt" }),
  call("grep", { pattern: "[0-9]+", path: "nums.txt", limit: 2 }),
  call("grep", { pattern: "foo(bar)", literal: true }),
  call("grep", { pattern: "one|three", path: "src", context: 1 }),
  call("grep", { pattern: "x", path: "long.txt" }),
  call("grep", { pattern: "line", path: "notes.txt", context: 1 }),
  call("grep", { pattern: "zzz" }),
  call("grep", { pattern: "two", path: "../" }),
  call("read", { path: "src/a.ts" }),
  call("read", { path: "src/a.ts", offset: 2, limit: 1 }),
  call("read", { path: "src/a.ts", offset: "3" }),
  call("read", { path: "src/a.ts", offset: 99 }),
  call("read", { path: "notes.txt" }),
  call("read", { path: "big.txt" }),
  call("read", { path: "big.txt", offset: 2001, limit: 3000 }),
  call("read", { path: "long.txt", limit: 1 }),
  call("read", { path: "bin.dat" }),
  call("read", { path: "pic.png" }),
  call("read", { path: "pic.JPG" }),
  call("read", { path: "missing.txt" }),
  call("read", { path: "src" }),
  call("read", { path: "" }),
  call("read", {}),
  call("read", { path: "../outside.txt" }),
  call("read", { path: "src/../a.ts" }),
  call("edit", { path: "edit.txt", edits: [{ oldText: "beta\nalpha", newText: "BETA\nALPHA" }] }),
  call("read", { path: "edit.txt" }),
  call("edit", { path: "edit.txt", edits: [{ oldText: "alpha", newText: "x" }] }),
  call("edit", {
    path: "edit.txt",
    edits: [
      { oldText: "gamma", newText: "g" },
      { oldText: "g", newText: "h" },
    ],
  }),
  call("edit", { path: "edit.txt", edits: [{ oldText: "", newText: "x" }] }),
  call("edit", { path: "edit.txt", edits: [{ oldText: 5, newText: "x" }] }),
  call("edit", { path: "edit.txt", edits: [] }),
  call("edit", { path: "edit.txt" }),
  call("edit", { path: "crlf.txt", edits: [{ oldText: "a\nb", newText: "1\n2" }] }),
  call("read", { path: "crlf.txt" }),
  call("write", { path: "new/dir/f.txt", content: "héllo" }),
  call("read", { path: "new/dir/f.txt" }),
  call("write", { path: "new/dir/f.txt" }),
  call("write", { path: "../out.txt", content: "x" }),
  call("write", { path: "../out.txt", content: "x" }, "full"),
  call("ls", { path: "new" }),
];

const PROVIDERS: object[] = [
  { name: " Local ", baseUrl: "http://127.0.0.1:1234/v1", models: [] },
  { name: "p", baseUrl: "HTTPS://x.dev/v1", apiKey: " k ", models: [{ id: " m ", efforts: [] }] },
  { name: "p", baseUrl: "https://x.dev/v1", apiKey: "", models: [] },
  { name: "p", baseUrl: "https://x.dev/v1", apiKey: null, models: [] },
  { name: "p", baseUrl: "https://x.dev/v1", apiKey: 5, models: [] },
  { name: "", baseUrl: "https://x.dev/v1", models: [] },
  { name: "\ufeff \u00a0", baseUrl: "https://x.dev/v1", models: [] },
  { name: "x".repeat(81), baseUrl: "https://x.dev/v1", models: [] },
  { name: "p", baseUrl: "ftp://x", models: [] },
  { name: "p", baseUrl: "https://", models: [] },
  { name: "p", baseUrl: "https://a b", models: [] },
  { name: "p", baseUrl: "http://[::1", models: [] },
  { name: "p", baseUrl: "http://localhost:99999/v1", models: [] },
  { name: "p", baseUrl: "http://user:pw@host:8080/v1/", models: [] },
  { name: "p", baseUrl: "https://ตัวอย่าง.ไทย/v1", models: [] },
  { name: "p", baseUrl: "http://exa%mple.com", models: [] },
  { name: "p", baseUrl: "http://1.2.3.256", models: [] },
  { name: "p", baseUrl: "https://x.dev/v1" },
  {
    name: "p",
    baseUrl: "https://x.dev/v1",
    models: Array.from({ length: 201 }, (_, i) => ({ id: `m${i}`, efforts: [] })),
  },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "a b", efforts: [] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "a\u00a0b", efforts: [] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "a\u0085b", efforts: [] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m" }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: ["m"] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", label: null, efforts: [] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", label: " L ", efforts: [] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", label: 5, efforts: [] }] },
  {
    name: "p",
    baseUrl: "https://x.dev/v1",
    models: [{ id: "m", efforts: [{ name: "a.b_c-1", params: { x: null, y: [1, { z: 2 }] } }] }],
  },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", efforts: [{ name: "x".repeat(33), params: {} }] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", efforts: [{ name: "", params: {} }] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", efforts: [{ name: "é", params: {} }] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", efforts: [{ name: "x" }] }] },
  { name: "p", baseUrl: "https://x.dev/v1", models: [{ id: "m", efforts: [{ name: "x", params: "no" }] }] },
  {
    name: "p",
    baseUrl: "https://x.dev/v1",
    models: [{ id: "m", efforts: Array.from({ length: 21 }, (_, i) => ({ name: `e${i}`, params: {} })) }],
  },
  {
    name: "p",
    baseUrl: "https://x.dev/v1",
    models: [
      {
        id: "m",
        efforts: [
          { name: "x", params: {} },
          { name: "y", params: {} },
          { name: "x", params: {} },
        ],
      },
    ],
  },
  {
    name: "p",
    baseUrl: "https://x.dev/v1",
    models: [
      { id: "m", efforts: [] },
      { id: "n", efforts: [] },
      { id: "m", efforts: [] },
    ],
  },
  null as unknown as object,
  { name: ["p"], baseUrl: "https://x.dev/v1", models: [] },
];

function parsed(input: object) {
  try {
    return { ok: parseProvider(input) };
  } catch (err) {
    const e = err as { key?: string; params?: object; message: string };
    return { key: e.key ?? e.message, ...(e.params ? { params: e.params } : {}) };
  }
}

/** The text of the golden file. */
export async function generate(): Promise<string> {
  const base = mkdtempSync(path.join(os.tmpdir(), "fstack-api-golden-"));
  const root = realpathSync.native(base);
  const work = path.join(root, "work");
  try {
    const put = (file: string, content: string | Buffer) => {
      mkdirSync(path.dirname(path.join(work, file)), { recursive: true });
      writeFileSync(path.join(work, file), content);
    };
    for (const [file, text] of Object.entries(FILES)) put(file, text);
    for (const dir of DIRS) mkdirSync(path.join(work, dir), { recursive: true });
    for (const [file, b64] of Object.entries(BINARY)) put(file, Buffer.from(b64, "base64"));
    writeFileSync(path.join(root, "outside.txt"), "outside\n");
    // The same tree in every run: <root> stands for the folder the tools work in, <tmp> for the one around it.
    const slashed = (s: string) => s.replaceAll("\\", "/");
    const generic = (s: string) => slashed(s).replaceAll(slashed(work), "<root>").replaceAll(slashed(root), "<tmp>");
    const calls = [];
    for (const c of CALLS) {
      const tool = toolSet(work, c.permission ?? "edit", []).find((t) => t.name === c.tool)!;
      let out: object;
      try {
        const r = await tool.run(c.args);
        out = typeof r === "string" ? { text: generic(r) } : { text: generic(r.text), image: r.image };
      } catch (err) {
        out = { error: generic((err as Error).message) };
      }
      calls.push({ ...c, out });
    }
    const providers = PROVIDERS.map((input) => ({ input, out: parsed(input) }));
    return JSON.stringify({ files: FILES, dirs: DIRS, binary: BINARY, calls, providers }, null, 2) + "\n";
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
}

if (import.meta.main) {
  await Bun.write(OUT, await generate());
  console.log(`wrote ${path.relative(ROOT, OUT)}`);
}
