// A minimal Chrome DevTools Protocol client for Playwright's headless shell: no browser window ever opens.
import { mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";

export const HEADLESS_SHELL =
  process.env.HEADLESS_SHELL ??
  "C:/Users/mysbryce/AppData/Local/ms-playwright/chromium_headless_shell-1259/chrome-headless-shell-win64/chrome-headless-shell.exe";

type Pending = { resolve: (v: any) => void; reject: (e: Error) => void };

export class Browser {
  private proc: ReturnType<typeof Bun.spawn>;
  private profile: string;
  private ws!: WebSocket;
  private next = 1;
  private pending = new Map<number, Pending>();

  private constructor(proc: ReturnType<typeof Bun.spawn>, profile: string) {
    this.proc = proc;
    this.profile = profile;
  }

  static async launch(port = 9333): Promise<Browser> {
    const profile = mkdtempSync(path.join(os.tmpdir(), "fstack-parity-"));
    const proc = Bun.spawn(
      [
        HEADLESS_SHELL,
        `--remote-debugging-port=${port}`,
        `--user-data-dir=${profile}`,
        "--force-device-scale-factor=1",
        "--disable-gpu",
        "--no-first-run",
        "about:blank",
      ],
      { stdout: "ignore", stderr: "ignore", windowsHide: true },
    );
    const browser = new Browser(proc, profile);
    let target: string | undefined;
    for (let i = 0; i < 100 && !target; i++) {
      try {
        const list = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()) as {
          type: string;
          webSocketDebuggerUrl: string;
        }[];
        target = list.find((t) => t.type === "page")?.webSocketDebuggerUrl;
      } catch {
        // Not listening yet.
      }
      if (!target) await Bun.sleep(100);
    }
    if (!target) throw new Error("the headless shell did not start");
    browser.ws = new WebSocket(target);
    await new Promise<void>((resolve, reject) => {
      browser.ws.onopen = () => resolve();
      browser.ws.onerror = () => reject(new Error("devtools socket failed"));
    });
    browser.ws.onmessage = (event) => {
      const msg = JSON.parse(String(event.data));
      // The page asks before it leaves unsaved edits behind; a scenario that typed has some, and the next one must go on.
      if (msg.method === "Page.javascriptDialogOpening")
        void browser.send("Page.handleJavaScriptDialog", { accept: true });
      const pending = browser.pending.get(msg.id);
      if (!pending) return;
      browser.pending.delete(msg.id);
      if (msg.error) pending.reject(new Error(`${msg.error.message}`));
      else pending.resolve(msg.result);
    };
    await browser.send("Page.enable");
    return browser;
  }

  send(method: string, params: object = {}): Promise<any> {
    const id = this.next++;
    return new Promise((resolve, reject) => {
      // A call the page never answers (a right-click that waits on a native menu) is an error, not a hang.
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`${method} got no answer in 20 s`));
      }, 20000);
      this.pending.set(id, {
        resolve: (v) => (clearTimeout(timer), resolve(v)),
        reject: (e) => (clearTimeout(timer), reject(e)),
      });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  /** Runs `expression` in the page and returns its value. */
  async eval<T = unknown>(expression: string): Promise<T> {
    const out = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (out.exceptionDetails) throw new Error(out.exceptionDetails.exception?.description ?? out.exceptionDetails.text);
    return out.result.value as T;
  }

  async close() {
    this.ws.close();
    this.proc.kill();
    await this.proc.exited;
    rmSync(this.profile, { recursive: true, force: true, maxRetries: 5 });
  }
}
