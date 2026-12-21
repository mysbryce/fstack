// Renders every screen on both sides, the page and the app, and writes a side-by-side PNG (page | app | difference) for
// each look. Later phases add their screens to SCENARIOS.
//
//   bun desktop/tools/parity/main.ts [--out dir] [--only name,name] [--looks dark:th,light:en] [--size 1280x800]
//                                    [--port 4400] [--cdp-port 4400+4933] [--page-only] [--snapshot exe]
//
// A look is `theme:locale`, or `theme:locale:size` with the text size (s, m, l or xl) the page and the app are set to.
//
// The page is this worktree's Bun server (port 4400, or `--port`), over the synthetic fixtures (`desktop/fixtures/data`),
// driven in Playwright's headless Chrome (debugging port 4400 + 4933, or `--cdp-port`). The app is the snapshot tool at the
// same size, data, theme and language. Nothing opens a
// window, and the repository's own `data/` and port 4317 are never touched. Build the tool first:
//   cargo build -p fstack-snapshot   (in desktop/, with CARGO_BUILD_JOBS=4)
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { en } from "../../../shared/locales/en.ts";
import { th } from "../../../shared/locales/th.ts";
import { Browser } from "./cdp.ts";
import { type Look, type PageSide, ROOT, type Release, type Step, shoot, startServer } from "./page.ts";
import { fillGraph } from "./graph.ts";
import { makeRepo, patchWorkspace } from "./rail.ts";

/** `--snapshot <exe>` runs another build of the tool, so a rebuild does not wait for a long run to end. */
const SNAPSHOT =
  argument("snapshot") ??
  path.join(ROOT, "desktop", "target", "debug", process.platform === "win32" ? "snapshot.exe" : "snapshot");
function argument(name: string): string | undefined {
  const at = process.argv.indexOf(`--${name}`);
  return at < 0 ? undefined : process.argv[at + 1];
}

const FIXTURES = path.join(ROOT, "desktop", "fixtures", "data");
/** A small project (TypeScript, Rust and a code graph) that the "code" data set opens as a third workspace. */
const CODE = path.join(ROOT, "desktop", "fixtures", "code");
const CODE_ID = "33333333-0000-4000-8000-000000000003";
/** The newest fixture workspace, which the app opens first. */
const NEWEST = "22222222-0000-4000-8000-000000000002";

/** The workspace that waits on a review, and the one whose feed has one of every kind of entry. */
const HELD = "55555555-0000-4000-8000-000000000005";
const FEED = "44444444-0000-4000-8000-000000000004";
/** The one whose folder is a git repository, and whose team is in every state a card has. */
const RAIL = "66666666-0000-4000-8000-000000000006";
type Text = (key: keyof typeof en) => string;

type Scenario = {
  name: string;
  /** The app's screen. */
  screen: string;
  /** The data the two sides read: the fixtures, an empty folder, or the fixtures with the code project as a workspace
   * (`graph`: with a lot in its code graph). */
  data?: "fixtures" | "empty" | "code" | "graph";
  /** The page's side: the route to open, and what to do there. */
  page: (t: Text) => PageSide;
  /** A window of its own size. The app's cannot be taller than the display. */
  size?: [number, number];
  /** The page's viewport, when it is not the run's size; the app takes the size of the page's `clip`. */
  viewport?: [number, number];
  /** The screen starts scrolled. */
  scroll?: Scroll;
  /** The page cannot be photographed (it asks with a browser dialog): only the app is rendered. */
  appOnly?: boolean;
  /** Selects the app starts open, by id: the page's steps open its own. */
  open?: string[];
  /** Keys the app presses after it draws: the page's steps press its own. A `hover` step's point goes to the app too. */
  keys?: string[];
};

/** Where a scroll area is, on the page (a selector) and in the app (an id), and how far down it starts. */
type Scroll = { selector: string; id: string; px: number };
const END = 99999;
const DIALOG_END: Scroll = { selector: "[role=dialog]", id: "workspace-scroll", px: END };
const pageScroll = (s: Scroll): Step => ({
  eval: `document.querySelector(${JSON.stringify(s.selector)}).scrollTo(0, ${s.px})`,
});

