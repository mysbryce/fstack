// Updates the real fstack.exe from one local release to the next, with no window: the old program, as `fstack update
// --apply`, asks a stand-in releases server on 127.0.0.1 (FSTACK_RELEASES_URL), downloads, checks the SHA-256, swaps
// its files and starts the new program, which says its version. Also: a bad checksum, a swap that fails and goes back,
// and the old files that the next start deletes.
//   node desktop/tools/update-e2e.ts <old folder> <new folder> <new version>
// Each folder is what `release.ps1 -Out <folder>` wrote: fstack-windows-x64.zip and its .sha256. See guide.md, "Cutting a
// release", for how two versions are built.
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ZIP, check, finish, powershell, releases, sha, start, unzip } from "./update-standin.ts";

const [oldDir, newDir, newVersion] = process.argv.slice(2);
if (!oldDir || !newDir || !newVersion) {
  console.error("usage: node desktop/tools/update-e2e.ts <old folder> <new folder> <new version>");
  process.exit(2);
}
const FILES = ["fstack.exe", "fgraph.exe"];
const scratch = mkdtempSync(join(tmpdir(), "fstack-update-e2e-"));

const sums = (dir: string) => FILES.map((f) => sha(join(dir, f)));

const { url, mode, seen, agents, stop } = await releases(newDir, newVersion, "Notes of the new release");

/** A copy of the old release's files, as a user has them unpacked. */
async function install(name: string) {
  const dir = join(scratch, name);
  await unzip(join(oldDir, ZIP), dir);
  return dir;
}

/** Runs the program to its end. A restarted one shares its pipes, so they close when that ends too. */
const fstack = (dir: string, args: string[], env: Record<string, string> = {}) =>
  start(join(dir, "fstack.exe"), args, {
    ...process.env,
    FSTACK_DATA: join(scratch, "data"),
    FSTACK_RELEASES_URL: url,
    ...env,
  }).done;

const lines = (text: string) => text.split(/\r?\n/).filter(Boolean);
/** The JSON lines `update --check` printed, in order. */
const infos = (text: string) =>
  lines(text)
    .filter((l) => l.startsWith("{"))
    .map((l) => JSON.parse(l));

async function until(ok: () => boolean, ms = 15_000) {
  for (const start = Date.now(); Date.now() - start < ms;) {
    if (ok()) return true;
    await new Promise((r) => setTimeout(r, 100));
  }
  return false;
}

const left = (dir: string) =>
  [...FILES.map((f) => `${f}.old`), "fstack-update"].filter((f) => existsSync(join(dir, f)));

