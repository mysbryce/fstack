import type { MessageKey, Params } from "../../shared/i18n.ts";
import type { GitBranch, GitCommit, GitOp, GitOverview } from "../../shared/types.ts";
import { chunks, current, git, type Run } from "./changes.ts";

const MAX_SHOW = 300_000;
const NET = 120_000;
const LOCAL = 60_000;

/** A refused or failed git action, as a message key the API translates. */
export class GitError extends Error {
  key: MessageKey;
  params?: Params;
  constructor(key: MessageKey, params?: Params) {
    super(key);
    this.key = key;
    this.params = params;
  }
}

const empty = (state: GitOverview["state"]): GitOverview => ({
  state,
  branch: null,
  head: "",
  ahead: 0,
  behind: 0,
  merging: false,
  branches: [],
  remotes: [],
  stashes: [],
  log: [],
});

/** "ahead 2, behind 1", "gone" or "" from %(upstream:track,nobracket). */
function track(s: string): Pick<GitBranch, "ahead" | "behind" | "gone"> {
  if (s === "gone") return { gone: true };
  return {
    ...(/ahead (\d+)/.exec(s) ? { ahead: Number(/ahead (\d+)/.exec(s)![1]) } : {}),
    ...(/behind (\d+)/.exec(s) ? { behind: Number(/behind (\d+)/.exec(s)![1]) } : {}),
  };
}

export async function overview(cwd: string): Promise<GitOverview> {
  const top = await git(cwd, ["rev-parse", "--show-toplevel"]);
  if (top.missing) return empty("nogit");
  if (top.code !== 0) return empty("norepo");
  const fmt =
    "%(refname)%00%(refname:short)%00%(objectname:short)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)%00%(HEAD)%00%(subject)";
  const [sym, head, refs, log, stash, merge, remotes] = await Promise.all([
    git(cwd, ["symbolic-ref", "--short", "-q", "HEAD"]),
    git(cwd, ["rev-parse", "--short", "-q", "--verify", "HEAD"]),
    git(cwd, ["for-each-ref", `--format=${fmt}`, "refs/heads", "refs/remotes"]),
    // Fails before the first commit: no history yet.
    git(cwd, ["log", "-n", "50", "--format=%H%x00%h%x00%an%x00%at%x00%D%x00%s%x1e"]),
    git(cwd, ["stash", "list", "--format=%gd%x00%s%x1e"]),
    git(cwd, ["rev-parse", "-q", "--verify", "MERGE_HEAD"]),
    git(cwd, ["remote"]),
  ]);
  const branches: GitBranch[] = [];
  for (const line of refs.out.split("\n")) {
    const [ref, name, sha, upstream, tr, at, mark, subject] = line.split("\0");
    // origin/HEAD only points at another remote branch.
    if (!name || ref.endsWith("/HEAD")) continue;
    branches.push({
      name,
      remote: ref.startsWith("refs/remotes/"),
      current: mark === "*",
      sha,
      subject: subject ?? "",
      at: Number(at) * 1000,
      ...(upstream ? { upstream } : {}),
      ...track(tr ?? ""),
    });
  }
  const branch = sym.code === 0 ? sym.out.trim() : null;
  const mine = branches.find((b) => !b.remote && b.name === branch);
  const records = (r: Run) =>
    r.code === 0
      ? r.out
          .split("\x1e")
          .map((x) => x.replace(/^\n/, ""))
          .filter(Boolean)
      : [];
  return {
    state: "ok",
    branch,
    head: head.code === 0 ? head.out.trim() : "",
    ...(mine?.upstream ? { upstream: mine.upstream } : {}),
    ahead: mine?.ahead ?? 0,
    behind: mine?.behind ?? 0,
    merging: merge.code === 0,
    branches,
    remotes: remotes.out
      .split("\n")
      .map((x) => x.trim())
      .filter(Boolean),
    stashes: records(stash).map((x) => {
      const [ref, subject] = x.split("\0");
      return { ref, subject: subject ?? "" };
    }),
    log: records(log).map((x): GitCommit => {
      const [sha, short, author, at, refs, subject] = x.split("\0");
      return { sha, short, author, at: Number(at) * 1000, refs: refs ?? "", subject: subject ?? "" };
    }),
  };
}

const SHA = /^[0-9a-f]{7,40}$/;
const STASH = /^stash@\{\d+\}$/;

/** One commit, or one stash, as a patch with its file list on top. */
export async function show(cwd: string, ref: string): Promise<{ text: string; truncated: boolean }> {
  const flags = ["--no-ext-diff", "--no-textconv", "--no-color", "-M"];
  let r: Run;
  if (STASH.test(ref))
    r = await git(cwd, ["stash", "show", ...flags, "--include-untracked", "--stat", "--patch", ref], MAX_SHOW);
  else if (SHA.test(ref))
    r = await git(
      cwd,
      ["show", ...flags, "--stat", "--patch", "--format=%H%nAuthor: %an <%ae>%nDate: %aD%n%n%B", ref, "--"],
      MAX_SHOW,
    );
  else throw new GitError("err.gitRef", { ref });
  if (r.code !== 0) throw failed(r);
  return { text: r.out, truncated: !!r.cut };
}

