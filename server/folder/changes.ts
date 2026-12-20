import { lstatSync, mkdirSync, readlinkSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { StringDecoder } from "node:string_decoder";
import type { FileChange, FileDiff, WorkspaceChanges } from "../../shared/types.ts";

const MAX_DIFF = 300_000;
// No shell; external diff and textconv helpers off; no prompts, pagers or optional locks.
const ENV = {
  ...process.env,
  GIT_EXTERNAL_DIFF: "",
  GIT_PAGER: "cat",
  GIT_TERMINAL_PROMPT: "0",
  GIT_OPTIONAL_LOCKS: "0",
};
const BASE = ["-c", "core.quotepath=off", "-c", "core.fsmonitor=false", "-c", "diff.external="];

export interface Run {
  code: number;
  out: string;
  /** What git wrote to stderr: why a command failed. */
  err: string;
  missing?: boolean;
  /** Output went past `max` bytes: `out` holds the first `max`. */
  cut?: boolean;
}

/** `timeout` (ms, 0 for none) kills a command that hangs, such as a push waiting on the network. */
export async function git(cwd: string, args: string[], max = 8_000_000, timeout = 0): Promise<Run> {
  let child: Bun.Subprocess<"ignore", "pipe", "pipe">;
  try {
    child = Bun.spawn(["git", ...BASE, ...args], {
      cwd,
      env: ENV,
      stdin: "ignore",
      stdout: "pipe",
      stderr: "pipe",
      windowsHide: true,
    });
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === "ENOENT") return { code: -1, out: "", err: "", missing: true };
    throw err;
  }
  let timedOut = false;
  const timer = timeout
    ? setTimeout(() => {
        timedOut = true;
        child.kill();
      }, timeout)
    : null;
  const chunks: Uint8Array[] = [];
  let size = 0;
  let cut = false;
  const readOut = async () => {
    for await (const chunk of child.stdout) {
      chunks.push(chunk);
      size += chunk.length;
      if (size > max) {
        cut = true;
        child.kill();
        break;
      }
    }
  };
  const [code, , said] = await Promise.all([child.exited, readOut(), new Response(child.stderr).text()]);
  if (timer) clearTimeout(timer);
  const out = Buffer.concat(chunks);
  // Bytes, not characters: the limit and the cut must agree for multibyte text. A character the cut splits is dropped.
  if (cut) return { code: 0, out: new StringDecoder("utf8").write(out.subarray(0, max)), err: said, cut: true };
  return {
    code: timedOut && !code ? 1 : code,
    out: out.toString("utf8"),
    err: timedOut ? `${said}\ngit took longer than ${timeout / 1000} s and was stopped.` : said,
  };
}

interface Raw {
  root: string;
  entries: { path: string; orig?: string; x: string; y: string }[];
}

/** `git status` for the workspace folder only. Paths are relative to the repo root here. */
async function rawStatus(cwd: string): Promise<Raw | "nogit" | "norepo"> {
  const top = await git(cwd, ["rev-parse", "--show-toplevel"]);
  if (top.missing) return "nogit";
  if (top.code !== 0) return "norepo";
  const st = await git(cwd, ["status", "--porcelain=v1", "-z", "--untracked-files=all", "--", "."]);
  // A failed read is not a clean folder.
  if (st.code !== 0) throw new Error(`git status failed (${st.code})`);
  const parts = st.out.split("\0");
  const entries: Raw["entries"] = [];
  for (let i = 0; i < parts.length; i++) {
    const p = parts[i];
    if (p.length < 4) continue;
    const x = p[0];
    const y = p[1];
    // A rename or copy names the old path in the next field.
    const orig = "RC".includes(x) || "RC".includes(y) ? parts[++i] : undefined;
    entries.push({ path: p.slice(3), orig, x, y });
  }
  return { root: top.out.trim(), entries };
}

