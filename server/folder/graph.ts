import { lstatSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { GraphNode, GraphSpan } from "../../shared/types.ts";
import { inside } from "./changes.ts";
import { within } from "./files.ts";

/** The code graph lives in the workspace folder, one JSON file per node, so it can be committed with the code. */
export const GRAPH_DIR = ".fstack/graph";
export const NODE_NAME = /^[a-z0-9][a-z0-9._-]{0,79}$/;
/** What .fstack keeps out of git: attachments, not the graph. */
export const FSTACK_IGNORE = "attachments/\n.gitignore\n";

/** A text file's lines, or undefined when it is missing, not a file, or outside the folder. */
export function readLines(cwd: string, file: string): string[] | undefined {
  const full = within(cwd, file);
  try {
    const lines = full ? readFileSync(full, "utf8").split("\n") : undefined;
    if (lines?.at(-1) === "") lines.pop();
    return lines;
  } catch {
    return undefined;
  }
}

/** A span over lines `from`-`to`, without blank lines at either end. */
export function makeSpan(file: string, lines: string[], from: number, to: number): GraphSpan {
  if (!(Number.isInteger(from) && Number.isInteger(to) && from >= 1 && to >= from && to <= lines.length)) {
    throw new Error(`lines ${from}-${to} are not in ${file}, which has ${lines.length} lines`);
  }
  while (from < to && !lines[from - 1].trim()) from++;
  while (to > from && !lines[to - 1].trim()) to--;
  return { file, from, to, head: lines[from - 1].trim(), tail: lines[to - 1].trim() };
}

/** The index of the line whose text is `text`, nearest to `near` and not before `min`; -1 when there is none. */
function nearest(lines: string[], text: string, near: number, min: number): number {
  for (let d = 0; near - d >= min || near + d < lines.length; d++) {
    const up = near - d;
    const down = near + d;
    if (up >= min && up < lines.length && lines[up].trim() === text) return up;
    if (d && down >= min && down < lines.length && lines[down].trim() === text) return down;
  }
  return -1;
}

/** The span where its lines are now: its first line nearest to where it was, its last line after that. */
export function anchor(span: GraphSpan, lines: string[] | undefined): GraphSpan {
  const { stale: _, ...s } = span;
  const from = lines ? nearest(lines, s.head, s.from - 1, 0) : -1;
  if (!lines || from < 0) return { ...s, stale: true };
  const length = s.to - s.from;
  const to = nearest(lines, s.tail, from + length, from);
  return { ...s, from: from + 1, to: (to < 0 ? Math.min(from + length, lines.length - 1) : to) + 1 };
}

function parseNode(name: string, text: string): GraphNode | null {
  try {
    const o = JSON.parse(text);
    const strs = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
    const spans: GraphSpan[] = (Array.isArray(o.spans) ? o.spans : [])
      .filter(
        (s: Partial<GraphSpan> | null) =>
          typeof s?.file === "string" &&
          Number.isInteger(s.from) &&
          Number.isInteger(s.to) &&
          s.from! >= 1 &&
          s.to! >= s.from! &&
          typeof s.head === "string" &&
          typeof s.tail === "string",
      )
      .map(({ file, from, to, head, tail }: GraphSpan) => ({ file, from, to, head, tail }));
    return { name, knowledge: strs(o.knowledge), spans, links: strs(o.links).filter((l) => NODE_NAME.test(l)) };
  } catch {
    // A hand-edited file that is not JSON is left out, not lost.
    return null;
  }
}

/** Every node, its spans moved to where their lines are now. `save`: also write back the spans that moved. */
export function loadGraph(cwd: string, save = false): GraphNode[] {
  const dir = within(cwd, GRAPH_DIR);
  if (!dir) return [];
  const files = new Map<string, string[] | undefined>();
  const lines = (file: string) => {
    if (!files.has(file)) files.set(file, readLines(cwd, file));
    return files.get(file);
  };
  const nodes: GraphNode[] = [];
  for (const f of readdirSync(dir)) {
    const name = f.slice(0, -5);
    const full = f.endsWith(".json") && NODE_NAME.test(name) ? within(cwd, `${GRAPH_DIR}/${f}`) : null;
    const node = full && parseNode(name, readFileSync(full, "utf8"));
    if (!node) continue;
    const spans = node.spans.map((s) => anchor(s, lines(s.file)));
    const moved = spans.some((s, i) => !s.stale && (s.from !== node.spans[i].from || s.to !== node.spans[i].to));
    if (save && moved) saveNode(cwd, { ...node, spans });
    nodes.push({ ...node, spans });
  }
  return nodes.sort((a, b) => a.name.localeCompare(b.name));
}

/** A node's file, its folders made when missing. Nothing on the way may be a link that leads outside the folder. */
function nodeFile(cwd: string, name: string): string {
  if (!NODE_NAME.test(name)) throw new Error(`${name} is not a node name: use lowercase letters, digits, . _ -`);
  const rel = `${GRAPH_DIR}/${name}.json`;
  // Each folder is checked before anything is made in it.
  for (const dir of [".fstack", GRAPH_DIR]) {
    if (!inside(cwd, dir)) throw new Error(`${dir} leads outside ${cwd}`);
    mkdirSync(path.join(cwd, dir), { recursive: true });
  }
  const link = lstatSync(path.join(cwd, rel), { throwIfNoEntry: false })?.isSymbolicLink();
  if (!inside(cwd, rel) || (link && !within(cwd, rel))) throw new Error(`${rel} leads outside ${cwd}`);
  // fstack once kept all of .fstack out of git; the graph is meant to be committed.
  const ignore = within(cwd, ".fstack/.gitignore");
  if (ignore && readFileSync(ignore, "utf8") === "*\n") writeFileSync(ignore, FSTACK_IGNORE);
  return path.join(cwd, rel);
}

export function saveNode(cwd: string, { name, knowledge, spans, links }: GraphNode) {
  const kept = spans.map(({ file, from, to, head, tail }) => ({ file, from, to, head, tail }));
  writeFileSync(nodeFile(cwd, name), `${JSON.stringify({ knowledge, spans: kept, links }, null, 2)}\n`);
}

export function removeNode(cwd: string, name: string) {
  rmSync(nodeFile(cwd, name), { force: true });
}

/** Nodes that match the words in their name, files or knowledge: more words matched first, then name over file over knowledge. */
export function findNodes(nodes: GraphNode[], query: string): GraphNode[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return nodes;
  return nodes
    .map((n) => {
      const files = n.spans.map((s) => s.file.toLowerCase()).join(" ");
      const know = n.knowledge.join(" ").toLowerCase();
      let score = 0;
      for (const w of words) {
        const s = (n.name.includes(w) ? 4 : 0) + (files.includes(w) ? 2 : 0) + (know.includes(w) ? 1 : 0);
        if (s) score += 10 + s;
      }
      return { n, score };
    })
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score || a.n.name.localeCompare(b.n.name))
    .map((x) => x.n);
}