try {
  const newApp = join(scratch, "new");
  await unzip(join(newDir, ZIP), newApp);
  const [oldFstack, oldFgraph] = sums(await install("probe"));
  const [newFstack, newFgraph] = sums(newApp);
  check("the two releases differ", oldFstack !== newFstack && oldFgraph !== newFgraph);

  // The notice's data.
  {
    const dir = await install("check");
    const r = await fstack(dir, ["update", "--check"]);
    const info = infos(r.out)[0];
    check(
      "the old program sees the new release and can update",
      r.code === 0 &&
        info?.latest === newVersion &&
        info.available &&
        info.canUpdate &&
        info.reason === "" &&
        info.phase === null,
      JSON.stringify(r),
    );
    check(
      "it says who it is and no more",
      [...agents].every((a) => a === "fstack"),
      [...agents].join(", "),
    );
    const oldVersion = info.current;
    check("its version is not the new one", oldVersion !== newVersion, oldVersion);
    mode.foreign = true;
    const foreign = infos((await fstack(dir, ["update", "--check"])).out)[0];
    check(
      "files listed on another host are not offered",
      foreign.available && !foreign.canUpdate && foreign.reason.includes("no download"),
      JSON.stringify(foreign),
    );
    mode.foreign = false;
  }

  // The whole update, and the program that comes back.
  {
    const dir = await install("apply");
    const before = sums(dir);
    seen.length = 0;
    // Watches for the files a swap leaves aside, which the new program deletes a moment after it starts.
    let saw = { old: false, stage: false };
    const watch = setInterval(() => {
      saw = {
        old: saw.old || existsSync(join(dir, "fstack.exe.old")),
        stage: saw.stage || existsSync(join(dir, "fstack-update")),
      };
    }, 2);
    const r = await fstack(dir, ["update", "--apply"]);
    clearInterval(watch);
    check(
      "the download went to fstack-update/ and the running program was renamed to fstack.exe.old",
      saw.old && saw.stage,
      JSON.stringify(saw),
    );
    const back = infos(r.out)[0];
    check(
      "apply downloads the zip and its checksum",
      seen.includes(`/dl/${ZIP}`) && seen.includes(`/dl/${ZIP}.sha256`),
      seen.join(" "),
    );
    check(
      "apply says what it installed",
      r.code === 0 && r.out.includes(`updated to ${newVersion}`),
      JSON.stringify(r),
    );
    check(
      "the program that comes back is the new version",
      back?.current === newVersion && back.available === false,
      JSON.stringify(r),
    );
    const now = sums(dir);
    check(
      "both files are the new release's",
      now[0] === newFstack && now[1] === newFgraph && now[0] !== before[0],
      `${now.join()} vs ${newFstack},${newFgraph}`,
    );
    // The new program deleted the old files at its start, once the old one had exited.
    check("the .old files and the stage are gone", await until(() => left(dir).length === 0), left(dir).join(", "));
    const again = infos((await fstack(dir, ["update", "--check"])).out)[0];
    check(
      "it keeps running as the new version, with nothing to update to",
      again.current === newVersion && !again.available,
      JSON.stringify(again),
    );
  }

  // What the next start deletes.
  {
    const dir = await install("stale");
    for (const f of FILES) writeFileSync(join(dir, `${f}.old`), "left by an update");
    mkdirSync(join(dir, "fstack-update"));
    writeFileSync(join(dir, "fstack-update", "download.zip"), "half a download");
    await fstack(dir, ["update", "--check"]);
    check(
      "the next start deletes the .old files and a stage left behind",
      left(dir).length === 0,
      left(dir).join(", "),
    );
    check("and leaves the program as it is", sums(dir).join() === [oldFstack, oldFgraph].join());
  }

  // A download that is not what the release published.
  {
    const dir = await install("badsum");
    mode.badSum = true;
    seen.length = 0;
    const r = await fstack(dir, ["update", "--apply"]);
    mode.badSum = false;
    check("a bad checksum is refused", r.code === 1 && r.err.includes("err.updateChecksum"), JSON.stringify(r));
    check("after the zip was downloaded", seen.includes(`/dl/${ZIP}`));
    check(
      "and nothing changed",
      sums(dir).join() === [oldFstack, oldFgraph].join() && left(dir).length === 0,
      left(dir).join(", "),
    );
    const info = infos((await fstack(dir, ["update", "--check"])).out)[0];
    check(
      "the program still runs, as the old version, and can try again",
      info.current !== newVersion && info.canUpdate,
      JSON.stringify(info),
    );
  }

  // A file that cannot be moved aside: the second one, after the first has been.
  {
    const dir = await install("locked");
    // A handle that denies delete and rename, as a scanner has: the same as a failed step of the swap.
    const holder = powershell(
      "-Command",
      `$f = [IO.File]::Open('${join(dir, "fgraph.exe")}', 'Open', 'Read', 'Read'); 'locked'; Start-Sleep -Seconds 60`,
    );
    const said = await new Promise((r) => holder.child.stdout.once("data", r));
    check("fgraph.exe is held open", String(said).includes("locked"));
    const r = await fstack(dir, ["update", "--apply"]);
    check(
      "a swap that fails is rolled back and says so",
      r.code === 1 && r.err.includes("err.updateRolledBack"),
      JSON.stringify(r),
    );
    check("every file is the old one again", sums(dir).join() === [oldFstack, oldFgraph].join(), sums(dir).join());
    check("with no .old file or stage left", left(dir).length === 0, left(dir).join(", "));
    const info = infos((await fstack(dir, ["update", "--check"])).out)[0];
    check("the old program still runs", info.current !== newVersion, JSON.stringify(info));
    holder.child.kill();
    await holder.done;
    const retry = await fstack(dir, ["update", "--apply"]);
    check(
      "and the update works once nothing holds the file",
      retry.code === 0 && infos(retry.out)[0]?.current === newVersion,
      JSON.stringify(retry),
    );
    check("with the new files", await until(() => sums(dir).join() === [newFstack, newFgraph].join()));
    await until(() => left(dir).length === 0);
  }

  // A check that finds nothing or fails is quiet.
  {
    const dir = await install("quiet");
    mode.status = 404;
    const none = await fstack(dir, ["update", "--check"]);
    check(
      "no release yet: no notice and no message",
      infos(none.out)[0]?.available === false && none.err === "",
      JSON.stringify(none),
    );
    mode.status = 500;
    const broken = await fstack(dir, ["update", "--check"]);
    check(
      "a failed check: no notice, one line in the log",
      infos(broken.out)[0]?.available === false && lines(broken.err).length === 1,
      JSON.stringify(broken),
    );
    mode.status = 200;
    const down = await fstack(dir, ["update", "--check"], { FSTACK_RELEASES_URL: "http://127.0.0.1:1/latest" });
    check(
      "a server that is not there: the same",
      infos(down.out)[0]?.available === false && lines(down.err).length === 1,
      JSON.stringify(down),
    );
  }
  // Nothing was left running: a window would have needed a process.
  const running = powershell("-Command", `@(Get-Process | Where-Object { $_.Path -like '${scratch}*' }).Count`);
  check("no program from the test is still running", (await running.done).out.trim() === "0");
} finally {
  stop();
  try {
    rmSync(scratch, { recursive: true, force: true });
  } catch {
    console.log(`left ${scratch}`);
  }
}
finish();
