// fgraph: the command sessions run to read and keep the code graph. fstack puts it on their PATH.
import { existsSync } from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import type { GraphNode, GraphSpan } from "../../shared/types.ts";
import { findNodes, GRAPH_DIR, loadGraph, makeSpan, NODE_NAME, readLines, removeNode, saveNode } from "./graph.ts";

const USAGE = `fgraph: the code graph of this folder, in ${GRAPH_DIR}

  fgraph find [WORDS...]        nodes that match by name, file or knowledge, best first; no words: every node
  fgraph show NODE              one node: what is known, its lines, and its links both ways
  fgraph file PATH [LINE]       the nodes that cover a file, or one line of it
  fgraph add NODE [--file PATH --lines FROM-TO]... [--know TEXT]... [--link NODE]...
                                make a node or add to it; a span replaces the node's span in that file
  fgraph rm NODE [--file PATH]... [--know NUMBER]... [--link NODE]...
                                take those off a node; with no flags, remove the node and links to it
  fgraph check                  save spans whose lines moved; list the nodes whose lines are gone

NODE: lowercase letters, digits, . _ -. Paths are relative to the current folder.`;

/** The workspace folder: fstack names it; outside fstack, the nearest folder up that has a graph. */
function root(): string {
  if (process.env.FSTACK_CWD) return process.env.FSTACK_CWD;
  for (let dir = process.cwd(); ; dir = path.dirname(dir)) {
    if (existsSync(path.join(dir, GRAPH_DIR))) return dir;
    if (path.dirname(dir) === dir) return process.cwd();
  }
}

const where = (s: GraphSpan) =>
  `${s.file}:${s.from}${s.to > s.from ? `-${s.to}` : ""}${s.stale ? " (stale: its lines are gone)" : ""}`;

function show(node: GraphNode, nodes: GraphNode[]): string {
  const known = new Set(nodes.map((n) => n.name));
  const from = nodes.filter((n) => n.links.includes(node.name)).map((n) => n.name);
  return [
    node.name,
    ...node.spans.map((s) => `  at ${where(s)}`),
    ...node.knowledge.map((k, i) => `  ${i + 1}. ${k}`),
    node.links.length && `  links to: ${node.links.map((l) => (known.has(l) ? l : `${l} (no node)`)).join(", ")}`,
    from.length && `  linked from: ${from.join(", ")}`,
  ]
    .filter(Boolean)
    .join("\n");
}

function brief(node: GraphNode): string {
  const first = node.knowledge[0] ?? "";
  return [
    `${node.name}  ${node.spans.map(where).join("  ")}`,
    first &&
      `  ${first.length > 160 ? `${first.slice(0, 159)}…` : first}${node.knowledge.length > 1 ? ` (+${node.knowledge.length - 1})` : ""}`,
    node.links.length && `  links: ${node.links.join(", ")}`,
  ]
    .filter(Boolean)
    .join("\n");
}

