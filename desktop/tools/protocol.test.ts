import { expect, test } from "bun:test";
import path from "node:path";
import { DIR, generate } from "./protocol.ts";

test("the protocol fixtures are what protocol.ts makes", async () => {
  for (const [file, text] of Object.entries(generate())) {
    expect(await Bun.file(path.join(DIR, file)).text(), file).toBe(text);
  }
});

test("the protocol fixtures hold every kind of reply block and every report status and member action", () => {
  const parsed = JSON.parse(generate()["parse-dispatches.json"]) as { output: Record<string, any> }[];
  const seen = (pick: (o: Record<string, any>) => unknown[]) => new Set(parsed.flatMap((c) => pick(c.output)));
  expect(seen((o) => [o.report?.status])).toEqual(new Set(["done", "partial", "blocked", "failed", undefined]));
  expect(seen((o) => o.members.map((m: { action: string }) => m.action))).toEqual(new Set(["stop", "reset", "remove"]));
  expect(seen((o) => [o.shared !== undefined, o.plan !== undefined, o.dispatches.length > 0])).toEqual(
    new Set([true, false]),
  );
});
