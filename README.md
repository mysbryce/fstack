# fstack

A local web app that runs the `claude`, `codex` and `agy` CLIs as one team. Each workspace is a folder: one CLI is the orchestrator you talk to, and it starts workers on any CLI the workspace allows and passes work between them. Each CLI runs in its own non-interactive mode with your existing logins. A fourth agent, `api`, is fstack's own small agent loop on any OpenAI-compatible provider you add in Settings, with your own models and effort levels per model.

- A shared task board, an optional review of the orchestrator's dispatches before they go out, a token budget, retries with fallbacks, and a watch for hung turns.
- A git panel (diff, stage, commit, branches, stash) and a file explorer that drops a file's path into the prompt.
- Thai and English UI.

## Run

Needs [Bun](https://bun.com) 1.5 or newer and at least one of the three CLIs installed and logged in, or an OpenAI-compatible provider. The video and audio skills also need [uv](https://github.com/astral-sh/uv).

```
git clone --recursive https://github.com/mysbryce/fstack
cd fstack
bun install
bun start
```

Open http://localhost:4317. The server listens on 127.0.0.1 only; `PORT` changes the port. `bun run dev` serves the source with hot reload.

When a newer release is out on GitHub, the page shows a notice with an Update button that updates the clone and restarts the server (see Updates in the guide). The check asks `api.github.com` and sends nothing about you; turn it off in Settings.

## Docs

- [docs/guide.md](docs/guide.md): how sessions talk, the task board, retries, permissions, settings.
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
