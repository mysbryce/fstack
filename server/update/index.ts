// Updating fstack from its GitHub releases: ask for the newest release, move this clone to its tag, restart.
import { readFileSync, realpathSync } from "node:fs";
import path from "node:path";
import { translate, type Locale } from "../../shared/i18n.ts";
import type { UpdateInfo, UpdatePhase } from "../../shared/types.ts";
import { git } from "../folder/changes.ts";
import { runtimes, save } from "../runtime/state.ts";
import { HttpError } from "../validate.ts";
import { isNewer, parseRelease, refusal, RELEASES_URL, tail, type Release, type TreeState } from "./rules.ts";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
/** The version this process started with: after an update it is the old one until the restart. */
const CURRENT: string = JSON.parse(readFileSync(path.join(ROOT, "package.json"), "utf8")).version;
const CACHE_MS = 3_600_000;

let cached: { at: number; release: Release | null } | null = null;
let asking: Promise<Release | null> | null = null;
let phase: UpdatePhase | null = null;

async function ask(): Promise<Release | null> {
  try {
    // FSTACK_RELEASES_URL replaces GitHub's address, for tests only.
    const res = await fetch(process.env.FSTACK_RELEASES_URL || RELEASES_URL, {
      headers: { accept: "application/vnd.github+json", "user-agent": "fstack" },
      signal: AbortSignal.timeout(10_000),
    });
    if (res.status === 404) return null; // no release yet
    if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
    return parseRelease(await res.json());
  } catch (err) {
    console.error(`fstack: update check failed: ${(err as Error).message}`);
    return null;
  }
}

/** The newest release, asked for at most once an hour. A failed check is kept like an answer, so it is not retried. */
function latest(): Promise<Release | null> {
  if (cached && Date.now() - cached.at < CACHE_MS) return Promise.resolve(cached.release);
  asking ??= ask()
    .then((release) => (cached = { at: Date.now(), release }).release)
    .finally(() => (asking = null));
  return asking;
}

const sameDir = (a: string, b: string) =>
  process.platform === "win32"
    ? path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase()
    : path.resolve(a) === path.resolve(b);

async function treeState(tag: string): Promise<TreeState> {
  const busy = [...runtimes.values()].some((r) => r.sessions.some((s) => s.status === "running"));
  const top = await git(ROOT, ["rev-parse", "--show-toplevel"]);
  // A copy unpacked inside someone else's repository has a top of its own that is not this folder.
  const origin = top.code === 0 ? await git(ROOT, ["remote", "get-url", "origin"]) : top;
  if (top.code !== 0 || origin.code !== 0 || !sameDir(top.out.trim(), realpathSync(ROOT)))
    return { clone: false, dirty: false, ancestor: null, busy };
  const status = await git(ROOT, ["status", "--porcelain"]);
  const ancestor = await git(ROOT, ["merge-base", "--is-ancestor", "HEAD", `refs/tags/${tag}`]);
  return {
    clone: true,
    dirty: status.code !== 0 || status.out.trim() !== "",
    // 1 means no; any other failure means the tag is not here yet.
    ancestor: ancestor.code === 0 ? true : ancestor.code === 1 ? false : null,
    busy,
  };
}

export async function updateInfo(locale: Locale): Promise<UpdateInfo> {
  const release = await latest();
  const available = !!release && isNewer(release.version, CURRENT);
  const info: UpdateInfo = {
    current: CURRENT,
    latest: release?.version ?? null,
    available,
    notes: release?.notes ?? "",
    url: release?.url ?? "",
    canUpdate: false,
    reason: "",
    phase,
  };
  // While it runs, the checks would only find the update's own changes.
  if (!release || !available || phase) return info;
  const why = refusal(await treeState(release.tag));
  return { ...info, canUpdate: !why, reason: why ? translate(locale, why) : "" };
}

class StepError extends Error {
  step: string;
  constructor(step: string, message: string) {
    super(message);
    this.step = step;
  }
}

