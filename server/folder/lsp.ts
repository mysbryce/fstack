import { realpathSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";
import type { Subprocess } from "bun";
import type { Suggestion, Suggestions } from "../../shared/types.ts";
import { within } from "./files.ts";

const require = createRequire(import.meta.url);

/** A language server: how to start it, and the language id LSP gives each file extension it answers for. */
interface LanguageServer {
  name: string;
  /** Null when it is not installed. */
  command: () => string[] | null;
  languages: Record<string, string>;
  options?: () => unknown;
}

/** TypeScript 7's compiler: a native program that is a language server too. */
function tsc(): string[] {
  const pkg = createRequire(require.resolve("typescript/package.json")).resolve(
    `@typescript/typescript-${process.platform}-${process.arch}/package.json`,
  );
  return [path.join(path.dirname(pkg), "lib", process.platform === "win32" ? "tsc.exe" : "tsc"), "--lsp", "--stdio"];
}
/** One the user installed, found on the PATH. */
const installed =
  (bin: string, ...args: string[]) =>
  () => {
    const found = Bun.which(bin);
    return found ? [found, ...args] : null;
  };

export const SERVERS: LanguageServer[] = [
  {
    name: "typescript",
    command: tsc,
    languages: {
      ts: "typescript",
      mts: "typescript",
      cts: "typescript",
      tsx: "typescriptreact",
      js: "javascript",
      mjs: "javascript",
      cjs: "javascript",
      jsx: "javascriptreact",
    },
  },
  {
    name: "pyright",
    // Run by the Bun that runs fstack.
    command: () => [process.execPath, require.resolve("pyright/langserver.index.js"), "--stdio"],
    languages: { py: "python", pyi: "python" },
  },
  { name: "rust-analyzer", command: installed("rust-analyzer"), languages: { rs: "rust" } },
  { name: "gopls", command: installed("gopls"), languages: { go: "go" } },
  {
    name: "clangd",
    command: installed("clangd"),
    languages: { c: "c", h: "c", cc: "cpp", cpp: "cpp", cxx: "cpp", hh: "cpp", hpp: "cpp", hxx: "cpp" },
  },
  { name: "jdtls", command: installed("jdtls"), languages: { java: "java" } },
  { name: "csharp-ls", command: installed("csharp-ls"), languages: { cs: "csharp" } },
  { name: "kotlin", command: installed("kotlin-language-server"), languages: { kt: "kotlin", kts: "kotlin" } },
  { name: "sourcekit-lsp", command: installed("sourcekit-lsp"), languages: { swift: "swift" } },
  { name: "dart", command: installed("dart", "language-server"), languages: { dart: "dart" } },
  { name: "lua", command: installed("lua-language-server"), languages: { lua: "lua" } },
  { name: "intelephense", command: installed("intelephense", "--stdio"), languages: { php: "php" } },
  { name: "solargraph", command: installed("solargraph", "stdio"), languages: { rb: "ruby" } },
];

/** Splits what a server wrote into its messages, each after a `Content-Length` header, and what is left over. */
export function readMessages(buf: Buffer): [unknown[], Buffer] {
  const out: unknown[] = [];
  for (;;) {
    const end = buf.indexOf("\r\n\r\n");
    if (end < 0) return [out, buf];
    const length = Number(/content-length: *(\d+)/i.exec(buf.subarray(0, end).toString())?.[1]);
    const start = end + 4;
    if (!Number.isFinite(length)) {
      buf = buf.subarray(start);
      continue;
    }
    if (buf.length < start + length) return [out, buf];
    try {
      out.push(JSON.parse(buf.subarray(start, start + length).toString()));
    } catch {
      // A message that is not JSON is dropped; the ones after it still arrive.
    }
    buf = buf.subarray(start + length);
  }
}

/** A snippet as plain text: placeholders keep their text, tab stops and choices beyond the first go. */
export function plain(snippet: string): string {
  let s = snippet;
  for (let was = ""; was !== s;) {
    was = s;
    s = s.replace(/\$\{\d+:([^${}]*)\}/g, "$1").replace(/\$\{\d+\|([^,|]*)[^}]*\}/g, "$1");
  }
  return s.replace(/\$\{\d+\}|\$\d+/g, "").replace(/\\([$}\\])/g, "$1");
}

