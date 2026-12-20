import { expect, test } from "bun:test";
import { CSS, generate, mix, OUT } from "./theme.ts";

// The expected values are what Chrome computes for `color-mix(in oklch, ...)`, read back from getComputedStyle.
test("mix matches the browser's color-mix in oklch", () => {
  expect(mix("#f3f3f3", "#000000", 0.05)).toBe("#e3e3e3");
  expect(mix("#161616", "#ffffff", 0.05)).toBe("#1f1f1f");
  expect(mix("#ffffff", "#000000", 0.2)).toBe("#bebebe");
});

test("the theme file is what index.css makes", async () => {
  expect(await Bun.file(OUT).text()).toBe(generate(await Bun.file(CSS).text()));
});

test("the theme carries the page's tokens", async () => {
  const theme = JSON.parse(generate(await Bun.file(CSS).text()));
  const [light, dark] = theme.themes;
  expect([light.colors.background, light.colors.foreground, light.colors["muted.foreground"]]).toEqual([
    "#ffffff",
    "#000000",
    "#6e6e6e",
  ]);
  expect([dark.colors.background, dark.colors.foreground, dark.colors["muted.foreground"]]).toEqual([
    "#000000",
    "#ffffff",
    "#8f8f8f",
  ]);
  expect(theme.radii.lg).toBe(12);
});
