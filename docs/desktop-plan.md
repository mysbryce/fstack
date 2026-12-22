# The Rust desktop app

fstack moves to one native desktop app written only in Rust: the runtime, the agents, the folder tools and the UI (GPUI). It replaces the Bun server and the React page once it does everything [guide.md](guide.md) describes. Until then both live in this repository and the Bun app stays the one people use.

This file is the plan and its progress. Whoever finishes a phase ticks it here in the same change.

## Decisions

- **All Rust.** No webview, no JavaScript at run time. The UI is GPUI through [GPUI Kit](https://github.com/longbridge/gpui-kit) (`gpui-kit` on crates.io: GPUI, GPUI Base, GPUI Component and assets). Its code editor (tree-sitter, LSP completion), markdown view, virtual lists and dock take the place of the page's custom parts.
- **Looks exactly like the page.** Native, but the same as the web UI wherever the eye can tell: the layout and sizes of every pane, the spacing, the colors and radii from `client/src/index.css` (light and dark), the fonts (Google Sans Flex, Sarabun for Thai, JetBrains Mono for code, embedded in the binary as static instances, because GPUI cannot use the variable ones), the lucide icons at the same sizes, the shadcn look of each control, hover and focus states, and the motion. GPUI Component's own theme is the starting point, set to these tokens, never its defaults.
- **Same behaviour.** `docs/guide.md` stays the spec for both apps. A behaviour change goes into the guide and into whichever app has the feature.
- **Same data.** The app reads and writes the JSON files the Bun app keeps in `data/` (workspaces, providers, history), field for field, so a user can switch with their workspaces intact. Its data folder is the OS one (`%APPDATA%\fstack` on Windows); `FSTACK_DATA` points it at a clone's `data/` instead. Never run both apps on one data folder at once: neither locks it.
- **Same rules.** Everything in AGENTS.md's Rules holds: local only, each CLI run as installed through its non-interactive mode, no Claude API or Artifacts, the `api` agent the only direct model call.
- **The runtime does not know the UI.** The crates below `app` are what `server/` is today, and `app` is what `client/` is. They talk the way the page and server do now: `app` calls runtime functions where the page calls `client/src/lib/api.ts`, and subscribes to the same `StreamEvent`s the page reads from `/api/.../stream`. That keeps the port mechanical, and keeps the runtime testable without a window.
- **Updates come from GitHub Releases** of `mysbryce/fstack`, for both apps. A release carries the source (for the Bun app's git update) and, once the desktop app ships, a Windows build with its SHA-256.
- **Windows first**, as the machine this is built on. macOS and Linux builds come after parity.

## Layout

```
desktop/
  Cargo.toml        the workspace, with versions pinned
  rustfmt.toml      max_width = 120
  crates/
    core/           types (the JSON of shared/types.ts), locales (locales.json, from shared/locales), data folder, saving and loading
    agents/         protocol.ts (preambles, reply blocks), cli.ts, commands.ts, skills.ts, learn.ts
    api/            the api agent: providers, the request loop, its tools
    folder/         files, git, changes and baseline, the code graph and fgraph, language servers
    runtime/        workspaces, sessions, routing, turns, board, review, team, checks, failures, the hang watch
    updater/        the GitHub Releases check and self-update
    app/            the `fstack` binary: every window, pane and dialog; theme/fstack.json (the page's tokens), fonts/ (the embedded fonts)
  fixtures/         JSON both apps must read the same way, and golden outputs of the TypeScript functions; data/ is a synthetic FSTACK_DATA folder
  tools/            scripts that write fixtures and assets from the page's code (they go when the Bun app goes), and the headless checks:
    theme.ts        client/src/index.css to app/theme/fstack.json (`bun desktop/tools/theme.ts`; a test keeps the two in step)
    locales.ts      shared/locales/*.ts to core/locales.json (`bun desktop/tools/locales.ts`; a test keeps the two in step)
    fixtures.ts     writes fixtures/ with the TypeScript writers (`bun desktop/tools/fixtures.ts`; a test keeps the two in step)
    fonts.py        the page's font files to the static fonts in app/fonts/ (`python desktop/tools/fonts.py`, needs fonttools and brotli)
    snapshot/       the snapshot tool: a view to a PNG, offscreen (`cargo run -p fstack-snapshot -- workspaces out.png --theme dark --data desktop/fixtures/data`); specimen.html is the page's side of the font check
    icons.ts        the lucide icons the page uses to app/icons/
    parity/         the side-by-side run: the page in the headless shell against the snapshot tool, per screen, theme and language (`bun desktop/tools/parity/main.ts --out <dir> [--only a,b] [--looks light:en,dark:th]`)
    smoke.ps1       runs the real `fstack.exe` on a hidden Win32 desktop and saves its window as a PNG
    release.ps1     builds `fstack.exe` and `fgraph.exe` in release mode, zips them with a `.sha256`; `-Publish` uploads both to an existing release
    update-e2e.ts   an update from one local test release to the next, on a stand-in releases API (`bun desktop/tools/update-e2e.ts <old> <new> <version>`)
```

The `fstack` binary also answers the subcommands that the Bun app runs as separate scripts: `fstack fgraph ...` (the command sessions run) and `fstack api-turn ...` (one `api` agent turn as its own process, so stop, the hang watch, retries and usage work as for a CLI).

The async runtime is tokio, on its own threads; GPUI's executors run the UI. Processes go through `tokio::process`, with the whole tree killed (`taskkill /T /F` on Windows), as `killTree` does.

## How parity is checked

1. **Golden tests.** For every pure TypeScript function that is ported (block parsing, preambles, the team block, classify, retry delays, command lines, CLI output parsers, failure kinds), a script in `desktop/tools/` runs the TypeScript on a set of inputs and writes the outputs to `desktop/fixtures/`. The Rust tests read the same inputs and must give the same outputs, byte for byte where it is text.
2. **Ported tests.** Each `*.test.ts` beside a ported file becomes Rust tests beside the Rust code.
3. **Stand-in CLIs.** Runtime tests run real turns with a stand-in program in place of `claude`, `codex` or `agy`, printing recorded output, as `server/runtime` was checked for stuck workers.
4. **Side by side with the page, headless.** Each UI phase renders the page (Playwright's headless shell) and the app at the same size, data, theme and language, puts the two images side by side, and diffs them. Nothing may show on the user's screen: the app renders offscreen (a GPUI test or render-to-image path, or a hidden Win32 desktop captured with `PrintWindow`), through the snapshot tool in `desktop/tools/`. A phase is not done while a difference shows beyond font rasterization; one GPUI cannot remove is listed in this file with the reason. GPUI's test contexts cover view logic.

   How it runs on Windows: the snapshot tool opens a hidden window (`show: false`, `focus: false`), sizes it, draws a frame and reads the D3D11 texture back with `Window::render_to_image` (gpui-kit's `test-support` feature), so nothing is shown or presented. The page side is `chrome-headless-shell.exe` from Playwright (`--force-device-scale-factor=1 --window-size=W,H --screenshot=out.png URL`). `smoke.ps1` is the check that the real binary starts: it runs it on a hidden desktop made with `CreateDesktopW` and captures it with `PrintWindow`. The specimen (`tools/snapshot/specimen.html` and its view) matches the page to within 3 px of width on 450 px lines; what remains is Chrome's text rasterization and its rounding of line heights.

5. **The guide.** The last phase walks `guide.md` section by section in the desktop app.

The check for desktop work is `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`, run in `desktop/`. `bun run check` must stay green too.

## Phases

Each phase is one branch and one PR (`desktop/phase-N-name`), with Conventional Commits such as `feat(desktop): ...`. It is done when its "done when" holds and both checks pass.

- [x] **0. Scaffold.** The cargo workspace and crates above. The `fstack` binary opens a GPUI Kit window in the black-and-white theme and lists the workspaces it finds in its data folder by name. AGENTS.md gains `desktop/` in Layout and the desktop checks in Checks. _Done when_ a headless snapshot of the window, on Windows, shows the names from workspace files in the shape of the real ones, and the snapshot tool is in `desktop/tools/` for later phases.
- [x] **1. Core.** Every type that is saved to disk or crosses the server-page line, with serde matching the TypeScript names and optional fields. Locales: a tool writes `shared/locales/*.ts` to JSON that `core` embeds, so the TypeScript files stay the one source until the Bun app goes. The data folder, atomic saves, the debounced save. _Done when_ every file in `data/` round-trips unchanged (same JSON after load and save), and every locale key resolves in both languages.
- [x] **2. Protocol.** `server/agents/protocol.ts` and its tests: preambles, the team, shared and board blocks, reply block parsing, block format checks, reports, the messages to the orchestrator. _Done when_ golden outputs match for every exported function.
- [x] **3. Agents.** `cli.ts` (command lines for each CLI and permission level, reading each CLI's streamed output, model lists), `commands.ts`, `skills.ts` (fstack's skills ship with the app), `learn.ts`. _Done when_ command lines and parsed outputs match goldens recorded from real runs of all three CLIs.
- [x] **4. Folder.** Files and paths (with the same refusals of paths that lead out), git, changes and the baseline, the code graph and `fstack fgraph`, the language-server client. _Done when_ the ported tests pass and `fstack fgraph` answers as the Bun one does on this repository.
- [x] **5. Runtime.** Workspaces, sessions, inboxes and routing, turns, the board, review, team changes, the token budget, block checks, retries, fallbacks and rests, the hang watch (CPU per process tree via `sysinfo`), handoff notes, and the `StreamEvent` stream. _Done when_ stand-in-CLI tests cover a dispatch round trip, review, a retry and a fallback, a stop, a stuck worker, and a restart that reloads a workspace mid-queue.
- [x] **6. The api agent.** Providers in `providers.json`, the OpenAI-compatible streaming loop, effort levels, its tools, `fstack api-turn`. _Done when_ a turn against a local stand-in OpenAI-compatible server runs tool calls and streams the reply, and the ported tests pass.
- [x] **7. App shell.** The frame, workspace list, create, edit and delete, Settings (workspace form, providers, Display: theme, text size, language, alerts), switching language at run time. _Done when_ each screen matches the page side by side (method 4), both themes, both languages.
- [x] **8. Feed and composer.** Feed entries, report cards, the review card, markdown, the usage table, shared context. The composer with the `/` and `$` menus, attachments, fstack's own commands. _Done when_ a real workspace's history matches the page side by side, and every composer command works.
- [x] **9. Right rail.** Sessions and the team, the task board, the file explorer, changes, git with its dialogs. _Done when_ every action in the guide's rail sections works and each panel matches the page side by side.
- [x] **10. Tabs.** The tab strip, file view, the code editor with LSP completion and the line-range menu, the graph view. _Done when_ editing, saving and completing a TypeScript and a Rust file works with their language servers, and the tabs and editor match the page side by side.
- [x] **11. Alerts.** The attention count in the window title and taskbar, native notifications with the same rules and the same off-by-default. _Done when_ each alert in the guide fires once and clears when seen.
- [x] **12. Updates.** The desktop updater (check, download, SHA-256, swap the binary, restart), the update notice, and a local release script that builds the Windows zip and publishes it with `gh release`. _Done when_ an update from one local test release to the next works end to end.
- [ ] **13. Parity and switch-over.** Walk the guide in the desktop app and close every gap. Then the README and AGENTS.md describe the desktop app, and the Bun app and `desktop/tools/` are removed. _Done when_ the guide holds in the desktop app; the removal waits for the user's go-ahead.

## What Phase 0 found about GPUI on Windows

- **Fonts.** The text system is DirectWrite: it cannot set a variable font's axes (only the weight picks a face), takes TTF bytes (`add_fonts`; fontsource ships woff2) and falls back only to system fonts, never to an embedded one. So `tools/fonts.py` writes static families with Sarabun's Thai merged in: `fstack Sans <size>` (the page loads Google Sans Flex's `full` files and Chrome sets its optical-size axis to the font size, so each size the page uses, 10 to 20 px, is its own family cut at that axis; `fonts::sans(px)` picks the nearest) and `fstack Mono`, each at weights 400, 500 and 600, the only ones the page uses. The merge drops Sarabun's Thai `locl` feature, which would swap the space in Thai text for Sarabun's.
- **Theme.** `app/theme/fstack.json` is written from `client/src/index.css` by `tools/theme.ts` (hex tokens, and the secondary hover `color-mix(in oklch, ...)` computed to match Chrome). It is a GPUI Component `ThemeSet` with a Light and a Dark theme, both monochrome. `Theme::change` rounds the radii to whole pixels, so the page's exact ones live in the `Radii` global and are set again after every change of mode. Nothing follows the system theme by itself: `window.observe_window_appearance` does it. The syntax-highlight section of the theme waits for Phase 10.
- **Thai line breaking.** GPUI breaks lines with ICU4X's segmenter for non-complex scripts, so Thai, which has no spaces, only breaks at spaces and overflows; it also prints "No segmentation model for complex script: Thai" on stderr. Text that may be Thai goes through `thai::breakable`, which adds U+200B at the word boundaries of ICU's dictionary: the lines then break where Chrome's do. Strip U+200B when text is copied.
- **Headless.** A window that was never shown keeps its default size: call `window.resize` and wait for `viewport_size` before drawing, or the image is 1 x 1. Drawing frames by hand panics in debug builds on a11y nodes with the same id, so give every element that can repeat (a `Label` in a loop) an explicit `.id(...)`. `HeadlessAppContext` exists only on macOS and Linux.
- **Builds.** The debug binary is a console app; the release one has `windows_subsystem = "windows"`. The snapshot tool turns on gpui-kit's `test-support`, which Cargo applies to `fstack` too when the whole workspace is built, so build releases with `-p fstack-app`. A first full build is about 1 min 40 s; later ones take seconds.

## What Phase 1 found about the data

- **Where things are.** `core` has `types.rs` (all of `shared/types.ts`), `saved.rs` (`Saved` of `state.ts`, `providers.json`, `cli-commands.json`), `api_session.rs` (the `api` agent's chat messages), `locale.rs`, `data.rs` (paths, loading, atomic saves, `list_workspaces`) and `debounce.rs`. Serde writes fields in the order the TypeScript builds its objects, and `serde_json` has `preserve_order` so free-form maps (`params`, `baseline`, `owners`, `cli-commands.json`) keep theirs.
- **Bytes.** The Bun app writes workspace files, conversations and `cli-commands.json` compact and `providers.json` indented by two spaces, none with a trailing newline; `data.rs` does the same, and the synthetic data folder in `fixtures/data/` round-trips byte for byte. Two cases are the same JSON but not the same bytes: a file whose objects an older version built in another key order (JavaScript keeps a loaded object's order, so one `id` first stays first), and a file lacking fields `hydrate` fills in (TypeScript appends them, serde writes field order).
- **Types are strict.** A field `shared/types.ts` gives as a number must be one: a hand-seeded workspace file with strings as log and task ids does not load (it is skipped, with a line on stderr), though the Bun app runs it by luck. A lone surrogate escape (`\ud83d` cut from an emoji by a `slice`) fails too, since serde cannot hold one. `// shortcut`: relax either if a real file shows it.
- **Floats.** Whole-valued `f64` fields (`Health.cpu`, `FileView.mtime`) are written `2.0` where JavaScript writes `2`. They only cross the old wire, so nothing compares them as text.
- **Locales.** `bun desktop/tools/locales.ts` writes `core/locales.json` (`{ th: { name, tag, messages } }`), embedded by `include_str!`. `translate(locale, key, params)` falls back to English and then to the key, and leaves an unknown `{name}` as it is, as `shared/i18n.ts` does; `fixtures/golden/translate.json` holds what the TypeScript gives for every message with a parameter. A language added to `shared/i18n.ts` also needs a `Locale` variant. Keys are strings: a typo shows as the key, not as a compile error.
- **Fixtures.** `bun desktop/tools/fixtures.ts` writes `fixtures/` with `serialize` (now exported by `state.ts`) and the `JSON.stringify` calls of the other writers; a Bun test keeps them in step and fails when a field of `shared/types.ts` appears in none of them. `fixtures/wire.json` has one list of samples per type that crosses the old wire; `fixtures/legacy/` is a file from before `hydrate`'s defaults, with its golden output. Phase 0's `fixtures/data` was never committed, because `.gitignore` ignored every folder named `data`; it now ignores only `/data`.
- **Saving.** `DebouncedSave` is `save(rt, now)` of `state.ts`: `request` (within 250 ms, requests meanwhile join it), `now`, `flush` (call it on quit: the Bun app loses up to 250 ms when killed), `close` (a deleted workspace). Its write closure runs on a timer thread, so it must take the lock that guards the state it writes, and `now` must not be called while holding that lock.
- **Left for later.** `parseTaskLine` of `shared/types.ts` goes with plan parsing in Phase 2. `publicSession` lets `briefed` through to the page; `Session` in Rust leaves it out. The app's two English strings become keys when Phase 7 has a language preference to read.

## What Phase 2 found about the protocol

- **Where it lives.** `fstack_agents::protocol`: `parse`, `blocks` and `preamble`. `parse_task_line` and `report_text` are there, not in `core`, and the app calls them from there. The preambles' fixed text is copied from the TypeScript, so a change there fails the goldens until it is copied over.
- **JavaScript strings.** Byte-equal output needs JavaScript's rules, kept in `protocol::js`: `\s` and `trim` (U+FEFF is space, U+0085 is not) and lengths and slices in UTF-16 units. A cut through an emoji gives U+FFFD where JavaScript keeps a lone surrogate.
- **Tags keep a bad agent.** `Dispatch.agent` and `MemberTag.agent` are `Option<String>`, so the runtime's checks can name an unknown agent; Phase 5 turns them into `AgentKind`.
- **Code in Markdown.** Blocks inside code are skipped using `markdown` (markdown-rs), which differs from the page's micromark on rare shapes (indented code opening a list item under a paragraph, a pipe-less line under a table): 7 of 30,000 random inputs.
- **Goldens.** `bun desktop/tools/protocol.ts` rewrites `desktop/fixtures/protocol/`; a Bun test fails when they are out of step with `protocol.ts`.

## What Phase 3 found about the agents

- **Skills ship inside the binary.** `agents/build.rs` embeds `skills/` (filtered as `installSkill` filters), so an update swaps one file and nothing depends on where the binary sits. A release build needs the submodules checked out, or the vendored code is left out.
- **Spawning (Phase 5).** The api agent's command is the running binary with `api-turn` and the JSON on stdin. `Command::new` finds only `.exe` on PATH, so a `.cmd` shim needs resolving. A line that does not start with `{` is output, not an event. `gather_history` blocks: run it off the UI thread. The model catalog's assembly, caching and the `agy models` run are left to the runtime.
- **/ commands.** The parser hands claude's listed names over as `TurnEvent::Commands` (the TypeScript now does the same through a `commands` handler); the runtime passes them to `remember_commands`.
- **Folder helpers.** `learn.rs` keeps private copies of `within` and `write_ignored`, marked `shortcut`: swap in the folder crate's.
- **Goldens.** Command lines (269 cases), streams (real turns of claude, codex and agy, scrubbed, plus hand-made ones), / commands, skills and learn, written by Bun scripts in `desktop/tools/`.

## What Phase 4 found about the folder

- **Async.** The folder crate runs on tokio: `list_dir`, `current`, `track`, `list_changes`, the git ops and `complete` are async. `track` takes an `FnOnce() -> Vec<String>`, `list_changes` an `FnOnce() -> Attribution`, `parse_op` a `serde_json::Value`. `GitError { key, params }` translates through `fstack_core::translate`.
- **Hidden processes.** `exec::command()` builds a command with `CREATE_NO_WINDOW`: reuse it for every child. Call `lsp::stop_servers()` on quit, or language servers keep running.
- **fgraph in a release build.** The release binary is a GUI-subsystem app, so `fstack fgraph` run from a session's shim may print nothing. Phase 5 needs a console-subsystem `fgraph` binary or `AttachConsole`; the shim sets `FSTACK_CWD` as `turn.ts` does.
- **Paths.** Rust refuses `.GIT/config` on Windows and links into `.git`, which the TypeScript `within` lets through.
- **Language servers.** The TypeScript server is found by walking up from the binary to `node_modules/@typescript/...`; the others on PATH. Phase 10 decides how to ship them.
- **Known limits.** Message and `text()` limits count chars, not UTF-16 units; the baseline does not reorder integer-like keys as JavaScript does; per-key gate locks in `changes` are never dropped.
- **Goldens.** `desktop/tools/folder.ts` writes `desktop/fixtures/folder/`, which depends on the local git's output format. `bun desktop/tools/fgraph-diff.ts` runs 128 queries through both fgraphs on copies of this repository: no difference.

## What Phase 6 found about the api agent

- **Launch.** `fstack api-turn` reads the turn JSON on stdin (`model, effort, permission, allow, resumeId, prompt`) and writes the same event lines as `server/agents/api/main.ts`; the agents parser can read them as `fstack_api::Event`. It inherits `FSTACK_DATA`, finds its own provider, and exits 0 even when the turn failed (1 only for unreadable stdin). The runtime kills its tree on stop.
- **Providers.** `list_providers`, `add_provider`, `update_provider`, `delete_provider`, `api_catalog` and `parse_provider` take the data folder and read the file on every call, so the app takes its own lock around edits. `parse_provider` errors carry a locale key and params. "No provider" is `api_catalog(data)?.models.is_empty()`.
- **HTTP.** `reqwest` on rustls with the OS root certificates, async on a current-thread tokio runtime. Never tried against a real HTTPS provider, HTTP/2 or a proxy.
- **Tools.** `grep` uses the `regex` crate: no lookaround or backreferences, and `\d`/`\w` are Unicode; its description still says JavaScript syntax so requests stay byte-equal. `prompt.rs` has a private `frontmatter` copy marked `shortcut`: swap in the agents crate's.
- **Parity.** `bun desktop/tools/api-compare.ts` runs 9 scripted turns through both agents against a Bun stand-in that splits the stream mid-character: events, requests, history and files are identical.

## What Phase 5 found about the runtime

- **The API.** `fstack_runtime::Runtime` is what the app calls where the page called `api.ts`; `lib.rs` documents it. `Runtime::start(data, Options)` once, `shutdown()` on close (dropping it ends the runtime but leaves CLIs running). It owns its tokio runtime, so its async methods can be awaited from GPUI. One method per route; `subscribe(id)` gives a workspace's `StreamEvent`s, the snapshot first. Methods that take a body take a `serde_json::Value` and refuse with `ApiError { status, key, params }` (ported `validate.ts`); `ApiError::message(locale)` translates it. The update routes are Phase 12's.
- **Processes.** `.cmd` shims are resolved as Bun resolves them; children are killed as a tree (`taskkill /T /F`; on unix only TERM to the CLI, marked `shortcut`).
- **fgraph.** A console-subsystem `fgraph.exe` (`crates/folder/src/bin/fgraph.rs`) sits beside `fstack.exe`; the shims in the data folder's `bin/` run it, or `fstack fgraph` when it is missing. Release packaging ships both.
- **Restart.** A queued inbox waits for the next event, as in Bun; running sessions become idle with `note.serverStopped`.
- **Hang watch.** `sysinfo` has no cumulative CPU time, so `watch.rs` sums each read into seconds.
- **Parity.** `bun desktop/tools/runtime-diff.ts` runs six scenarios (dispatch round trip, fallback, member stop, no reply, review, user stop) on stand-in CLIs through a scratch Bun server and the Rust runtime, and compares events and saved files without times and ids: all the same. Not covered there: the api agent under the runtime, learn and interrogate, and CPU readings of a real busy tree.

## What Phase 12 found about updates

- **Tested end to end.** `bun desktop/tools/update-e2e.ts` passes all 28 checks on two local release builds: update and restart as the new version, a bad checksum refused with nothing changed, a held `fgraph.exe` rolled back, `.old` files cleaned on the next start, quiet failed checks. `bun desktop/tools/update-gui-e2e.ts` does it through the real window on a hidden desktop (`update-gui.ps1` presses Update): the notice shows, the old program ends, the new one opens with no notice and cleans the `.old` files.
- **What the notice calls.** One `Updater::new()` per app. `info(locale, runtime.busy())` off the UI thread when the window opens and each day; on Update, `apply(|| runtime.busy())` on a worker thread, showing `updater.phase()`'s `Phase::key()`. On `Ok(applied)`, save and `shutdown()` the runtime, then `applied.restart(args)`, which returns only on failure, with the files put back. Errors show with `err.message(locale)`. The app calls `fstack_updater::cleanup()` once at start, off the UI thread.
- **The swap.** A running exe can be renamed but not overwritten: both files become `.old`, the new ones take their names, and the next start deletes the `.old` files.
- **Downloads.** Only from `github.com/mysbryce/fstack/releases/download/`, or the stand-in's own address when `FSTACK_RELEASES_URL` is set. Not tried: an HTTPS download through rustls, an install folder the user cannot write to, other antivirus locks.

## What Phase 7 found about the app shell

- **Building blocks.** Views call the runtime only through `app/src/backend.rs` (`Env::start` for the app, `Env::offline` for snapshots and tests; errors reach views as `Failure`). Parts come from `app/src/ui`: `Ui`, `Tw`, `Size`, `Button`, `Dialog`, `Select`, `TextField`, `ScrollY`, and `text_tight` for `tracking-tight` headings. A dialog is drawn by the view that owns it, over the page with absolute `inset_0`. `Models` holds the catalog; the prefs are `prefs.json` in the data folder. The app shuts the runtime down when its last window closes and runs `fstack_updater::cleanup()` at start, off the UI thread.
- **Snapshots.** `snapshot <screen> <out.png> [--theme --locale --size --text-size --data --home --scroll id=px]`, plus `compare`, `crop` and `measure` (text widths in GPUI; `parity/measure.ts` gives Chrome's). Each scenario needs its own copy of the data for the app side: the runtime rewrites the folder it starts on.
- **Tests.** A test module whose parent imports `gpui_kit::*` must not `use super::*`: the glob brings gpui's `test` attribute over the built-in one. The catalog reload is off under `cfg(test)`, since GPUI's test scheduler aborts when the runtime's threads wake a task.
- **Fonts.** Cut per size with the first font's line metrics, kerning on and tight headings; that brought the settings pages to a pixel match. The mono font has no per-size nudge, so its baseline can sit 1 px off.
- **What still differs from the page**, and stays: no backdrop blur behind dialogs, and dialog text keeps ClearType where Chrome goes grayscale under that blur; dialogs on whole pixels; gray text selection; paragraph text about 0.3% wider (DirectWrite advances); Select popups open under the trigger, not item-aligned; no number spinners, `required` bubble, scrollbar drag, hover motion; the radio look is approximated. ICU breaks some Thai words where Chrome does not (เซิร์ฟ|เวอร์). Mismatch is 0.3–1.7% of pixels on the frame and settings, 3.6–8% on the forms.
- **For Phase 13.** Some strings speak of the browser and the server ("kept in this browser", "kept on the server"), which the desktop app should say its own way. Not compared yet: text sizes other than the default, Select popups, hover and focus states.

## What Phase 8 found about the workspace page

- **Mounting into the page.** `Shell::page` (`shell.rs`) makes the page per route; after that, `page.update(cx, |p, cx| { p.set_rail(..); p.set_tabs(..); })`. `set_rail` takes a view that draws only its content: the column already has its border, surface, width (20, 24 or 28 rem, from 1024 px wide) and the shared-context panel under it. `set_tabs` sits above the center column and draws its own `h-9 border-b bg-surface`. `set_tab_content` takes an `absolute().inset_0()` view with its own background; the feed stays laid out underneath, so its scroll and the composer's text survive. Rail and tab views read and drive the page through `state()`, `focus()`, `to()`, `set_focus`, `insert`, `stop`, `remove_worker`, `use_primary` and `WorkspaceEvent::Changed`.
- **Dialogs** go through the page's `overlays()`, drawn by the Shell root over the whole window: Taffy places an absolute child against its parent, so a dialog inside the page lands in the wrong place.
- **Parity.** New screens add a step in `WorkspacePage::script` and an entry in `workspace_screen()` (`lib.rs`). The page-side step in `parity/main.ts` deletes the tab strip and rail until the app mounts its own; whoever mounts one deletes that part. The live card needs running sessions, which the runtime clears when a folder loads, so a `live` step feeds stream events instead. `fixtures/data` has a "Sample feed" (every kind of entry) and a "Sample review" workspace; snapshots must run on a copy, since the runtime rewrites the folder.
- **Layout.** GPUI measures text as max-content, so a flex child that should wrap needs `min_w`. Mismatch: 1–4% on the page and feed, up to 5.6% at some scroll steps, about 6% on the usage and shared dialogs (the missing backdrop blur). Headless Chrome breaks Thai only at spaces, the app between words.
- **Left for later.** The feed is not virtualized: it builds every item each frame (about 45 ms for 100 dense replies in release). No tooltips, no text selection in the feed, scrollbars do not drag. Not exercised: real mouse clicks, wheel scrolling with pin-to-bottom, live streaming on a real clock.

## What Phase 10 found about the tabs

- **Mounting and reuse.** `Shell::tabs()` gives the open tabs; `Tabs::go(Tab::file(ws, path), line, cx)` opens a file at a line. `tabs::file_icon::{file_icon, dir_icon}` and `tabs::path_menu::{path_menu, prompt_path, full_path}` are public for the rail. `Mount::workspaces_changed` drops tabs of a deleted workspace. `Tabs::has_drafts` says whether any editor holds unsaved text, for the close confirmation in Phase 13.
- **Language servers.** TypeScript runs through `tsc --lsp` (TypeScript 7 from a `node_modules` above the program), Rust through `rust-analyzer` on PATH. Servers are keyed by name and folder; `lsp::stop_servers_in(root)` stops one folder's servers and `stop_servers()` all of them, which only `Runtime::shutdown` calls. `complete` returns `None` when a server dies mid-request, and the editor then stops asking for the rest of its session, as the Bun app does.
- **Parity.** Tabs screens differ by 0.5–2.5%. The page-side step deletes only `main + aside` (the workspace rail), so the graph's own node list stays and is compared. The GPUI Component editor's caret drifts slightly from the page's; a hover highlight can appear where the real cursor sits over the hidden window. 12 px sans text sits about 1 px lower than on the page everywhere (`Tw::text` in `ui/mod.rs`); Chrome's half-pixel line heights round differently from GPUI's whole pixels.
- **Not exercised.** A graph with many nodes, a long search result, a node whose name or path truncates.

## What Phase 11 found about alerts

- **Where the count shows.** The window title (`(N) name · fstack`) and a red overlay badge on the taskbar button (`ITaskbarList3::SetOverlayIcon`, the number up to 9, then `9+`), both set by `Shell::chrome()`. A badge was chosen over a flash: it holds until the window is seen and carries the number. Like the page, only the open workspace page is watched.
- **Notifications.** GPUI's own notification API, off by default, tagged by workspace id, with the workspace name and the reason, never message text. Clicking one brings the window forward; seeing the window clears the count and dismisses it. Tests record notifications on the test platform, so no toast shows; a real toast and a click on a minimized window were not tried, since they show on the screen.
- **The update notice.** `Shell` holds `update: Entity<UpdateNotice>`, a bar above the sidebar and page (Settings too). `Env` has an `updater` field; `Lab` and `Env::offline` point it at a dead address, so tests never reach api.github.com. The page-side parity step stubs `/api/update`. Dialogs differ from the page by its backdrop blur (2.6–3.1%), the bar and Settings rows by 1.1–1.7%.
- **Left for later.** A failed restart after the windows close only reaches stderr (`shortcut:` in `update.rs`).

## What Phase 9 found about the right rail

- **Wiring.** `WorkspacePage::rail()` returns the mounted rail. `RailEvent::{OpenFile, OpenGraph}` is wired in `Shell::wire_rail`, which also feeds the open file back through `Rail::set_viewing`. The rail reuses Phase 10's `file_icon` and `path_menu`; `ContextMenu` gained separators and destructive rows, `ui/menu.rs` is the status dropdown, `ui/avatar.rs` draws round avatars, and `Button` has `Xs`, `dim` and `text_color`. Diffs scroll sideways with `markdown::code::HScroll`.
- **Tests.** Rail tests run on stand-in CLIs and scratch git repositories with a local bare remote: focus and remove a worker, board edits, opening a file, the path menu by real clicks, changes and "mark all as seen", every git operation, init, branches and the commit show dialog. The snapshot tool waits for `backend::in_flight()` to reach 0 before drawing.
- **Parity.** A "Sample rail" fixture with its own repository. The page-side step no longer removes the rail or the tab strip, so every workspace screen now compares them too: rail screens differ by 1.5–4.6%, the branches and show dialogs by 6.6–7.9% (the page's backdrop blur). `rail-remove` and `rail-prompt` are app-only, since the page uses the browser's own dialogs. The git tab's "Checked HH:MM" changes with the minute of the run.
- **Left for later.** No Escape or arrow keys in menus, no tooltips, scrollbars do not drag, the status dropdown only opens under its trigger. A diff over 2000 lines is cut, not virtualised; in a diff taller than 20rem the horizontal bar sits under the whole diff instead of sticking to the box's bottom.

## What Phase 13 found

- **Text sizes.** Parity was measured only at the default text size until this phase. Settings also offers small, large and extra large, where the root is 14, 18 and 20 px and nearly every length is a fraction: screens were 4–8% off there. The parity tool takes the size as a look's third part (`--looks light:en:xl`), so check a UI change at more than one.
- **Rounding.** GPUI rounds each padding, gap, size and line height to whole pixels before layout; the browser rounds only where a box ends up. In a row or a list the errors add up. `ui/mod.rs` holds the answers: `Ui::steps` for lengths that follow one another, `Ui::pad_y` for a padded line, `Ui::lost` with the rail's `Mend` to give a loss back as a percentage margin (the one length GPUI leaves alone), and `markdown::Spread` for a list of rows of one fractional height.
- **Baselines.** The browser puts a baseline at `floor((line - A - D) / 2) + A`, with ascent and descent rounded; GPUI centres the font as it is. `Ui::lift` is the difference and `.lifted()` applies it. Google Sans Flex has an optical size axis, so each text size needs its own cut: `tools/fonts.py` makes them, 16 MB in all.
- **Thai.** Browsers break Thai lines with ICU's dictionary. The segmenter's default for Thai is a neural model, which cut 238 of the 574 Thai strings in `shared/locales/th.ts` somewhere a full browser does not, "ราย|การ" among them; its dictionary does so in 27. The headless shell has no Thai dictionary, so a Thai line that wraps can differ in a parity sheet and be right.
- **Selecting text.** GPUI has no selectable text, so `workspace/select.rs` does it for the feed. The feed draws only the rows in view, so a position is a row, a block in it and a byte of the block's text, which outlives the frame. A copy holds only what was drawn: rows scrolled past quickly are left out.
- **Tests.** The page hears the runtime on a 50 ms timer. A view test that draws straight after a change paints the state from before it: use the rig's `show`, which lets the events in first. Calling `.tip()` twice on one element panics, in debug builds only.
- **What GPUI cannot do.** The blur behind a dialog; Chrome's glyph antialiasing; and a fractional line height, so long wrapped text and the editor drift by a pixel every few lines at the other text sizes.
- **Left for later.** The provider dialog scrolls whole, where the page keeps its footer in view. Number fields have no spinner arrows. At extra large, the feed lacks the page's horizontal scrollbar.

## Working rules for each phase

- Read AGENTS.md, GLOSSARY.md and the guide sections the phase covers, then the TypeScript you port. Port behaviour, not line by line: idiomatic Rust, but the same names from the glossary.
- Comments say why, in one line, as in the TypeScript.
- Every UI string is a locale key. Build each view from the React component it replaces: same structure, same Tailwind values turned into the same pixels.
- Test headless only: no window, browser or console may appear on the user's screen.
- Pin crate versions in the workspace `Cargo.toml`. Add a crate only where it replaces real work.
- Leave the Bun app working. A fix found while porting goes to both apps, or to the Bun app with a note here.
