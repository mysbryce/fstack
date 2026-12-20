// Lists each CLI's / commands in a synthetic folder tree, for agents.ts. It runs as its own process because commands.ts
// reads the home folder when it loads, and USERPROFILE and HOME are set to the tree's home for it:
// `bun agents-home.ts <root>` prints { claude, codex, agy } as JSON. Only names that start with "fx-" are kept, because
// agy also looks in every folder above the project, which on a real machine holds the user's own skills.
import path from "node:path";
import type { CliCommand } from "../../shared/types.ts";

const { listCommands } = await import("../../server/agents/commands.ts");
const root = process.argv[2];
const keep = (list: CliCommand[]) => list.filter((c) => c.name.replace(/^.*:/, "").startsWith("fx-"));
const project = path.join(root, "project");
console.log(
  JSON.stringify({
    claude: keep(listCommands("claude", project)),
    codex: keep(listCommands("codex", project)),
    agy: keep(listCommands("agy", project)),
  }),
);
