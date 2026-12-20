import assert from "node:assert/strict";
import { test } from "bun:test";
import type { GraphNode } from "@shared/types";
import { filterNodes, layout } from "./graph-layout";

const node = (name: string, links: string[] = [], file = "a.ts", know = ""): GraphNode => ({
  name,
  knowledge: know ? [know] : [],
  spans: [{ file, from: 1, to: 2, head: "", tail: "" }],
  links,
});

test("linked nodes settle closer than unlinked ones, the same way every time", () => {
  const nodes = [node("a", ["b"]), node("b"), node("c"), node("d", ["missing", "d"])];
  const pos = layout(nodes);
  const gap = (p: string, q: string) => Math.hypot(pos.get(p)!.x - pos.get(q)!.x, pos.get(p)!.y - pos.get(q)!.y);
  assert.ok(gap("a", "b") < gap("a", "c"));
  assert.ok([...pos.values()].every((p) => Number.isFinite(p.x) && Number.isFinite(p.y)));
  assert.deepEqual(layout(nodes), pos);
  assert.equal(layout([]).size, 0);
});

test("filter keeps nodes that hold every word in their name, files or knowledge", () => {
  const nodes = [node("cart-total", [], "src/cart.ts", "Sums the cart"), node("pay", [], "src/pay.ts", "Charges")];
  assert.deepEqual(
    filterNodes(nodes, "CART sums").map((n) => n.name),
    ["cart-total"],
  );
  assert.deepEqual(
    filterNodes(nodes, "src/").map((n) => n.name),
    ["cart-total", "pay"],
  );
  assert.equal(filterNodes(nodes, "").length, 2);
});
