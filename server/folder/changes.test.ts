import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "bun:test";
import { chunks, fileDiff, inside, listChanges, takeBaseline, track, type Owners } from "./changes.ts";

test("changes: kinds, baseline, diffs and refused paths", async () => {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-git-"));
  const git = (...a: string[]) =>
    execFileSync("git", ["-c", "user.email=t@t", "-c", "user.name=t", ...a], {
      cwd: dir,
    });
  try {
    git("init", "-q");
    for (const f of ["keep.txt", "edit.txt", "gone.txt", "old.txt"])
      writeFileSync(path.join(dir, f), `${f}\n`.repeat(20));
    git("add", ".");
    git("commit", "-qm", "init");
    writeFileSync(path.join(dir, "keep.txt"), "changed before the team\n");
    const baseline = await takeBaseline(dir);

    // api's turn: these changes happen while it runs.
    let owners: Owners = await track(dir, baseline, {}, []);
    writeFileSync(path.join(dir, "edit.txt"), "team edit\n");
    rmSync(path.join(dir, "gone.txt"));
    git("mv", "old.txt", "new.txt");
    writeFileSync(path.join(dir, "fresh.bin"), Buffer.from([0, 1, 2, 0, 255]));
    owners = await track(dir, baseline, owners, ["api"]);
    // Nobody runs: the user edits.
    writeFileSync(path.join(dir, "mine.txt"), "by hand\n");
    owners = await track(dir, baseline, owners, []);
    // ui runs now and has touched a file since the last boundary.
    writeFileSync(path.join(dir, "ui.txt"), "ui\n");
    const who = () => ({ baseline, owners, running: ["ui"] });
    // Two callers while a read runs: the second gets a read that started after it asked.
    const [c, again] = await Promise.all([listChanges("ws", dir, who), listChanges("ws", dir, who)]);
    assert.ok(again.at >= c.at);
    assert.equal(c.state, "ok");
    const by = Object.fromEntries(c.files.map((f) => [f.path, f]));
    assert.equal(by["keep.txt"].by, undefined);
    assert.equal(by["edit.txt"].kind, "modified");
    assert.deepEqual(by["edit.txt"].by, ["api"]);
    assert.deepEqual(by["mine.txt"].by, []);
    assert.deepEqual(by["ui.txt"].by, ["ui"]);
    assert.equal(by["gone.txt"].kind, "deleted");
    assert.equal(by["new.txt"].kind, "renamed");
    assert.equal(by["new.txt"].from, "old.txt");
    assert.equal(by["fresh.bin"].kind, "untracked");

    assert.match((await fileDiff(dir, "edit.txt"))!.parts[0].text, /\+team edit/);
    // Staged, then undone in the working tree: both layers show, though HEAD and the file match.
    git("add", "edit.txt");
    writeFileSync(path.join(dir, "edit.txt"), "edit.txt\n".repeat(20));
    const layered = (await fileDiff(dir, "edit.txt"))!;
    assert.deepEqual(
      layered.parts.map((p) => p.layer),
      ["staged", "unstaged"],
    );
    assert.match(layered.parts[0].text, /\+team edit/);
    assert.match(layered.parts[1].text, /-team edit/);
    // A big Thai diff: cut at the byte limit, and marked as cut.
    writeFileSync(path.join(dir, "big.txt"), "ภาษาไทยยาวมาก\n".repeat(20_000));
    const big = (await fileDiff(dir, "big.txt"))!;
    assert.equal(big.truncated, true);
    assert.ok(Buffer.byteLength(big.parts[0].text) <= 300_000);
    assert.equal((await fileDiff(dir, "fresh.bin"))!.parts[0].binary, true);
    assert.equal(await fileDiff(dir, "../outside.txt"), null);
    assert.equal(await fileDiff(dir, "keep2.txt"), null);

    // A change only to the staged copy is still a change, and it is the running session's.
    const before = await track(dir, baseline, owners, []);
    writeFileSync(path.join(dir, "keep.txt"), "staged by a worker\n");
    git("add", "keep.txt");
    writeFileSync(path.join(dir, "keep.txt"), "changed before the team\n");
    const after = await track(dir, baseline, before, ["w"]);
    assert.deepEqual(after["keep.txt\0index"]?.by, ["w"]);
    // The working tree is as it was before the team: that side has no owner.
    assert.equal(after["keep.txt\0work"], undefined);
    // A staged deletion and a new untracked file under the same name: both show.
    git("rm", "-q", "-f", "--cached", "edit.txt");
    const twice = (await fileDiff(dir, "edit.txt"))!;
    assert.deepEqual(
      twice.parts.map((p) => p.layer),
      ["staged", "new"],
    );

    // A symbolic link is recorded by its target and never followed (skipped where links need extra rights).
    let linked = true;
    try {
      symlinkSync(path.join(dir, "..", "outside.txt"), path.join(dir, "out.lnk"));
    } catch {
      linked = false;
    }
    if (linked) {
      const t2 = await track(dir, baseline, {}, ["w"]);
      assert.deepEqual(t2["out.lnk\0work"]?.by, ["w"]);
      rmSync(path.join(dir, "out.lnk"));
    }

    renameSync(path.join(dir, ".git"), path.join(dir, "not-git"));
    assert.equal((await listChanges("ws", dir, who)).state, "norepo");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("changes: a rename only in the working tree keeps both names", async () => {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-rename-"));
  const git = (...a: string[]) =>
    execFileSync("git", ["-c", "user.email=t@t", "-c", "user.name=t", ...a], {
      cwd: dir,
      stdio: "pipe",
    });
  try {
    git("init", "-q");
    writeFileSync(path.join(dir, "old.txt"), "hello world\nline2\nline3\n");
    git("add", ".");
    git("commit", "-qm", "init");
    renameSync(path.join(dir, "old.txt"), path.join(dir, "new.txt"));
    git("add", "-N", "new.txt");
    const c = await listChanges("rename", dir, () => ({
      owners: {},
      running: [],
    }));
    assert.deepEqual(
      c.files.map((f) => [f.kind, f.path, f.from]),
      [["renamed", "new.txt", "old.txt"]],
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("changes: a link or junction on the way out of the folder is outside", () => {
  const top = mkdtempSync(path.join(tmpdir(), "fstack-inside-"));
  const dir = path.join(top, "ws");
  const out = path.join(top, "out");
  try {
    mkdirSync(dir);
    mkdirSync(out);
    writeFileSync(path.join(out, "x.txt"), "secret");
    symlinkSync(out, path.join(dir, "sub"), "junction");
    assert.equal(inside(dir, "a.txt"), true);
    assert.equal(inside(dir, "deep/new/a.txt"), false); // a folder that does not exist yet cannot be checked: refused
    assert.equal(inside(dir, "sub/x.txt"), false);
    assert.equal(inside(dir, "../out/x.txt"), false);
    // A folder whose name starts with two dots is inside.
    mkdirSync(path.join(dir, "..notes"));
    assert.equal(inside(dir, "..notes/todo.txt"), true);
  } finally {
    rmSync(top, { recursive: true, force: true });
  }
});

test("changes: many paths stay under the command-line limit", async () => {
  assert.deepEqual(chunks(["a", "b", "c"], 8), [["a", "b"], ["c"]]);
  assert.ok(
    chunks(Array.from({ length: 1000 }, (_, i) => `${"x".repeat(36)}${i}.txt`)).every(
      (c) => c.join("   ").length < 20_000,
    ),
  );
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-git-"));
  try {
    execFileSync("git", ["init", "-q"], { cwd: dir });
    for (let i = 0; i < 1000; i++)
      writeFileSync(path.join(dir, `${"untracked-file-name-padding-".padEnd(36, "x")}${i}.txt`), `${i}\n`);
    const baseline = await takeBaseline(dir);
    assert.equal(Object.keys(baseline).length, 1000);
    assert.ok(Object.values(baseline).every((h) => /^[0-9a-f]{40}:-$/.test(h)));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("changes: each status entry of a path is judged on its own side, staged mode included", async () => {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-git-"));
  const git = (...a: string[]) =>
    execFileSync("git", ["-c", "user.email=t@t", "-c", "user.name=t", ...a], {
      cwd: dir,
    });
  try {
    git("init", "-q");
    for (const f of ["a.txt", "b.txt"]) writeFileSync(path.join(dir, f), `${f}\n`);
    git("add", ".");
    git("commit", "-qm", "init");
    // Before the team: a's deletion is staged, b is edited.
    git("rm", "-q", "a.txt");
    writeFileSync(path.join(dir, "b.txt"), "edited before\n");
    const baseline = await takeBaseline(dir);
    let owners = await track(dir, baseline, {}, []);
    // w's turn: a comes back untracked, and only b's staged mode changes.
    writeFileSync(path.join(dir, "a.txt"), "back\n");
    git("update-index", "--chmod=+x", "b.txt");
    owners = await track(dir, baseline, owners, ["w"]);
    const { files } = await listChanges("sides", dir, () => ({
      baseline,
      owners,
      running: [],
    }));
    const by = (p: string, untracked: boolean) =>
      files.find((f) => f.path === p && (f.kind === "untracked") === untracked)?.by;
    assert.equal(by("a.txt", false), undefined);
    assert.deepEqual(by("a.txt", true), ["w"]);
    assert.deepEqual(by("b.txt", false), ["w"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("changes: a staged change from before stays before after a team edit is undone", async () => {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-git-"));
  const git = (...a: string[]) =>
    execFileSync("git", ["-c", "user.email=t@t", "-c", "user.name=t", ...a], {
      cwd: dir,
    });
  try {
    git("init", "-q");
    writeFileSync(path.join(dir, "s.txt"), "one\n");
    git("add", ".");
    git("commit", "-qm", "init");
    writeFileSync(path.join(dir, "s.txt"), "staged before\n");
    git("add", "s.txt");
    const baseline = await takeBaseline(dir);
    let owners = await track(dir, baseline, {}, []);
    writeFileSync(path.join(dir, "s.txt"), "api edit\n");
    owners = await track(dir, baseline, owners, ["api"]);
    git("checkout", "--", "s.txt");
    owners = await track(dir, baseline, owners, []);
    const { files } = await listChanges("undo", dir, () => ({
      baseline,
      owners,
      running: [],
    }));
    assert.equal(files.find((f) => f.path === "s.txt")?.by, undefined);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("changes: each side keeps its owner as entries come and go; odd file names are plain paths", async () => {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-git-"));
  const git = (...a: string[]) =>
    execFileSync("git", ["-c", "user.email=t@t", "-c", "user.name=t", ...a], {
      cwd: dir,
    });
  try {
    git("init", "-q");
    writeFileSync(path.join(dir, "s.txt"), "one\n");
    git("add", ".");
    git("commit", "-qm", "init");
    const baseline = await takeBaseline(dir);
    // The user stages a change while nobody runs, api edits the working copy, the user undoes that edit.
    writeFileSync(path.join(dir, "s.txt"), "user staged\n");
    git("add", "s.txt");
    let owners = await track(dir, baseline, {}, []);
    writeFileSync(path.join(dir, "s.txt"), "api edit\n");
    owners = await track(dir, baseline, owners, ["api"]);
    let files = (await listChanges("sides", dir, () => ({ baseline, owners, running: [] }))).files;
    assert.deepEqual(files.find((f) => f.path === "s.txt")?.by, ["api"]);
    git("checkout", "--", "s.txt");
    owners = await track(dir, baseline, owners, []);
    files = (await listChanges("sides", dir, () => ({ baseline, owners, running: [] }))).files;
    assert.deepEqual(files.find((f) => f.path === "s.txt")?.by, []);
    // A file named after an Object member is a file like any other.
    writeFileSync(path.join(dir, "constructor"), "x\n");
    owners = await track(dir, baseline, owners, ["web"]);
    files = (await listChanges("sides", dir, () => ({ baseline, owners, running: [] }))).files;
    assert.deepEqual(files.find((f) => f.path === "constructor")?.by, ["web"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
