// Updates the real fstack window from one local release to the next, on a hidden desktop: the old program asks a
// stand-in releases server on 127.0.0.1 (FSTACK_RELEASES_URL, never api.github.com), shows the notice, and update-gui.ps1
// presses Update; the program downloads, checks and swaps its files, ends, and the new program opens its window.
//   node desktop/tools/update-gui-e2e.ts <old folder> <new folder> <new version>
// Each folder is what `release.ps1 -Out <folder>` wrote. See guide.md, "Cutting a release", for how two versions are built.
// The refusal while the team works is not here: it needs a running session, and the app's tests drive that on stand-in CLIs.
import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ZIP, check, finish, powershell, releases, sha, unzip } from "./update-standin.ts";

const [oldDir, newDir, newVersion] = process.argv.slice(2);
if (!oldDir || !newDir || !newVersion) {
  console.error("usage: node desktop/tools/update-gui-e2e.ts <old folder> <new folder> <new version>");
  process.exit(2);
}
const scratch = mkdtempSync(join(tmpdir(), "fstack-update-gui-"));
const { url, seen, stop } = await releases(newDir, newVersion, "## What's new\n\n- Notes of the new release");

try {
  // The old release as a user has it unpacked, and a data folder in the dark theme, which the script looks for.
  const app = join(scratch, "app");
  await unzip(join(oldDir, ZIP), app);
  const data = join(scratch, "data");
  mkdirSync(data);
  writeFileSync(join(data, "prefs.json"), JSON.stringify({ theme: "dark", locale: "en", updates: true }));
  const before = sha(join(app, "fstack.exe"));
  const fresh = join(scratch, "new");
  await unzip(join(newDir, ZIP), fresh);

  const out = join(scratch, "shots");
  const { out: text, err } = await powershell(
    "-File",
    join(import.meta.dirname, "update-gui.ps1"),
    "-Exe",
    join(app, "fstack.exe"),
    "-Data",
    data,
    "-Releases",
    url,
    "-Out",
    out,
  ).done;
  const got = Object.fromEntries(
    text
      .split(/\r?\n/)
      .map((l) => l.split("="))
      .filter((p) => p.length === 2),
  );
  console.log(text.trim());
  if (err.trim()) console.log(err.trim());

  const now = sha(join(app, "fstack.exe"));
  check("the window opens", got.window === "True");
  check("the notice shows its button", got.bar === "True", "no light block in the top rows");
  check("the old program ends once it has swapped its files", got.first_exited === "True");
  check(
    "a new program opens its window on the same desktop",
    got.restarted === "True" && got.new_pid_differs === "True",
  );
  check("the new window shows no notice: it is the newest release", got.bar_after === "False");
  check("fstack.exe is the new release's, not the old one", now === sha(join(fresh, "fstack.exe")) && now !== before);
  // The renamed files stay until the new program starts, which deletes them with fstack-update/ (guide.md, "Updating the desktop app").
  check(
    "the new program cleaned up the old files at its start",
    !existsSync(join(app, "fstack.exe.old")) && !existsSync(join(app, "fstack-update")),
  );
  check(
    "it asked the stand-in for the release, then the zip and its sum",
    seen.includes("/latest") && seen.includes(`/dl/${ZIP}`) && seen.includes(`/dl/${ZIP}.sha256`),
    seen.join(" "),
  );
  const keep = process.env.FSTACK_E2E_SHOTS;
  if (keep && existsSync(out)) cpSync(out, keep, { recursive: true });
} finally {
  stop();
  await new Promise((r) => setTimeout(r, 500));
  rmSync(scratch, { recursive: true, force: true });
}
finish();
