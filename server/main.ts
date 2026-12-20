import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { Server } from "bun";
import page from "../client/index.html";
import { AGENTS } from "../shared/types.ts";
import { AGY_ARG_LIMIT, getCatalog } from "./agents/cli.ts";
import { isLocale, translate, type Locale } from "../shared/i18n.ts";
import * as rt from "./runtime/index.ts";
import { installSkill, listSkills } from "./agents/skills.ts";
import { listCommands } from "./agents/commands.ts";
import { inside } from "./folder/changes.ts";
import { FSTACK_IGNORE, loadGraph } from "./folder/graph.ts";
import { listDir, listFolders, readImage, readView, writeText } from "./folder/files.ts";
import { complete } from "./folder/lsp.ts";
import { GitError, overview, parseOp, runOp, show } from "./folder/git.ts";
import { addProvider, deleteProvider, listProviders, updateProvider } from "./agents/api/providers.ts";
import { applyUpdate, updateInfo } from "./update/index.ts";
import { HttpError, parseBoardEdit, parseConfig, parseProvider, readJson, str } from "./validate.ts";

const PORT = Number(process.env.PORT) || 4317;
const HOST = "127.0.0.1";
const ALLOWED_HOSTS = new Set([`127.0.0.1:${PORT}`, `localhost:${PORT}`]);

/** The page sends its UI language so errors come back in it. */
function localeOf(req: Request): Locale {
  const v = req.headers.get("x-fstack-locale");
  return isLocale(v) ? v : "en";
}

const MAX_FILE = 20 * 1024 * 1024;

/** Writes an attached file under <cwd>/.fstack/attachments and returns its path relative to cwd, for the message. */
function saveAttachment(cwd: string, name: string, base64: string): string {
  const data = Buffer.from(base64, "base64");
  if (!data.length) throw new HttpError(400, "err.emptyFile");
  if (data.length > MAX_FILE) throw new HttpError(413, "err.tooLarge");
  // basename drops any folder part; the rest keeps letters (Thai too), digits, dot, dash and underscore.
  const safe =
    path
      .basename(name)
      .normalize("NFC")
      .replace(/[^\p{L}\p{M}\p{N}._-]+/gu, "-")
      .replace(/^[.-]+/, "")
      .slice(-80) || "file";
  const root = path.join(cwd, ".fstack");
  // .fstack or attachments could be a link or junction to somewhere else: write only inside the workspace folder,
  // and check each level before making the next, so nothing is made outside either.
  mkdirSync(root, { recursive: true });
  if (!inside(cwd, ".fstack/.gitignore")) throw new HttpError(400, "err.attachOutside");
  mkdirSync(path.join(root, "attachments"), { recursive: true });
  if (!inside(cwd, ".fstack/attachments/file")) throw new HttpError(400, "err.attachOutside");
  // "wx" never follows a link already there, also a broken one.
  try {
    writeFileSync(path.join(root, ".gitignore"), FSTACK_IGNORE, { flag: "wx" });
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== "EEXIST") throw err;
  }
  const stamp = new Date().toISOString().replace(/[-:]/g, "").replace("T", "-").slice(0, 15);
  for (let i = 0; ; i++) {
    const file = path.join(root, "attachments", `${stamp}${i ? `-${i}` : ""}-${safe}`);
    try {
      writeFileSync(file, data, { flag: "wx" });
      // Full path: the folder may be given relative to the server, and a queued message may outlive a folder change.
      return path.resolve(file).split(path.sep).join("/");
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== "EEXIST" || i > 50) throw err;
    }
  }
}

const send = (status: number, body: unknown) => Response.json(body ?? null, { status });

/**
 * The API spawns agents that can run commands, so only this machine's own page may call it:
 * a Host check stops DNS rebinding, and requiring JSON plus a same-origin Origin stops cross-site form posts.
 */
function guard(req: Request) {
  const host = req.headers.get("host") ?? "";
  if (!ALLOWED_HOSTS.has(host)) throw new HttpError(403, "err.forbidden");
  if (req.method === "GET") return;
  if (!req.headers.get("content-type")?.startsWith("application/json")) throw new HttpError(415, "err.contentType");
  const origin = req.headers.get("origin");
  if (origin && origin !== `http://${host}`) throw new HttpError(403, "err.forbidden");
}

