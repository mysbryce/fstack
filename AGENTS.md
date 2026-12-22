# fstack

A desktop app, all Rust (GPUI), that runs the claude, codex and agy CLIs as one team. Use the terms in [GLOSSARY.md](GLOSSARY.md) in code, docs and UI text. [docs/guide.md](docs/guide.md) is the behaviour spec: read the section for the feature you change, and update it in the same change.
[docs/desktop-plan.md](docs/desktop-plan.md) records how the app was built and what each part taught: read the section for the crate you work in.

fstack was a web app first (Bun and React), and the app was ported from it. Comments that name `client/`, `server/`, `shared/`, a `.ts` file, Bun or "the page" mean that code. It is in the git history up to `8071ac3`: `git show 8071ac3:server/runtime/turn.ts`.

## Rules

- Everything runs on the user's machine, and the app opens no port.
- fstack runs each CLI as installed, through its own non-interactive mode (`claude -p`, `codex exec`, `agy --print`). An agent feature goes in through CLI flags, config overrides or prompt text: fstack patches no harness. The one place fstack calls a model API itself is the `api` agent (`desktop/crates/api/`), on an OpenAI-compatible provider the user adds in Settings.
- Besides the CLIs and the `api` agent, the one network call fstack makes itself is the update check to `api.github.com` (`desktop/crates/updater/`), which the user can turn off in Settings.
- Build only on local tools: Claude Artifacts and the Claude API stay out of this project.

## Layout

```
desktop/           the app, a cargo workspace
  crates/
    core/          the types that are saved, the UI text (locales.json), the data folder, saving and loading
    agents/        the CLIs: command lines, output, reply blocks, skills, / commands
    api/           the api agent and its providers
    folder/        files, git, changes, the code graph and its fgraph command, language servers
    runtime/       workspaces, sessions, routing, turns, the board, review, checks, retries, the hang watch
    updater/       the GitHub Releases check and self-update
    app/           the `fstack` binary: the GPUI windows, the theme (theme/fstack.json), the embedded fonts and icons
  fixtures/        what the tests read: recorded CLI output, what the web app gave for the same input, a synthetic data folder
  tools/           the headless snapshot tool, the release script and the installer, the checks of both and of an update, and the script that cuts the fonts
skills/            skills fstack installs for a workspace's CLIs, embedded in the binary; a skill's vendor/ holds git submodules
data/              not in git: the data folder of the web app, if this clone ran it. It is the user's: never read or write it
```

- The crates below `app` do not know the UI. `runtime/src/lib.rs` is all the app calls: `app/src/backend.rs` has one function per action, and the pages subscribe to the runtime's `StreamEvent`s.
- `runtime/src/`: `state.rs` holds workspaces in memory and saves them. `workspaces.rs` is what the user does, `routing.rs` which session runs next, and `turn.rs` one CLI turn and its reply. `retry.rs` and `watch.rs` hold the pure parts of retries and the hang watch.
- `agents/src/`: `cli.rs` builds each agent's command line and reads its output and model list. `protocol/` writes the preambles and parses reply blocks.
- `app/src/`: `shell.rs` is the frame, `workspace/` a workspace's page (feed, composer, `rail/`), `tabs/` the file tabs and the editor, and `ui/` the shared controls.

## Conventions

- `cargo fmt` formats the code at 120 columns, with LF line endings.
- Every UI string is a key in `core/locales.json`, in Thai and in English; a test fails until both have it. Notices are stored as keys too.
- UI parts build on the controls in `app/src/ui/` and keep the black-and-white theme. Color carries meaning only: code tokens, file icons by kind, and the `ok`, `warn`, `bad` and `info` tones for diffs, git status and outcomes.
- A length is in rem, through `Ui::r` and the helpers beside it, since Settings has four text sizes.
- Tests sit in the file they test. Runtime and view tests run on stand-in CLIs, never on the real ones.
- Pin crate versions in the workspace `Cargo.toml`.
- Comments say why, in one line.

A new workspace setting goes in `WorkspaceConfig` (`core/src/types.rs`), `parse_config` (`runtime/src/validate.rs`), a field in `app/src/fields.rs` or `workspace_form.rs`, its default for a new workspace in `app/src/prefs.rs`, and `locales.json`.

## Checks

Before calling a change done, run in `desktop/`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`.

A UI change is also looked at, headless and never on the screen: `cargo run -p fstack-snapshot -- <view> out.png --theme dark --text-size xl --data <a copy of fixtures/data>` renders a view offscreen (it writes in that folder), and `snapshot compare` shows what changed between two pictures. Look at both themes, both languages and more than one text size.

## Commits

Conventional Commits with a one-line message (`feat(runtime): ...`, `fix(app): ...`, `docs: ...`): no body and no `Co-Authored-By` trailer. The author is the repository's configured git user.
