import { expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { generate } from "./agents.ts";
import { DIR } from "./fixtures.ts";

test("the agent fixtures are what the TypeScript makes", async () => {
  for (const [file, text] of Object.entries(generate())) {
    expect(await Bun.file(path.join(DIR, file)).text(), file).toBe(text);
  }
});

test("a recording of a real turn holds nothing personal", async () => {
  const dir = path.join(DIR, "agents", "streams");
  const real = readdirSync(dir).filter((f) => f.endsWith("-real.jsonl"));
  expect(real.length).toBeGreaterThan(0);
  for (const file of real) {
    const text = await Bun.file(path.join(dir, file)).text();
    expect(text.toLowerCase(), file).not.toContain(os.userInfo().username.toLowerCase());
    expect(text.replaceAll("user@example.com", ""), file).not.toMatch(/[\w.+-]+@[\w-]+\.\w+/);
  }
});
