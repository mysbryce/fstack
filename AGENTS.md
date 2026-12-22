# fstack

A local app that runs the claude, codex and agy CLIs as one team. It comes in two apps with the same behaviour: the all-Rust desktop app in `desktop/` (GPUI), and the Bun web app (`server/`, `client/`) it replaces, which stays until it is removed. Use the terms in [GLOSSARY.md](GLOSSARY.md) in code, docs and UI text. [docs/guide.md](docs/guide.md) is the behaviour spec for both: read the section for the feature you change, and update it in the same change.
[docs/desktop-plan.md](docs/desktop-plan.md) is the move to the desktop app and what each phase found: read it before working in `desktop/`.

## Rules

- Everything runs on the user's machine. The desktop app opens no port. The Bun server listens on 127.0.0.1 and refuses a non-GET request unless it is JSON from the app's own origin.
- While both apps exist, a change in behaviour goes to both, and the desktop UI matches the page pixel for pixel, checked headless.
- fstack runs each CLI as installed, through its own non-interactive mode (`claude -p`, `codex exec`, `agy --print`). An agent feature goes in through CLI flags, config overrides or prompt text: fstack patches no harness. The one place fstack calls a model API itself is the `api` agent (`desktop/crates/api/`, `server/agents/api/`), on an OpenAI-compatible provider the user adds in Settings.
- Besides the CLIs and the `api` agent, the one network call fstack makes itself is the update check to `api.github.com` (`desktop/crates/updater/`, `server/update/`), which the user can turn off in Settings.
- Build only on local tools: Claude Artifacts and the Claude API stay out of this project.

## Layout

```
client/            the page: React, which Bun bundles from index.html when the server starts
  index.html
  public/          files served as they are (the icon)
  src/
    routes/        the workspace and settings pages
    components/    their parts, by page area
      common/      used on every page: the page frame, agent marks, markdown
      feed/        the feed and the composer under it
      rail/        the right rail: sessions, task board, files, changes, git
      tabs/        the tabs in the middle of the page and the file editor
      settings/    the workspace form and its fields, providers
      ui/          shadcn primitives
    hooks/
    lib/           api.ts (every call to the server), prefs.ts, utils.ts
server/            Bun: `bun server/main.ts` runs the TypeScript as it is
  agents/          talking to each agent: command lines, output, reply blocks, skills, / commands
    api/           the api agent and its providers
  folder/          reading the workspace folder: files, git, changes, the code graph and its fgraph command, language servers
  runtime/         workspaces and their sessions
  update/          the update check on GitHub Releases, moving this clone to a release, restarting the server
shared/            types and UI text that both the page and the server import
  locales/         one file per language
skills/            skills fstack installs for a workspace's CLIs; each one's vendor/ holds git submodules
data/              workspaces and their history, made at run time; bin/ holds the fgraph command sessions run
desktop/           the all-Rust desktop app that replaces the Bun app (a cargo workspace; see docs/desktop-plan.md)
  crates/
    core/          the types of shared/types.ts, the data folder, saving and loading
    agents/        the CLIs: command lines, output, reply blocks, skills, / commands
    api/           the api agent and its providers
    folder/        files, git, changes, the code graph, language servers
    runtime/       workspaces, sessions, routing, turns, the board, retries, the hang watch
    updater/       the GitHub Releases check and self-update
    app/           the `fstack` binary: the GPUI windows, the page's theme and the embedded fonts
  fixtures/        files both apps must read the same way, and a synthetic data folder
  tools/           scripts that generate the theme and fonts from the page, and the headless snapshot tool
```

The page imports `client/src` as `@/` and `shared/` as `@shared/`; the server imports `shared/` by relative path. Config files stay at the top, where their tools look for them: `package.json`, `tsconfig.json`, `bunfig.toml` (Bun's test, lint and format settings, and the Tailwind plugin for the page) and `components.json` (shadcn).

- `server/main.ts`: HTTP routes, the local-only guard, and serving the page. `server/validate.ts` parses and checks what the page sends.
- `server/runtime/`: `index.ts` is all `main.ts` calls, and it loads saved workspaces at start.
  - `state.ts`: workspaces in memory, saving them to `data/`, the log, notes and sessions.
  - `workspaces.ts`: create, edit and delete, the user's messages, stop and resume.
  - `routing.ts`: inboxes, which session runs next, and delivering dispatches.
  - `turn.ts`: running one CLI turn and acting on its reply.
  - `board.ts`, `review.ts`, `team.ts`: the task board, changed files and review, and changes to workers.
  - `checks.ts`: the token budget and checks of the orchestrator's member and dispatch blocks. `failures.ts`: retries and fallbacks. `health.ts`: the hang watch.
  - `retry.ts` and `watch.ts` hold the pure parts of retries and the hang watch.
- `server/agents/`: `cli.ts` builds each agent's command line and reads its output and model list. `protocol.ts` writes the preambles and parses reply blocks. `skills.ts` installs fstack's and learned skills into a workspace or the user's home; `learn.ts` gathers past chats for /learn-my-flow; `commands.ts` lists each CLI's / commands and skills.
- `server/agents/api/` is the `api` agent: `main.ts` runs one turn as its own process, `agent.ts` the request loop and history, `tools.ts` its tools. `providers.ts` keeps the providers in `data/providers.json`.
- `server/update/`: `rules.ts` holds the pure parts (version compare, release parsing, when an update is refused) and `rules.test.ts` tests them; `index.ts` asks GitHub, runs the git and `bun install` steps and restarts the server.

## Conventions

- `bun fmt` formats the code at 120 columns, with LF line endings.
- Bun runs the server's TypeScript directly: `import type` for types, and `.ts` extensions in server imports. The server uses Bun's own API where there is one: `Bun.serve`, `Bun.spawn`, `Bun.Glob`.
- `server/runtime/` modules import each other in cycles. Keep their top level to declarations; startup work goes in `runtime/index.ts`.
- Every UI string is a key in `shared/locales/th.ts` with its English in `en.ts`; `tsc` fails until both have it. The server stores its notices as keys too.
- UI parts build on the shadcn primitives in `client/src/components/ui/` and keep the black-and-white theme. Color carries meaning only: code tokens, file icons by kind, and the `ok`, `warn`, `bad` and `info` tones (in `client/src/index.css`) for diffs, git status and outcomes.
- Tests are `bun:test` files beside the code they test.
- Comments say why, in one line.

A new workspace setting goes in `WorkspaceConfig` (`shared/types.ts`), `parseConfig` (`server/validate.ts`), a field in `client/src/components/settings/workspace-fields.tsx` or `workspace-form.tsx` with its default in `BLANK_WORKSPACE`, and each file under `shared/locales/`.

## Checks

Before calling a change done, run `bun run check`: `bun lint` with type checks, `bun fmt --check` and `bun test`.

For a UI change, also run `bun run dev` and use the page at http://localhost:4317. On Windows the running server holds `client/` open: stop it before moving folders there.

For a change in `desktop/`, run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` there. A UI change is checked headless, never on the screen: `cargo run -p fstack-snapshot -- <view> out.png --theme dark --data fixtures/data` renders a view offscreen to compare with the page (docs/desktop-plan.md, "How parity is checked").

## Commits

Conventional Commits with a one-line message (`feat(server): ...`, `fix(client): ...`, `docs: ...`): no body and no `Co-Authored-By` trailer. The author is the repository's configured git user.
