// What both update checks use: a hash, a program with no window, and the stand-in releases server on 127.0.0.1.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";

export const ZIP = "fstack-windows-x64.zip";
export const sha = (file: string) => createHash("sha256").update(readFileSync(file)).digest("hex");

/** Starts a program with no window. `done` resolves once it has ended and its pipes are closed. */
export function start(program: string, args: string[], env = process.env) {
  const child = spawn(program, args, { env, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  let [out, err] = ["", ""];
  child.stdout.setEncoding("utf8").on("data", (d) => (out += d));
  child.stderr.setEncoding("utf8").on("data", (d) => (err += d));
  const done = new Promise<{ code: number | null; out: string; err: string }>((resolve, reject) =>
    child.on("error", reject).on("close", (code) => resolve({ code, out, err })),
  );
  return { child, done };
}

export const powershell = (...args: string[]) =>
  start("powershell", ["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", ...args]);

export async function unzip(zip: string, to: string) {
  const { code, err } = await powershell(
    "-Command",
    `Expand-Archive -LiteralPath '${zip}' -DestinationPath '${to}' -Force`,
  ).done;
  if (code !== 0) throw new Error(`could not unpack ${zip}: ${err}`);
}

/** Offers the zip and checksum of `dir` as release `version`. A scenario changes `mode`; `seen` has the paths asked for. */
export async function releases(dir: string, version: string, notes: string) {
  const mode = { status: 200, badSum: false, foreign: false };
  const seen: string[] = [];
  const agents = new Set<string>();
  const server = createServer((req, res) => {
    const path = req.url ?? "";
    const base = mode.foreign ? "http://127.0.0.2:9" : `http://${req.headers.host}`;
    const name = path.replace("/dl/", "");
    seen.push(path);
    agents.add(req.headers["user-agent"] ?? "");
    if (path === "/latest" && mode.status === 200) {
      res.setHeader("content-type", "application/json").end(
        JSON.stringify({
          tag_name: `v${version}`,
          body: notes,
          html_url: `https://github.com/mysbryce/fstack/releases/tag/v${version}`,
          assets: [ZIP, `${ZIP}.sha256`].map((name) => ({ name, browser_download_url: `${base}/dl/${name}` })),
        }),
      );
    } else if (path.startsWith("/dl/") && [ZIP, `${ZIP}.sha256`].includes(name)) {
      res.end(mode.badSum && name.endsWith(".sha256") ? `${"0".repeat(64)}  ${ZIP}\n` : readFileSync(join(dir, name)));
    } else {
      res.writeHead(path === "/latest" ? mode.status : 404).end();
    }
  });
  await new Promise<void>((ready) => server.listen(0, "127.0.0.1", ready));
  const { port } = server.address() as { port: number };
  const stop = () => {
    server.closeAllConnections();
    server.close();
  };
  return { url: `http://127.0.0.1:${port}/latest`, mode, seen, agents, stop };
}

let failures = 0;
export function check(name: string, ok: boolean, detail = "") {
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : `\n       ${detail}`}`);
  if (!ok) failures++;
}

export function finish() {
  console.log(failures ? `\n${failures} failed` : "\nall passed");
  process.exit(failures ? 1 : 0);
}
