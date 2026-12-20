// Updates the real fstack.exe from one local release to the next, with no window: the old program, as `fstack update
// --apply`, asks a stand-in releases server on 127.0.0.1 (FSTACK_RELEASES_URL), downloads, checks the SHA-256, swaps
// its files and starts the new program, which says its version. Also: a bad checksum, a swap that fails and goes back,
// and the old files that the next start deletes.
//   bun desktop/tools/update-e2e.ts <old folder> <new folder> <new version>
// Each folder is what `release.ps1 -Out <folder>` wrote: fstack-windows-x64.zip and its .sha256. See guide.md, "Cutting a
// release", for how two versions are built.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [oldDir, newDir, newVersion] = process.argv.slice(2);
if (!oldDir || !newDir || !newVersion) {
  console.error("usage: bun desktop/tools/update-e2e.ts <old folder> <new folder> <new version>");
  process.exit(2);
}
const ZIP = "fstack-windows-x64.zip";
const FILES = ["fstack.exe", "fgraph.exe"];
const scratch = mkdtempSync(join(tmpdir(), "fstack-update-e2e-"));

let failures = 0;
function check(name: string, ok: boolean, detail = "") {
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : `\n       ${detail}`}`);
  if (!ok) failures++;
}

const sha = (file: string) => new Bun.CryptoHasher("sha256").update(readFileSync(file)).digest("hex");
const sums = (dir: string) => FILES.map((f) => sha(join(dir, f)));

/** A hidden PowerShell. */
function powershell(script: string) {
  return Bun.spawn(["powershell", "-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script], {
    stdout: "pipe",
    stderr: "pipe",
    stdin: "ignore",
    windowsHide: true,
  });
}

async function unzip(zip: string, to: string) {
  const p = powershell(`Expand-Archive -LiteralPath '${zip}' -DestinationPath '${to}' -Force`);
  if ((await p.exited) !== 0) throw new Error(`could not unpack ${zip}: ${await new Response(p.stderr).text()}`);
}

// What the stand-in serves: the new release, unless a scenario changes it.
const mode = { status: 200, badSum: false, foreign: false };
const seen: string[] = [];
const agents = new Set<string>();
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  fetch(req) {
    const { pathname, origin } = new URL(req.url);
    seen.push(pathname);
    agents.add(req.headers.get("user-agent") ?? "");
    const base = mode.foreign ? "http://127.0.0.2:9" : origin;
    if (pathname === "/latest") {
      if (mode.status !== 200) return new Response("", { status: mode.status });
      return Response.json({
        tag_name: `v${newVersion}`,
        body: "Notes of the new release",
        html_url: `https://github.com/mysbryce/fstack/releases/tag/v${newVersion}`,
        assets: [ZIP, `${ZIP}.sha256`].map((name) => ({ name, browser_download_url: `${base}/dl/${name}` })),
      });
    }
    const name = pathname.replace("/dl/", "");
    if (pathname.startsWith("/dl/") && [ZIP, `${ZIP}.sha256`].includes(name)) {
      if (mode.badSum && name.endsWith(".sha256")) return new Response(`${"0".repeat(64)}  ${ZIP}\n`);
      return new Response(Bun.file(join(newDir, name)));
    }
    return new Response("", { status: 404 });
  },
});
if (server.port === 4317) throw new Error("the stand-in landed on fstack's port");
const releases = `http://127.0.0.1:${server.port}/latest`;

/** A copy of the old release's files, as a user has them unpacked. */
async function install(name: string) {
  const dir = join(scratch, name);
  await unzip(join(oldDir, ZIP), dir);
  return dir;
}

async function fstack(dir: string, args: string[], env: Record<string, string> = {}) {
  const p = Bun.spawn([join(dir, "fstack.exe"), ...args], {
    env: { ...process.env, FSTACK_DATA: join(scratch, "data"), FSTACK_RELEASES_URL: releases, ...env },
    stdout: "pipe",
    stderr: "pipe",
    stdin: "ignore",
    windowsHide: true,
  });
  // The restarted program shares these pipes, so they close when it ends too.
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
  return { code: await p.exited, out, err };
}

const lines = (text: string) => text.split(/\r?\n/).filter(Boolean);
/** The JSON lines `update --check` printed, in order. */
const infos = (text: string) =>
  lines(text)
    .filter((l) => l.startsWith("{"))
    .map((l) => JSON.parse(l));

async function until(ok: () => boolean, ms = 15_000) {
  for (const start = Date.now(); Date.now() - start < ms;) {
    if (ok()) return true;
    await Bun.sleep(100);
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
      `$f = [IO.File]::Open('${join(dir, "fgraph.exe")}', 'Open', 'Read', 'Read'); 'locked'; Start-Sleep -Seconds 60`,
    );
    const reader = holder.stdout.getReader();
    check("fgraph.exe is held open", new TextDecoder().decode((await reader.read()).value).includes("locked"));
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
    holder.kill();
    await holder.exited;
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
  const running = powershell(`@(Get-Process | Where-Object { $_.Path -like '${scratch}*' }).Count`);
  check("no program from the test is still running", (await new Response(running.stdout).text()).trim() === "0");
} finally {
  await server.stop(true);
  try {
    rmSync(scratch, { recursive: true, force: true });
  } catch {
    console.log(`left ${scratch}`);
  }
}
console.log(failures ? `${failures} failed` : "all passed");
process.exit(failures ? 1 : 0);