function kindOf(x: string, y: string): FileChange["kind"] {
  if (x === "?") return "untracked";
  if (x === "R" || y === "R") return "renamed";
  if (x === "D" || y === "D") return "deleted";
  if (x === "A") return "added";
  return "modified";
}

/** path relative to cwd -> content hash ("deleted" for a deleted file): what a change looked like at a point in time. */
export type Baseline = Record<string, string>;

/** Working-tree content and staged content together: a change to either one is a change. */
/**
 * Whether the folder holding `rel` (relative to `cwd`) really is inside `cwd`: a symbolic link or junction on the way
 * could lead anywhere. The last part is not followed, so a link itself counts as inside.
 */
export function inside(cwd: string, rel: string): boolean {
  try {
    const root = realpathSync.native(cwd);
    const dir = realpathSync.native(path.dirname(path.resolve(cwd, rel)));
    const back = path.relative(root, dir);
    // "..notes" is a folder inside; only ".." itself or "../" leads out.
    return back !== ".." && !back.startsWith(`..${path.sep}`) && !path.isAbsolute(back);
  } catch {
    return false;
  }
}

/** Makes `dir` (under .fstack, relative to `cwd`) with a .gitignore of *, then writes `files` into it. False when it leads outside. */
export function writeIgnored(cwd: string, dir: string, files: [name: string, text: string][]): boolean {
  for (const d of [".fstack", dir]) {
    if (!inside(cwd, d)) return false;
    mkdirSync(path.join(cwd, d), { recursive: true });
  }
  for (const [name, text] of [[".gitignore", "*\n"], ...files]) {
    const rel = `${dir}/${name}`;
    if (!inside(cwd, rel)) return false;
    // A link left in its place is removed, not followed: "wx" writes only a new file.
    rmSync(path.join(cwd, rel), { force: true });
    writeFileSync(path.join(cwd, rel), text, { flag: "wx" });
  }
  return true;
}

/** Paths split into groups so each git command line stays well under Windows' 32,767-character limit. */
export function chunks(paths: string[], max = 16_000): string[][] {
  const out: string[][] = [];
  let len = 0;
  for (const p of paths) {
    // +3: the space before it and quotes, when it needs them.
    if (!out.length || len + p.length + 3 > max) {
      out.push([]);
      len = 0;
    }
    out.at(-1)!.push(p);
    len += p.length + 3;
  }
  return out;
}

async function hashes(cwd: string, files: FileChange[]): Promise<Baseline> {
  const paths = [...new Set(files.map((f) => f.path))];
  const work = new Map<string, string>();
  const exec = new Set<string>();
  // Only regular files are hashed: a missing path is a deletion, and a folder (a submodule) would fail the whole call.
  // A symbolic link is recorded by where it points and never followed, so nothing outside the workspace is read.
  const onDisk = paths.filter((p) => {
    const full = path.join(cwd, p);
    const st = lstatSync(full, { throwIfNoEntry: false });
    if (!st) return false;
    if (!inside(cwd, p)) {
      work.set(p, "outside");
      return false;
    }
    if (st?.isSymbolicLink()) work.set(p, `link:${readlinkSync(full)}`);
    // Where git tracks it, the executable bit is part of the change (Windows has none to read).
    if (st.isFile() && process.platform !== "win32" && st.mode & 0o100) exec.add(p);
    return !!st?.isFile();
  });
  for (const part of chunks(onDisk)) {
    const lines = (await git(cwd, ["hash-object", "--no-filters", "--", ...part])).out.trim().split(/\r?\n/);
    part.forEach((p, i) => work.set(p, `${lines[i] ?? ""}${exec.has(p) ? "@x" : ""}`));
  }
  const staged = new Map<string, string>();
  for (const part of chunks(paths)) {
    // "<mode> <hash> <stage>\t<path>", paths relative to cwd like the pathspecs.
    for (const rec of (await git(cwd, ["ls-files", "-s", "-z", "--", ...part])).out.split("\0")) {
      const tab = rec.indexOf("\t");
      // The mode too, so a staged executable bit counts as a change; a regular file keeps the bare hash.
      const [mode, hash] = rec.slice(0, tab).split(" ");
      if (tab > 0) staged.set(rec.slice(tab + 1), mode === "100644" ? hash : `${hash}@${mode}`);
    }
  }
  return Object.fromEntries(paths.map((p) => [p, `${work.get(p) ?? "deleted"}:${staged.get(p) ?? "-"}`]));
}

