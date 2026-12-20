// Writes desktop/fixtures/protocol from server/agents/protocol.ts: `bun desktop/tools/protocol.ts`. Each file is the
// cases of one exported function, `{ input, output }` one to a line; crates/agents reads them and must give the same
// text, byte for byte. A test keeps the files in step with the TypeScript.
import path from "node:path";
import {
  boardBlock,
  formatMessages,
  handoffBlock,
  INTERROGATE_DIR,
  interrogatePrompt,
  MEMBER_ACTIONS,
  NAME_RE,
  noReplyMessage,
  orchestratorPreamble,
  parseDispatches,
  protocolErrorMessage,
  RESERVED_NAMES,
  sharedBlock,
  stoppedMessage,
  stuckMessage,
  teamBlock,
  transcript,
  workerPreamble,
} from "../../server/agents/protocol.ts";
import { parseTaskLine, reportText } from "../../shared/types.ts";
import {
  BOARDS,
  ERROR_LISTS,
  INTERROGATES,
  MESSAGES,
  NAMES,
  NOTES,
  PARSE,
  PREAMBLES,
  REPORT_TEXTS,
  SHARED_CONTEXTS,
  STUCKS,
  TASK_LINES,
  TEAMS,
  TRANSCRIPTS,
  WHO,
  WORKER_PREAMBLES,
} from "./protocol-inputs.ts";

const ROOT = path.resolve(import.meta.dirname, "..", "..");
export const DIR = path.join(ROOT, "desktop", "fixtures", "protocol");

// A slice through an emoji leaves half a surrogate pair, which UTF-8 cannot hold: where the CLI reads it, it is
// U+FFFD, and so it is in the files.
const LONE_HALF = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g;
const wellFormed = (_key: string, value: unknown) =>
  typeof value === "string" ? value.replace(LONE_HALF, "\ufffd") : value;

function cases<I, O>(inputs: I[], run: (input: I) => O): string {
  const lines = inputs.map((input) => JSON.stringify({ input, output: run(input) }, wellFormed));
  return `[\n${lines.join(",\n")}\n]\n`;
}

/** Every file, by name. */
export function generate(): Record<string, string> {
  return {
    "parse-dispatches.json": cases(PARSE, parseDispatches),
    "parse-task-line.json": cases(TASK_LINES, parseTaskLine),
    "report-text.json": cases(REPORT_TEXTS, reportText),
    "protocol-error-message.json": cases(ERROR_LISTS, protocolErrorMessage),
    "shared-block.json": cases(SHARED_CONTEXTS, sharedBlock),
    "transcript.json": cases(TRANSCRIPTS, (t) => transcript(t.log, new Set(t.skip), t.max)),
    "handoff-block.json": cases(NOTES, handoffBlock),
    "team-block.json": cases(TEAMS, (t) => teamBlock(t.workers, t.board)),
    "board-block.json": cases(BOARDS, boardBlock),
    "format-messages.json": cases(MESSAGES, formatMessages),
    "orchestrator-preamble.json": cases(PREAMBLES, (p) => orchestratorPreamble(p.ws, p.catalog, p.earlier)),
    "worker-preamble.json": cases(WORKER_PREAMBLES, (p) => workerPreamble(p.ws, p.name, p.others)),
    "interrogate-prompt.json": cases(INTERROGATES, (i) => interrogatePrompt(i.focus, i.changed)),
    "stuck-message.json": cases(STUCKS, (s) => stuckMessage(s.name, s.waiting, s.min, s.procs, s.output)),
    "no-reply-message.json": cases(WHO, noReplyMessage),
    "stopped-message.json": cases(WHO, stoppedMessage),
    "name-re.json": cases(NAMES, (name) => NAME_RE.test(name)),
    "constants.json":
      JSON.stringify({
        reservedNames: [...RESERVED_NAMES],
        memberActions: MEMBER_ACTIONS,
        interrogateDir: INTERROGATE_DIR,
      }) + "\n",
  };
}

if (import.meta.main) {
  for (const [file, text] of Object.entries(generate())) await Bun.write(path.join(DIR, file), text);
  console.log(`wrote ${Object.keys(generate()).length} files to ${path.relative(ROOT, DIR)}`);
}
