// Takes the page side of one URL, to look at it: `bun desktop/tools/parity/peek.ts /settings/general out.png [dark|light] [en|th]`
import { mkdtempSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { Browser } from "./cdp.ts";
import { shoot, startServer } from "./page.ts";

const [url = "/", out = "peek.png", theme = "light", locale = "en", width = "1280", height = "800", steps = "[]"] =
  process.argv.slice(2);
const scratch = mkdtempSync(path.join(os.tmpdir(), "fstack-peek-"));
const server = await startServer(4400, scratch, true);
const browser = await Browser.launch();
try {
  await shoot(
    browser,
    4400,
    { url, steps: JSON.parse(steps) },
    { theme: theme as "light", locale: locale as "en" },
    [Number(width), Number(height)],
    out,
  );
} finally {
  await browser.close();
  server.kill();
}
