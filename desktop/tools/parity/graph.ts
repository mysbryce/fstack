// A code graph with a lot in it, for the screens that need one: many nodes, a search that matches most of them, and
// nodes whose name or file path is longer than the side list. Both sides read the folder this writes into.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

/** A file with a path that does not fit in the side list, which the long node's span points into. */
export const LONG_FILE = "web/features/checkout/summary/order-summary-line-item-breakdown-panel-with-a-long-name.ts";
export const LONG_NODE = "order-summary-line-item-breakdown-panel-that-goes-past-the-edge-of-the-list";

const PARTS = ["cart", "line", "discount", "subtotal", "total", "limit", "price", "quantity", "sku", "checkout"];

/** Adds `count` nodes to the graph of `cwd`, over `web/cart.ts`, and the long one over a deep file. */
export function fillGraph(cwd: string, count = 60) {
  const lines = readFileSync(path.join(cwd, "web", "cart.ts"), "utf8").split("\n");
  const span = (file: string, from: number, to: number) => ({
    file,
    from,
    to,
    head: lines[from - 1].trim(),
    tail: lines[to - 1].trim(),
  });
  mkdirSync(path.join(cwd, ".fstack", "graph"), { recursive: true });
  mkdirSync(path.join(cwd, path.dirname(LONG_FILE)), { recursive: true });
  writeFileSync(path.join(cwd, LONG_FILE), lines.join("\n"));
  const names: string[] = [];
  for (let i = 0; i < count; i++)
    names.push(`${PARTS[i % PARTS.length]}-${PARTS[(i * 3 + 1) % PARTS.length]}-${i + 1}`);
  const save = (name: string, node: object) =>
    writeFileSync(path.join(cwd, ".fstack", "graph", `${name}.json`), JSON.stringify(node));
  names.forEach((name, i) => {
    const from = 13 + (i % 20);
    save(name, {
      knowledge: [
        `Part ${i + 1} of the cart: ${PARTS[i % PARTS.length]} for the ${PARTS[(i * 3 + 1) % PARTS.length]}.`,
      ],
      spans: [span("web/cart.ts", from, from + 2)],
      links: [names[(i + 1) % count], names[(i + 7) % count]],
    });
  });
  save(LONG_NODE, {
    knowledge: [
      "Breaks an order summary down line by line, with the discount taken off each one and the total rounded to whole cents at the end of the list.",
    ],
    spans: [span(LONG_FILE, 13, 17), span("web/cart.ts", 21, 30)],
    links: [names[0], names[1], names[2]],
  });
  names.push(LONG_NODE);
  return names;
}
