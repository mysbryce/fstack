import { expect, test } from "bun:test";
import path from "node:path";
import { DIR, generate } from "./folder.ts";

// Each case makes folders and runs git, so it takes longer than the default five seconds.
test("the folder fixtures are what the TypeScript makes", async () => {
  for (const [file, text] of Object.entries(await generate())) {
    expect(await Bun.file(path.join(DIR, file)).text(), file).toBe(text);
  }
}, 120_000);