/** The feed's scroll box: on the page the first scrolling box in `main`, in the app the scroll area `feed`. */
const FEED_SCROLL = { selector: "main .min-h-0.flex-1.overflow-y-auto", id: "feed" };
/** Types into the message box, as a person does: focus it first, so that its menu opens. */
const typed = (text: string, steps: Step[] = []): Step[] => [
  { click: "textarea" },
  { fill: ["textarea", text] },
  ...steps,
];
/** The one change to the page itself: the rail and the tab strip are both in the app now, so nothing is hidden. */
const THAI_WRAP: Step = {
  eval: `
    // The reply's grid has no min-w-0, so a Thai paragraph (headless Chrome has no Thai dictionary and breaks it only at
    // spaces) widens it past the card and the card clips it. With a dictionary it would wrap: this makes it wrap here too.
    document.querySelectorAll('article > div.grid').forEach((g) => (g.style.gridTemplateColumns = 'minmax(0, 1fr)'));`,
};
/** The rail's tabs, in order: team, tasks, files, git. */
const railTab = (n: number): Step => ({ click: `[role=tab]:nth-child(${n})` });
/** Clicks the first button whose text has `text`, which a row of the rail is: its name, its folder and who changed it. */
const press = (text: string): Step => ({
  eval: `[...document.querySelectorAll('aside button')].find((b) => b.textContent.includes(${JSON.stringify(text)}))?.click()`,
});
const workspace = (id: string, steps: Step[] = []) => ({ url: `/w/${id}`, steps: [THAI_WRAP, ...steps] });
const settings = (tab: string, steps: Step[] = []) => ({ url: `/settings/${tab}`, steps });

/** The home page with release 0.2.0 offered; the page's first answer takes a moment. */
const update = (release: Release, steps: Step[] = []) => ({
  url: "/",
  release,
  steps: [{ wait: 400 }, ...steps],
});
const READY: Release = { canUpdate: true, apply: "never" };

/**
 * The page walks five git steps and the app four file steps: the list is cut to four (done, done, current, later) and
 * given the app's words, so what is compared is the dialog's layout. The note under them is the app's too.
 */
const appSteps = (t: Text): Step => ({
  eval: `(() => {
    const dialog = document.querySelector('[role=dialog]');
    const rows = [...dialog.querySelectorAll('ol li')];
    rows[2].remove();
    const words = ${JSON.stringify(["update.phase.download", "update.phase.verify", "update.phase.swap", "update.phase.relaunch"].map((k) => t(k as keyof typeof en)))};
    [rows[0], rows[1], rows[3], rows[4]].forEach((li, i) => (li.lastChild.textContent = words[i]));
    dialog.querySelector('p').textContent = ${JSON.stringify(t("update.keepOpenApp"))};
  })()`,
});