function run(argv: string[]): { out: string; code?: number } {
  const cwd = root();
  const { values, positionals } = parseArgs({
    args: argv,
    allowPositionals: true,
    options: {
      file: { type: "string", multiple: true, default: [] },
      lines: { type: "string", multiple: true, default: [] },
      know: { type: "string", multiple: true, default: [] },
      link: { type: "string", multiple: true, default: [] },
      help: { type: "boolean", short: "h" },
    },
  });
  const [cmd, name, ...rest] = positionals;
  if (!cmd || values.help) return { out: USAGE };
  // A path as the session wrote it, relative to where it runs, becomes one relative to the workspace folder.
  const rel = (p: string) => {
    const r = path.relative(cwd, path.resolve(p)).split(path.sep).join("/");
    if (!r || r === ".." || r.startsWith("../") || path.isAbsolute(r)) throw new Error(`${p} is not inside ${cwd}`);
    return r;
  };
  const nodes = loadGraph(cwd, cmd === "check");
  const get = (n: string | undefined) => {
    if (!n || !NODE_NAME.test(n)) throw new Error(`give a node name: lowercase letters, digits, . _ -\n\n${USAGE}`);
    return nodes.find((x) => x.name === n);
  };

  switch (cmd) {
    case "find": {
      if (!nodes.length) return { out: `No code graph yet in ${cwd}. Add nodes with fgraph add.` };
      const found = findNodes(nodes, [name, ...rest].filter(Boolean).join(" "));
      return { out: found.length ? found.slice(0, 20).map(brief).join("\n") : "No node matches." };
    }
    case "show": {
      const node = get(name);
      if (!node) throw new Error(`no node ${name}: fgraph find lists them`);
      return { out: show(node, nodes) };
    }
    case "file": {
      if (!name) throw new Error(`give a path\n\n${USAGE}`);
      const file = rel(name);
      const line = rest[0] ? Number(rest[0]) : undefined;
      const hits = nodes.filter((n) =>
        n.spans.some((s) => s.file === file && (line === undefined || (s.from <= line && line <= s.to))),
      );
      return { out: hits.length ? hits.map(brief).join("\n") : `No node covers ${file}${line ? `:${line}` : ""}.` };
    }
    case "add": {
      const node = get(name) ?? { name, knowledge: [], spans: [], links: [] };
      if (values.file.length !== values.lines.length) throw new Error("give one --lines FROM-TO for each --file");
      if (!values.file.length && !values.know.length && !values.link.length) {
        throw new Error("add needs --file and --lines, --know or --link");
      }
      values.file.forEach((f, i) => {
        const file = rel(f);
        const lines = readLines(cwd, file);
        if (!lines) throw new Error(`${file} is not a text file in ${cwd}`);
        const [from, to = from] = values.lines[i].split("-").map(Number);
        node.spans = [...node.spans.filter((s) => s.file !== file), makeSpan(file, lines, from, to)];
      });
      for (const k of values.know.map((k) => k.trim()).filter(Boolean)) {
        if (!node.knowledge.includes(k)) node.knowledge.push(k);
      }
      for (const l of values.link) {
        if (!NODE_NAME.test(l) || l === node.name) throw new Error(`--link ${l}: give another node's name`);
        if (!node.links.includes(l)) node.links.push(l);
      }
      saveNode(cwd, node);
      const all = [...nodes.filter((n) => n.name !== node.name), node];
      const missing = node.links.filter((l) => !all.some((n) => n.name === l));
      const note = missing.length ? `\nnote: no node yet for ${missing.join(", ")}` : "";
      return { out: `${show(node, all)}${note}` };
    }
    case "rm": {
      const node = get(name);
      if (!node) throw new Error(`no node ${name}: fgraph find lists them`);
      if (!values.file.length && !values.know.length && !values.link.length) {
        removeNode(cwd, node.name);
        // Links to it would lead nowhere.
        for (const n of nodes.filter((x) => x.links.includes(node.name))) {
          saveNode(cwd, { ...n, links: n.links.filter((l) => l !== node.name) });
        }
        return { out: `removed ${node.name}` };
      }
      const files = new Set(values.file.map(rel));
      const drop = new Set(values.know.map(Number));
      for (const n of drop) {
        if (!(n >= 1 && n <= node.knowledge.length))
          throw new Error(`--know ${n}: ${node.name} has ${node.knowledge.length}`);
      }
      const next = {
        ...node,
        spans: node.spans.filter((s) => !files.has(s.file)),
        knowledge: node.knowledge.filter((_, i) => !drop.has(i + 1)),
        links: node.links.filter((l) => !values.link.includes(l)),
      };
      saveNode(cwd, next);
      return { out: show(next, nodes) };
    }
    case "check": {
      const stale = nodes.filter((n) => n.spans.some((s) => s.stale));
      if (!stale.length) return { out: `All ${nodes.length} nodes match their lines.` };
      return {
        out: [
          "These nodes cover lines that are gone. Fix each: fgraph add NODE --file PATH --lines FROM-TO for where it is now, fgraph rm NODE --file PATH, or fgraph rm NODE.",
          ...stale.map((n) => show(n, nodes)),
        ].join("\n"),
        code: 1,
      };
    }
    default:
      throw new Error(`unknown command ${cmd}\n\n${USAGE}`);
  }
}

if (import.meta.main) {
  try {
    const { out, code = 0 } = run(process.argv.slice(2));
    console.log(out);
    process.exitCode = code;
  } catch (err) {
    console.error(`fgraph: ${(err as Error).message}`);
    process.exitCode = 2;
  }
}

export { run as fgraph };
