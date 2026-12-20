import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "bun:test";
import { runAgent, type ApiEvent, type ApiTurn } from "./agent.ts";
import { allowedCommand, fromClixml, pathIn, toolSet } from "./tools.ts";

const tmp = () => mkdtempSync(path.join(os.tmpdir(), "fstack-api-"));
const tool = (cwd: string, name: string, permission: "read" | "edit" | "full" = "edit") =>
  toolSet(cwd, permission, ["npm test"]).find((t) => t.name === name)!;

test("the edit level runs only plain commands that start with an allowed prefix", () => {
  const allow = ["npm test", "git status"];
  for (const ok of ["npm test", "npm test -- --watch", "git status -s"])
    assert.equal(allowedCommand(ok, allow), true, ok);
  for (const no of [
    "npm testing",
    "rm -rf x",
    "npm test; rm x",
    "npm test | tee x",
    "npm test > x",
    "git status\nrm x",
    "npm test $(rm x)",
  ]) {
    assert.equal(allowedCommand(no, allow), false, no);
  }
});

test("file tools stay in the workspace folder below full permission", () => {
  const cwd = tmp();
  assert.equal(pathIn(cwd, "a/b.txt", false), path.join(realpathSync.native(cwd), "a", "b.txt"));
  assert.throws(() => pathIn(cwd, "../x.txt", false), /outside the workspace/);
  assert.throws(() => pathIn(cwd, path.join(os.tmpdir(), "elsewhere.txt"), false), /outside the workspace/);
  assert.equal(pathIn(cwd, "../x.txt", true), path.resolve(cwd, "../x.txt"));
});

test("each permission level gets its own tools", () => {
  const cwd = tmp();
  const names = (p: "read" | "edit" | "full", allow: string[]) => toolSet(cwd, p, allow).map((t) => t.name);
  assert.deepEqual(names("read", []), ["read", "grep", "find", "ls"]);
  // Read only gets a shell for commands that only read, such as fgraph find.
  assert.deepEqual(names("read", ["fgraph find"]), ["read", "grep", "find", "ls", "shell"]);
  assert.deepEqual(names("edit", []), ["read", "write", "edit", "grep", "find", "ls"]);
  assert.deepEqual(names("edit", ["npm test"]), ["read", "write", "edit", "shell", "grep", "find", "ls"]);
  assert.deepEqual(names("full", []), ["read", "write", "edit", "shell", "grep", "find", "ls"]);
});

test("edit matches on \\n endings and keeps a CRLF file CRLF", async () => {
  const cwd = tmp();
  writeFileSync(path.join(cwd, "f.txt"), "a\r\nb\r\nc\r\nb2\r\n");
  const edit = tool(cwd, "edit");
  await edit.run({
    path: "f.txt",
    edits: [
      { oldText: "b\nc", newText: "B\nC" },
      { oldText: "a", newText: "A" },
    ],
  });
  assert.equal(readFileSync(path.join(cwd, "f.txt"), "utf8"), "A\r\nB\r\nC\r\nb2\r\n");
  assert.throws(() => edit.run({ path: "f.txt", edits: [{ oldText: "\n", newText: "x" }] }), /more than once/);
  assert.throws(
    () =>
      edit.run({
        path: "f.txt",
        edits: [
          { oldText: "A\nB", newText: "x" },
          { oldText: "B\nC", newText: "y" },
        ],
      }),
    /overlap/,
  );
  assert.throws(() => edit.run({ path: "f.txt", edits: [{ oldText: "zzz", newText: "x" }] }), /not in f.txt/);
});

