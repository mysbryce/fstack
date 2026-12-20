// The page's side of a parity check: the Bun server from this worktree, driven in Playwright's headless shell.
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { Browser } from "./cdp.ts";

export const ROOT = path.resolve(import.meta.dirname, "..", "..", "..");
const DATA = path.join(ROOT, "data");
const MARKER = path.join(DATA, ".parity-fixtures");
const FIXTURES = path.join(ROOT, "desktop", "fixtures", "data");

/** What a screen needs to be in before it is photographed. */
export type Step =
  | { click: string }
  | { clickText: string }
  | { fill: [selector: string, value: string] }
  | { hover: string }
  | { key: "Tab" | "Enter" | "Escape"; shift?: boolean }
  | { wait: number }
  | { eval: string };

export type PageSide = {
  /** The route to open, e.g. `/settings/general`. */
  url: string;
  steps?: Step[];
};

export type Look = { theme: "light" | "dark"; locale: "en" | "th"; textSize?: "s" | "m" | "l" | "xl" };

/** The server's `data/` is the repository's own: only a folder this tool made may be replaced. */
function resetData(fixtures: boolean) {
  if (existsSync(DATA) && !existsSync(MARKER) && readdirSync(DATA).length) {
    throw new Error(`${DATA} is not a parity fixtures folder: refusing to replace it`);
  }
  rmSync(DATA, { recursive: true, force: true });
  mkdirSync(DATA, { recursive: true });
  if (fixtures) cpSync(FIXTURES, DATA, { recursive: true });
  writeFileSync(MARKER, "made by desktop/tools/parity; safe to delete\n");
}

/**
 * Starts the server on `port` over fresh data: the synthetic fixtures, or none. A scratch home holds the codex model
 * cache, so the model lists are the same on every machine; the release check points at nothing, so no notice shows.
 */
export async function startServer(port: number, scratch: string, fixtures: boolean) {
  resetData(fixtures);
  const home = path.join(scratch, "home");
  mkdirSync(path.join(home, ".codex"), { recursive: true });
  cpSync(
    path.join(ROOT, "desktop", "fixtures", "catalog", "models_cache.json"),
    path.join(home, ".codex", "models_cache.json"),
  );
  // `agy` is not found on PATH, so its list is empty, as the app's is under the same scratch home.
  const bunDir = path.dirname(process.execPath);
  const proc = Bun.spawn([process.execPath, "server/main.ts"], {
    cwd: ROOT,
    env: {
      ...process.env,
      PORT: String(port),
      USERPROFILE: home,
      HOME: home,
      PATH: [bunDir, process.env.SystemRoot ? path.join(process.env.SystemRoot, "System32") : ""].join(path.delimiter),
      FSTACK_RELEASES_URL: "http://127.0.0.1:9/none",
    },
    stdout: "ignore",
    stderr: "ignore",
    windowsHide: true,
  });
  for (let i = 0; i < 100; i++) {
    try {
      if ((await fetch(`http://127.0.0.1:${port}/api/workspaces`)).ok) return proc;
    } catch {
      // Not listening yet.
    }
    await Bun.sleep(100);
  }
  proc.kill();
  throw new Error("the server did not start");
}

const HELPERS = `
  window.__find = (selector) => document.querySelector(selector);
  // The last match: a dialog is at the end of the page, over a button of the same name beneath it.
  window.__text = (text) => [...document.querySelectorAll('button, a, label, [role=button]')]
    .filter((el) => el.textContent.trim() === text).pop();
  window.__set = (el, value) => {
    const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
  };
  window.__center = (el) => { const r = el.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; };
`;

async function mouse(browser: Browser, expression: string, click: boolean) {
  await browser.eval(`${expression}.scrollIntoView({ block: 'nearest' })`);
  const [x, y] = await browser.eval<[number, number]>(`__center(${expression})`);
  await browser.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
  if (!click) return;
  await browser.send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
  await browser.send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
}

async function run(browser: Browser, step: Step) {
  if ("click" in step) await mouse(browser, `__find(${JSON.stringify(step.click)})`, true);
  else if ("clickText" in step) await mouse(browser, `__text(${JSON.stringify(step.clickText)})`, true);
  else if ("hover" in step) await mouse(browser, `__find(${JSON.stringify(step.hover)})`, false);
  else if ("fill" in step)
    await browser.eval(`__set(__find(${JSON.stringify(step.fill[0])}), ${JSON.stringify(step.fill[1])})`);
  else if ("key" in step) {
    const code = { Tab: 9, Enter: 13, Escape: 27 }[step.key];
    const base = { key: step.key, code: step.key, windowsVirtualKeyCode: code, modifiers: step.shift ? 8 : 0 };
    await browser.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...base });
    await browser.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
  } else if ("wait" in step) await Bun.sleep(step.wait);
  else await browser.eval(step.eval);
  await Bun.sleep(60);
}

/** Opens `side.url` in the given look, runs its steps and saves the viewport as a PNG. */
export async function shoot(
  browser: Browser,
  port: number,
  side: PageSide,
  look: Look,
  size: [number, number],
  out: string,
) {
  await browser.send("Emulation.setDeviceMetricsOverride", {
    width: size[0],
    height: size[1],
    deviceScaleFactor: 1,
    mobile: false,
  });
  await browser.send("Emulation.setEmulatedMedia", { features: [] });
  const prefs = { locale: look.locale, theme: look.theme, textSize: look.textSize ?? "m", updates: true };
  // Set before the page's own scripts read it, so the first paint is already in this look.
  const { identifier } = await browser.send("Page.addScriptToEvaluateOnNewDocument", {
    // Headless Chrome denies notifications, so the page would show its "blocked" note, which a desktop app has no use for.
    source: `localStorage.setItem('fstack-prefs', ${JSON.stringify(JSON.stringify(prefs))}); localStorage.removeItem('fstack-tabs');
      Object.defineProperty(Notification, 'permission', { get: () => 'default' });`,
  });
  await browser.send("Page.navigate", { url: `http://127.0.0.1:${port}${side.url}` });
  await browser.eval(`new Promise((r) => (document.readyState === 'complete' ? r() : addEventListener('load', r)))`);
  await browser.eval(HELPERS);
  await browser.eval(`document.fonts.ready.then(() => true)`);
  await Bun.sleep(500);
  for (const step of side.steps ?? []) await run(browser, step);
  // The dialogs fade in over 100 ms.
  await Bun.sleep(300);
  const shot = await browser.send("Page.captureScreenshot", { format: "png" });
  writeFileSync(out, Buffer.from(shot.data, "base64"));
  await browser.send("Page.removeScriptToEvaluateOnNewDocument", { identifier });
}
