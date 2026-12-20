import assert from "node:assert/strict";
import { test } from "bun:test";
import { parseProvider } from "./validate.ts";

test("a provider keeps each model's own efforts and the JSON each one sends", () => {
  const input = {
    name: " Local ",
    baseUrl: "http://127.0.0.1:1234/v1",
    models: [
      { id: "qwen/coder", label: "", efforts: [{ name: "deep", params: { reasoning_effort: "high", top_p: 0.9 } }] },
    ],
  };
  assert.deepEqual(parseProvider(input), {
    name: "Local",
    baseUrl: "http://127.0.0.1:1234/v1",
    models: [
      { id: "qwen/coder", label: "", efforts: [{ name: "deep", params: { reasoning_effort: "high", top_p: 0.9 } }] },
    ],
  });
  // A key left out keeps the saved one; a key sent is kept, even blank.
  assert.equal("apiKey" in parseProvider(input), false);
  assert.equal(parseProvider({ ...input, apiKey: "" }).apiKey, "");
});

test("a provider with a bad URL, model, effort or duplicate is refused", () => {
  const ok = { name: "p", baseUrl: "https://x.dev/v1", models: [] };
  const model = (m: object) => ({ ...ok, models: [{ id: "m", label: "", efforts: [], ...m }] });
  const key = (b: object) => {
    try {
      parseProvider(b);
    } catch (err) {
      return (err as { key: string }).key;
    }
  };
  assert.equal(key({ ...ok, name: " " }), "err.providerName");
  assert.equal(key({ ...ok, baseUrl: "ftp://x" }), "err.baseUrl");
  assert.equal(key(model({ id: "a b" })), "err.modelId");
  assert.equal(key(model({ efforts: [{ name: "x y", params: {} }] })), "err.effortName");
  assert.equal(key(model({ efforts: [{ name: "x", params: [] }] })), "err.effortParams");
  assert.equal(
    key(
      model({
        efforts: [
          { name: "x", params: {} },
          { name: "x", params: {} },
        ],
      }),
    ),
    "err.duplicate",
  );
  assert.equal(
    key({
      ...ok,
      models: [
        { id: "m", efforts: [] },
        { id: "m", efforts: [] },
      ],
    }),
    "err.duplicate",
  );
});
