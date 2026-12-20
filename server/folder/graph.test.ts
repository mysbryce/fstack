import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "bun:test";
import { fgraph } from "./fgraph.ts";
import { anchor, findNodes, loadGraph, makeSpan } from "./graph.ts";

const lines = (s: string) => s.split("\n");

test("a span skips blank edge lines and refuses lines the file does not have", () => {
  const file = lines("a\n\nfunction total() {\n  return 1;\n}\n\nb");
  assert.deepEqual(makeSpan("x.ts", file, 2, 6), {
    file: "x.ts",
    from: 3,
    to: 5,
    head: "function total() {",
    tail: "}",
  });
  assert.throws(() => makeSpan("x.ts", file, 5, 9), /x\.ts, which has 7 lines/);
  assert.throws(() => makeSpan("x.ts", file, 0, 2));
});

test("a span follows its lines when they move, and goes stale when its first line is gone", () => {
  const span = makeSpan("x.ts", lines("function total() {\n  return 1;\n}"), 1, 3);
  // Two lines above it, and one more line inside it.
  assert.deepEqual(anchor(span, lines("// a\n// b\nfunction total() {\n  const n = 1;\n  return n;\n}")), {
    ...span,
    from: 3,
    to: 6,
  });
  // The nearest of two copies of its first line wins.
  const twice = lines("function total() {\n}\nx\nx\nx\nfunction total() {\n}");
  assert.equal(anchor({ ...span, from: 5, to: 6 }, twice).from, 6);
  assert.equal(anchor(span, lines("function sum() {\n}")).stale, true);
  assert.equal(anchor(span, undefined).stale, true);
  // Found again, it is no longer stale.
  assert.equal(anchor({ ...span, stale: true }, lines("function total() {\n}")).stale, undefined);
});

test("find ranks more matched words first, then name over file over knowledge", () => {
  const node = (name: string, file: string, know: string) => ({
    name,
    knowledge: [know],
    spans: [{ file, from: 1, to: 1, head: "", tail: "" }],
    links: [],
  });
  const nodes = [
    node("checkout", "src/pay.ts", "charges the cart"),
    node("cart-total", "src/cart.ts", "sums the cart with discounts"),
    node("discount", "src/cart.ts", "percent off"),
  ];
  assert.deepEqual(
    findNodes(nodes, "cart").map((n) => n.name),
    ["cart-total", "discount", "checkout"],
  );
  assert.deepEqual(
    findNodes(nodes, "cart discounts").map((n) => n.name),
    ["cart-total", "discount", "checkout"],
  );
  assert.deepEqual(findNodes(nodes, "nothing"), []);
});

test("fgraph adds, shows, finds, follows moved lines, and removes nodes with the links to them", () => {
  const cwd = mkdtempSync(path.join(tmpdir(), "fstack-graph-"));
  process.env.FSTACK_CWD = cwd;
  const src = path.join(cwd, "src");
  mkdirSync(src);
  writeFileSync(path.join(src, "cart.ts"), "export function total() {\n  return 1;\n}\n");
  // An older fstack ignored all of .fstack.
  mkdirSync(path.join(cwd, ".fstack"));
  writeFileSync(path.join(cwd, ".fstack/.gitignore"), "*\n");
  const f = path.join(src, "cart.ts");
  try {
    assert.match(fgraph(["find"]).out, /No code graph yet/);
    const added = fgraph([
      "add",
      "cart-total",
      "--file",
      f,
      "--lines",
      "1-3",
      "--know",
      "Sums the cart",
      "--link",
      "pay",
    ]);
    assert.match(added.out, /at src\/cart\.ts:1-3/);
    assert.match(added.out, /no node yet for pay/);
    assert.equal(readFileSync(path.join(cwd, ".fstack/.gitignore"), "utf8"), "attachments/\n.gitignore\n");
    fgraph(["add", "pay", "--know", "Charges the card"]);
    fgraph(["add", "cart-total", "--know", "Sums the cart", "--know", "Rounds down"]);
    const shown = fgraph(["show", "cart-total"]).out;
    assert.match(shown, /1\. Sums the cart\n {2}2\. Rounds down/);
    assert.match(fgraph(["show", "pay"]).out, /linked from: cart-total/);
    assert.match(fgraph(["find", "sums"]).out, /^cart-total {2}src\/cart\.ts:1-3/);
    assert.match(fgraph(["file", f, "2"]).out, /cart-total/);
    assert.match(fgraph(["file", f, "9"]).out, /No node covers/);

    writeFileSync(f, "// note\n\nexport function total() {\n  return 1;\n}\n");
    assert.deepEqual(fgraph(["check"]), { out: "All 2 nodes match their lines." });
    const saved = JSON.parse(readFileSync(path.join(cwd, ".fstack/graph/cart-total.json"), "utf8"));
    assert.deepEqual([saved.spans[0].from, saved.spans[0].to], [3, 5]);

    writeFileSync(f, "export const total = 1;\n");
    const stale = fgraph(["check"]);
    assert.equal(stale.code, 1);
    assert.match(stale.out, /src\/cart\.ts:3-5 \(stale/);
    assert.equal(loadGraph(cwd).find((n) => n.name === "cart-total")?.spans[0].stale, true);

    assert.match(fgraph(["rm", "cart-total", "--know", "1"]).out, /1\. Rounds down/);
    assert.throws(() => fgraph(["rm", "cart-total", "--know", "5"]), /has 1/);
    fgraph(["rm", "pay"]);
    assert.deepEqual(
      loadGraph(cwd).map((n) => [n.name, n.links]),
      [["cart-total", []]],
    );
    assert.throws(() => fgraph(["add", "Bad Name", "--know", "x"]), /node name/);
    assert.throws(
      () => fgraph(["add", "x", "--file", path.join(tmpdir(), "elsewhere.ts"), "--lines", "1"]),
      /not inside/,
    );
  } finally {
    delete process.env.FSTACK_CWD;
  }
});
