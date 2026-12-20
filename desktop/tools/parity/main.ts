// Renders every screen on both sides, the page and the app, and writes a side-by-side PNG (page | app | difference) for
// each look. Later phases add their screens to SCENARIOS.
//
//   bun desktop/tools/parity/main.ts [--out dir] [--only name,name] [--looks dark:th,light:en] [--size 1280x800]
//
// The page is this worktree's Bun server on port 4400, over the synthetic fixtures (`desktop/fixtures/data`), driven in
// Playwright's headless Chrome. The app is the snapshot tool at the same size, data, theme and language. Nothing opens a
// window, and the repository's own `data/` and port 4317 are never touched. Build the tool first:
//   cargo build -p fstack-snapshot   (in desktop/, with CARGO_BUILD_JOBS=4)
import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { en } from "../../../shared/locales/en.ts";
import { th } from "../../../shared/locales/th.ts";
import { Browser } from "./cdp.ts";
import { type Look, type PageSide, ROOT, type Step, shoot, startServer } from "./page.ts";

const PORT = 4400;
const SNAPSHOT = path.join(
  ROOT,
  "desktop",
  "target",
  "debug",
  process.platform === "win32" ? "snapshot.exe" : "snapshot",
);
const FIXTURES = path.join(ROOT, "desktop", "fixtures", "data");
/** The newest fixture workspace, which the app opens first. */
const NEWEST = "22222222-0000-4000-8000-000000000002";

type Text = (key: keyof typeof en) => string;

type Scenario = {
  name: string;
  /** The app's screen. */
  screen: string;
  /** The data the two sides read: the fixtures or an empty folder. */
  data?: "fixtures" | "empty";
  /** The page's side: the route to open, and what to do there. */
  page: (t: Text) => PageSide;
  /** A window of its own size. The app's cannot be taller than the display. */
  size?: [number, number];
  /** The screen starts scrolled. */
  scroll?: Scroll;
  /** The page cannot be photographed (it asks with a browser dialog): only the app is rendered. */
  appOnly?: boolean;
};

/** Where a scroll area is, on the page (a selector) and in the app (an id), and how far down it starts. */
type Scroll = { selector: string; id: string; px: number };
const END = 99999;
const DIALOG_END: Scroll = { selector: "[role=dialog]", id: "workspace-scroll", px: END };
const pageScroll = (s: Scroll): Step => ({
  eval: `document.querySelector(${JSON.stringify(s.selector)}).scrollTo(0, ${s.px})`,
});

const settings = (tab: string, steps: Step[] = []) => ({ url: `/settings/${tab}`, steps });

export const SCENARIOS: Scenario[] = [
  { name: "home", screen: "home", page: () => ({ url: "/" }) },
  { name: "home-empty", screen: "home", data: "empty", page: () => ({ url: "/" }) },
  { name: "workspace", screen: "workspace", page: () => ({ url: `/w/${NEWEST}` }) },
  {
    name: "form-new",
    screen: "form-new",
    page: (t) => ({ url: "/", steps: [{ clickText: t("nav.new") }] }),
  },
  {
    name: "form-new-error",
    screen: "form-new-error",
    page: (t) => ({
      url: "/",
      steps: [
        { clickText: t("nav.new") },
        { fill: ["#ws-name", "Demo workspace"] },
        { fill: ["#ws-cwd", "Z:\\no\\such\\folder"] },
        { clickText: t("form.create") },
        { wait: 400 },
      ],
    }),
  },
  {
    name: "form-edit",
    screen: "form-edit",
    page: (t) => ({ url: `/w/${NEWEST}`, steps: [{ clickText: t("ws.settings") }] }),
  },
  {
    name: "form-edit-end",
    screen: "form-edit",
    scroll: DIALOG_END,
    page: (t) => ({ url: `/w/${NEWEST}`, steps: [{ clickText: t("ws.settings") }, pageScroll(DIALOG_END)] }),
  },
  ...[700, 1400, END].map((px): Scenario => {
    const scroll = { ...DIALOG_END, px };
    return {
      name: `form-edit-team-${px === END ? "end" : px}`,
      screen: "form-edit-team",
      scroll,
      page: (t) => ({
        url: "/w/11111111-0000-4000-8000-000000000001",
        steps: [{ clickText: t("ws.settings") }, pageScroll(scroll)],
      }),
    };
  }),
  {
    name: "form-delete",
    screen: "form-delete",
    scroll: DIALOG_END,
    page: (t) => ({
      url: `/w/${NEWEST}`,
      steps: [{ clickText: t("ws.settings") }, pageScroll(DIALOG_END), { clickText: t("form.delete") }],
    }),
  },
  { name: "settings-general", screen: "settings-general", page: () => settings("general") },
  { name: "settings-appearance", screen: "settings-appearance", page: () => settings("appearance") },
  { name: "settings-workspace", screen: "settings-workspace", page: () => settings("workspace") },
  { name: "settings-providers", screen: "settings-providers", page: () => settings("providers") },
  {
    name: "settings-workspace-end",
    screen: "settings-workspace",
    scroll: { selector: "main", id: "settings-main", px: END },
    page: () => settings("workspace", [pageScroll({ selector: "main", id: "settings-main", px: END })]),
  },
  {
    name: "provider-form",
    screen: "provider-form",
    page: (t) => settings("providers", [{ clickText: t("prov.add") }]),
  },
  {
    name: "provider-form-edit",
    screen: "provider-form-edit",
    page: (t) => settings("providers", [{ click: `button[title="${t("prov.edit")}"]` }]),
  },
  { name: "provider-delete", screen: "provider-delete", appOnly: true, page: () => settings("providers") },
];

