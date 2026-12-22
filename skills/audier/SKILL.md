---
name: audier
description: Turn speech in an audio or video file into a timestamped transcript on this computer, and map where it is loud, quiet or silent. Use when the user shares or names a recording, voice note, meeting, podcast, song or video and asks what is said, when something is said, for subtitles, or about sounds and silence. Works offline in about 100 languages, Thai included.
---

# audier

Speech to text with OpenAI's open-weight Whisper models through faster-whisper, on this machine. Nothing is uploaded.

## Run it

The script is `scripts/audier.py` in this skill's folder: `.claude/skills/audier/` for claude, `.agents/skills/audier/` for codex, agy and fstack's api agent. Run it with [uv](https://github.com/astral-sh/uv), which installs what it needs the first time:

```
uv run .agents/skills/audier/scripts/audier.py FILE
```

- `--language th` (or `en`, `ja` ...) when you know the language: faster, and short clips are not misdetected.
- `--start 1:30 --end 2:10` for one window; times in the output stay those of the whole file.
- `--hint "fstack, Kubernetes, Somchai"` for names and jargon to spell right.
- `--out talk.srt` (or `.vtt`, `.txt`, `.json`) to also write a file, such as subtitles.
- `--levels` (or `--levels 0.5`) prints where the sound is silent, quiet, steady or loud instead of words. Sound with no speech in the transcript at that time is music, noise or another non-speech sound.
- `--model large-v3-turbo` on a CPU when accuracy matters more than time; `--device cpu` to leave the GPU alone.

It picks the device itself: an NVIDIA GPU runs `large-v3-turbo` (about 50x faster than real time), anything else runs `small` with 8-bit weights (about 3x faster than real time on a desktop CPU). The first run downloads the model once (about 1.6 GB or 500 MB) and, on an NVIDIA GPU, NVIDIA's CUDA libraries (about 1 GB), so give that run a long timeout. A GPU that fails falls back to the CPU with a note.

If uv says `Distribution not found at ... vendor/faster-whisper` (fstack was cloned without its submodules), add `--no-sources` after `uv run` to install faster-whisper from PyPI instead. Without uv: `pip install ./vendor/faster-whisper "av<19"` from this skill's folder, then `python scripts/audier.py FILE`. Python 3.10 to 3.13.

## Steps

1. Run audier on the file, whole or the window the question is about. For a video, pass the video itself: the sound track is read from it.
2. Answer from the transcript, quoting the times (`[01:12.4 - 01:15.0]`) so the user can check.
3. For questions about sounds rather than words (when the music starts, a long silence, a bang), run `--levels` and line it up with the transcript.

Say what audier cannot tell you: it writes down speech but does not name speakers, describe music or identify sounds. Whisper can invent words over music or silence, so treat text inside a span that `--levels` calls silent, or over loud music, as doubtful. Distinguish a file with no sound track from speech that was not found.

Running commands needs Auto or Full permission, or `uv run` in the workspace's allowed commands.

Built on [faster-whisper](https://github.com/SYSTRAN/faster-whisper) (MIT, bundled in `vendor/`), [Whisper](https://github.com/openai/whisper) models (MIT) and [PyAV](https://github.com/PyAV-Org/PyAV).