function workspaceFor(id: string) {
  const w = rt.getRuntime(id);
  if (!w) throw new HttpError(404, "err.noWorkspace");
  return w;
}

function stream(req: Request, server: Server<undefined>, id: string) {
  const w = workspaceFor(id);
  server.timeout(req, 0); // the stream stays open while the page does; pings keep proxies from closing it
  const bytes = new TextEncoder();
  let stop = () => {};
  const body = new ReadableStream<Uint8Array>({
    start(c) {
      const write = (text: string) => c.enqueue(bytes.encode(text));
      const event = (e: unknown) => write(`data: ${JSON.stringify(e)}\n\n`);
      event({ type: "snapshot", state: rt.snapshot(w) });
      const off = rt.subscribe(w, event);
      const ping = setInterval(() => write(": ping\n\n"), 20_000);
      stop = () => {
        off();
        clearInterval(ping);
      };
    },
    // Bun cancels the stream when the page goes away.
    cancel: () => stop(),
  });
  return new Response(body, { headers: { "content-type": "text/event-stream", "cache-control": "no-cache" } });
}

async function api(req: Request, server: Server<undefined>): Promise<Response> {
  guard(req);
  const url = new URL(req.url);
  const parts = url.pathname.split("/").filter(Boolean).slice(1); // drop "api"
  const [resource, id, action] = parts;
  const m = req.method;

  if (resource === "catalog" && m === "GET") return send(200, await getCatalog());
  if (resource === "folders" && m === "GET") {
    const dir = url.searchParams.get("path") ?? "";
    const list = listFolders(dir);
    if (!list) throw new HttpError(400, "err.folder", { path: dir });
    return send(200, list);
  }
  if (resource === "update") {
    if (m === "GET") return send(200, await updateInfo(localeOf(req)));
    if (m === "POST") {
      server.timeout(req, 0); // fetching, installing packages and the restart take longer than the idle limit
      return send(200, await applyUpdate());
    }
    throw new HttpError(405, "err.method");
  }
  if (resource === "providers") {
    if (!id && m === "GET") return send(200, listProviders());
    if (!id && m === "POST") return send(201, addProvider(parseProvider(await readJson(req))));
    const p = id && m === "PUT" ? updateProvider(id, parseProvider(await readJson(req))) : null;
    if (p) return send(200, p);
    if (id && m === "DELETE" && deleteProvider(id)) return send(200, { ok: true });
    throw new HttpError(404, "err.notFound");
  }
  if (resource !== "workspaces") throw new HttpError(404, "err.notFound");

  if (!id) {
    if (m === "GET") return send(200, rt.listWorkspaces());
    if (m === "POST") return send(201, rt.createWorkspace(parseConfig(await readJson(req))));
  } else if (!action) {
    const w = workspaceFor(id);
    if (m === "PUT") return send(200, rt.updateWorkspace(w, parseConfig(await readJson(req))));
    if (m === "DELETE") {
      rt.deleteWorkspace(w);
      return send(200, { ok: true });
    }
  } else if (action === "stream" && m === "GET") {
    return stream(req, server, id);
  } else if (action === "commands" && m === "GET") {
    const agent = url.searchParams.get("agent");
    if (!AGENTS.includes(agent as never)) throw new HttpError(400, "err.agent", { field: "agent" });
    return send(200, listCommands(agent as (typeof AGENTS)[number], workspaceFor(id).workspace.cwd));
  } else if (action === "files" && m === "POST") {
    const w = workspaceFor(id);
    const body = await readJson(req, MAX_FILE * 1.4);
    return send(200, {
      path: saveAttachment(w.workspace.cwd, str(body.name, "name", 500), str(body.data, "data", MAX_FILE * 1.4)),
    });
  } else if (action === "changes" && m === "GET") {
    return send(200, await rt.changes(workspaceFor(id)));
  } else if (action === "diff" && m === "GET") {
    const file = url.searchParams.get("path") ?? "";
    const diff = await rt.diffOf(workspaceFor(id), file);
    if (!diff) throw new HttpError(404, "err.noFile", { path: file });
    return send(200, diff);
  } else if (action === "tree" && m === "GET") {
    const list = await listDir(workspaceFor(id).workspace.cwd, url.searchParams.get("dir") ?? "");
    if (!list) throw new HttpError(404, "err.noFile", { path: url.searchParams.get("dir") ?? "" });
    return send(200, list);
  } else if (action === "file" && m === "GET") {
    const file = url.searchParams.get("path") ?? "";
    const view = readView(workspaceFor(id).workspace.cwd, file);
    if (!view) throw new HttpError(404, "err.noFile", { path: file });
    return send(200, view);
  } else if (action === "file" && m === "PUT") {
    const body = await readJson(req, 4_000_000);
    const file = str(body.path, "path", 4000);
    if (body.mtime !== undefined && typeof body.mtime !== "number")
      throw new HttpError(400, "err.number", { field: "mtime" });
    const view = writeText(workspaceFor(id).workspace.cwd, file, str(body.text, "text", 3_000_000), body.mtime);
    if (view === "changed") throw new HttpError(409, "err.fileChanged", { path: file });
    if (!view) throw new HttpError(404, "err.noEdit", { path: file });
    // The code graph follows lines the edit moved.
    try {
      loadGraph(workspaceFor(id).workspace.cwd, true);
    } catch {
      // A graph that cannot be written stays as it is; the file is saved.
    }
    return send(200, view);
  } else if (action === "complete" && m === "POST") {
    const body = await readJson(req, 4_000_000);
    const [line, character] = [body.line, body.character];
    for (const [field, v] of [
      ["line", line],
      ["character", character],
    ] as const)
      if (!Number.isInteger(v) || v < 0) throw new HttpError(400, "err.number", { field });
    const file = str(body.path, "path", 4000);
    const text = str(body.text, "text", 3_000_000);
    return send(200, await complete(workspaceFor(id).workspace.cwd, file, text, line, character));
  } else if (action === "graph" && m === "GET") {
    return send(200, loadGraph(workspaceFor(id).workspace.cwd));
  } else if (action === "raw" && m === "GET") {
    const file = url.searchParams.get("path") ?? "";
    const img = readImage(workspaceFor(id).workspace.cwd, file);
    if (!img) throw new HttpError(404, "err.noFile", { path: file });
    // An SVG opened on its own runs no script and reaches nothing: it shares this API's origin.
    return new Response(img.data as Uint8Array<ArrayBuffer>, {
      headers: {
        "content-type": img.type,
        "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        "x-content-type-options": "nosniff",
        "cache-control": "no-cache",
      },
    });
  } else if (action === "git") {
    const w = workspaceFor(id);
    try {
      if (m === "GET" && !parts[3]) return send(200, await overview(w.workspace.cwd));
      if (m === "GET" && parts[3] === "show")
        return send(200, await show(w.workspace.cwd, url.searchParams.get("ref") ?? ""));
      if (m === "POST" && !parts[3]) {
        const op = parseOp(await readJson(req));
        await runOp(
          w.workspace.cwd,
          op,
          w.sessions.some((s) => s.status === "running"),
        );
        return send(200, { ok: true });
      }
    } catch (err) {
      if (err instanceof GitError) throw new HttpError(409, err.key, err.params);
      throw err;
    }
  } else if (action === "baseline" && m === "POST") {
    await rt.resetBaseline(workspaceFor(id));
    return send(200, { ok: true });
  } else if (action === "review" && m === "POST") {
    const w = workspaceFor(id);
    const body = await readJson(req);
    if (!Number.isInteger(body.id) || typeof body.approve !== "boolean") throw new HttpError(400, "err.json");
    // Approval checks models and efforts against the catalog: wait for it after a restart instead of skipping them.
    if (body.approve) await getCatalog();
    // Deciding twice, or after a reload showed an old card, is a no-op.
    const done = rt.decideReview(w, body.id, body.approve, str(body.note ?? "", "note", 5000).trim());
    return send(200, { ok: true, done });
  } else if (action === "skills" && m === "GET") {
    return send(200, listSkills(workspaceFor(id).workspace.cwd));
  } else if (action === "skills" && m === "POST") {
    const w = workspaceFor(id);
    const body = await readJson(req);
    const name = str(body.name, "name", 64);
    const done = installSkill(w.workspace.cwd, name, body.everywhere === true);
    if (!done) throw new HttpError(404, "err.noSkill", { name });
    rt.note(w, "note.skillInstalled", { skill: name, paths: done.paths.join(", ") });
    return send(200, done.skill);
  } else if (action === "shared" && m === "PUT") {
    const w = workspaceFor(id);
    rt.setShared(w, str((await readJson(req)).text, "text", 50_000), "user");
    return send(200, { ok: true });
  } else if (m === "POST") {
    const w = workspaceFor(id);
    const body = await readJson(req);
    if (action === "messages") {
      const text = str(body.text, "text", 200_000).trim();
      if (!text) throw new HttpError(400, "err.emptyMessage");
      const to = str(body.to, "to", 32);
      const agent = body.agent === undefined ? undefined : AGENTS.find((a) => a === body.agent);
      if (body.agent !== undefined && !agent) throw new HttpError(400, "err.json");
      const sent = rt.sendUserMessage(w, to, text, agent, body.bound === true);
      if (sent === "noSession") throw new HttpError(400, "err.noSession", { name: to });
      if (sent === "agentChanged")
        throw new HttpError(409, "err.agentChanged", {
          name: to,
          agent: w.sessions.find((s) => s.name === to)?.agent ?? "",
        });
      if (sent === "slashTooLong") throw new HttpError(400, "err.slashTooLong", { max: AGY_ARG_LIMIT });
      return send(200, { ok: true });
    }
    if (action === "stop") {
      rt.stop(w, body.name ? str(body.name, "name", 32) : undefined);
      return send(200, { ok: true });
    }
    if (action === "remove") {
      const name = str(body.name, "name", 32);
      if (!rt.removeWorker(w, name)) throw new HttpError(400, "err.noSession", { name });
      return send(200, { ok: true });
    }
    if (action === "resume") {
      rt.resume(w);
      return send(200, { ok: true });
    }
    if (action === "learn") {
      const to = str(body.to, "to", 32);
      const done = await rt.learnMyFlow(w, to, str(body.focus ?? "", "focus", 2000).trim());
      if (done === "noSession") throw new HttpError(400, "err.noSession", { name: to });
      if (done === "readOnly") throw new HttpError(409, "err.learnReadOnly");
      if (done === "outside") throw new HttpError(400, "err.learnOutside");
      return send(200, { ok: true });
    }
    if (action === "interrogate") {
      const done = await rt.interrogate(w, str(body.focus ?? "", "focus", 2000).trim());
      if (done === "noSession") throw new HttpError(400, "err.noSession", { name: "orchestrator" });
      if (done === "readOnly") throw new HttpError(409, "err.interrogateReadOnly");
      if (done === "outside") throw new HttpError(400, "err.interrogateOutside");
      return send(200, { ok: true });
    }
    if (action === "board") {
      if (!rt.editBoard(w, parseBoardEdit(body))) throw new HttpError(404, "err.noTask");
      return send(200, { ok: true });
    }
    if (action === "primary") {
      rt.usePrimary(w);
      return send(200, { ok: true });
    }
  }
  throw new HttpError(405, "err.method");
}

const prod = process.argv.includes("--prod");

/** The server an update restarts starts while the old one still holds the port, so a taken port is retried for 15 s. */
async function listen() {
  for (let tries = 0; ; tries++) {
    try {
      return Bun.serve({
        hostname: HOST,
        port: PORT,
        // An attachment is sent as base64 JSON, a third larger than the file.
        maxRequestBodySize: MAX_FILE * 1.5,
        // The page is bundled from client/ in memory: rebuilt with hot reload while developing, built once with --prod.
        development: prod ? false : { hmr: true, console: false },
        routes: {
          "/api/*": async (req, server) => {
            try {
              return await api(req, server);
            } catch (err) {
              const locale = localeOf(req);
              if (err instanceof HttpError) return send(err.status, { error: translate(locale, err.key, err.params) });
              console.error(err);
              return send(500, { error: translate(locale, "err.server", { message: (err as Error).message }) });
            }
          },
          // Any other path gets the page, so client routes load.
          "/*": page,
        },
      });
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== "EADDRINUSE" || tries >= 30) throw err;
      await Bun.sleep(500);
    }
  }
}

await listen();
console.log(`fstack: http://localhost:${PORT}`);
void getCatalog(); // agy lists its models over the network; start before the first turn needs them