function failed(r: Run): GitError {
  // The end says why; long output (a hook's log) keeps only its last part.
  const said = (r.err.trim() || r.out.trim() || `git exited with ${r.code}`).slice(-2000);
  return new GitError("err.gitFailed", { message: said });
}

async function run(cwd: string, args: string[], timeout = LOCAL): Promise<Run> {
  const r = await git(cwd, args, 8_000_000, timeout);
  if (r.missing) throw new GitError("err.gitMissing");
  if (r.code !== 0) throw failed(r);
  return r;
}

/** Changes that rewrite files on disk: refused while a CLI may be writing the same files. */
const TOUCHES_FILES = new Set<GitOp["op"]>([
  "discard",
  "switch",
  "merge",
  "abortMerge",
  "pull",
  "stash",
  "stashApply",
  "stashPop",
  "revert",
]);

/** A new branch name: git's own rule, and never one that reads as an option. */
async function newName(cwd: string, name: unknown): Promise<string> {
  const n = typeof name === "string" ? name.trim() : "";
  if (!n || n.startsWith("-") || n.length > 200 || (await git(cwd, ["check-ref-format", "--branch", n])).code !== 0)
    throw new GitError("err.gitName", { name: n });
  return n;
}

const text = (v: unknown, max = 20_000) => (typeof v === "string" ? v.slice(0, max) : "");

/** Reads an action from the request body: anything it does not know is refused. */
export function parseOp(b: any): GitOp {
  const op = b?.op;
  const paths = Array.isArray(b?.paths) ? b.paths.filter((p: unknown): p is string => typeof p === "string") : [];
  switch (op) {
    case "init":
    case "stageAll":
    case "unstageAll":
    case "abortMerge":
    case "fetch":
    case "pull":
    case "push":
      return { op };
    case "stage":
    case "unstage":
    case "discard":
      if (!paths.length) throw new GitError("err.gitPath", { path: "" });
      return { op, paths };
    case "commit":
      return { op, message: text(b.message), amend: b.amend === true, all: b.all === true };
    case "switch":
    case "merge":
      return { op, branch: text(b.branch, 300) };
    case "branch":
      return {
        op,
        name: text(b.name, 300),
        from: b.from === undefined ? undefined : text(b.from, 300),
        switch: b.switch === true,
      };
    case "deleteBranch":
      return { op, branch: text(b.branch, 300), force: b.force === true };
    case "renameBranch":
      return { op, branch: text(b.branch, 300), name: text(b.name, 300) };
    case "stash":
      return { op, message: text(b.message, 500) };
    case "stashApply":
    case "stashPop":
    case "stashDrop":
      return { op, ref: text(b.ref, 50) };
    case "revert":
      return { op, sha: text(b.sha, 50) };
  }
  throw new GitError("err.gitOp", { op: String(op) });
}

/**
 * Runs one action in the workspace folder. Names, refs and paths must be ones the repository has now (a path: one
 * `git status` lists), so nothing a request makes up reaches git as an option or a pathspec. `busy`: a CLI is running.
 */
