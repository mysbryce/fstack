import { expect, test } from "bun:test";
import { generate, OUT } from "./api-goldens.ts";

test("the api goldens are what the TypeScript tools and parseProvider answer", async () => {
  expect(await Bun.file(OUT).text()).toBe(await generate());
});
