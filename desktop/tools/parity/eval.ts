// Runs JavaScript in the page and prints what it returns, to read sizes off the real thing:
//   bun desktop/tools/parity/eval.ts /settings/workspace dark en "JSON.stringify(document.querySelector('input').getBoundingClientRect())"
// An optional last argument is a steps file (JSON) to run first.
import { mkdtempSync, readFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { Browser } from "./cdp.ts";
import { shoot, startServer } from "./page.ts";

const [url = "/", theme = "light", locale = "en", expression = "1", steps] = process.argv.slice(2);
const scratch = mkdtempSync(path.join(os.tmpdir(), "fstack-eval-"));
const server = await startServer(4401, scratch, true);
const browser = await Browser.launch(9334);
try {
  await shoot(
    browser,
    4401,
    { url, steps: steps ? JSON.parse(readFileSync(steps, "utf8")) : [] },
    { theme: theme as "light", locale: locale as "en" },
    [1280, 800],
    path.join(scratch, "eval.png"),
  );
  console.log(await browser.eval(expression));
} finally {
  await browser.close();
  server.kill();
}
