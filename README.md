# fstack

A desktop app that runs the `claude`, `codex` and `agy` CLIs as one team. Each workspace is a folder: one CLI is the orchestrator you talk to, and it starts workers on any CLI the workspace allows and passes work between them. Each CLI runs in its own non-interactive mode with your existing logins. A fourth agent, `api`, is fstack's own small agent loop on any OpenAI-compatible provider you add in Settings, with your own models and effort levels per model.

- A shared task board, an optional review of the orchestrator's dispatches before they go out, a token budget, retries with fallbacks, and a watch for hung turns.
- A git panel (diff, stage, commit, branches, stash) and a file explorer that drops a file's path into the prompt.
- File tabs with an editor that completes from language servers, and a code graph of the workspace.
- Thai and English UI.

The desktop app is written in Rust (GPUI), with no webview. It does what the web app below does: [docs/guide.md](docs/guide.md) is the spec for both, and says where the desktop app differs. Only Windows x64 is built and released so far.

## Install

Needs at least one of the three CLIs installed and logged in, or an OpenAI-compatible provider. The video and audio skills also need [uv](https://github.com/astral-sh/uv).

1. Download `fstack-windows-x64.zip` from the newest release on the [releases page](https://github.com/mysbryce/fstack/releases) that has it. Its `.sha256` file is beside it; `Get-FileHash fstack-windows-x64.zip -Algorithm SHA256` gives the hash to compare.
2. Unzip it into a folder you can write to, since an update replaces the files there. The zip holds `fstack.exe` and `fgraph.exe`: keep them together, because `fgraph.exe` is the code graph command that sessions run.
3. Run `fstack.exe`.

## Build from source

Needs git and a current stable Rust (the workspace is edition 2024). The skills in `skills/` are embedded in the program, so clone with the submodules:

```
git clone --recursive https://github.com/mysbryce/fstack
cd fstack/desktop
cargo build --release -p fstack-app -p fstack-folder --bin fstack --bin fgraph
```

`fstack.exe` and `fgraph.exe` are in `desktop/target/release`. Build those two packages, not the whole workspace: the snapshot tool in it turns on a test feature that must not reach a release.

`powershell -File desktop/tools/release.ps1` builds the same two files and zips them as `fstack-windows-x64.zip` with its `.sha256`, as a release carries them (see Cutting a release in the guide).

## Data folder

Workspaces and their history (`workspaces/`), `providers.json`, the api agent's conversations (`api-sessions/`) and `prefs.json`, the app's preferences, are kept in `%APPDATA%\fstack`. Set `FSTACK_DATA` to use another folder.

The files are the web app's, field for field, so a clone's `data/` carries over with its workspaces, providers and history: start the app with `FSTACK_DATA` set to that folder.

```
$env:FSTACK_DATA = "C:\path\to\fstack\data"
.\fstack.exe
```

Set it as a user environment variable for it to hold when the app is started from a shortcut. Preferences do not carry over, since the web app keeps them in the browser. Do not run both apps on one data folder at once: neither locks it.

## The CLIs

fstack runs each CLI as installed, through its own non-interactive mode (`claude -p`, `codex exec`, `agy --print`), and patches none of them. It finds them on your PATH and uses the logins they already have.

## The api agent

Settings > Providers adds a provider: a name, a base URL (the part before `/chat/completions`, usually ending in `/v1`), an optional API key, and its models, each with the efforts you name for it. A workspace can then pick `api` and one of those models, beside the three CLIs.

The key is kept as plain text in `providers.json` in the data folder and is never shown again; leave it blank when editing to keep it. This is the one place fstack calls a model API itself.

## Updates

The app asks `api.github.com` for the newest release when its window opens and once a day while it stays open, and sends nothing about you. When that release is newer than the app, a bar at the top says so, with What's new and Update. Update downloads `fstack-windows-x64.zip` and its checksum from the release, compares the SHA-256, replaces `fstack.exe` and `fgraph.exe` where they sit (the old ones stay as `.old` files until the next start) and restarts. It refuses while any session is running a turn, and a release with no Windows zip shows the reason in place of the button.

Settings > General > Check for updates turns the check off. It is on by default; with it off, the app asks GitHub for nothing. The only other call fstack makes itself is to a provider you added.

## Language servers

Completion in the editor comes from a language server for the file's kind. The release does not hold TypeScript's server or pyright, so the app looks for them:

- TypeScript and JavaScript: TypeScript 7's own server, `node_modules/@typescript/typescript-win32-x64/lib/tsc.exe`, in the folder that holds `fstack.exe` or any folder above it. `npm install typescript@7` in one of those folders puts it there, and so does `bun install` in a clone that a build from source sits in.
- Python: `pyright-langserver` on the PATH (the `pyright` package from npm provides it).
- Rust, Go, C and C++, Java, C#, Kotlin, Swift, Dart, Lua, PHP and Ruby: `rust-analyzer`, `gopls`, `clangd`, `jdtls`, `csharp-ls`, `kotlin-language-server`, `sourcekit-lsp`, `dart`, `lua-language-server`, `intelephense` and `solargraph`, on the PATH.

A file with no server found completes from the words already in it. A server installed while fstack runs is used after fstack restarts.

## The web app

The first fstack, a local web app, is still in this repository (`client/` and `server/`) and still runs. It stays until it is removed.

Needs [Bun](https://bun.com) 1.5 or newer, and the same CLIs or a provider as above.

```
git clone --recursive https://github.com/mysbryce/fstack
cd fstack
bun install
bun start
```

Open http://localhost:4317. The server listens on 127.0.0.1 only; `PORT` changes the port. `bun run dev` serves the source with hot reload. It keeps its data in the clone's `data/` folder.

When a newer release is out on GitHub, the page shows a notice with an Update button that updates the clone and restarts the server (see Updates in the guide). The check asks `api.github.com` and sends nothing about you; turn it off in Settings.

## Docs

- [docs/guide.md](docs/guide.md): how sessions talk, the task board, retries, permissions, settings.
- [docs/desktop-plan.md](docs/desktop-plan.md): the plan for moving to the desktop app, and what each phase found.
- [AGENTS.md](AGENTS.md): code layout, conventions and checks for contributors.
- [GLOSSARY.md](GLOSSARY.md): the project's terms.

## Credits

The bundled `vidder` and `audier` skills are built on these projects:

- [faster-whisper](https://github.com/SYSTRAN/faster-whisper) by SYSTRAN (MIT), bundled as a git submodule, with [CTranslate2](https://github.com/OpenNMT/CTranslate2), running OpenAI's [Whisper](https://github.com/openai/whisper) models (MIT).
- [PyAV](https://github.com/PyAV-Org/PyAV) and [FFmpeg](https://github.com/FFmpeg/FFmpeg) for decoding video and sound.
- [Pillow](https://github.com/python-pillow/Pillow) and [NumPy](https://github.com/numpy/numpy) for frames and contact sheets.
- [Qwen3-VL](https://github.com/QwenLM/Qwen3-VL) by the Qwen team (Apache 2.0), run with Hugging Face [Transformers](https://github.com/huggingface/transformers) and [PyTorch](https://github.com/pytorch/pytorch), for models that cannot see images.
- [PySceneDetect](https://github.com/Breakthrough/PySceneDetect), whose content detector vidder's scene cuts follow.
- [uv](https://github.com/astral-sh/uv) by Astral, which runs the scripts and installs what they need.