test("read, grep, find and ls work on a folder that is not a git repo", async () => {
  const cwd = tmp();
  await tool(cwd, "write").run({ path: "src/a.ts", content: "one\ntwo\nthree\n" });
  await tool(cwd, "write").run({ path: "src/b.md", content: "two words\n" });
  assert.equal(
    await tool(cwd, "read").run({ path: "src/a.ts", offset: 2, limit: 1 }),
    "two\n\n[lines 2-2 of 4; offset=3 reads on]",
  );
  assert.equal(await tool(cwd, "grep").run({ pattern: "two", glob: "*.ts" }), "src/a.ts:2: two");
  assert.equal(
    await tool(cwd, "grep").run({ pattern: "TWO", ignoreCase: true, path: "src/b.md" }),
    "src/b.md:1: two words",
  );
  assert.equal(await tool(cwd, "find").run({ pattern: "*.md" }), "src/b.md");
  assert.equal(await tool(cwd, "ls").run({ path: "." }), "src/");
});

/** A provider that answers each request with the next script entry: SSE chunks, or a status with a body. */
function mockProvider(
  script: ({ chunks: object[] } | { status: number; body: object; headers?: Record<string, string> })[],
) {
  const requests: { body: any; auth?: string }[] = [];
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(req) {
      requests.push({ body: await req.json(), auth: req.headers.get("authorization") ?? undefined });
      const step = script[requests.length - 1];
      if ("status" in step) return Response.json(step.body, { status: step.status, headers: step.headers });
      const sse = step.chunks.map((c) => `data: ${JSON.stringify(c)}\n\n`).join("") + "data: [DONE]\n\n";
      return new Response(sse, { headers: { "content-type": "text/event-stream" } });
    },
  });
  const close = () => void server.stop(true);
  return { requests, close, baseUrl: `http://127.0.0.1:${server.port}/v1` };
}

async function run(turn: Partial<ApiTurn>, cwd: string, dir: string, baseUrl: string, params = {}) {
  const events: ApiEvent[] = [];
  const target = { id: "p/m", baseUrl, apiKey: "k", model: "m", params };
  const full: ApiTurn = {
    model: "p/m",
    effort: "",
    permission: "edit",
    allow: [],
    resumeId: null,
    prompt: "go",
    ...turn,
  };
  await runAgent(full, cwd, target, (e) => events.push(e), dir);
  return events;
}

test("the agent runs a streamed tool call, sends its result back and ends on the reply", async () => {
  const cwd = tmp();
  const dir = tmp();
  const call = (args: string, head = {}, name?: string) => ({
    choices: [
      { delta: { tool_calls: [{ index: 0, ...head, function: { ...(name ? { name } : {}), arguments: args } }] } },
    ],
  });
  const p = mockProvider([
    { chunks: [call('{"path":"out.txt",', { id: "c1", type: "function" }, "write"), call('"content":"hi"}')] },
    {
      chunks: [
        { choices: [{ delta: { reasoning_content: "thinking" } }] },
        { choices: [{ delta: { content: "do" } }] },
        { choices: [{ delta: { content: "ne" } }] },
        {
          choices: [],
          usage: { prompt_tokens: 10, completion_tokens: 2, prompt_tokens_details: { cached_tokens: 4 } },
        },
      ],
    },
    { chunks: [{ choices: [{ delta: { content: "again" } }] }] },
  ]);
  try {
    const events = await run({}, cwd, dir, p.baseUrl, { reasoning_effort: "high", stream_options: null });
    assert.equal(readFileSync(path.join(cwd, "out.txt"), "utf8"), "hi");
    const session = events.find((e) => e.type === "session") as { id: string };
    assert.deepEqual(
      events.filter((e) => e.type !== "session"),
      [
        { type: "model", id: "p/m" },
        { type: "tool", text: "write out.txt" },
        { type: "thinking", text: "thinking" },
        { type: "text", text: "do" },
        { type: "text", text: "ne" },
        { type: "usage", input: 10, cached: 4, output: 2 },
        { type: "text", text: "\n\n" },
        { type: "done", text: "done" },
      ],
    );
    const [first, second] = p.requests;
    assert.equal(first.auth, "Bearer k");
    assert.equal(first.body.model, "m");
    assert.equal(first.body.reasoning_effort, "high");
    assert.equal(first.body.stream, true);
    assert.equal("stream_options" in first.body, false);
    assert.equal(first.body.messages[0].role, "system");
    assert.deepEqual(first.body.messages.slice(1), [{ role: "user", content: "go" }]);
    assert.deepEqual(second.body.messages.slice(-1), [
      { role: "tool", tool_call_id: "c1", content: "wrote 2 bytes to out.txt" },
    ]);

    // Resuming sends the earlier conversation first.
    await run({ resumeId: session.id, prompt: "more" }, cwd, dir, p.baseUrl);
    const roles = p.requests[2].body.messages.map((m: { role: string }) => m.role);
    assert.deepEqual(roles, ["system", "user", "assistant", "tool", "assistant", "user"]);
  } finally {
    p.close();
  }
});

