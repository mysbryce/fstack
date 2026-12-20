// Writes the desktop app's locales from shared/locales/*.ts: `bun desktop/tools/locales.ts`.
// The TypeScript files stay the one source; rerun this after a message changes there.
import path from "node:path";
import { LOCALE_NAMES, LOCALE_TAGS, LOCALES } from "../../shared/i18n.ts";
import { en } from "../../shared/locales/en.ts";
import { th } from "../../shared/locales/th.ts";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
export const OUT = path.join(ROOT, "desktop", "crates", "core", "locales.json");

const messages = { th, en };

/** Every language with its name, its BCP 47 tag and its messages, in the order the page lists them. */
export function generate(): string {
  const packs = Object.fromEntries(
    LOCALES.map((l) => [l, { name: LOCALE_NAMES[l], tag: LOCALE_TAGS[l], messages: messages[l] }]),
  );
  return JSON.stringify(packs, null, 2) + "\n";
}

if (import.meta.main) {
  await Bun.write(OUT, generate());
  console.log(`wrote ${path.relative(ROOT, OUT)}`);
}
