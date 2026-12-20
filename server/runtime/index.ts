import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { checkHealth } from "./health.ts";
import { BIN_DIR, hydrate, note, type Saved, WS_DIR } from "./state.ts";
import { settleMember } from "./team.ts";

export { editBoard } from "./board.ts";
export { changes, decideReview, diffOf, interrogate, resetBaseline } from "./review.ts";
export { MAX_AUTO_TURNS, note, ROTATE_AT } from "./state.ts";
export { removeWorker } from "./team.ts";
export {
  createWorkspace,
  deleteWorkspace,
  getRuntime,
  learnMyFlow,
  listWorkspaces,
  resume,
  sendUserMessage,
  setShared,
  snapshot,
  stop,
  subscribe,
  updateWorkspace,
  usePrimary,
} from "./workspaces.ts";

for (const file of readdirSync(WS_DIR).filter((f) => f.endsWith(".json"))) {
  const saved: Saved = JSON.parse(readFileSync(path.join(WS_DIR, file), "utf8"));
  const rt = hydrate(saved);
  for (const s of rt.sessions) {
    if (s.status === "running") {
      s.status = "idle";
      s.startedAt = undefined;
      note(rt, "note.serverStopped", { name: s.name });
    }
    // A retry that was running when the server stopped has nothing left to retry.
    if (!s.inbox.length) s.retry = undefined;
  }
  // Its turn ended with the server: what waited for that end happens now.
  for (const s of [...rt.sessions]) if (s.after) settleMember(rt, s, s.after);
}

// fgraph for the sessions' PATH: a script for sh and bash, a .cmd for PowerShell and cmd. Bun runs it as fstack runs.
const fgraph = path.resolve(import.meta.dirname, "..", "folder", "fgraph.ts");
const quoted = (p: string) => `'${p.split(path.sep).join("/").replaceAll("'", "'\\''")}'`;
mkdirSync(BIN_DIR, { recursive: true });
writeFileSync(path.join(BIN_DIR, "fgraph"), `#!/bin/sh\nexec ${quoted(process.execPath)} ${quoted(fgraph)} "$@"\n`, {
  mode: 0o755,
});
writeFileSync(
  path.join(BIN_DIR, "fgraph.cmd"),
  `@"${process.execPath.replaceAll("%", "%%")}" "${fgraph.replaceAll("%", "%%")}" %*\r\n`,
);

setInterval(() => void checkHealth(), 15_000).unref();
