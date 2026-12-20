import { createReadStream, existsSync, mkdirSync, statSync, writeFileSync } from "node:fs";
import http from "node:http";
import path from "node:path";
import { AGENTS } from "../shared/types.ts";
import { AGY_ARG_LIMIT, getCatalog } from "./agents.ts";
import { isLocale, translate, type Locale } from "../shared/i18n.ts";
import * as rt from "./runtime/index.ts";
import { installSkill, listSkills } from "./skills.ts";
import { listCommands } from "./commands.ts";
import { inside } from "./changes.ts";
import { listDir, listFolders, readImage, readView } from "./files.ts";
import { GitError, overview, parseOp, runOp, show } from "./git.ts";
import { addProvider, deleteProvider, listProviders, updateProvider } from "./providers.ts";
import { HttpError, parseBoardEdit, parseConfig, parseProvider, readJson, str } from "./validate.ts";

const PORT = Number(process.env.PORT) || 4317;
const HOST = "127.0.0.1";
const ALLOWED_HOSTS = new Set([`127.0.0.1:${PORT}`, `localhost:${PORT}`]);

/** The page sends its UI language so errors come back in it. */
function localeOf(req: http.IncomingMessage): Locale {
  const v = req.headers["x-fstack-locale"];
  return isLocale(v) ? v : "en";
}

const MAX_FILE = 20 * 1024 * 1024;

