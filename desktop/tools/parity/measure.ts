// The browser's side of `snapshot measure`: how wide Chrome sets a text in the page's fonts, at each size.
//   bun desktop/tools/parity/measure.ts sans 400 "The quick brown fox" 12 14 16
import { mkdtempSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { Browser } from "./cdp.ts";
import { shoot, startServer } from "./page.ts";

const [family = "sans", weight = "400", text = "Hello", ...sizes] = process.argv.slice(2);
const scratch = mkdtempSync(path.join(os.tmpdir(), "fstack-measure-"));
const server = await startServer(4402, scratch, true);
const browser = await Browser.launch(9335);
try {
  await shoot(browser, 4402, { url: "/" }, { theme: "light", locale: "en" }, [1280, 800], path.join(scratch, "m.png"));
  const stack = family === "mono" ? "var(--font-mono)" : "var(--font-sans)";
  for (const size of sizes) {
    const width = await browser.eval<number>(`(() => {
      const el = document.createElement('span');
      el.style.cssText = 'position:absolute;white-space:pre;font:${weight} ${size}px ${stack}';
      el.textContent = ${JSON.stringify(text)};
      document.body.append(el);
      const w = el.getBoundingClientRect().width;
      el.remove();
      return w;
    })()`);
    console.log(size, width);
  }
} finally {
  await browser.close();
  server.kill();
}