export const SCENARIOS: Scenario[] = [
  { name: "home", screen: "home", page: () => ({ url: "/" }) },
  { name: "home-empty", screen: "home", data: "empty", page: () => ({ url: "/" }) },
  { name: "workspace", screen: "workspace", page: () => workspace(NEWEST) },
  { name: "ws-review", screen: "ws-review", page: () => workspace(HELD) },
  // The feed from the bottom, where the page opens it, and from the top, a screen at a time.
  { name: "ws-feed", screen: "ws-feed", page: () => workspace(FEED) },
  ...[0, 700, 1400, 2100, 2800, 3500].map((px): Scenario => {
    const scroll = { ...FEED_SCROLL, px };
    return { name: `ws-feed-${px}`, screen: "ws-feed", scroll, page: () => workspace(FEED, [pageScroll(scroll)]) };
  }),
  {
    name: "ws-usage",
    screen: "ws-usage",
    page: (t) => workspace(FEED, [{ click: `button[aria-label="${t("usage.open")}"]` }]),
  },
  {
    name: "ws-shared",
    screen: "ws-shared",
    page: (t) => workspace(FEED, [{ click: `button[aria-label="${t("shared.edit")}"]` }]),
  },
  { name: "ws-slash", screen: "ws-slash", page: () => workspace(FEED, typed("/")) },
  { name: "ws-dollar", screen: "ws-dollar", page: () => workspace(FEED, typed("$")) },
  {
    name: "ws-text",
    screen: "ws-text",
    page: () => workspace(FEED, typed("ช่วยตรวจหน้า checkout แล้วสรุปให้หน่อย")),
  },
  // Running sessions are reset when a folder loads, so the live cards have no page side to photograph.
  { name: "ws-live", screen: "ws-live", appOnly: true, page: () => workspace(FEED) },
  // Attachments come from a file dialog, which the page's headless side cannot answer.
  { name: "ws-files", screen: "ws-files", appOnly: true, page: () => workspace(FEED) },
  {
    name: "ws-error",
    screen: "ws-error",
    page: () => workspace(FEED, typed("/task", [{ key: "Enter" }, { wait: 300 }])),
  },
  // The right rail: the team in every state a card has, the board, the folder as a tree, and git.
  { name: "rail-team", screen: "ws-rail-team", page: () => workspace(RAIL, []) },
  {
    name: "rail-focus",
    screen: "ws-rail-focus",
    // The rail's card, not the composer's chip that comes first in the page and only picks who is written to.
    page: () =>
      workspace(RAIL, [
        {
          eval: `[...document.querySelectorAll('button[aria-pressed]')].find((b) => b.className.includes('rounded-xl') && b.textContent.includes('tester')).click()`,
        },
      ]),
  },
  { name: "rail-tasks", screen: "ws-rail-tasks", page: () => workspace(RAIL, [railTab(2)]) },
  {
    name: "rail-tasks-edit",
    screen: "ws-rail-tasks-edit",
    page: (t) => workspace(RAIL, [railTab(2), { click: `button[aria-label="${t("board.goalEdit")}"]` }, { wait: 100 }]),
  },
  {
    name: "rail-files",
    screen: "ws-rail-files",
    page: () => workspace(RAIL, [railTab(3), { wait: 300 }, press("src")]),
  },
  { name: "rail-git", screen: "ws-rail-git", page: () => workspace(RAIL, [railTab(4)]) },
  {
    name: "rail-git-diff",
    screen: "ws-rail-git-diff",
    page: () => workspace(RAIL, [railTab(4), { wait: 300 }, press("ProductCard.tsx"), { wait: 300 }]),
  },
  {
    name: "rail-git-end",
    screen: "ws-rail-git-end",
    scroll: { selector: "aside [role=tabpanel]", id: "rail-git", px: END },
    page: () =>
      workspace(RAIL, [
        railTab(4),
        { wait: 300 },
        { eval: `document.querySelectorAll('aside details')[0].open = true` },
        pageScroll({ selector: "aside [role=tabpanel]", id: "rail-git", px: END }),
      ]),
  },
  {
    name: "rail-branches",
    screen: "ws-rail-branches",
    page: () => workspace(RAIL, [railTab(4), { wait: 300 }, press("main")]),
  },
  {
    name: "rail-show",
    screen: "ws-rail-show",
    page: () => workspace(RAIL, [railTab(4), { wait: 300 }, press("Round the total to cents"), { wait: 400 }]),
  },
  {
    name: "rail-menu",
    screen: "ws-rail-menu",
    page: () =>
      workspace(RAIL, [
        railTab(3),
        { wait: 300 },
        press("src"),
        { wait: 200 },
        { rightClickOn: `button[title="src/cart.ts"]`, at: [1000, 300] },
      ]),
  },
  {
    name: "rail-menu-git",
    screen: "ws-rail-menu-git",
    page: () =>
      workspace(RAIL, [railTab(4), { wait: 300 }, { rightClickOn: `button[title="src/heart.ts"]`, at: [1000, 300] }]),
  },
  // The page asks these with the browser's own dialogs, which its headless side cannot photograph.
  { name: "rail-remove", screen: "ws-rail-remove", appOnly: true, page: () => workspace(RAIL) },
  { name: "rail-prompt", screen: "ws-rail-prompt", appOnly: true, page: () => workspace(RAIL) },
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
  { name: "update-bar", screen: "update-bar", page: () => update(READY) },
  {
    name: "update-busy",
    screen: "update-busy",
    page: (t) => update({ canUpdate: false, reason: t("err.updateBusy"), apply: "never" }),
  },
  { name: "update-notes", screen: "update-notes", page: (t) => update(READY, [{ clickText: t("update.notes") }]) },
  {
    name: "update-run",
    screen: "update-run",
    // The poll answers every second: the second answer is the one that moves the step.
    page: (t) => update(READY, [{ clickText: t("update.go") }, { wait: 1600 }, appSteps(t)]),
  },
  {
    name: "update-failed",
    screen: "update-failed",
    page: (t) =>
      update({ canUpdate: true, apply: { fails: t("err.updateChecksum") } }, [
        { clickText: t("update.go") },
        { wait: 400 },
      ]),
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
  // A select's list: the page's Radix list is set over the chosen item, the app's must be too. Radix opens on a press of the
  // mouse, so these click for real. The form's first select is the main AI's model, its second the effort.
  // The status of a task is a Radix select too: its list opens over the icon, with the task's own status on it.
  {
    name: "select-status",
    screen: "ws-rail-tasks-status",
    page: () =>
      workspace(RAIL, [railTab(2), { wait: 200 }, { click: "li:nth-child(2) button[role=combobox]" }, { wait: 200 }]),
  },
  {
    name: "select-model",
    screen: "form-edit",
    open: ["orch-model"],
    page: (t) => ({
      url: `/w/${NEWEST}`,
      // The dialog zooms in for 100 ms, and a list that opens meanwhile takes its width from the dialog's half-grown trigger.
      steps: [
        { clickText: t("ws.settings") },
        { wait: 300 },
        { click: "[role=dialog] [role=combobox]" },
        { wait: 200 },
      ],
    }),
  },
  {
    name: "select-effort",
    screen: "form-edit",
    open: ["orch-effort"],
    page: (t) => ({
      url: `/w/${NEWEST}`,
      steps: [
        { clickText: t("ws.settings") },
        { wait: 300 },
        { eval: `document.querySelectorAll('[role=dialog] [role=combobox]')[1].setAttribute('data-pick', '1')` },
        { click: "[data-pick]" },
        { wait: 200 },
      ],
    }),
  },
  // Hover and focus states: the pointer rests on one control, or Tab has reached it. The app is told the same point.
  { name: "hover-sidebar", screen: "home", page: () => ({ url: "/", steps: [{ hover: "nav ul li:nth-child(3) a" }] }) },
  { name: "hover-new", screen: "home", page: () => ({ url: "/", steps: [{ hover: "nav button" }] }) },
  {
    name: "hover-pill",
    screen: "settings-general",
    page: () => settings("general", [{ hover: "label:has(input[value=th])" }]),
  },
  {
    name: "hover-create",
    screen: "form-new",
    page: (t) => ({ url: "/", steps: [{ clickText: t("nav.new") }, { hoverText: t("form.create") }] }),
  },
  {
    name: "hover-close",
    screen: "form-new",
    page: (t) => ({ url: "/", steps: [{ clickText: t("nav.new") }, { hover: "[data-slot=dialog-close]" }] }),
  },
  {
    name: "hover-select",
    screen: "form-edit",
    page: (t) => ({
      url: `/w/${NEWEST}`,
      steps: [{ clickText: t("ws.settings") }, { hover: "[role=dialog] [role=combobox]" }],
    }),
  },
  {
    name: "focus-back",
    screen: "settings-general",
    keys: ["tab"],
    page: () => settings("general", [{ key: "Tab" }]),
  },
  {
    name: "focus-pill",
    screen: "settings-appearance",
    keys: ["tab", "tab", "tab", "tab", "tab", "tab"],
    page: () =>
      settings("appearance", [
        { key: "Tab" },
        { key: "Tab" },
        { key: "Tab" },
        { key: "Tab" },
        { key: "Tab" },
        { key: "Tab" },
      ]),
  },
];

/** The code project's workspace, in the tab scenarios: the whole page, with the tabs open as the app opens them. */
const CODE_URL = (search: string) => `/w/${CODE_ID}${search}`;
const OPEN_TABS = [
  { ws: CODE_ID },
  { ws: CODE_ID, file: "web/cart.ts" },
  { ws: CODE_ID, file: "src/lib.rs" },
  { ws: CODE_ID, graph: true as const },
];
const TAB_VIEW = [1536, 900] as [number, number];
const tab = (
  name: string,
  search: string,
  steps: Step[] | ((t: Text) => Step[]) = [],
  viewport = TAB_VIEW,
  data: "code" | "graph" = "code",
): Scenario => ({
  name,
  screen: name,
  data,
  viewport,
  page: (t) => ({
    url: CODE_URL(search),
    tabs: OPEN_TABS,
    steps: [THAI_WRAP, ...(typeof steps === "function" ? steps(t) : steps)],
  }),
});
/** The open file's editor: the workspace page's own message box is a textarea too, under the file's view. */
const EDITOR = `section.absolute textarea`;
/** Puts the caret at the end of the open file's text, as a click below its last line does. */
const CARET_END: Step = {
  eval: `(() => { const el = document.querySelector(${JSON.stringify(EDITOR)}); el.focus(); el.setSelectionRange(el.value.length, el.value.length); })()`,
};
/** Selects whole lines of the open file, counting from 1. */
const lines = (from: number, to: number): Step => ({
  eval: `(() => { const el = document.querySelector(${JSON.stringify(EDITOR)}); el.focus(); const l = el.value.split("\\n"); const a = l.slice(0, ${from - 1}).join("\\n").length + ${from > 1 ? 1 : 0}; el.setSelectionRange(a, a + l.slice(${from - 1}, ${to}).join("\\n").length); })()`,
});
const SAVE_OVER = (file: string) => ({
  eval: `fetch("/api/workspaces/${CODE_ID}/file", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ path: ${JSON.stringify(file)}, text: "// changed by an agent\\n" }) })`,
});

export const TAB_SCENARIOS: Scenario[] = [
  // The home page lists the open tabs, with none on show.
  {
    name: "home-tabs",
    screen: "home-tabs",
    data: "code",
    viewport: TAB_VIEW,
    page: () => ({ url: "/", tabs: OPEN_TABS, steps: [THAI_WRAP] }),
  },
  tab("tabs-file-ts", "?file=web%2Fcart.ts"),
  tab("tabs-file-rs-edited", "?file=src%2Flib.rs", [CARET_END, { type: "//" }]),
  // Taller than the file, so the page and the app need no scroll to show the caret and the menu under it.
  tab(
    "tabs-completion",
    "?file=web%2Fcart.ts",
    [CARET_END, { key: "Enter" }, { type: "cart." }, { wait: 3000 }],
    [1536, 1040],
  ),
  // On a file of its own: the agent's write stays in the page's copy of the folder, and the code graph reads the others.
  tab("tabs-conflict", "?file=tsconfig.json", (t) => [
    CARET_END,
    { type: "//" },
    SAVE_OVER("tsconfig.json"),
    { wait: 300 },
    { clickText: t("file.save") },
    { wait: 500 },
  ]),
  tab("tabs-line-menu", "?file=web%2Fcart.ts", [lines(33, 35), { rightClick: [500, 760] }, { wait: 300 }]),
  tab("tabs-graph", "?graph=true"),
  tab("tabs-graph-node", "?graph=true", [{ wait: 800 }, { click: "aside ul li:nth-child(1) button" }]),
  tab("tabs-graph-stale", "?graph=true", [{ wait: 800 }, { click: "aside ul li:nth-child(3) button" }]),
  // A graph with sixty-seven nodes: the side list scrolls, and a search narrows it to the ones that match.
  tab("tabs-graph-many", "?graph=true", [{ wait: 800 }], TAB_VIEW, "graph"),
  tab(
    "tabs-graph-search",
    "?graph=true",
    [{ wait: 800 }, { click: "aside input" }, { type: "sku" }, { wait: 400 }],
    TAB_VIEW,
    "graph",
  ),
  // The node whose name and file are longer than the panel: both are cut with an ellipsis, as they are in the list.
  tab(
    "tabs-graph-long",
    "?graph=true",
    [
      { wait: 800 },
      { click: "aside input" },
      { type: "breakdown" },
      { wait: 300 },
      { click: "aside ul li:nth-child(1) button" },
      { wait: 300 },
    ],
    TAB_VIEW,
    "graph",
  ),
  // The update bar over a workspace page that has its tabs open.
  (() => {
    const base = tab("update-tabs", "?file=web%2Fcart.ts", [{ wait: 400 }]);
    return { ...base, page: (t: Text) => ({ ...base.page(t), release: READY }) };
  })(),
];
SCENARIOS.push(...TAB_SCENARIOS);

const PORT = Number(argument("port") ?? 4400);
// A run on its own `--port` gets a debugging port of its own too.
const CDP_PORT = Number(argument("cdp-port") ?? PORT + 4933);
const out = path.resolve(argument("out") ?? path.join(os.tmpdir(), "fstack-parity"));
const only = argument("only")?.split(",");
/** Only the page's side, to look at it. */
const pageOnly = process.argv.includes("--page-only");
const looks: Look[] = (argument("looks") ?? "light:en,light:th,dark:en,dark:th").split(",").map((l) => {
  const [theme, locale, textSize] = l.split(":");
  return { theme, locale, textSize } as Look;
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
// The "Sample rail" workspace's folder, a git repository both sides read.
const repo = path.join(scratch, "sample-rail");
const attribution = makeRepo(repo, path.join(scratch, "sample-rail-origin.git"));
const withRepo = (data: string) => patchWorkspace(data, repo, attribution);
withRepo(appFixtures);
const appCode = path.join(scratch, "app-code");
cpSync(FIXTURES, appCode, { recursive: true });
addCodeWorkspace(appCode, path.join(scratch, "code-app"));
const appGraph = path.join(scratch, "app-graph");
cpSync(FIXTURES, appGraph, { recursive: true });
addCodeWorkspace(appGraph, path.join(scratch, "graph-app"), true);
const rows: string[] = [];

/** The third workspace: the first one's file, with the code project as its folder. The folder is a copy per side. */
function addCodeWorkspace(data: string, cwd: string, graph = false) {
  cpSync(CODE, cwd, { recursive: true });
  if (graph) fillGraph(cwd);
  const first = JSON.parse(
    readFileSync(path.join(FIXTURES, "workspaces", "11111111-0000-4000-8000-000000000001.json"), "utf8"),
  );
  Object.assign(first.workspace, { id: CODE_ID, name: "shop", cwd, createdAt: 1700000200000 });
  writeFileSync(path.join(data, "workspaces", `${CODE_ID}.json`), JSON.stringify(first));
}

try {
  // One server run per data set: the page reads its data folder when it starts.
  for (const data of ["fixtures", "empty", "code", "graph"] as const) {
    const wanted = SCENARIOS.filter((s) => (s.data ?? "fixtures") === data && (!only || only.includes(s.name)));
    if (!wanted.length) continue;
    const server = await startServer(PORT, scratch, data !== "empty", (dir) => {
      if (data === "code" || data === "graph")
        addCodeWorkspace(dir, path.join(scratch, `${data}-page`), data === "graph");
      else if (data === "fixtures") withRepo(dir);
    });
    const browser = await Browser.launch(CDP_PORT);
    try {
      for (const look of looks) {
        const text: Text = (key) => (look.locale === "th" ? th : en)[key];
        for (const s of wanted) {
          const stem = `${s.name}.${look.theme}.${look.locale}${look.textSize ? `.${look.textSize}` : ""}`;
          const page = path.join(out, "parts", `${stem}.page.png`);
          const app = path.join(out, "parts", `${stem}.app.png`);
          // A step can race the page (a click before its dialog is in): one more try, and then the sheet is marked and the run
          // goes on instead of ending with the sheets it has not reached.
          const take = () => shoot(browser, PORT, s.page(text), look, s.viewport ?? s.size ?? size, page);
          let shot: Awaited<ReturnType<typeof shoot>> | undefined;
          try {
            shot = s.appOnly ? undefined : await take().catch(take);
          } catch (err) {
            rows.push(`${stem.padEnd(40)} page failed: ${String(err).split("\n")[0]}`);
            continue;
          }
          const seen = shot?.size;
          if (pageOnly) {
            rows.push(`${stem.padEnd(40)} ${seen?.join("x")}`);
            continue;
          }
          snapshot([
            s.screen,
            app,
            "--theme",
            look.theme,
            "--locale",
            look.locale,
            ...(look.textSize ? ["--text-size", look.textSize] : []),
            "--size",
            (seen ?? s.size ?? size).join("x"),
            "--data",
            { fixtures: appFixtures, empty, code: appCode, graph: appGraph }[data],
            "--home",
            path.join(scratch, "home"),
            ...(s.scroll ? ["--scroll", `${s.scroll.id}=${s.scroll.px}`] : []),
            ...(s.open ?? []).flatMap((id) => ["--open", id]),
            ...(s.keys ? ["--keys", s.keys.join(",")] : []),
            ...(shot?.pointer ? ["--hover", shot.pointer.join(",")] : []),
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