export async function current(cwd: string): Promise<{ state: WorkspaceChanges["state"]; files: FileChange[] }> {
  const raw = await rawStatus(cwd);
  if (typeof raw === "string") return { state: raw, files: [] };
  const rel = (p: string) => path.relative(cwd, path.join(raw.root, p)).split(path.sep).join("/");
  const files: FileChange[] = raw.entries.map((e) => ({
    path: rel(e.path),
    ...(e.orig ? { from: rel(e.orig) } : {}),
    kind: kindOf(e.x, e.y),
    staged: e.x !== " " && e.x !== "?",
    unstaged: e.y !== " ",
    // Both sides changed it in a merge, or one deleted what the other changed: the user must pick.
    ...(/^(DD|AU|UD|UA|DU|AA|UU)$/.test(e.x + e.y) ? { conflict: true } : {}),
  }));
  return { state: "ok", files };
}

export async function takeBaseline(cwd: string): Promise<Baseline> {
  const { files } = await current(cwd);
  return hashes(cwd, files);
}

/** Who changed a file, as of the content it had then: `by` lists the sessions that were running ([] for none). */
export type Owners = Record<string, { hash: string; by: string[] }>;

/**
 * Called whenever a turn starts or ends. Every file whose content moved since the last call goes to `active`, the
 * sessions that ran in between: they are the only ones that could have changed it, unless someone else did at the
 * same time. Files back to how they were before the team started, or no longer changed, drop out.
 */
/**
 * What one status entry is about: a path can have two (a staged deletion and an untracked file of the same name), and
 * each is judged by its own side of the fingerprint, `<working tree>:<staged copy>`.
 */
type Side = "index" | "work" | "both";
/** Each side of a path keeps its own owner, whichever entries git lists it in over time. */
const sidesOf = (f: FileChange): Side[] => [
  ...(f.staged ? (["index"] as const) : []),
  ...(f.unstaged ? (["work"] as const) : []),
];
/** Own keys only: a file may be named "constructor" or "__proto__". */
const get = <T>(rec: Record<string, T>, key: string): T | undefined => (Object.hasOwn(rec, key) ? rec[key] : undefined);
function part(h: string, side: Side): string {
  const cut = h.lastIndexOf(":");
  return side === "index" ? h.slice(cut + 1) : side === "work" ? h.slice(0, cut) : h;
}
/** Saved hashes from before the staged copy was part of them hold the working-tree hash alone: compare that part. */
function same(saved: string | undefined, now: string, side: Side = "both"): boolean {
  if (saved === undefined) return false;
  if (!saved.includes(":")) return part(now, "work") === saved;
  return part(saved, side) === part(now, side);
}

/** `active` may be a function, read once the folder has been read: who ran by then. */
export async function track(
  cwd: string,
  baseline: Baseline,
  owners: Owners,
  active: string[] | (() => string[]),
): Promise<Owners> {
  const { state, files } = await current(cwd);
  if (state !== "ok") return owners;
  const now = await hashes(cwd, files);
  if (typeof active === "function") active = active();
  const next: Owners = {};
  for (const f of files) {
    const hash = get(now, f.path) ?? "";
    for (const side of sidesOf(f)) {
      // Back to how it was before the team started (on this side): nobody's change.
      if (same(get(baseline, f.path), hash, side)) continue;
      const key = `${f.path}\0${side}`;
      // Records saved before entries had sides are keyed by path alone.
      const prev = get(owners, key) ?? get(owners, f.path);
      next[key] = prev && same(prev.hash, hash, side) ? prev : { hash, by: active };
    }
  }
  return next;
}

