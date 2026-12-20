import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync, existsSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { test } from "bun:test";
import { listDir, listFolders, readImage, readView, within, writeText } from "./files.ts";
import { GitError, overview, parseOp, runOp, show } from "./git.ts";

const refused = (key: string) => (e: unknown) => e instanceof GitError && e.key === key;

test("git: stage, commit, branches, merge, stash, revert, and what is refused", async () => {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-gitops-"));
  const git = (...a: string[]) => execFileSync("git", a, { cwd: dir }).toString();
  const op = (b: object, busy = false) => runOp(dir, parseOp(b), busy);
  try {
    assert.equal((await overview(dir)).state, "norepo");
    await op({ op: "init" });
    git("config", "user.email", "t@t");
    git("config", "user.name", "t");
    writeFileSync(path.join(dir, "a.txt"), "one\n");
    writeFileSync(path.join(dir, "[ab].txt"), "glob name\n");
    let o = await overview(dir);
    assert.equal(o.state, "ok");
    assert.equal(o.head, "");
    assert.deepEqual(o.log, []);

    await op({ op: "stage", paths: ["a.txt"] });
    // Before the first commit, unstaging takes the file out of the index.
    await op({ op: "unstage", paths: ["a.txt"] });
    assert.match(git("status", "--porcelain"), /^\?\? a\.txt$/m);
    await assert.rejects(op({ op: "commit", message: "  " }), refused("err.gitMessage"));
    await op({ op: "commit", message: "first", all: true });
    o = await overview(dir);
    assert.equal(o.log[0].subject, "first");
    assert.ok(o.branch);
    const main = o.branch;
    // A path git status does not list is refused; a pathspec-looking name is only that file.
    await assert.rejects(op({ op: "stage", paths: ["nope.txt"] }), refused("err.gitPath"));
    writeFileSync(path.join(dir, "[ab].txt"), "changed\n");
    writeFileSync(path.join(dir, "a.txt"), "two\n");
    // As a glob, "[ab].txt" would stage a.txt too.
    await op({ op: "stage", paths: ["[ab].txt"] });
    assert.match(git("status", "--porcelain"), /^M {2}\[ab\]\.txt$/m);
    assert.match(git("status", "--porcelain"), /^ M a\.txt$/m);

    // Busy: anything that rewrites files waits; staging does not.
    await assert.rejects(op({ op: "discard", paths: ["a.txt"] }, true), refused("err.gitBusy"));
    await op({ op: "discard", paths: ["a.txt", "[ab].txt"] });
    assert.equal(readFileSync(path.join(dir, "a.txt"), "utf8").replace(/\r/g, ""), "one\n");
    assert.equal(git("status", "--porcelain"), "");

    // Branch names: git's rule, never an option, never one that exists.
    await assert.rejects(op({ op: "branch", name: "-D" }), refused("err.gitName"));
    await assert.rejects(op({ op: "branch", name: "a..b" }), refused("err.gitName"));
    await assert.rejects(op({ op: "branch", name: main }), refused("err.gitExists"));
    await op({ op: "branch", name: "feature", switch: true });
    writeFileSync(path.join(dir, "f.txt"), "feature\n");
    await op({ op: "commit", message: "feature work", all: true });
    await op({ op: "switch", branch: main });
    await assert.rejects(op({ op: "switch", branch: "--orphan" }), refused("err.gitBranch"));
    await op({ op: "merge", branch: "feature" });
    assert.ok(existsSync(path.join(dir, "f.txt")));
    await op({ op: "renameBranch", branch: "feature", name: "done" });
    await assert.rejects(op({ op: "deleteBranch", branch: main }), refused("err.gitCurrent"));
    await op({ op: "deleteBranch", branch: "done" });
    o = await overview(dir);
    assert.deepEqual(
      o.branches.map((b) => b.name),
      [main],
    );

    // Stash keeps untracked files too, and comes back.
    writeFileSync(path.join(dir, "wip.txt"), "wip\n");
    await op({ op: "stash", message: "half done" });
    assert.ok(!existsSync(path.join(dir, "wip.txt")));
    o = await overview(dir);
    assert.equal(o.stashes.length, 1);
    assert.match(o.stashes[0].subject, /half done/);
    assert.match((await show(dir, o.stashes[0].ref)).text, /wip\.txt/);
    await op({ op: "stashPop", ref: o.stashes[0].ref });
    assert.ok(existsSync(path.join(dir, "wip.txt")));
    await assert.rejects(op({ op: "stashDrop", ref: "stash@{5}" }), refused("err.gitRef"));
    rmSync(path.join(dir, "wip.txt"));

    // Revert and show take a hash, nothing else.
    const last = (await overview(dir)).log[0];
    assert.match((await show(dir, last.sha)).text, /f\.txt/);
    await assert.rejects(show(dir, "--output=x"), refused("err.gitRef"));
    await op({ op: "revert", sha: last.sha });
    assert.ok(!existsSync(path.join(dir, "f.txt")));
    // No remote: fetch and push say so instead of failing inside git.
    await assert.rejects(op({ op: "push" }), refused("err.gitNoRemote"));
    await assert.rejects(op({ op: "pull" }), refused("err.gitNoUpstream"));
    assert.throws(() => parseOp({ op: "gc" }), refused("err.gitOp"));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  // Some 60 git runs: past the 5 s default when the machine is busy.
}, 30_000);

test("files: listing, ignored entries, reading, and paths that lead out", async () => {
  const root = mkdtempSync(path.join(tmpdir(), "fstack-files-"));
  const dir = path.join(root, "ws");
  try {
    mkdirSync(path.join(dir, "src"), { recursive: true });
    mkdirSync(path.join(dir, "dist"));
    writeFileSync(path.join(dir, "src", "app.ts"), "export {};\n");
    writeFileSync(path.join(dir, "b.txt"), "hello\n");
    writeFileSync(path.join(dir, "blob.bin"), Buffer.from([1, 0, 2]));
    writeFileSync(path.join(dir, "pic.svg"), "<svg/>");
    writeFileSync(path.join(dir, ".gitignore"), "dist/\n");
    writeFileSync(path.join(root, "secret.txt"), "no\n");
    execFileSync("git", ["init", "-q"], { cwd: dir });

    const top = await listDir(dir, "");
    assert.ok(top);
    assert.deepEqual(
      top.entries.map((e) => e.name),
      ["dist", "src", ".gitignore", "b.txt", "blob.bin", "pic.svg"],
    );
    assert.equal(top.entries.find((e) => e.name === "dist")?.ignored, true);
    assert.equal(top.entries.find((e) => e.name === "src")?.ignored, undefined);
    assert.deepEqual(
      (await listDir(dir, "src"))?.entries.map((e) => e.name),
      ["app.ts"],
    );

    assert.equal(readView(dir, "b.txt")?.text?.replace(/\r/g, ""), "hello\n");
    assert.equal(readView(dir, "blob.bin")?.binary, true);
    assert.equal(readView(dir, "pic.svg")?.image, true);
    assert.equal(readImage(dir, "pic.svg")?.type, "image/svg+xml");
    assert.equal(readImage(dir, "b.txt"), null);

    // Saving: only as the file was opened, and only whole text files inside the folder.
    const opened = readView(dir, "b.txt")!;
    const saved = writeText(dir, "b.txt", "edited\n", opened.mtime);
    assert.ok(saved && saved !== "changed");
    assert.equal(readFileSync(path.join(dir, "b.txt"), "utf8"), "edited\n");
    assert.equal(writeText(dir, "b.txt", "stale\n", opened.mtime - 1000), "changed");
    assert.notEqual(writeText(dir, "b.txt", "over\n"), null);
    assert.equal(readFileSync(path.join(dir, "b.txt"), "utf8"), "over\n");
    for (const bad of ["blob.bin", "pic.svg", "../secret.txt", "nope.txt"])
      assert.equal(writeText(dir, bad, "x"), null, bad);
    writeFileSync(path.join(dir, "big.txt"), "x".repeat(300_001));
    assert.equal(writeText(dir, "big.txt", "x"), null);

    symlinkSync(path.join(dir, ".git"), path.join(dir, "gitlink"), "junction");
    const bads = [
      "../secret.txt",
      path.join(root, "secret.txt"),
      ".git/config",
      ".GIT/config",
      "gitlink/config",
      "nope.txt",
    ];
    for (const bad of bads) {
      assert.equal(within(dir, bad), null, bad);
      assert.equal(readView(dir, bad), null, bad);
    }
    rmSync(path.join(dir, "gitlink"));
    assert.equal(await listDir(dir, ".."), null);
    assert.equal(await listDir(dir, ".git"), null);

    // The folder picker: subfolders only, hidden ones left out, and a way up.
    const folders = listFolders(dir);
    assert.deepEqual(folders?.dirs, ["dist", "src"]);
    assert.equal(folders?.parent, root);
    assert.ok(folders?.roots.length);
    assert.equal(listFolders(path.join(dir, "b.txt")), null);
    assert.equal(listFolders(path.join(dir, "missing")), null);
    assert.equal(listFolders("")?.path, homedir());
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
