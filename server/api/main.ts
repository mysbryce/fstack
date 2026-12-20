// fstack's own agent for OpenAI-compatible providers: one turn per run, the turn as JSON on stdin, events as JSON lines out.
import { resolveApi } from "../providers.ts";
import { runAgent, type ApiEvent, type ApiTurn } from "./agent.ts";

const emit = (e: ApiEvent) => process.stdout.write(`${JSON.stringify(e)}\n`);

let raw = "";
for await (const chunk of process.stdin) raw += chunk;
const turn: ApiTurn = JSON.parse(raw);
await runAgent(turn, process.cwd(), resolveApi(turn.model, turn.effort), emit);
// Open keep-alive sockets would hold the process, and so the turn, for seconds more.
process.stdout.write("", () => process.exit(0));
