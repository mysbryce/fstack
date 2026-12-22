---
name: vidder
description: Look inside a video on this computer, with any model. Use when the user attaches, links or names a video, screen recording or animation, or refers back to a clip, and asks for a recap with timestamps, what happens at a moment, feedback, counts of events, text on screen, or where to cut. Gives a short overview when they share only the video.
---

# vidder

Frames, contact sheets and scene cuts from a video file, made on this machine. Models that see images look at the frames; models that cannot get a written description from a small local vision model. Speech comes from the audier skill. Nothing is uploaded.

## Run it

The scripts are in this skill's `scripts/` folder: `.claude/skills/vidder/` for claude, `.agents/skills/vidder/` for codex, agy and fstack's api agent. Run them with [uv](https://github.com/astral-sh/uv), which installs what they need the first time:

```
uv run .agents/skills/vidder/scripts/vidder.py info FILE
uv run .agents/skills/vidder/scripts/vidder.py frames FILE [--start 1:00 --end 2:00] [--count 12 | --fps 4 | --at 0:12,0:40] [--width 1600]
uv run .agents/skills/vidder/scripts/vidder.py scenes FILE [--start ... --end ...]
uv run .agents/skills/vidder/scripts/describe.py FRAMES... [-q "question"]
```

Images go to `.fstack/vidder/<video>/<window>/`, which git ignores: `sheet.jpg` (the frames in a grid, numbered, each with its time) and one `fNN_<time>.jpg` per frame.

## Route by intent

- Only a video, or "thoughts?": inspect it and describe briefly what happens, with feedback tied to specific moments.
- A summary, timeline, count or comparison: overview first, then closer looks where it matters.
- A known time or interval: go straight to that window.
- Speech, music or sounds: run audier on the same file (`uv run .agents/skills/audier/scripts/audier.py FILE`); if audier is not installed, ask the user to install it from the workspace's skills.
- An edit (cut, trim, convert, rename): inspect first only if the footage decides the cut; then use ffmpeg or file tools. vidder never changes the video.
- A web link: download it only if the user asks and has the right to (for example with yt-dlp), otherwise ask for the file.

## Inspect efficiently

1. `info` once: length, size, frame rate, sound and subtitle tracks.
2. Overview: `frames FILE` spreads 12 frames over the whole video. Look at `sheet.jpg` first: one image shows them all. For a long video keep the overview sparse (12 to 16 frames) and zoom in rather than sampling densely.
3. Closer look: `--start/--end` with `--count`, or `--fps 4` (up to 8) over a few seconds for fast action. `scenes` lists the cuts and prints a `frames --at` line with one frame per shot.
4. Small text such as code or an error on a screen recording: one frame with `--at TIME --width 1600` or wider.
5. Ground every conclusion in the frames and the transcript, with times the user can check.

For a long review, say briefly what you found and what you check next when you move from the overview to a closer look, or from pictures to sound.

## Seeing the frames

Open the JPG files with the tool your harness has for images:

- claude: the Read tool on the image file.
- codex: the `view_image` tool.
- agy: open the image file; it is shown to the model.
- fstack's api agent: the `read` tool, which shows the image to models that take images.

If your model cannot see images (no image tool, or the result says the image was left out), run `describe.py` on the frame files (`.../f*.jpg`), with your question in `-q`. It runs Qwen3-VL-2B locally and answers in text, one frame at a time, copying on-screen text. Give it frames, not the sheet: the small model misreads the small tiles of a sheet. The first run downloads PyTorch (about 3 GB) and the model (about 4.5 GB); after that, six frames take about 40 seconds on an NVIDIA GPU and several minutes on a CPU. Say that the description came from a small local model.

Never claim to have heard a sound track you did not transcribe, or seen a moment you did not sample. Tell a video with no sound track apart from sound you did not check.

Running commands needs Auto or Full permission, or `uv run` in the workspace's allowed commands.

Built on [PyAV](https://github.com/PyAV-Org/PyAV) and [FFmpeg](https://github.com/FFmpeg/FFmpeg), [Pillow](https://github.com/python-pillow/Pillow), [Qwen3-VL](https://github.com/QwenLM/Qwen3-VL) with [Transformers](https://github.com/huggingface/transformers), and the scene measure of [PySceneDetect](https://github.com/Breakthrough/PySceneDetect).
