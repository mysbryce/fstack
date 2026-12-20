# fstack

A local web app that runs the claude, codex and agy CLIs as one team. Use the terms in [GLOSSARY.md](GLOSSARY.md) in code, docs and UI text. [docs/guide.md](docs/guide.md) is the behaviour spec: read the section for the feature you change, and update it in the same change.

## Rules

- Everything runs on the user's machine. The server listens on 127.0.0.1 and refuses a non-GET request unless it is JSON from the app's own origin.
- fstack runs each CLI as installed, through its own non-interactive mode (`claude -p`, `codex exec`, `agy --print`). An agent feature goes in through CLI flags, config overrides or prompt text: fstack patches no harness. The one place fstack calls a model API itself is the `api` agent (`server/api/`), on an OpenAI-compatible provider the user adds in Settings.
- Build only on local tools: Claude Artifacts and the Claude API stay out of this project.

## Layout

```
client/            the page: React, built by Vite into dist/
  index.html
  public/          files served as they are (the icon)
  src/
    routes/        the workspace and settings pages
    components/    their parts; shadcn primitives in components/ui/
    hooks/
    lib/           api.ts (every call to the server), prefs.ts, utils.ts
server/            plain Node: `node server/main.ts` runs the TypeScript as it is
  runtime/         workspaces and their sessions
shared/            types and UI text that both the page and the server import
  locales/         one file per language
skills/            skills fstack installs for a workspace's CLIs; each one's vendor/ holds git submodules
data/              workspaces and their history, made at run time
dist/              the built page, made by `npm run build`
```

The page imports `client/src` as `@/` and `shared/` as `@shared/`; the server imports `shared/` by relative path. Config files stay at the top, where their tools look for them: `package.json`, `tsconfig.json`, `vite.config.ts` (it points Vite at `client/`) and `components.json` (shadcn).

- `server/main.ts`: HTTP routes, the local-only guard, and serving the page. `server/validate.ts` parses and checks what the page sends.
- `server/runtime/`: `index.ts` is all `main.ts` calls, and it loads saved workspaces at start.
  - `state.ts`: workspaces in memory, saving them to `data/`, the log, notes and sessions.
  - `workspaces.ts`: create, edit and delete, the user's messages, stop and resume.
  - `routing.ts`: inboxes, which session runs next, and delivering dispatches.
  - `turn.ts`: running one CLI turn and acting on its reply.
  - `board.ts`, `review.ts`, `team.ts`: the task board, changed files and review, and changes to workers.
  - `checks.ts`: the token budget and checks of the orchestrator's member and dispatch blocks. `failures.ts`: retries and fallbacks. `health.ts`: the hang watch.
- `server/api/` is the `api` agent: `main.ts` runs one turn as its own process, `agent.ts` the request loop and history, `tools.ts` its tools. `server/providers.ts` keeps the providers in `data/providers.json`.
- `server/agents.ts` builds each CLI's command line and reads its output and model list. `server/protocol.ts` writes the preambles and parses reply blocks. `server/changes.ts`, `git.ts` and `files.ts` read the workspace folder. `server/retry.ts` and `watch.ts` hold the pure parts of retries and the hang watch.

## Conventions

- Code is hand-formatted to about 120 columns, with no formatter. Match the file you edit and keep its line endings (most files are CRLF). Git Bash's `sed -i` rewrites CRLF to LF, so edit with tools that keep line endings.
- Node runs the server's TypeScript directly: erasable syntax only, `import type` for types, and `.ts` extensions in server imports.
- `server/runtime/` modules import each other in cycles. Keep their top level to declarations; startup work goes in `runtime/index.ts`.
- Every UI string is a key in `shared/locales/th.ts` with its English in `en.ts`; `tsc` fails until both have it. The server stores its notices as keys too.
- UI parts build on the shadcn primitives in `client/src/components/ui/` and keep the black-and-white theme.
- Tests are `node:test` files beside the code they test.
- Comments say why, in one line.

A new workspace setting goes in `WorkspaceConfig` (`shared/types.ts`), `parseConfig` (`server/validate.ts`), a field in `client/src/components/workspace-fields.tsx` or `workspace-form.tsx` with its default in `BLANK_WORKSPACE`, and each file under `shared/locales/`.

## Checks

Before calling a change done, run:

```
npm run typecheck
npm test
npm run build
```

For a UI change, also run `npm run dev` and use the page at http://localhost:4317. On Windows the running server holds `client/` open: stop it before moving folders there.

## Commits

Conventional Commits with a one-line message (`feat(server): ...`, `fix(client): ...`, `docs: ...`): no body and no `Co-Authored-By` trailer. The author is the repository's configured git user.
