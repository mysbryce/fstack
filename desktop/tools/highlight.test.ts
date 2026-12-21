import { expect, test } from "bun:test";
import { FILES, generate, golden } from "./highlight.ts";

test("the highlight goldens are what lowlight and index.css make of the code fixtures", async () => {
  for (const [file, lang] of FILES) expect(await Bun.file(golden(file)).text()).toBe(generate(file, lang));
});
