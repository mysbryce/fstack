// The folder behind the "Sample rail" fixture workspace: a small git repository with a history, branches, a stash, a remote
// and changes in every group of the Git tab. Dates, names and contents are fixed, so every commit is the same on every
// run. Both sides read the one folder; neither writes to it in the scenarios that use it.
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

export const RAIL = "66666666-0000-4000-8000-000000000006";

const CLEAN_ENV = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("GIT_")));

function git(cwd: string, args: string[], when?: string): string {
  const who = { GIT_AUTHOR_NAME: "Ada Lovelace", GIT_AUTHOR_EMAIL: "ada@example.com" };
  const run = Bun.spawnSync(["git", "-c", "core.autocrlf=false", "-c", "core.safecrlf=false", ...args], {
    cwd,
    env: {
      ...CLEAN_ENV,
      ...who,
      GIT_COMMITTER_NAME: "Ada Lovelace",
      GIT_COMMITTER_EMAIL: "ada@example.com",
      ...(when ? { GIT_AUTHOR_DATE: when, GIT_COMMITTER_DATE: when } : {}),
    },
    stdout: "pipe",
    stderr: "pipe",
    windowsHide: true,
  });
  if (run.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${run.stderr.toString()}`);
  return run.stdout.toString().trim();
}

function put(dir: string, file: string, text: string) {
  const full = path.join(dir, file);
  mkdirSync(path.dirname(full), { recursive: true });
  writeFileSync(full, text);
}

const lines = (...l: string[]) => `${l.join("\n")}\n`;

/** Makes the repository in `dir` and its remote in `remote`. */
export function makeRepo(dir: string, remote: string) {
  mkdirSync(dir, { recursive: true });
  mkdirSync(remote, { recursive: true });
  git(remote, ["init", "--bare", "-b", "main"]);
  git(dir, ["init", "-b", "main"]);
  const at = (day: number, hour: number) =>
    `2023-11-${String(day).padStart(2, "0")}T${String(hour).padStart(2, "0")}:15:00Z`;
  const commit = (message: string, day: number, hour: number) => {
    git(dir, ["add", "-A"]);
    git(dir, ["commit", "-m", message], at(day, hour));
  };

  put(dir, "README.md", lines("# Storefront", "", "A small shop.", ""));
  put(dir, "package.json", lines("{", '  "name": "storefront",', '  "version": "0.1.0"', "}"));
  put(dir, "src/index.ts", lines('import { total } from "./cart";', "", "console.log(total([]));"));
  put(
    dir,
    "src/cart.ts",
    lines("export function total(prices: number[]): number {", "  return prices.reduce((a, b) => a + b, 0);", "}"),
  );
  put(
    dir,
    "src/ProductCard.tsx",
    lines("export function ProductCard({ name }: { name: string }) {", "  return <li>{name}</li>;", "}"),
  );
  put(
    dir,
    "tests/cart.test.ts",
    lines('import { expect, test } from "bun:test";', "", 'test("total", () => expect(1).toBe(1));'),
  );
  put(dir, "assets/old-banner.svg", lines('<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"></svg>'));
  put(dir, "docs/notes.md", lines("# Notes", "", "- one"));
  commit("Start the storefront", 14, 22);

  put(
    dir,
    "src/cart.ts",
    lines(
      "export function total(prices: number[]): number {",
      "  return prices.reduce((a, b) => a + b, 0);",
      "}",
      "",
      "export const count = (prices: number[]) => prices.length;",
    ),
  );
  commit("Add the cart count", 15, 9);
  git(dir, ["branch", "feature/hearts"]);

  put(
    dir,
    "src/ProductCard.tsx",
    lines(
      "export function ProductCard({ name, price }: { name: string; price: number }) {",
      "  return (",
      "    <li>",
      "      {name} {price}",
      "    </li>",
      "  );",
      "}",
    ),
  );
  commit("Show the price on each card", 15, 14);
  git(dir, ["tag", "v0.1.0"]);
  git(dir, ["remote", "add", "origin", remote]);
  git(dir, ["push", "-u", "origin", "main"]);

  put(
    dir,
    "src/cart.ts",
    lines(
      "export function total(prices: number[]): number {",
      "  return Math.round(prices.reduce((a, b) => a + b, 0) * 100) / 100;",
      "}",
      "",
      "export const count = (prices: number[]) => prices.length;",
    ),
  );
  commit("Round the total to cents", 16, 10);

  // A stash from work that was put aside.
  put(
    dir,
    "src/cart.ts",
    lines(
      "export function total(prices: number[]): number {",
      "  return Math.round(prices.reduce((a, b) => a + b, 0) * 100) / 100;",
      "}",
      "",
      "export const count = (prices: number[]) => prices.length;",
      "",
      "// TODO: tax",
    ),
  );
  git(dir, ["stash", "push", "-m", "wip: cart totals"], at(16, 11));

  // Before the team started: a changed file and a staged new one.
  put(dir, "package.json", lines("{", '  "name": "storefront",', '  "version": "0.2.0"', "}"));
  put(dir, ".gitignore", lines("node_modules", "dist"));
  git(dir, ["add", ".gitignore"]);
  const before = ["package.json", ".gitignore"];
  const baseline = Object.fromEntries(before.map((f) => [f, fingerprint(dir, f)]));

  // Then the team's changes, each side of a path with its own owner, and what nobody claims.
  put(
    dir,
    "src/ProductCard.tsx",
    lines(
      "export function ProductCard({ name, price }: { name: string; price: number }) {",
      "  const saved = useSaved(name);",
      "  return (",
      "    <li>",
      "      {name} {price}",
      "      <button aria-pressed={saved}>heart</button>",
      "    </li>",
      "  );",
      "}",
    ),
  );
  put(dir, "src/heart.ts", lines('export const heart = (on: boolean) => (on ? "filled" : "outline");'));
  put(
    dir,
    "tests/cart.test.ts",
    lines(
      'import { expect, test } from "bun:test";',
      'import { total } from "../src/cart";',
      "",
      'test("total", () => expect(total([1, 2])).toBe(3));',
    ),
  );
  git(dir, ["add", "tests/cart.test.ts"]);
  const owners: Record<string, { hash: string; by: string[] }> = {
    "src/ProductCard.tsx\0work": { hash: fingerprint(dir, "src/ProductCard.tsx"), by: ["designer"] },
    "src/heart.ts\0work": { hash: fingerprint(dir, "src/heart.ts"), by: ["tester", "designer"] },
    "tests/cart.test.ts\0index": { hash: fingerprint(dir, "tests/cart.test.ts"), by: ["tester"] },
  };
  // Nobody's: a deleted file, and a rename that git has staged.
  rmSync(path.join(dir, "assets", "old-banner.svg"));
  put(dir, "docs/notes.md", lines("# Notes", "", "- one", "- two"));
  git(dir, ["mv", "src/index.ts", "src/main.ts"]);
  return { baseline, owners };
}

/** What `hashes` of the folder crate writes for a path: `<working tree>:<staged copy>`. */
function fingerprint(dir: string, file: string): string {
  const work = git(dir, ["hash-object", "--no-filters", "--", file]);
  const listed = git(dir, ["ls-files", "-s", "--", file]).split(/\s+/);
  return `${work}:${listed[1] ?? "-"}`;
}

/** Points the workspace of the fixtures at the repository, with the attribution the repository was made for. */
export function patchWorkspace(data: string, repo: string, made: ReturnType<typeof makeRepo>) {
  const file = path.join(data, "workspaces", `${RAIL}.json`);
  const saved = JSON.parse(readFileSync(file, "utf8"));
  saved.workspace.cwd = repo;
  saved.baseline = made.baseline;
  saved.owners = made.owners;
  // Tomorrow at 9:30 local time: a timer set years ahead fires at once.
  const retry = new Date();
  retry.setDate(retry.getDate() + 1);
  retry.setHours(9, 30, 0, 0);
  for (const s of saved.sessions) if (s.retry) s.retry.at = retry.getTime();
  writeFileSync(file, JSON.stringify(saved));
}
