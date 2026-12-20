import {
  lstatSync,
  openSync,
  readdirSync,
  readFileSync,
  readSync,
  closeSync,
  realpathSync,
  statSync,
  writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import type { FileEntry, FileView, FolderList } from "../../shared/types.ts";
import { chunks, git } from "./changes.ts";

const MAX_ENTRIES = 5000;
const MAX_TEXT = 300_000;
const MAX_IMAGE = 20_000_000;

/**
 * The folders inside `dir` (the home folder when empty), for picking a workspace folder. Hidden and system folders
 * ($Recycle.Bin and the like) are left out. Null when `dir` is not a folder that can be read.
 */
const isDir = (p: string) => {
  try {
    return !!statSync(p, { throwIfNoEntry: false })?.isDirectory();
  } catch {
    return false; // A drive with no disc in it, or a folder this user cannot read.
  }
};

export function listFolders(dir: string): FolderList | null {
  const full = path.resolve(dir || os.homedir());
  let names: string[];
  try {
    names = readdirSync(full, { withFileTypes: true })
      .filter((e) => !/^[.$]/.test(e.name))
      // A link counts when it leads to a folder.
      .filter((e) => e.isDirectory() || (e.isSymbolicLink() && isDir(path.join(full, e.name))))
      .map((e) => e.name)
      .sort((a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" }));
  } catch {
    return null;
  }
  const parent = path.dirname(full);
  const roots =
    process.platform === "win32" ? [..."ABCDEFGHIJKLMNOPQRSTUVWXYZ"].map((d) => `${d}:\\`).filter(isDir) : ["/"];
  return {
    path: full,
    parent: parent === full ? null : parent,
    home: os.homedir(),
    roots,
    dirs: names.slice(0, MAX_ENTRIES),
    truncated: names.length > MAX_ENTRIES,
  };
}

export const IMAGE_TYPES: Record<string, string> = {
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
  ".avif": "image/avif",
  ".bmp": "image/bmp",
  ".ico": "image/x-icon",
  ".svg": "image/svg+xml",
};

const inGit = (p: string) => p.split(/[\\/]/).some((part) => part.toLowerCase() === ".git");

/**
 * The real path of `rel` (relative to `cwd`) when it, followed through every link and junction, stays inside the
 * folder, and is not in .git. Anything else, or a path that does not exist, is null.
 */
export function within(cwd: string, rel: string): string | null {
  if (inGit(rel)) return null;
  try {
    const root = realpathSync.native(cwd);
    const full = realpathSync.native(path.resolve(root, rel));
    const back = path.relative(root, full);
    // Checked again on the real path: a link can lead into .git, and Windows matches .GIT to it.
    if (back === ".." || back.startsWith(`..${path.sep}`) || path.isAbsolute(back) || inGit(back)) return null;
    return full;
  } catch {
    return null;
  }
}

/** One folder's entries, folders first. Links are listed but only opened through `within`. */
export async function listDir(cwd: string, rel: string): Promise<{ entries: FileEntry[]; truncated: boolean } | null> {
  const dir = within(cwd, rel || ".");
  if (!dir || !lstatSync(dir).isDirectory()) return null;
  const all = readdirSync(dir, { withFileTypes: true }).filter((d) => d.name !== ".git");
  const entries: FileEntry[] = all.slice(0, MAX_ENTRIES).map((d) => {
    const link = d.isSymbolicLink();
    let isDir = d.isDirectory();
    let size: number | undefined;
    try {
      // A link counts as a folder when it leads to one inside the workspace.
      const target = link ? within(cwd, path.join(rel, d.name)) : path.join(dir, d.name);
      const st = target ? lstatSync(target) : undefined;
      if (link) isDir = !!st?.isDirectory();
      if (st?.isFile()) size = st.size;
    } catch {
      // Gone or unreadable since the listing: shown without a size.
    }
    return { name: d.name, dir: isDir, ...(link ? { link: true } : {}), ...(size === undefined ? {} : { size }) };
  });
  // Dimmed in the tree, so build output and dependencies stand apart. Outside a repository nothing is ignored.
  const names = entries.map((e) => path.posix.join(rel.split(path.sep).join("/"), e.name));
  const ignored = new Set<string>();
  for (const part of chunks(names)) {
    // One path per line, as given (-z needs --stdin). A name git has to quote just stays undimmed.
    const r = await git(cwd, ["check-ignore", "--", ...part]);
    if (r.code === 0) for (const p of r.out.split(/\r?\n/)) if (p) ignored.add(p);
  }
  entries.forEach((e, i) => {
    if (ignored.has(names[i])) e.ignored = true;
  });
  entries.sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.localeCompare(b.name, undefined, { numeric: true }));
  return { entries, truncated: all.length > MAX_ENTRIES };
}

/** A file to look at: text up to 300 KB, or a note that it is an image or binary. */
export function readView(cwd: string, rel: string): FileView | null {
  const full = within(cwd, rel);
  if (!full) return null;
  const st = lstatSync(full);
  if (!st.isFile()) return null;
  const view: FileView = { path: rel, size: st.size, mtime: st.mtimeMs };
  if (IMAGE_TYPES[path.extname(full).toLowerCase()]) return { ...view, image: true };
  const fd = openSync(full, "r");
  const buf = Buffer.alloc(Math.min(st.size, MAX_TEXT));
  try {
    readSync(fd, buf, 0, buf.length, 0);
  } finally {
    closeSync(fd);
  }
  // A NUL byte early on: not text.
  if (buf.subarray(0, 8000).includes(0)) return { ...view, binary: true };
  return { ...view, text: buf.toString("utf8").replace(/\uFFFD$/, ""), truncated: st.size > MAX_TEXT };
}

/**
 * Saves text edited on the page. Only a whole text file is written, and only as it was opened (`mtime`): one an agent
 * changed since stays as it is, unless the user chose to save over it (no `mtime`).
 */
export function writeText(cwd: string, rel: string, text: string, mtime?: number): FileView | "changed" | null {
  const view = readView(cwd, rel);
  const full = within(cwd, rel);
  if (view?.text === undefined || view.truncated || !full) return null;
  if (mtime !== undefined && view.mtime !== mtime) return "changed";
  writeFileSync(full, text);
  return readView(cwd, rel);
}

/** An image's bytes, for the preview. Only image types, so the page never loads a script from the folder. */
export function readImage(cwd: string, rel: string): { type: string; data: Buffer } | null {
  const full = within(cwd, rel);
  const type = full && IMAGE_TYPES[path.extname(full).toLowerCase()];
  if (!full || !type) return null;
  const st = lstatSync(full);
  if (!st.isFile() || st.size > MAX_IMAGE) return null;
  return { type, data: readFileSync(full) };
}
