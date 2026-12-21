// Writes how the page colors the code fixtures, for the Rust editor's own lexer to match: `bun desktop/tools/highlight.ts`.
// Each golden is the file's lines, each followed by a ruler with one letter under every colored character: the color
// highlight.js's classes give it through the `.hljs-*` rules of client/src/index.css.
import { all, createLowlight } from "lowlight";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
const CODE = path.join(ROOT, "desktop", "fixtures", "code");
export const OUT = path.join(ROOT, "desktop", "fixtures", "highlight");
export const FILES: [file: string, lang: string][] = [
  ["web/cart.ts", "ts"],
  ["src/lib.rs", "rs"],
];

const lowlight = createLowlight(all);

type Letter = "k" | "t" | "s" | "n" | "y" | "c" | ".";
/** The `.hljs-*` rules of index.css in order: a rule is the classes one element needs (plus an ancestor's), and its color. */
type Rule = [classes: string[], ancestor: string | null, tone: Letter];
/** One rule for each of the names, all of one color. */
const group = (names: string[], tone: Letter): Rule[] => names.map((c) => [[`hljs-${c}`], null, tone]);
const RULES: Rule[] = [
  ...group(["keyword", "selector-tag", "literal", "doctag"], "k"),
  [["hljs-keyword"], "hljs-meta", "k"],
  [["hljs-title"], null, "t"],
  [["hljs-title", "function_"], null, "t"],
  [["hljs-title", "class_"], null, "t"],
  ...group(["section", "selector-id", "selector-class"], "t"),
  ...group(["string", "regexp", "template-tag", "link"], "s"),
  [["hljs-char", "escape_"], null, "s"],
  [["hljs-string"], "hljs-meta", "s"],
  ...group(["number", "symbol", "bullet", "attr", "attribute", "property", "meta"], "n"),
  [["hljs-variable", "constant_"], null, "n"],
  ...group(["type", "built_in", "params", "variable", "template-variable"], "y"),
  [["hljs-title", "class_", "inherited__"], null, "y"],
  ...group(["name", "tag", "selector-pseudo"], "."),
  ...group(["comment", "quote"], "c"),
  ...group(["punctuation", "operator"], "."),
];

/** The color an element's classes give it, or null to inherit: the most specific rule that matches, the later on a tie. */
function toneOf(classes: string[], ancestors: string[][]): Letter | null {
  let best: { weight: number; order: number; tone: Letter } | null = null;
  RULES.forEach(([need, ancestor, tone], order) => {
    if (!need.every((c) => classes.includes(c))) return;
    if (ancestor && !ancestors.some((a) => a.includes(ancestor))) return;
    const weight = need.length + (ancestor ? 1 : 0);
    if (!best || weight >= best.weight) best = { weight, order, tone };
  });
  return (best as { tone: Letter } | null)?.tone ?? null;
}

/** One letter per character of `text`: its color, or a space for white space. */
function letters(text: string, lang: string): string {
  const out: string[] = [];
  const walk = (nodes: any[], ancestors: string[][], inherited: Letter) => {
    for (const n of nodes) {
      if (n.type === "text") {
        for (const ch of n.value as string) out.push(/\s/.test(ch) ? ch : inherited);
        continue;
      }
      const classes: string[] = n.properties.className ?? [];
      walk(n.children, [...ancestors, classes], toneOf(classes, ancestors) ?? inherited);
    }
  };
  walk(lowlight.highlight(lang, text).children, [], ".");
  return out.join("");
}

/** The lines of `text`, each followed by its ruler; newlines of the ruler line are what the source has. */
export function ruler(text: string, lang: string): string {
  const colored = letters(text, lang).split("\n");
  return text
    .split("\n")
    .map((line, i) => `${line}\n${colored[i].replace(/[^ktsnyc.]/g, " ").trimEnd()}`)
    .join("\n");
}

export function generate(file: string, lang: string): string {
  return `${ruler(readFileSync(path.join(CODE, file), "utf8"), lang)}\n`;
}

export const golden = (file: string) => path.join(OUT, `${file.replace(/\//g, "-")}.tones`);

if (import.meta.main) {
  mkdirSync(OUT, { recursive: true });
  for (const [file, lang] of FILES) writeFileSync(golden(file), generate(file, lang));
  console.log(`wrote ${FILES.length} files to ${path.relative(ROOT, OUT)}`);
}