function argument(name: string): string | undefined {
  const at = process.argv.indexOf(`--${name}`);
  return at < 0 ? undefined : process.argv[at + 1];
}

const out = path.resolve(argument("out") ?? path.join(os.tmpdir(), "fstack-parity"));
const only = argument("only")?.split(",");
const looks: Look[] = (argument("looks") ?? "light:en,light:th,dark:en,dark:th").split(",").map((l) => {
  const [theme, locale] = l.split(":");
  return { theme, locale } as Look;
});
const size = (argument("size") ?? "1280x800").split("x").map(Number) as [number, number];

function snapshot(args: string[]) {
  const run = Bun.spawnSync([SNAPSHOT, ...args], { stdout: "pipe", stderr: "pipe", windowsHide: true });
  if (run.exitCode !== 0) throw new Error(`snapshot ${args.join(" ")}: ${run.stderr.toString()}`);
  return run.stdout.toString().trim();
}

if (!existsSync(SNAPSHOT)) throw new Error(`build the snapshot tool first: ${SNAPSHOT}`);
mkdirSync(path.join(out, "parts"), { recursive: true });
const scratch = mkdtempSync(path.join(os.tmpdir(), "fstack-parity-"));
const empty = path.join(scratch, "empty-data");
mkdirSync(empty);
// The app's runtime writes to its data folder (the shims, a saved workspace it tidies), so it gets a copy.
const appFixtures = path.join(scratch, "app-fixtures");
cpSync(FIXTURES, appFixtures, { recursive: true });
const rows: string[] = [];

try {
  // One server run per data set: the page reads its data folder when it starts.
  for (const data of ["fixtures", "empty"] as const) {
    const wanted = SCENARIOS.filter((s) => (s.data ?? "fixtures") === data && (!only || only.includes(s.name)));
    if (!wanted.length) continue;
    const server = await startServer(PORT, scratch, data === "fixtures");
    const browser = await Browser.launch();
    try {
      for (const look of looks) {
        const text: Text = (key) => (look.locale === "th" ? th : en)[key] as string;
        for (const s of wanted) {
          const stem = `${s.name}.${look.theme}.${look.locale}`;
          const page = path.join(out, "parts", `${stem}.page.png`);
          const app = path.join(out, "parts", `${stem}.app.png`);
          if (!s.appOnly) await shoot(browser, PORT, s.page(text), look, s.size ?? size, page);
          snapshot([
            s.screen,
            app,
            "--theme",
            look.theme,
            "--locale",
            look.locale,
            "--size",
            (s.size ?? size).join("x"),
            "--data",
            data === "fixtures" ? appFixtures : empty,
            "--home",
            path.join(scratch, "home"),
            ...(s.scroll ? ["--scroll", `${s.scroll.id}=${s.scroll.px}`] : []),
          ]);
          const result = s.appOnly ? "app only" : snapshot(["compare", page, app, path.join(out, `${stem}.png`)]);
          rows.push(`${stem.padEnd(40)} ${result}`);
        }
      }
    } finally {
      await browser.close();
      server.kill();
    }
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
console.log(rows.join("\n"));
console.log(`\nside-by-side PNGs (page | app | difference) are in ${out}`);