/** The part of a server's completion this page uses: what goes on from the word before the caret, best first. */
export function toSuggestions(result: any, lineText: string, character: number): Suggestions {
  const before = lineText.slice(0, character);
  const from = before.length - (/[\w$]*$/.exec(before)?.[0].length ?? 0);
  const prefix = before.slice(from);
  const low = prefix.toLowerCase();
  const list: any[] = Array.isArray(result) ? result : (result?.items ?? []);
  const key = (it: any) => String(it.filterText ?? it.label).replace(/^[^\w$]+/, "");
  const picked = list
    .filter((it) => typeof it?.label === "string" && key(it).toLowerCase().startsWith(low))
    .sort(
      (a, b) =>
        Number(!key(a).startsWith(prefix)) - Number(!key(b).startsWith(prefix)) ||
        String(a.sortText ?? a.label).localeCompare(String(b.sortText ?? b.label)) ||
        a.label.localeCompare(b.label),
    );
  const items = picked.slice(0, 200).map((it): Suggestion => {
    const edit = it.textEdit;
    const range = edit?.range ?? edit?.replace;
    const text = edit?.newText ?? it.insertText ?? it.label;
    const s: Suggestion = { label: it.label, insert: it.insertTextFormat === 2 ? plain(text) : text };
    if (typeof it.kind === "number") s.kind = it.kind;
    const detail = it.labelDetails?.description ?? it.detail;
    if (typeof detail === "string" && detail) s.detail = detail.split("\n")[0].slice(0, 200);
    // An edit that starts before the word, such as `.` becoming `?.` or `->`, replaces from there.
    const start = range?.start;
    if (start && start.line === range.end.line && start.character < from) s.from = start.character;
    return s;
  });
  return { items, incomplete: !!result?.isIncomplete || picked.length > items.length };
}

type Pending = { resolve: (v: unknown) => void; reject: (e: Error) => void };

/** One language server running for one folder, kept warm between requests. */
class Connection {
  readonly proc: Subprocess<"pipe", "pipe", "ignore">;
  private next = 1;
  private pending = new Map<number, Pending>();
  private docs = new Map<string, { version: number; text: string }>();
  readonly ready: Promise<unknown>;
  used = Date.now();

  constructor(command: string[], root: string, options: unknown, onExit: () => void) {
    this.proc = Bun.spawn(command, { cwd: root, stdin: "pipe", stdout: "pipe", stderr: "ignore" });
    void this.read();
    void this.proc.exited.then(() => {
      for (const p of this.pending.values()) p.reject(new Error("the language server stopped"));
      this.pending.clear();
      onExit();
    });
    const uri = pathToFileURL(root).href;
    this.ready = this.request(
      "initialize",
      {
        processId: process.pid,
        rootUri: uri,
        workspaceFolders: [{ uri, name: path.basename(root) }],
        initializationOptions: options,
        capabilities: {
          general: { positionEncodings: ["utf-16"] },
          textDocument: {
            synchronization: { dynamicRegistration: false },
            completion: {
              completionItem: { snippetSupport: false, labelDetailsSupport: true },
              completionItemKind: { valueSet: Array.from({ length: 25 }, (_, i) => i + 1) },
              contextSupport: true,
            },
          },
          workspace: { configuration: true, workspaceFolders: true },
        },
      },
      120_000,
    ).then(() => this.notify("initialized", {}));
    // A server that never gets ready is stopped, so the next request starts it again.
    this.ready.catch(() => this.proc.kill());
  }

  private async read() {
    let buf: Buffer = Buffer.alloc(0);
    for await (const chunk of this.proc.stdout) {
      let messages: unknown[];
      [messages, buf] = readMessages(Buffer.concat([buf, chunk]));
      for (const m of messages as any[]) {
        if (m.method !== undefined && m.id !== undefined) this.answer(m);
        else if (m.id !== undefined) {
          const p = this.pending.get(m.id);
          this.pending.delete(m.id);
          if (m.error) p?.reject(new Error(m.error.message));
          else p?.resolve(m.result);
        }
      }
    }
  }

