# fstack

A local web app that runs the `claude`, `codex` and `agy` CLIs as one team. Each workspace is a folder: one CLI is the orchestrator you talk to, and it starts workers on any CLI the workspace allows and passes work between them. Each CLI runs in its own non-interactive mode with your existing logins. A fourth agent, `api`, is fstack's own small agent loop on any OpenAI-compatible provider you add in Settings, with your own models and effort levels per model.

- A shared task board, an optional review of the orchestrator's dispatches before they go out, a token budget, retries with fallbacks, and a watch for hung turns.
- A git panel (diff, stage, commit, branches, stash) and a file explorer that drops a file's path into the prompt.
- Thai and English UI.

## Run

Needs Node.js 22.18 or newer (developed on 26) and at least one of the three CLIs installed and logged in, or an OpenAI-compatible provider.

```
npm install
npm start
```

Open http://localhost:4317. The server listens on 127.0.0.1 only; `PORT` changes the port. `npm run dev` serves the source with hot reload.

## Docs

- [docs/guide.md](docs/guide.md): how sessions talk, the task board, retries, permissions, settings.
- [AGENTS.md](AGENTS.md): code layout, conventions and checks for contributors.
- [GLOSSARY.md](GLOSSARY.md): the project's terms.