/** Writes an attached file under <cwd>/.fstack/attachments and returns its path relative to cwd, for the message. */
function saveAttachment(cwd: string, name: string, base64: string): string {
  const data = Buffer.from(base64, "base64");
  if (!data.length) throw new HttpError(400, "err.emptyFile");
  if (data.length > MAX_FILE) throw new HttpError(413, "err.tooLarge");
  // basename drops any folder part; the rest keeps letters (Thai too), digits, dot, dash and underscore.
  const safe = path.basename(name).normalize("NFC").replace(/[^\p{L}\p{M}\p{N}._-]+/gu, "-").replace(/^[.-]+/, "").slice(-80) || "file";
  const root = path.join(cwd, ".fstack");
  // .fstack or attachments could be a link or junction to somewhere else: write only inside the workspace folder,
  // and check each level before making the next, so nothing is made outside either.
  mkdirSync(root, { recursive: true });
  if (!inside(cwd, ".fstack/.gitignore")) throw new HttpError(400, "err.attachOutside");
  mkdirSync(path.join(root, "attachments"), { recursive: true });
  if (!inside(cwd, ".fstack/attachments/file")) throw new HttpError(400, "err.attachOutside");
  // "wx" never follows a link already there, also a broken one.
  try {
    writeFileSync(path.join(root, ".gitignore"), "*\n", { flag: "wx" });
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

function send(res: http.ServerResponse, status: number, body: unknown) {
  res.writeHead(status, { "content-type": "application/json; charset=utf-8" });
  res.end(JSON.stringify(body ?? null));
}

/**
 * The API spawns agents that can run commands, so only this machine's own page may call it:
 * a Host check stops DNS rebinding, and requiring JSON plus a same-origin Origin stops cross-site form posts.
 */
function guard(req: http.IncomingMessage) {
  const host = req.headers.host ?? "";
  if (!ALLOWED_HOSTS.has(host)) throw new HttpError(403, "err.forbidden");
  if (req.method === "GET") return;
  if (!req.headers["content-type"]?.startsWith("application/json")) throw new HttpError(415, "err.contentType");
  const origin = req.headers.origin;
  if (origin && origin !== `http://${host}`) throw new HttpError(403, "err.forbidden");
}

function workspaceFor(id: string) {
  const w = rt.getRuntime(id);
  if (!w) throw new HttpError(404, "err.noWorkspace");
  return w;
}

function stream(req: http.IncomingMessage, res: http.ServerResponse, id: string) {
  const w = workspaceFor(id);
  res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache", connection: "keep-alive" });
  const write = (e: unknown) => res.write(`data: ${JSON.stringify(e)}\n\n`);
  write({ type: "snapshot", state: rt.snapshot(w) });
  const off = rt.subscribe(w, write);
  const ping = setInterval(() => res.write(": ping\n\n"), 20_000);
  req.on("close", () => {
    off();
    clearInterval(ping);
  });
}

async function api(req: http.IncomingMessage, res: http.ServerResponse) {
  guard(req);
  const url = new URL(req.url!, `http://${req.headers.host}`);
  const parts = url.pathname.split("/").filter(Boolean).slice(1); // drop "api"
  const [resource, id, action] = parts;
  const m = req.method;

  if (resource === "catalog" && m === "GET") return send(res, 200, await getCatalog());
  if (resource === "folders" && m === "GET") {
    const dir = url.searchParams.get("path") ?? "";
    const list = listFolders(dir);
    if (!list) throw new HttpError(400, "err.folder", { path: dir });
    return send(res, 200, list);
  }
  if (resource === "providers") {
    if (!id && m === "GET") return send(res, 200, listProviders());
    if (!id && m === "POST") return send(res, 201, addProvider(parseProvider(await readJson(req))));
    const p = id && m === "PUT" ? updateProvider(id, parseProvider(await readJson(req))) : null;
    if (p) return send(res, 200, p);
    if (id && m === "DELETE" && deleteProvider(id)) return send(res, 200, { ok: true });
    throw new HttpError(404, "err.notFound");
  }
  if (resource !== "workspaces") throw new HttpError(404, "err.notFound");

  if (!id) {
    if (m === "GET") return send(res, 200, rt.listWorkspaces());
    if (m === "POST") return send(res, 201, rt.createWorkspace(parseConfig(await readJson(req))));
  } else if (!action) {
    const w = workspaceFor(id);
    if (m === "PUT") return send(res, 200, rt.updateWorkspace(w, parseConfig(await readJson(req))));
    if (m === "DELETE") {
      rt.deleteWorkspace(w);
      return send(res, 200, { ok: true });
    }
  } else if (action === "stream" && m === "GET") {
    return stream(req, res, id);
  } else if (action === "commands" && m === "GET") {
    const agent = url.searchParams.get("agent");
    if (!AGENTS.includes(agent as never)) throw new HttpError(400, "err.agent", { field: "agent" });
    return send(res, 200, listCommands(agent as (typeof AGENTS)[number], workspaceFor(id).workspace.cwd));
  } else if (action === "files" && m === "POST") {
    const w = workspaceFor(id);
    const body = await readJson(req, MAX_FILE * 1.4);
    return send(res, 200, { path: saveAttachment(w.workspace.cwd, str(body.name, "name", 500), str(body.data, "data", MAX_FILE * 1.4)) });
  } else if (action === "changes" && m === "GET") {
    return send(res, 200, await rt.changes(workspaceFor(id)));
  } else if (action === "diff" && m === "GET") {
    const file = url.searchParams.get("path") ?? "";
    const diff = await rt.diffOf(workspaceFor(id), file);
    if (!diff) throw new HttpError(404, "err.noFile", { path: file });
    return send(res, 200, diff);
  } else if (action === "tree" && m === "GET") {
    const list = await listDir(workspaceFor(id).workspace.cwd, url.searchParams.get("dir") ?? "");
    if (!list) throw new HttpError(404, "err.noFile", { path: url.searchParams.get("dir") ?? "" });
    return send(res, 200, list);
  } else if (action === "file" && m === "GET") {
    const file = url.searchParams.get("path") ?? "";
    const view = readView(workspaceFor(id).workspace.cwd, file);
    if (!view) throw new HttpError(404, "err.noFile", { path: file });
    return send(res, 200, view);
  } else if (action === "raw" && m === "GET") {
    const file = url.searchParams.get("path") ?? "";
    const img = readImage(workspaceFor(id).workspace.cwd, file);
    if (!img) throw new HttpError(404, "err.noFile", { path: file });
    // An SVG opened on its own runs no script and reaches nothing: it shares this API's origin.
    res.writeHead(200, {
      "content-type": img.type,
      "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'; sandbox",
      "x-content-type-options": "nosniff",
      "cache-control": "no-cache",
    });
    return res.end(img.data);
  } else if (action === "git") {
    const w = workspaceFor(id);
    try {
      if (m === "GET" && !parts[3]) return send(res, 200, await overview(w.workspace.cwd));
      if (m === "GET" && parts[3] === "show") return send(res, 200, await show(w.workspace.cwd, url.searchParams.get("ref") ?? ""));
      if (m === "POST" && !parts[3]) {
        const op = parseOp(await readJson(req));
        await runOp(w.workspace.cwd, op, w.sessions.some((s) => s.status === "running"));
        return send(res, 200, { ok: true });
      }
    } catch (err) {
      if (err instanceof GitError) throw new HttpError(409, err.key, err.params);
      throw err;
    }
  } else if (action === "baseline" && m === "POST") {
    await rt.resetBaseline(workspaceFor(id));
    return send(res, 200, { ok: true });
  } else if (action === "review" && m === "POST") {
    const w = workspaceFor(id);
    const body = await readJson(req);
    if (!Number.isInteger(body.id) || typeof body.approve !== "boolean") throw new HttpError(400, "err.json");
    // Approval checks models and efforts against the catalog: wait for it after a restart instead of skipping them.
    if (body.approve) await getCatalog();
    // Deciding twice, or after a reload showed an old card, is a no-op.
    const done = rt.decideReview(w, body.id, body.approve, str(body.note ?? "", "note", 5000).trim());
    return send(res, 200, { ok: true, done });
  } else if (action === "skills" && m === "GET") {
    return send(res, 200, listSkills(workspaceFor(id).workspace.cwd));
  } else if (action === "skills" && m === "POST") {
    const w = workspaceFor(id);
    const name = str((await readJson(req)).name, "name", 64);
    const done = installSkill(w.workspace.cwd, name);
    if (!done) throw new HttpError(404, "err.noSkill", { name });
    rt.note(w, "note.skillInstalled", { skill: name, paths: done.paths.join(", ") });
    return send(res, 200, done.skill);
  } else if (action === "shared" && m === "PUT") {
    const w = workspaceFor(id);
    rt.setShared(w, str((await readJson(req)).text, "text", 50_000), "user");
    return send(res, 200, { ok: true });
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
      if (sent === "agentChanged") throw new HttpError(409, "err.agentChanged", { name: to, agent: w.sessions.find((s) => s.name === to)?.agent ?? "" });
      if (sent === "slashTooLong") throw new HttpError(400, "err.slashTooLong", { max: AGY_ARG_LIMIT });
      return send(res, 200, { ok: true });
    }
    if (action === "stop") {
      rt.stop(w, body.name ? str(body.name, "name", 32) : undefined);
      return send(res, 200, { ok: true });
    }
    if (action === "remove") {
      const name = str(body.name, "name", 32);
      if (!rt.removeWorker(w, name)) throw new HttpError(400, "err.noSession", { name });
      return send(res, 200, { ok: true });
    }
    if (action === "resume") {
      rt.resume(w);
      return send(res, 200, { ok: true });
    }
    if (action === "board") {
      if (!rt.editBoard(w, parseBoardEdit(body))) throw new HttpError(404, "err.noTask");
      return send(res, 200, { ok: true });
    }
    if (action === "primary") {
      rt.usePrimary(w);
      return send(res, 200, { ok: true });
    }
  }
  throw new HttpError(405, "err.method");
}

const DIST = path.resolve(import.meta.dirname, "..", "dist");
const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
  ".png": "image/png",
};