  /** The few things servers ask of the editor: settings (none, so their defaults), and leave to show progress. */
  private answer(m: any) {
    const result = m.method === "workspace/configuration" ? (m.params?.items ?? []).map(() => null) : null;
    this.send({ jsonrpc: "2.0", id: m.id, result });
  }

  private send(message: unknown) {
    const body = JSON.stringify(message);
    try {
      void this.proc.stdin.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
      void this.proc.stdin.flush();
    } catch {
      // It stopped: the exit handler answers what is pending.
    }
  }

  notify(method: string, params: unknown) {
    this.send({ jsonrpc: "2.0", method, params });
  }

  request(method: string, params: unknown, ms: number): Promise<unknown> {
    const id = this.next++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        this.notify("$/cancelRequest", { id });
        reject(new Error(`${method} took over ${ms} ms`));
      }, ms);
      this.pending.set(id, {
        resolve: (v) => (clearTimeout(timer), resolve(v)),
        reject: (e) => (clearTimeout(timer), reject(e)),
      });
      this.send({ jsonrpc: "2.0", id, method, params });
    });
  }

  /** Gives the server the editor's text of a file, which may not be saved yet. */
  sync(uri: string, language: string, text: string) {
    const doc = this.docs.get(uri);
    if (!doc) {
      this.docs.set(uri, { version: 1, text });
      this.notify("textDocument/didOpen", { textDocument: { uri, languageId: language, version: 1, text } });
    } else if (doc.text !== text) {
      doc.version++;
      doc.text = text;
      this.notify("textDocument/didChange", {
        textDocument: { uri, version: doc.version },
        contentChanges: [{ text }],
      });
    }
  }
}

const IDLE_MS = 10 * 60_000;
const running = new Map<string, Connection | null>();
let sweeper: ReturnType<typeof setInterval> | undefined;

/** The folder's server for a kind of file, started the first time; null when none is installed or it will not start. */
function connect(server: LanguageServer, root: string): Connection | null {
  const key = `${server.name}\0${root}`;
  if (running.has(key)) return running.get(key)!;
  let conn: Connection | null = null;
  try {
    const command = server.command();
    if (command) conn = new Connection(command, root, server.options?.(), () => running.delete(key));
  } catch {
    // It cannot be spawned: asked again only after fstack restarts.
  }
  running.set(key, conn);
  if (!sweeper) {
    sweeper = setInterval(() => {
      for (const c of running.values()) if (c && Date.now() - c.used > IDLE_MS) c.proc.kill();
    }, 60_000);
    sweeper.unref();
    process.once("exit", () => void stopServers());
  }
  return conn;
}

/** Stops every language server; on Windows each holds its folder open. */
export async function stopServers() {
  const all = [...running.values()].filter((c) => c !== null);
  for (const c of all) c.proc.kill();
  await Promise.all(all.map((c) => c.proc.exited));
}

/**
 * Completion at a position of the editor's text of a file, from the language server for its kind. Null when no server
 * answers for it, so the page stops asking; empty while the server is still loading the folder.
 */
export async function complete(
  cwd: string,
  file: string,
  text: string,
  line: number,
  character: number,
): Promise<Suggestions | null> {
  const ext = file.split(".").at(-1)?.toLowerCase() ?? "";
  const server = SERVERS.find((s) => Object.hasOwn(s.languages, ext));
  const full = server && within(cwd, file);
  if (!server || !full) return null;
  const conn = connect(server, realpathSync.native(cwd));
  if (!conn) return null;
  conn.used = Date.now();
  const lineText = text.split("\n")[line] ?? "";
  const loading: Suggestions = { items: [], incomplete: true };
  try {
    await conn.ready;
    const uri = pathToFileURL(full).href;
    conn.sync(uri, server.languages[ext], text);
    const result = await conn.request(
      "textDocument/completion",
      { textDocument: { uri }, position: { line, character }, context: { triggerKind: 1 } },
      8000,
    );
    return toSuggestions(result, lineText.replace(/\r$/, ""), character);
  } catch {
    return conn.proc.exitCode === null ? loading : null;
  }
}