export interface Attribution {
  baseline?: Baseline;
  owners: Owners;
  /** Sessions running now: a change newer than the last turn boundary is theirs so far. */
  running: string[];
}

const inflight = new Map<string, Promise<WorkspaceChanges>>();
const queued = new Map<string, Promise<WorkspaceChanges>>();

/**
 * Coalesced per workspace (`key`), since attribution is a workspace's own: callers asking while a read runs share the
 * next one, which starts when it ends, so nobody gets a status taken before they asked. `who` is read when a read starts.
 */
export function listChanges(id: string, cwd: string, who: () => Attribution): Promise<WorkspaceChanges> {
  // Per folder too: a request made after the folder changed never shares a read of the old one.
  const key = `${id}\0${cwd}`;
  const running = inflight.get(key);
  if (running) {
    let next = queued.get(key);
    if (!next) {
      next = running
        .catch(() => undefined)
        .then(() => {
          queued.delete(key);
          return listChanges(id, cwd, who);
        });
      queued.set(key, next);
    }
    return next;
  }
  const p = (async (): Promise<WorkspaceChanges> => {
    const { baseline, owners, running: now } = who();
    const { state, files } = await current(cwd);
    if (state === "ok" && baseline) {
      const hash = await hashes(cwd, files);
      for (const f of files) {
        const h = get(hash, f.path) ?? "";
        for (const side of sidesOf(f)) {
          if (same(get(baseline, f.path), h, side)) continue;
          const own = get(owners, `${f.path}\0${side}`) ?? get(owners, f.path);
          // Changed since the last turn boundary: whoever runs now, or nobody.
          const by = own && same(own.hash, h, side) ? own.by : now;
          // An entry showing both sides names everyone behind either one.
          f.by = [...new Set([...(f.by ?? []), ...by])];
        }
      }
    }
    return { state, files, baselined: !!baseline, at: Date.now() };
  })().finally(() => inflight.delete(key));
  inflight.set(key, p);
  return p;
}

/** The diff of one file that `git status` lists right now: any other path is refused, so nothing outside the workspace is read. */
export async function fileDiff(cwd: string, file: string): Promise<FileDiff | null> {
  const { state, files } = await current(cwd);
  // One path can be listed twice: a staged deletion and an untracked file of the same name. Both show.
  const found = state === "ok" ? files.filter((x) => x.path === file) : [];
  if (!found.length) return null;
  // On disk behind a link that leads out of the folder: not read. A deleted file is read from git, not the disk.
  if (lstatSync(path.join(cwd, file), { throwIfNoEntry: false }) && !inside(cwd, file)) return null;
  const flags = ["--no-ext-diff", "--no-textconv", "--no-color", "-M"];
  type Layer = [FileDiff["parts"][number]["layer"], string[]];
  // Each layer on its own, so a staged change undone in the working tree (or the reverse) still shows.
  const layers = found.flatMap((f): Layer[] => {
    const paths = f.from ? [f.from, f.path] : [f.path];
    if (f.kind === "untracked") return [["new", ["--no-index", "--", "/dev/null", f.path]]];
    return [
      ...(f.staged ? [["staged", ["--cached", "--", ...paths]] as Layer] : []),
      ...(f.unstaged ? [["unstaged", ["--", ...paths]] as Layer] : []),
    ];
  });
  const parts: FileDiff["parts"] = [];
  let left = MAX_DIFF;
  let truncated = false;
  for (const [layer, args] of layers) {
    if (left <= 0) {
      truncated = true;
      break;
    }
    const r = await git(cwd, ["diff", ...flags, ...args], left);
    if (/^Binary files .* differ$/m.test(r.out) || /^GIT binary patch$/m.test(r.out))
      parts.push({ layer, text: "", binary: true });
    else parts.push({ layer, text: r.out });
    left -= Buffer.byteLength(r.out);
    truncated ||= !!r.cut;
  }
  return { path: file, parts, truncated };
}
