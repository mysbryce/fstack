import { expect, test } from "bun:test";
import path from "node:path";
import { DIR, generate } from "./fixtures.ts";

test("the fixtures are what the TypeScript makes", async () => {
  for (const [file, text] of Object.entries(generate())) {
    expect(await Bun.file(path.join(DIR, file)).text(), file).toBe(text);
  }
});

/** Every key of every JSON object in the generated files, however deep. */
function keysOf(value: unknown, into = new Set<string>()): Set<string> {
  if (Array.isArray(value)) for (const v of value) keysOf(v, into);
  else if (value && typeof value === "object") {
    for (const [k, v] of Object.entries(value)) keysOf(v, into.add(k));
  }
  return into;
}

test("the fixtures hold every field shared/types.ts declares, so the Rust types are checked on each one", async () => {
  const found = new Set<string>();
  for (const [file, text] of Object.entries(generate())) {
    if (file.endsWith(".json") && !file.startsWith("golden/")) keysOf(JSON.parse(text), found);
  }
  const source = (await Bun.file(path.join(DIR, "..", "..", "shared", "types.ts")).text())
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/.*$/gm, "");
  // Not fields: a constant, and the parameters of reportText and parseTaskLine.
  const notFields = ["IMAGE_AGENTS", "r", "line"];
  const declared = new Set([...source.matchAll(/\b(\w+)\??:/g)].map((m) => m[1]).filter((n) => !notFields.includes(n)));
  expect([...declared].filter((n) => !found.has(n))).toEqual([]);
});