test("a provider error ends the turn with its status, so the retry rules can read it", async () => {
  const p = mockProvider([
    { status: 429, body: { error: { message: "Rate limit reached" } }, headers: { "retry-after": "7" } },
  ]);
  try {
    const events = await run({}, tmp(), tmp(), p.baseUrl);
    assert.deepEqual(events.at(-1), {
      type: "done",
      text: "",
      error: "HTTP 429 Too Many Requests: Rate limit reached (retry-after: 7)",
    });
  } finally {
    p.close();
  }
  const missing = await run({ resumeId: "nope" }, tmp(), tmp(), "http://127.0.0.1:9");
  assert.deepEqual(missing, [{ type: "done", text: "", error: "conversation nope not found" }]);
});

test("read shows an image to the model, and a model that refuses images gets notes instead", async () => {
  const cwd = tmp();
  const png = Buffer.from("89504e470d0a1a0a0000000d49484452", "hex");
  writeFileSync(path.join(cwd, "a.png"), png);
  const read = (id: string) => ({
    chunks: [
      {
        choices: [
          {
            delta: {
              tool_calls: [
                { index: 0, id, type: "function", function: { name: "read", arguments: '{"path":"a.png"}' } },
              ],
            },
          },
        ],
      },
    ],
  });
  const p = mockProvider([
    read("c1"),
    { status: 400, body: { error: { message: "image input is not supported" } } },
    read("c2"),
    { chunks: [{ choices: [{ delta: { content: "seen" } }] }] },
  ]);
  try {
    const events = await run({}, cwd, tmp(), p.baseUrl);
    assert.deepEqual(events.at(-1), { type: "done", text: "seen" });
    const shown = p.requests[1].body.messages.at(-1);
    assert.equal(shown.role, "user");
    assert.deepEqual(shown.content, [
      { type: "text", text: "a.png: image, 1 KB, shown below" },
      { type: "image_url", image_url: { url: `data:image/png;base64,${png.toString("base64")}` } },
    ]);
    const retried = p.requests[2].body.messages;
    assert.equal(
      retried.some((m: { content: unknown }) => Array.isArray(m.content)),
      false,
    );
    assert.equal(
      retried.at(-1).content,
      "a.png: image, 1 KB, shown below\n(image left out: this model does not take images)",
    );
    const last = p.requests[3].body.messages;
    assert.deepEqual(last.at(-1), {
      role: "tool",
      tool_call_id: "c2",
      content: "a.png: image, 1 KB (image left out: this model does not take images)",
    });
  } finally {
    p.close();
  }
});

test("PowerShell's CLIXML errors read as their text, without progress records", () => {
  const raw =
    'out\r\n#< CLIXML\r\n<Objs Version="1.1.0.1" xmlns="x"><Obj S="progress" RefId="0"><TN RefId="0"><T>A</T></TN></Obj>' +
    '<S S="Error">bad &amp; &lt;worse&gt;_x000D__x000A_</S><S S="Error">    + CategoryInfo : x_x000D__x000A_</S></Objs>';
  assert.equal(fromClixml(raw), "out\r\nbad & <worse>\r\n    + CategoryInfo : x\r\n");
  assert.equal(fromClixml("plain\n"), "plain\n");
});
