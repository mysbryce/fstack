import { lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { Permission } from "../../../shared/types.ts";

const MAX_LINES = 2000;
const MAX_CHARS = 50_000;
const MAX_FILE = 2_000_000;
const MAX_IMAGE = 5_000_000;
const IMAGE_TYPES: Record<string, string> = {
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
};

/** A tool's answer: text, or text with an image the model is shown after the tool results. */
export type ToolResult = string | { text: string; image: string };

export interface Tool {
  name: string;
  /** One line for the system prompt's tool list. */
  summary: string;
  description: string;
  parameters: Record<string, unknown>;
  /** The line the activity log shows for a call. */
  describe(args: any): string;
  run(args: any): ToolResult | Promise<ToolResult>;
}

/** Keeps the end of long output, where results and errors land. */
function tail(text: string): string {
  const lines = text.split("\n");
  let out = lines.length > MAX_LINES ? lines.slice(-MAX_LINES).join("\n") : text;
  if (out.length > MAX_CHARS) out = out.slice(-MAX_CHARS);
  return out.length < text.length ? `[earlier output left out: ${text.length - out.length} characters]\n${out}` : out;
}

const isBinary = (buf: Buffer) => buf.subarray(0, 8000).includes(0);
const slash = (p: string) => p.split(path.sep).join("/");

/** At the edit level a command runs only when it is an allowed prefix, plain: nothing chained, piped or redirected. */
export function allowedCommand(command: string, allow: string[]): boolean {
  if (/[;&|<>`$(){}\r\n]/.test(command)) return false;
  const c = command.trim();
  return allow.some((p) => c === p || c.startsWith(`${p} `));
}

/** A path the tools may use. Below full permission it must stay inside the workspace folder, links followed. */
export function pathIn(root: string, p: unknown, anywhere: boolean): string {
  if (typeof p !== "string" || !p) throw new Error("path is required");
  const full = path.resolve(root, p);
  if (anywhere) return full;
  // A file about to be made has no real path yet: resolve the part that exists and keep the rest.
  let probe = full;
  const rest: string[] = [];
  while (!lstatSync(probe, { throwIfNoEntry: false }) && path.dirname(probe) !== probe) {
    rest.unshift(path.basename(probe));
    probe = path.dirname(probe);
  }
  const real = path.join(realpathSync.native(probe), ...rest);
  const back = path.relative(realpathSync.native(root), real);
  if (back === ".." || back.startsWith(`..${path.sep}`) || path.isAbsolute(back)) {
    throw new Error(`${p} is outside the workspace folder`);
  }
  return real;
}

/** Files under `dir`, relative to it: git's list where there is one, so ignored files stay out. */
function listFiles(dir: string): string[] {
  try {
    const git = Bun.spawnSync(["git", "ls-files", "-co", "--exclude-standard", "-z"], {
      cwd: dir,
      stdout: "pipe",
      stderr: "ignore",
      windowsHide: true,
    });
    if (git.success) return git.stdout.toString().split("\0").filter(Boolean);
  } catch {
    // No git on this machine: walk the folder instead.
  }
  const files: string[] = [];
  const walk = (rel: string) => {
    for (const d of readdirSync(path.join(dir, rel), { withFileTypes: true })) {
      if (files.length >= 100_000) return;
      if (d.name === ".git" || d.name === "node_modules") continue;
      const r = rel ? `${rel}/${d.name}` : d.name;
      if (d.isDirectory()) walk(r);
      else if (d.isFile()) files.push(r);
    }
  };
  walk("");
  return files;
}

/** A glob without "/" matches a file name at any depth, as `find -name` does. */
function globMatch(glob: string): (file: string) => boolean {
  const g = new Bun.Glob(glob);
  return glob.includes("/") ? (f) => g.match(f) : (f) => g.match(path.posix.basename(f));
}

/** PowerShell writes errors to a redirected stderr as CLIXML: keep their text and drop progress records. */
export const fromClixml = (text: string) =>
  text.replace(/#< CLIXML\r?\n/g, "").replace(/<Objs [^>]*>([\s\S]*?)<\/Objs>/g, (_, body: string) =>
    [...body.matchAll(/<S S="Error">([\s\S]*?)<\/S>/g)]
      .map((m) => m[1].replace(/_x([0-9A-F]{4})_/g, (_x, hex: string) => String.fromCharCode(parseInt(hex, 16))))
      .join("")
      .replace(
        /&lt;|&gt;|&quot;|&apos;|&amp;/g,
        (e) => ({ "&lt;": "<", "&gt;": ">", "&quot;": '"', "&apos;": "'", "&amp;": "&" })[e]!,
      ),
  );

async function runShell(cwd: string, command: string, seconds?: number): Promise<string> {
  const win = process.platform === "win32";
  // Encoded, so quotes in the command reach PowerShell as written.
  const script = `try{[Console]::OutputEncoding=[Text.Encoding]::UTF8}catch{};$ProgressPreference='SilentlyContinue';${command}`;
  const cmd = win
    ? [
        "powershell.exe",
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        Buffer.from(script, "utf16le").toString("base64"),
      ]
    : ["sh", "-c", command];
  let child: Bun.Subprocess<"ignore", "pipe", "pipe">;
  try {
    child = Bun.spawn(cmd, { cwd, stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true });
  } catch (err) {
    return `could not run the command: ${(err as Error).message}`;
  }
  let out = "";
  // stdout and stderr land in one text in the order they arrive, as a terminal shows them.
  const read = async (stream: ReadableStream<Uint8Array>) => {
    const text = new TextDecoder();
    for await (const chunk of stream) out = (out + text.decode(chunk, { stream: true })).slice(-MAX_CHARS * 4);
  };
  let timedOut = false;
  const timer =
    seconds && seconds > 0
      ? setTimeout(() => {
          timedOut = true;
          // PowerShell's own children die with it only through taskkill's tree kill.
          if (win)
            Bun.spawn(["taskkill", "/pid", String(child.pid), "/T", "/F"], { stdout: "ignore", windowsHide: true });
          else child.kill("SIGKILL");
        }, seconds * 1000)
      : null;
  const [code] = await Promise.all([child.exited, read(child.stdout), read(child.stderr)]);
  if (timer) clearTimeout(timer);
  const status = timedOut ? `[stopped after ${seconds}s]` : code ? `[exit code ${code}]` : "";
  return [tail((win ? fromClixml(out) : out).trimEnd()) || "(no output)", status].filter(Boolean).join("\n");
}

/** The tools a turn may use at this permission level. */
export function toolSet(cwd: string, permission: Permission, allow: string[]): Tool[] {
  const anywhere = permission === "full";
  const at = (p: unknown) => pathIn(cwd, p, anywhere);
  // Real paths come back from `at`, so paths are shown against the real folder too (Windows short names differ).
  const root = realpathSync.native(cwd);
  const shown = (full: string) => {
    const rel = path.relative(root, full);
    return rel && !rel.startsWith("..") && !path.isAbsolute(rel) ? slash(rel) : slash(full);
  };
  const str = (v: unknown, name: string) => {
    if (typeof v !== "string") throw new Error(`${name} must be a string`);
    return v;
  };

  const read: Tool = {
    name: "read",
    summary: "Read file contents, text or images",
    description: `Read a text file, or look at an image (png, jpg, gif, webp). Long files come in parts of ${MAX_LINES} lines or ${MAX_CHARS / 1000} KB: use offset and limit to read on.`,
    parameters: {
      type: "object",
      properties: {
        path: { type: "string", description: "File path, relative to the working directory or absolute" },
        offset: { type: "integer", description: "First line to read, from 1" },
        limit: { type: "integer", description: "Most lines to read" },
      },
      required: ["path"],
    },
    describe: (a) => `read ${a?.path ?? ""}`,
    run(a): ToolResult {
      const file = at(a.path);
      const mime = IMAGE_TYPES[path.extname(file).toLowerCase()];
      if (mime) {
        const size = statSync(file).size;
        if (size > MAX_IMAGE)
          throw new Error(
            `${a.path} is ${(size / 1e6).toFixed(1)} MB: images over ${MAX_IMAGE / 1e6} MB need a smaller copy first`,
          );
        return {
          text: `${a.path}: image, ${Math.ceil(size / 1000)} KB, shown below`,
          image: `data:${mime};base64,${readFileSync(file).toString("base64")}`,
        };
      }
      const buf = readFileSync(file);
      if (isBinary(buf)) return `${a.path} is a binary file of ${buf.length} bytes`;
      const lines = buf.toString("utf8").split(/\r?\n/);
      const start = Math.max(1, Number(a.offset) || 1) - 1;
      if (start >= lines.length)
        throw new Error(`offset ${a.offset} is past the end: the file has ${lines.length} lines`);
      const max = Math.min(lines.length, start + Math.max(1, Number(a.limit) || MAX_LINES));
      let end = start;
      let size = 0;
      while (end < max && (end === start || size + lines[end].length + 1 <= MAX_CHARS)) size += lines[end++].length + 1;
      const text = lines.slice(start, end).join("\n").slice(0, MAX_CHARS);
      return end < lines.length
        ? `${text}\n\n[lines ${start + 1}-${end} of ${lines.length}; offset=${end + 1} reads on]`
        : text;
    },
  };

  const ls: Tool = {
    name: "ls",
    summary: "List directory contents",
    description: "List a directory's entries, folders marked with a trailing /, dotfiles included.",
    parameters: {
      type: "object",
      properties: {
        path: { type: "string", description: "Directory, the working directory by default" },
        limit: { type: "integer", description: "Most entries, 500 by default" },
      },
    },
    describe: (a) => `ls ${a?.path ?? "."}`,
    run(a) {
      const limit = Math.max(1, Number(a.limit) || 500);
      const names = readdirSync(at(a.path || "."), { withFileTypes: true })
        .map((d) => (d.isDirectory() ? `${d.name}/` : d.name))
        .sort((x, y) => x.localeCompare(y));
      if (!names.length) return "(empty directory)";
      return names.slice(0, limit).join("\n") + (names.length > limit ? `\n[${names.length - limit} more]` : "");
    },
  };

  const find: Tool = {
    name: "find",
    summary: "Find files by glob pattern (respects .gitignore)",
    description:
      'Find files by glob. A pattern without "/" matches file names at any depth ("*.ts"); one with "/" matches paths ("src/**/*.ts").',
    parameters: {
      type: "object",
      properties: {
        pattern: { type: "string", description: "Glob pattern" },
        path: { type: "string", description: "Directory to search, the working directory by default" },
        limit: { type: "integer", description: "Most results, 1000 by default" },
      },
      required: ["pattern"],
    },
    describe: (a) => `find ${a?.pattern ?? ""}`,
    run(a) {
      const pattern = str(a.pattern, "pattern");
      const dir = at(a.path || ".");
      const limit = Math.max(1, Number(a.limit) || 1000);
      const hits = listFiles(dir).filter(globMatch(pattern));
      if (!hits.length) return "no files found";
      const list = hits.slice(0, limit).map((f) => shown(path.join(dir, f)));
      return list.join("\n") + (hits.length > limit ? `\n[${hits.length - limit} more]` : "");
    },
  };

  const grep: Tool = {
    name: "grep",
    summary: "Search file contents for patterns (respects .gitignore)",
    description:
      "Search file contents with a regular expression, or plain text when literal is true. Prints path:line: text.",
    parameters: {
      type: "object",
      properties: {
        pattern: { type: "string", description: "Regular expression (JavaScript syntax), or text when literal" },
        path: { type: "string", description: "File or directory to search, the working directory by default" },
        glob: { type: "string", description: 'Only files matching this glob, e.g. "*.ts"' },
        ignoreCase: { type: "boolean" },
        literal: { type: "boolean", description: "Treat pattern as plain text" },
        context: { type: "integer", description: "Lines to show around each match" },
        limit: { type: "integer", description: "Most matches, 100 by default" },
      },
      required: ["pattern"],
    },
    describe: (a) => `grep ${a?.pattern ?? ""}`,
    run(a) {
      const pattern = str(a.pattern, "pattern");
      const re = new RegExp(
        a.literal ? pattern.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") : pattern,
        a.ignoreCase ? "i" : "",
      );
      const target = at(a.path || ".");
      const one = statSync(target).isFile();
      const dir = one ? path.dirname(target) : target;
      const files = one ? [path.basename(target)] : listFiles(dir);
      const limit = Math.max(1, Number(a.limit) || 100);
      const around = Math.max(0, Number(a.context) || 0);
      const out: string[] = [];
      let found = 0;
      const wanted = a.glob ? globMatch(String(a.glob)) : () => true;
      for (const f of files) {
        if (found >= limit) break;
        if (!wanted(f)) continue;
        let buf: Buffer;
        try {
          buf = readFileSync(path.join(dir, f));
        } catch {
          continue;
        }
        if (buf.length > MAX_FILE || isBinary(buf)) continue;
        const name = shown(path.join(dir, f));
        const lines = buf.toString("utf8").split(/\r?\n/);
        let printed = -1;
        for (let i = 0; i < lines.length && found < limit; i++) {
          if (!re.test(lines[i])) continue;
          found++;
          for (let j = Math.max(printed + 1, i - around); j <= Math.min(lines.length - 1, i + around); j++) {
            out.push(`${name}${j === i ? ":" : "-"}${j + 1}${j === i ? ":" : "-"} ${lines[j].slice(0, 500)}`);
            printed = j;
          }
        }
      }
      if (!out.length) return "no matches";
      return tail(out.join("\n")) + (found >= limit ? `\n[stopped at ${limit} matches]` : "");
    },
  };

  const write: Tool = {
    name: "write",
    summary: "Create or overwrite files",
    description: "Write a whole file, making its folders. For a change to an existing file, use edit.",
    parameters: {
      type: "object",
      properties: { path: { type: "string" }, content: { type: "string" } },
      required: ["path", "content"],
    },
    describe: (a) => `write ${a?.path ?? ""}`,
    run(a) {
      const file = at(a.path);
      const content = str(a.content, "content");
      mkdirSync(path.dirname(file), { recursive: true });
      writeFileSync(file, content);
      return `wrote ${Buffer.byteLength(content)} bytes to ${shown(file)}`;
    },
  };

  const edit: Tool = {
    name: "edit",
    summary: "Make precise file edits with exact text replacement, including multiple disjoint edits in one call",
    description:
      "Replace exact text in a file. Each oldText must match the file exactly once, and edits must not overlap; all are matched against the file as it was before the call.",
    parameters: {
      type: "object",
      properties: {
        path: { type: "string" },
        edits: {
          type: "array",
          items: {
            type: "object",
            properties: { oldText: { type: "string" }, newText: { type: "string" } },
            required: ["oldText", "newText"],
          },
        },
      },
      required: ["path", "edits"],
    },
    describe: (a) => `edit ${a?.path ?? ""}`,
    run(a) {
      const file = at(a.path);
      const raw = readFileSync(file, "utf8");
      // Matched on \n endings, so a model that writes \n still edits a CRLF file, which keeps CRLF.
      const crlf = raw.includes("\r\n");
      const text = crlf ? raw.replace(/\r\n/g, "\n") : raw;
      if (!Array.isArray(a.edits) || !a.edits.length)
        throw new Error("edits must list at least one {oldText, newText}");
      const spans = a.edits
        .map((e: any, i: number) => {
          const old = str(e?.oldText, `edits[${i}].oldText`).replace(/\r\n/g, "\n");
          const neu = str(e?.newText, `edits[${i}].newText`).replace(/\r\n/g, "\n");
          if (!old) throw new Error(`edits[${i}].oldText is empty`);
          const from = text.indexOf(old);
          if (from < 0) throw new Error(`edits[${i}].oldText is not in ${a.path}`);
          if (text.indexOf(old, from + 1) >= 0)
            throw new Error(`edits[${i}].oldText occurs more than once in ${a.path}: add lines around it`);
          return { from, to: from + old.length, neu };
        })
        .sort((x: { from: number }, y: { from: number }) => x.from - y.from);
      for (let i = 1; i < spans.length; i++) {
        if (spans[i].from < spans[i - 1].to) throw new Error("two edits overlap: merge them into one");
      }
      let out = "";
      let pos = 0;
      for (const s of spans) {
        out += text.slice(pos, s.from) + s.neu;
        pos = s.to;
      }
      out += text.slice(pos);
      writeFileSync(file, crlf ? out.replace(/\n/g, "\r\n") : out);
      return `edited ${shown(file)}: ${spans.length} change${spans.length === 1 ? "" : "s"}`;
    },
  };

  const shellName = process.platform === "win32" ? "PowerShell" : "sh";
  const shell: Tool = {
    name: "shell",
    summary:
      permission === "full"
        ? `Run ${shellName} commands`
        : `Run ${shellName} commands that start with: ${allow.join(", ")}`,
    description:
      `Run a ${shellName} command in the working directory and get its combined output and exit code.` +
      (permission === "full"
        ? ""
        : ` Only commands that start with one of these run, with no ; & | < > $ ( ): ${allow.join(", ")}`),
    parameters: {
      type: "object",
      properties: {
        command: { type: "string" },
        timeout: { type: "number", description: "Seconds before the command is stopped; none by default" },
      },
      required: ["command"],
    },
    describe: (a) => `$ ${a?.command ?? ""}`,
    run(a) {
      const command = str(a.command, "command");
      if (permission !== "full" && !allowedCommand(command, allow)) {
        throw new Error(`not allowed: commands must start with one of ${allow.join(", ")} and hold no ; & | < > $ ( )`);
      }
      return runShell(cwd, command, Number(a.timeout) || undefined);
    },
  };

  // At the read level, `allow` holds only commands that read, such as fgraph find.
  if (permission === "read") return [read, grep, find, ls, ...(allow.length ? [shell] : [])];
  return [read, write, edit, ...(permission === "full" || allow.length ? [shell] : []), grep, find, ls];
}
