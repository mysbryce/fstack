import assert from "node:assert/strict";
import { test } from "bun:test";
import { frontmatter, listCommands } from "./commands.ts";

test("frontmatter reads plain, quoted and block values", () => {
  const fm = frontmatter(
    '---\nname: "theme"\ndescription: >-\n  Create themes.\n  Use for /theme.\nargument-hint: [file]\n---\nbody',
  );
  assert.deepEqual(fm, { name: "theme", description: "Create themes. Use for /theme.", "argument-hint": "[file]" });
});

test("listCommands returns unique entries for every CLI", () => {
  for (const agent of ["claude", "codex", "agy"] as const) {
    const all = listCommands(agent, process.cwd());
    assert.equal(new Set(all.map((c) => `${c.kind}:${c.name}`)).size, all.length);
  }
});
