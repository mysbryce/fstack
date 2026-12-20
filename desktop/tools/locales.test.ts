import { expect, test } from "bun:test";
import { en } from "../../shared/locales/en.ts";
import { th } from "../../shared/locales/th.ts";
import { generate, OUT } from "./locales.ts";

test("the locales file is what shared/locales makes", async () => {
  expect(await Bun.file(OUT).text()).toBe(generate());
});

test("both languages have the same keys, so every key resolves in each", () => {
  expect(Object.keys(en).sort()).toEqual(Object.keys(th).sort());
});
