// Writes the desktop app's icons from the ones the page draws: `bun desktop/tools/icons.ts`.
// The lucide icons come from the lucide-react in node_modules, so their paths are the page's; the agent marks are the
// LOGOS of client/src/components/common/agent-mark.tsx. Rerun after changing ICONS here or the logos there.
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
const OUT = path.join(ROOT, "desktop", "crates", "app", "icons");
const LUCIDE = path.join(ROOT, "node_modules", "lucide-react");
const MARKS = path.join(ROOT, "client", "src", "components", "common", "agent-mark.tsx");

/** The lucide icons the app draws, by file name; `Trash2` is the `trash` file in lucide 1.x. Keep in step with assets.rs. */
export const ICONS = [
  "arrow-left",
  "arrow-up",
  "bell",
  "check",
  "chevron-down",
  "chevron-right",
  "circle-question-mark",
  "copy",
  "cpu",
  "file-text",
  "folder",
  "folder-open",
  "gauge",
  "globe",
  "hourglass",
  "house",
  "image",
  "loader-circle",
  "palette",
  "paperclip",
  "pencil",
  "plug",
  "plus",
  "settings",
  "settings-2",
  "shield-check",
  "square",
  "square-plus",
  "trash",
  "triangle-exclamation-point",
  "wifi-off",
  "wrench",
  "x",
];

type Node = [tag: string, attrs: Record<string, string | number>];

const attrs = (a: Record<string, string | number>) =>
  Object.entries(a)
    .filter(([k]) => k !== "key")
    .map(([k, v]) => `${k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}="${v}"`)
    .join(" ");

async function lucide(name: string) {
  const { __iconData } = (await import(path.join(LUCIDE, "dist", "esm", "icons", `${name}.mjs`))) as {
    __iconData: { node: Node[] };
  };
  const body = __iconData.node.map(([tag, a]) => `  <${tag} ${attrs(a)} />`).join("\n");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">\n${body}\n</svg>\n`;
}

/** The marks are one filled path in a 24 box; `fill-rule: evenodd` is how the page draws all but the circle and bar. */
function marks(): Record<string, string> {
  const source = readFileSync(MARKS, "utf8");
  const out: Record<string, string> = {};
  for (const [, agent, d] of source.matchAll(/^\s{2}(\w+):\s*\n?\s*"([^"]+)",$/gm)) out[`agent-${agent}`] = d;
  const wrap = (inner: string) =>
    `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor">${inner}</svg>\n`;
  return {
    ...Object.fromEntries(
      Object.entries(out).map(([k, d]) => [k, wrap(`<path fill-rule="evenodd" clip-rule="evenodd" d="${d}" />`)]),
    ),
    "agent-user": wrap(`<circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" stroke-width="2.5" />`),
    "agent-app": wrap(`<path d="M3 10.5h18v3H3z" />`),
  };
}

if (import.meta.main) {
  mkdirSync(OUT, { recursive: true });
  for (const file of readdirSync(OUT)) rmSync(path.join(OUT, file));
  for (const name of ICONS) writeFileSync(path.join(OUT, `${name}.svg`), await lucide(name));
  for (const [name, svg] of Object.entries(marks())) writeFileSync(path.join(OUT, `${name}.svg`), svg);
  copyFileSync(path.join(LUCIDE, "LICENSE"), path.join(OUT, "LICENSE-lucide.txt"));
  console.log(`wrote ${readdirSync(OUT).length} files to ${path.relative(ROOT, OUT)}`);
}