async function runGit(args: string[], timeout: number) {
  const r = await git(ROOT, args, 1_000_000, timeout);
  if (r.code !== 0)
    throw new StepError(`git ${args[0]}`, tail(r.err || r.out || (r.missing ? "git is not installed" : "")));
}

/** `bun install` with the bun that runs this server. */
async function bunInstall() {
  const child = Bun.spawn([process.execPath, "install"], {
    cwd: ROOT,
    stdin: "ignore",
    stdout: "pipe",
    stderr: "pipe",
    windowsHide: true,
  });
  const timer = setTimeout(() => child.kill(), 600_000);
  const [code, out, err] = await Promise.all([
    child.exited,
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ]);
  clearTimeout(timer);
  if (code !== 0) throw new StepError("bun install", tail(err || out));
}

/** Back to the commit the update started from. The tree was clean, so a hard reset loses nothing. */
async function rollback(old: string, failed: StepError) {
  try {
    await runGit(["reset", "--hard", old], 60_000);
    await runGit(["submodule", "update", "--init", "--recursive"], 600_000);
    // A bun install that died halfway leaves node_modules between two versions.
    if (failed.step === "bun install") await bunInstall().catch(() => {});
  } catch (err) {
    return (err as Error).message;
  }
}

/** Moves this clone to the newest release and, once that works, restarts the server. Returns when the restart is set. */
export async function applyUpdate(): Promise<{ version: string }> {
  if (phase) throw new HttpError(409, "err.updateRunning");
  phase = "fetch";
  try {
    const release = await latest();
    if (!release || !isNewer(release.version, CURRENT)) throw new HttpError(409, "err.updateNone");
    const check = async () => {
      const why = refusal(await treeState(release.tag));
      if (why) throw new HttpError(409, why);
    };
    await check();
    try {
      await runGit(["fetch", "--tags", "origin"], 120_000);
      if ((await git(ROOT, ["rev-parse", "-q", "--verify", `refs/tags/${release.tag}^{commit}`])).code !== 0)
        throw new StepError("git fetch", `origin has no tag ${release.tag}`);
    } catch (err) {
      if (err instanceof StepError)
        throw new HttpError(500, "err.updateFailed", { step: err.step, message: err.message });
      throw err;
    }
    // The tag is only here now: whether HEAD is behind it could not be known before.
    await check();

    const old = (await git(ROOT, ["rev-parse", "HEAD"])).out.trim();
    const branch = (await git(ROOT, ["symbolic-ref", "-q", "--short", "HEAD"])).out.trim();
    const ref = `refs/tags/${release.tag}`;
    try {
      phase = "merge";
      await runGit(branch ? ["merge", "--ff-only", ref] : ["checkout", "--detach", ref], 120_000);
      phase = "submodules";
      await runGit(["submodule", "update", "--init", "--recursive"], 600_000);
      phase = "install";
      await bunInstall();
    } catch (cause) {
      const err = cause instanceof StepError ? cause : new StepError("update", (cause as Error).message);
      const stuck = await rollback(old, err);
      throw stuck
        ? new HttpError(500, "err.updateStuck", { step: err.step, message: err.message, back: stuck, sha: old })
        : new HttpError(500, "err.updateRolledBack", { step: err.step, message: err.message });
    }
    phase = "restart";
    // After the response: the page is waiting for it.
    setTimeout(restart, 300);
    return { version: release.version };
  } catch (err) {
    if (phase !== "restart") phase = null;
    throw err;
  }
}

/** Saves, starts this same server again, and exits. The new one waits for the port, which main.ts retries for 15 s. */
export function restart(): never {
  for (const rt of runtimes.values()) save(rt, true);
  const child = Bun.spawn([process.execPath, ...process.execArgv, ...process.argv.slice(1)], {
    cwd: process.cwd(),
    env: process.env,
    stdin: "ignore",
    stdout: "inherit",
    stderr: "inherit",
    detached: true,
    windowsHide: true,
  });
  child.unref();
  process.exit(0);
}
