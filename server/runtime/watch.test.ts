import assert from "node:assert/strict";
import { test } from "bun:test";
import { classify, cpuShare, parseCim, parsePs, promptHint, QUIET_MS, STALL_MS, tree, type Proc } from "./watch.ts";

const p = (pid: number, ppid: number, cpu = 0): Proc => ({ pid, ppid, name: `p${pid}`, cmd: "", cpu });

test("finds a CLI's whole process tree", () => {
  const procs = [p(1, 0), p(10, 1), p(11, 10), p(12, 11), p(13, 10), p(20, 1), p(30, 30)];
  assert.deepEqual(
    tree(procs, 10).map((x) => x.pid),
    [10, 11, 12, 13],
  );
  assert.deepEqual(tree(procs, 99), []);
  assert.deepEqual(
    tree(procs, 30).map((x) => x.pid),
    [30],
  );
});

test("measures CPU across the tree, counting new processes from zero", () => {
  const before = new Map([
    [10, 1],
    [11, 2],
  ]);
  // 10 used 0.5 s, 11 exited, 12 is new and used 1 s, over 3 s: half a core.
  assert.equal(cpuShare(before, [p(10, 0, 1.5), p(12, 10, 1)], 3000), 0.5);
  assert.equal(cpuShare(before, [], 0), 0);
});

test("tells working, waiting, and stuck apart", () => {
  const now = 10_000_000;
  const at = (quiet: number) => now - quiet;
  assert.equal(classify({ now, lastOutputAt: at(QUIET_MS - 1), cpuShare: 0, text: "" }), null);
  assert.equal(classify({ now, lastOutputAt: at(QUIET_MS), cpuShare: null, text: "" }), "quiet");
  assert.equal(classify({ now, lastOutputAt: at(QUIET_MS), cpuShare: 0.5, text: "" }), "busy");
  assert.equal(classify({ now, lastOutputAt: at(QUIET_MS), cpuShare: 0, text: "Overwrite file? (y/n)" }), "waiting");
  assert.equal(classify({ now, lastOutputAt: at(STALL_MS - 1), cpuShare: 0, text: "" }), "quiet");
  assert.equal(classify({ now, lastOutputAt: at(STALL_MS), cpuShare: 0, text: "" }), "stalled");
  assert.equal(classify({ now, lastOutputAt: at(STALL_MS), cpuShare: 0.3, text: "" }), "busy");
  // Without a CPU reading, silence alone does not count as stuck.
  assert.equal(classify({ now, lastOutputAt: at(STALL_MS), cpuShare: null, text: "" }), "quiet");
  // CPU use means work, even after a line that reads like a prompt.
  assert.equal(classify({ now, lastOutputAt: at(QUIET_MS), cpuShare: 0.5, text: "Overwrite file? (y/n)" }), "busy");
});

test("spots prompts nobody can answer", () => {
  assert.equal(promptHint("loading\nPress Enter to continue\n"), "Press Enter to continue");
  assert.equal(
    promptHint("To sign in, open the following URL: https://x"),
    "To sign in, open the following URL: https://x",
  );
  assert.equal(promptHint("compiled 3 files\nall tests passed"), null);
  // A test named after a login, printed before more output, is not a prompt.
  assert.equal(promptHint("✓ signs in with a password\n✓ a\n✓ b\n✓ c\n"), null);
});

test("reads process lists from Windows and POSIX", () => {
  const cim = JSON.stringify([
    {
      ProcessId: 10,
      ParentProcessId: 1,
      KernelModeTime: 5_000_000,
      UserModeTime: 15_000_000,
      Name: "node.exe",
      Cmd: "node x.js",
    },
    { ProcessId: 11, ParentProcessId: 10, KernelModeTime: 0, UserModeTime: 0, Name: "cmd.exe", Cmd: null },
  ]);
  assert.deepEqual(parseCim(cim), [
    { pid: 10, ppid: 1, name: "node.exe", cmd: "node x.js", cpu: 2 },
    { pid: 11, ppid: 10, name: "cmd.exe", cmd: "", cpu: 0 },
  ]);
  // A single process comes back as an object, not an array.
  assert.equal(parseCim(JSON.stringify({ ProcessId: 4, ParentProcessId: 0 })).length, 1);

  const ps = [
    "  10     1 00:01:05 /usr/bin/node /app/x.js --flag",
    "  11    10 1-02:00:00 bash -c npm test",
    "garbage",
  ].join("\n");
  assert.deepEqual(parsePs(ps), [
    { pid: 10, ppid: 1, name: "node", cmd: "/usr/bin/node /app/x.js --flag", cpu: 65 },
    { pid: 11, ppid: 10, name: "bash", cmd: "bash -c npm test", cpu: 86_400 + 7200 },
  ]);
});