export async function runOp(cwd: string, op: GitOp, busy: boolean): Promise<void> {
  if (busy && TOUCHES_FILES.has(op.op)) throw new GitError("err.gitBusy");
  if (op.op === "init") {
    await run(cwd, ["init", "-q"]);
    return;
  }
  const o = await overview(cwd);
  if (o.state === "nogit") throw new GitError("err.gitMissing");
  if (o.state === "norepo") throw new GitError("err.gitNoRepo");
  const local = (name: string) => o.branches.find((b) => !b.remote && b.name === name);
  const anyBranch = (name: string) => {
    const b = o.branches.find((x) => x.name === name);
    if (!b) throw new GitError("err.gitBranch", { name });
    return b;
  };
  // Pathspec magic such as ":(top)" off: a path is only ever that path.
  const lit = ["--literal-pathspecs"];

  switch (op.op) {
    case "stage":
    case "unstage":
    case "discard": {
      const { files } = await current(cwd);
      const picked = op.paths.map((p) => {
        const f = files.filter((x) => x.path === p);
        if (!f.length) throw new GitError("err.gitPath", { path: p });
        return f;
      });
      if (op.op === "stage") {
        for (const part of chunks(op.paths)) await run(cwd, [...lit, "add", "-A", "--", ...part]);
        return;
      }
      if (op.op === "unstage") {
        // A rename is undone by naming both of its paths.
        const all = [...new Set(picked.flat().flatMap((f) => (f.from ? [f.from, f.path] : [f.path])))];
        for (const part of chunks(all))
          // Before the first commit there is no HEAD to restore from: take the files out of the index instead.
          await run(
            cwd,
            o.head
              ? [...lit, "restore", "--staged", "--", ...part]
              : [...lit, "rm", "--cached", "-r", "-q", "--", ...part],
          );
        return;
      }
      for (const f of picked.flat()) {
        if (f.kind === "untracked") await run(cwd, [...lit, "clean", "-f", "-q", "--", f.path]);
        else if (f.kind === "added" || !o.head) await run(cwd, [...lit, "rm", "-f", "-q", "--", f.path]);
        else if (f.from) {
          await run(cwd, [...lit, "restore", "--source=HEAD", "--staged", "--worktree", "--", f.from]);
          await run(cwd, [...lit, "rm", "-f", "-q", "--ignore-unmatch", "--", f.path]);
        } else await run(cwd, [...lit, "restore", "--source=HEAD", "--staged", "--worktree", "--", f.path]);
      }
      return;
    }
    case "stageAll":
      await run(cwd, [...lit, "add", "-A", "--", "."]);
      return;
    case "unstageAll":
      await run(cwd, [...lit, "reset", "-q", "--", "."]);
      return;
    case "commit": {
      const message = op.message.trim();
      if (!message && !op.amend) throw new GitError("err.gitMessage");
      if (op.all) await run(cwd, [...lit, "add", "-A", "--", "."]);
      await run(cwd, [
        "commit",
        "-q",
        ...(op.amend ? ["--amend"] : []),
        ...(message ? ["-m", message] : ["--no-edit"]),
      ]);
      return;
    }
    case "switch": {
      const b = anyBranch(op.branch);
      if (b.current) return;
      if (!b.remote) {
        await run(cwd, ["switch", "-q", b.name]);
        return;
      }
      // A remote branch: its local copy, made to follow it the first time.
      const remote = o.remotes.find((r) => b.name.startsWith(`${r}/`));
      const name = remote ? b.name.slice(remote.length + 1) : b.name;
      if (local(name)) await run(cwd, ["switch", "-q", name]);
      else await run(cwd, ["switch", "-q", "-c", await newName(cwd, name), "--track", b.name]);
      return;
    }
    case "branch": {
      const name = await newName(cwd, op.name);
      if (local(name)) throw new GitError("err.gitExists", { name });
      const from = op.from ? (SHA.test(op.from) ? op.from : anyBranch(op.from).name) : undefined;
      await run(
        cwd,
        op.switch ? ["switch", "-q", "-c", name, ...(from ? [from] : [])] : ["branch", name, ...(from ? [from] : [])],
      );
      return;
    }
    case "deleteBranch": {
      const b = local(op.branch);
      if (!b) throw new GitError("err.gitBranch", { name: op.branch });
      if (b.current) throw new GitError("err.gitCurrent");
      await run(cwd, ["branch", op.force ? "-D" : "-d", b.name]);
      return;
    }
    case "renameBranch": {
      const b = local(op.branch);
      if (!b) throw new GitError("err.gitBranch", { name: op.branch });
      const name = await newName(cwd, op.name);
      if (local(name)) throw new GitError("err.gitExists", { name });
      await run(cwd, ["branch", "-m", b.name, name]);
      return;
    }
    case "merge": {
      const b = anyBranch(op.branch);
      if (b.current) throw new GitError("err.gitCurrent");
      await run(cwd, ["merge", "--no-edit", b.name]);
      return;
    }
    case "abortMerge":
      await run(cwd, ["merge", "--abort"]);
      return;
    case "fetch":
      if (!o.remotes.length) throw new GitError("err.gitNoRemote");
      await run(cwd, ["fetch", "--all", "--prune"], NET);
      return;
    case "pull":
      if (!o.upstream) throw new GitError("err.gitNoUpstream");
      await run(cwd, ["pull", "--no-edit"], NET);
      return;
    case "push": {
      if (!o.branch) throw new GitError("err.gitDetached");
      if (o.upstream) {
        await run(cwd, ["push"], NET);
        return;
      }
      // First push of this branch: to origin (or the only remote), and follow it from now on.
      const remote = o.remotes.includes("origin") ? "origin" : o.remotes[0];
      if (!remote) throw new GitError("err.gitNoRemote");
      await run(cwd, ["push", "-u", remote, o.branch], NET);
      return;
    }
    case "stash":
      await run(cwd, [
        "stash",
        "push",
        "--include-untracked",
        ...(op.message?.trim() ? ["-m", op.message.trim()] : []),
      ]);
      return;
    case "stashApply":
    case "stashPop":
    case "stashDrop": {
      if (!o.stashes.some((s) => s.ref === op.ref)) throw new GitError("err.gitRef", { ref: op.ref });
      await run(cwd, ["stash", op.op === "stashApply" ? "apply" : op.op === "stashPop" ? "pop" : "drop", "-q", op.ref]);
      return;
    }
    case "revert":
      if (!SHA.test(op.sha)) throw new GitError("err.gitRef", { ref: op.sha });
      await run(cwd, ["revert", "--no-edit", op.sha]);
      return;
  }
}
