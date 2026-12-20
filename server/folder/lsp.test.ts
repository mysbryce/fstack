import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "bun:test";
import { complete, plain, readMessages, stopServers, toSuggestions } from "./lsp.ts";

const frame = (m: unknown) => {
  const body = JSON.stringify(m);
  return `Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`;
};

test("messages split on their byte length and keep a cut-off one for later", () => {
  const all = Buffer.from(frame({ id: 1, result: "ไทย" }) + "Bad: 1\r\n\r\n" + frame({ id: 2 }) + frame({ id: 3 }));
  const cut = all.length - 5;
  const [first, rest] = readMessages(all.subarray(0, cut));
  assert.deepEqual(first, [{ id: 1, result: "ไทย" }, { id: 2 }]);
  const [second, left] = readMessages(Buffer.concat([rest, all.subarray(cut)]));
  assert.deepEqual(second, [{ id: 3 }]);
  assert.equal(left.length, 0);
  assert.deepEqual(readMessages(Buffer.from("Content-Length: 3\r\n\r\nnop" + frame({ id: 4 })))[0], [{ id: 4 }]);
});

test("snippets become plain text", () => {
  assert.equal(plain("log(${1:message}, ${2:args})$0"), "log(message, args)");
  assert.equal(plain("${1:a${2:b}}c"), "abc");
  assert.equal(plain("${1|one,two|} \\$x"), "one $x");
});

test("suggestions go on from the word before the caret, in its case first", () => {
  const items = [
    { label: "toString", kind: 2, sortText: "1" },
    { label: "TOP", sortText: "0" },
    { label: "other" },
    {
      label: "toFixed",
      sortText: "3",
      insertText: "toFixed(${1:digits})",
      insertTextFormat: 2,
      detail: "(digits?: number)\nmore",
    },
    {
      label: "to-do",
      sortText: "2",
      textEdit: { range: { start: { line: 0, character: 1 }, end: { line: 0, character: 4 } }, newText: '["to-do"]' },
    },
  ];
  const r = toSuggestions({ items, isIncomplete: false }, "n.to", 4);
  assert.deepEqual(
    r.items.map((s) => s.label),
    ["toString", "to-do", "toFixed", "TOP"],
  );
  assert.deepEqual(r.items[2], { label: "toFixed", insert: "toFixed(digits)", detail: "(digits?: number)" });
  assert.equal(r.items[1].from, 1);
  assert.equal(r.incomplete, false);
  assert.equal(
    toSuggestions(
      Array.from({ length: 250 }, (_, i) => ({ label: `a${i}` })),
      "a",
      1,
    ).incomplete,
    true,
  );
  assert.deepEqual(toSuggestions(null, "", 0), { items: [], incomplete: false });
});

test("TypeScript's own server completes from the editor's unsaved text", async () => {
  const dir = mkdtempSync(path.join(tmpdir(), "fstack-lsp-"));
  try {
    writeFileSync(path.join(dir, "a.ts"), "");
    writeFileSync(path.join(dir, "notes.txt"), "");
    const r = await complete(dir, "a.ts", 'const s = "x";\ns.toU', 1, 5);
    assert.ok(r?.items.some((s) => s.label === "toUpperCase"));
    assert.equal(await complete(dir, "notes.txt", "x", 0, 1), null);
    assert.equal(await complete(dir, "../a.ts", "x", 0, 1), null);
  } finally {
    await stopServers();
    rmSync(dir, { recursive: true, force: true });
  }
}, 60_000);
