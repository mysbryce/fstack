import { expect, test } from "bun:test";
import { complete, indentUnit, lineStart, narrow, reindent, selectedLines } from "./edit.ts";

test("selected lines", () => {
  const text = "one\ntwo\nthree\n";
  expect(selectedLines(text, 2, 2)).toBeNull();
  expect(selectedLines(text, 0, 3)).toEqual([1, 1]);
  expect(selectedLines(text, 5, 10)).toEqual([2, 3]);
  // A selection of whole lines ends at the next line's start.
  expect(selectedLines(text, 0, 8)).toEqual([1, 2]);
});

test("line start", () => {
  expect(lineStart("\nab", 0)).toBe(0);
  expect(lineStart("\nab", 2)).toBe(1);
  expect(lineStart("a\nb\nc", 4)).toBe(4);
});

test("indent unit", () => {
  expect(indentUnit("a\n\tb")).toBe("\t");
  expect(indentUnit("def f():\n    return 1")).toBe("    ");
  expect(indentUnit("none")).toBe("  ");
});

test("indent and outdent lines", () => {
  const text = "a\n  b\n\nc\n";
  expect(reindent(text, 0, 1, "  ", false)).toBeNull();
  expect(reindent(text, 0, 7, "  ", false)).toEqual({ from: 0, to: 7, text: "  a\n    b\n\n" });
  expect(reindent(text, 3, 4, "  ", true)).toEqual({ from: 2, to: 4, text: "" });
  expect(reindent("\tx", 1, 1, "\t", true)).toEqual({ from: 0, to: 1, text: "" });
});

test("completions", () => {
  const words = new Set(["count", "Counter", "countAll", "cart", "co"]);
  expect(complete(words, "co")).toEqual(["count", "countAll", "Counter"]);
  expect(complete(words, "count")).toEqual(["countAll", "Counter"]);
  expect(complete(words, "x")).toEqual([]);
});

test("a server's suggestions narrow as the word grows, its case first", () => {
  const s = (label: string) => ({ label, insert: label });
  const items = [s("Total"), s("toString"), s("other"), s("to-do"), s("total")];
  expect(narrow(items, "to").map((x) => x.label)).toEqual(["toString", "to-do", "total", "Total"]);
  expect(narrow(items, "tot").map((x) => x.label)).toEqual(["total", "Total"]);
  expect(narrow([s("total")], "total")).toEqual([]);
});