/** `--prod` serves the built app from dist; any unknown path gets index.html so client routes load. */
function serveBuilt(req: http.IncomingMessage, res: http.ServerResponse) {
  let file = path.join(DIST, path.normalize(decodeURIComponent(new URL(req.url ?? "/", "http://x").pathname)));
  if (!file.startsWith(DIST + path.sep) || !existsSync(file) || statSync(file).isDirectory()) file = path.join(DIST, "index.html");
  const hashed = file.startsWith(path.join(DIST, "assets") + path.sep);
  res.writeHead(200, {
    "content-type": TYPES[path.extname(file)] ?? "application/octet-stream",
    "cache-control": hashed ? "public, max-age=31536000, immutable" : "no-cache",
  });
  createReadStream(file).pipe(res);
}

const server = http.createServer();
const prod = process.argv.includes("--prod");
if (prod && !existsSync(path.join(DIST, "index.html"))) throw new Error("dist/ is missing: run `npm run build` first");
const vite = prod
  ? null
  : await (await import("vite")).createServer({
      configFile: path.resolve(import.meta.dirname, "..", "vite.config.ts"),
      server: { middlewareMode: true, hmr: { server } },
      appType: "spa",
    });

server.on("request", (req, res) => {
  if (!req.url?.startsWith("/api/")) return vite ? vite.middlewares(req, res) : serveBuilt(req, res);
  api(req, res).catch((err) => {
    const locale = localeOf(req);
    if (err instanceof HttpError) return send(res, err.status, { error: translate(locale, err.key, err.params) });
    console.error(err);
    send(res, 500, { error: translate(locale, "err.server", { message: (err as Error).message }) });
  });
});

server.listen(PORT, HOST, () => console.log(`fstack: http://localhost:${PORT}`));
void getCatalog(); // agy lists its models over the network; start before the first turn needs them
