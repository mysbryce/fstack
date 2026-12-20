# /// script
# requires-python = ">=3.10,<3.14"
# dependencies = ["av>=11,<19", "pillow>=10.1", "numpy"]
# ///
"""vidder: look inside a video on this computer: its details, frames at chosen times, and where the scenes cut.

Decoding goes through FFmpeg's libraries (https://github.com/FFmpeg/FFmpeg) by way of PyAV
(https://github.com/PyAV-Org/PyAV); images are drawn with Pillow (https://github.com/python-pillow/Pillow).
Nothing leaves the machine. Run with uv (https://github.com/astral-sh/uv): `uv run vidder.py info FILE`.
"""

import argparse
import math
import os
import sys


def stamp(t: float) -> str:
    h, rest = divmod(max(t, 0), 3600)
    m, s = divmod(rest, 60)
    return f"{int(h)}:{int(m):02d}:{s:04.1f}" if h else f"{int(m):02d}:{s:04.1f}"


def seconds(text: str) -> float:
    """75, 1:15 or 0:01:15.5."""
    total = 0.0
    for part in str(text).split(":"):
        total = total * 60 + float(part)
    return total


def open_video(path: str):
    import av

    if not os.path.isfile(path):
        sys.exit(f"vidder: no file at {path}")
    try:
        container = av.open(path, metadata_errors="ignore")
    except TypeError:  # newer PyAV dropped the option
        container = av.open(path)
    if not container.streams.video:
        sys.exit(f"vidder: {path} has no video stream; for sound use audier")
    stream = container.streams.video[0]
    stream.thread_type = "AUTO"
    return container, stream


def duration_of(container, stream) -> float:
    if stream.duration and stream.time_base:
        return float(stream.duration * stream.time_base)
    return container.duration / 1_000_000 if container.duration else 0.0


def start_of(stream) -> float:
    return float(stream.start_time * stream.time_base) if stream.start_time is not None else 0.0


def info(a) -> None:
    container, v = open_video(a.file)
    size = os.path.getsize(a.file)
    print(f"file: {a.file} ({size / 1_048_576:.1f} MB, {container.format.long_name})")
    print(f"duration: {stamp(duration_of(container, v))} ({duration_of(container, v):.2f} s)")
    rate = float(v.average_rate) if v.average_rate else 0
    turn = ""
    try:
        frame = next(container.decode(v))
        turn = f", shown turned {getattr(frame, 'rotation', 0)} degrees" if getattr(frame, "rotation", 0) else ""
    except Exception:
        pass
    print(f"video: {v.codec_context.name} {v.codec_context.width}x{v.codec_context.height}, {rate:.2f} fps{turn}")
    for s in container.streams.audio:
        lang = s.metadata.get("language", "")
        print(f"audio: {s.codec_context.name}, {s.codec_context.sample_rate} Hz, {s.codec_context.channels} channels"
              + (f", {lang}" if lang else ""))
    if not container.streams.audio:
        print("audio: none (the file has no sound track)")
    for s in container.streams.subtitles:
        print(f"subtitles: {s.codec_context.name} {s.metadata.get('language', '')}".rstrip())
    title = container.metadata.get("title")
    if title:
        print(f"title: {title}")


def picture(frame, width: int):
    """The frame as a Pillow image, turned the way players show it and scaled down to `width`."""
    img = frame.to_image()
    turn = getattr(frame, "rotation", 0) or 0
    if turn:
        img = img.rotate(turn, expand=True)
    if width and img.width > width:
        img = img.resize((width, round(img.height * width / img.width)))
    return img


def grab(container, stream, times: list[float], width: int):
    """Yields (time, image) for each time: the first frame shown at or after it, or the last frame."""
    base = start_of(stream)
    for t in times:
        target = base + t
        container.seek(max(0, int(target / stream.time_base)), stream=stream, backward=True)
        last = None
        for frame in container.decode(stream):
            if frame.time is None:
                continue
            last = frame
            if frame.time >= target - 0.001:
                break
        if last is not None:
            yield max(0.0, last.time - base), picture(last, width)


def label_font(size: int):
    from PIL import ImageFont

    try:
        return ImageFont.load_default(size=size)
    except TypeError:  # Pillow without FreeType has one fixed size
        return ImageFont.load_default()


def sheets(shots: list, folder: str, per_sheet: int = 16) -> list[str]:
    """Contact sheets: the frames in a grid, in time order, each with its time in the corner."""
    from PIL import Image, ImageDraw

    paths = []
    for n in range(0, len(shots), per_sheet):
        group = shots[n : n + per_sheet]
        cols = min(4, math.ceil(math.sqrt(len(group))))
        rows = math.ceil(len(group) / cols)
        tw = min(384, max(img.width for _, img in group))
        th = max(round(img.height * tw / img.width) for _, img in group)
        sheet = Image.new("RGB", (cols * tw + (cols - 1) * 4, rows * th + (rows - 1) * 4), "white")
        draw = ImageDraw.Draw(sheet)
        font = label_font(max(14, tw // 14))
        for i, (t, img) in enumerate(group):
            x, y = i % cols * (tw + 4), i // cols * (th + 4)
            sheet.paste(img.resize((tw, round(img.height * tw / img.width))), (x, y))
            text = f"{n + i + 1}  {stamp(t)}"
            box = draw.textbbox((x + 6, y + 4), text, font=font)
            draw.rectangle((box[0] - 4, box[1] - 3, box[2] + 4, box[3] + 3), fill="black")
            draw.text((x + 6, y + 4), text, fill="white", font=font)
        name = os.path.join(folder, f"sheet{n // per_sheet + 1}.jpg" if len(shots) > per_sheet else "sheet.jpg")
        sheet.save(name, quality=85)
        paths.append(name)
    return paths


def out_folder(a, label: str) -> str:
    if a.out:
        folder = a.out
    else:
        # Under .fstack, which fstack keeps out of git with its own .gitignore.
        root = os.path.join(os.getcwd(), ".fstack")
        os.makedirs(root, exist_ok=True)
        ignore = os.path.join(root, ".gitignore")
        if not os.path.exists(ignore):
            with open(ignore, "w") as f:
                f.write("*\n")
        stem = os.path.splitext(os.path.basename(a.file))[0][:60] or "video"
        folder = os.path.join(root, "vidder", stem, label)
    os.makedirs(folder, exist_ok=True)
    for old in os.listdir(folder):
        if old.endswith(".jpg") and (old.startswith("f") or old.startswith("sheet")):
            os.remove(os.path.join(folder, old))
    return folder


def frames(a) -> None:
    container, v = open_video(a.file)
    length = duration_of(container, v)
    if a.at:
        times = sorted(seconds(t) for t in a.at.split(",") if t.strip())
        label = "at-" + "_".join(stamp(t).replace(":", "-") for t in times[:3]) + ("_more" if len(times) > 3 else "")
    else:
        start = a.start or 0.0
        end = min(a.end if a.end is not None else length, length) if length else (a.end or 0)
        if end <= start:
            sys.exit(f"vidder: the window {stamp(start)}-{stamp(end)} is empty; the video is {stamp(length)} long")
        if a.fps:
            count = min(int((end - start) * a.fps) or 1, a.max)
            times = [start + i / a.fps for i in range(count)]
        else:
            count = min(a.count, a.max)
            # Middle of each equal slice: skips the black first frame and the end of the file.
            times = [start + (i + 0.5) * (end - start) / count for i in range(count)]
        label = f"{stamp(start)}_{stamp(end)}".replace(":", "-") + (f"_{a.fps}fps" if a.fps else f"_{count}")
    if len(times) > a.max:
        times = times[: a.max]
    folder = out_folder(a, label)
    shots = list(grab(container, v, times, a.width))
    shown = lambda p: os.path.relpath(p) if not os.path.relpath(p).startswith("..") else p
    for i, (t, img) in enumerate(shots, 1):
        name = os.path.join(folder, f"f{i:02d}_{stamp(t).replace(':', '-')}.jpg")
        img.save(name, quality=88)
    print(f"{len(shots)} frame{'s' if len(shots) != 1 else ''} from {os.path.basename(a.file)} ({stamp(length)} long), {shots[0][1].width}px wide, in {shown(folder)}:")
    if not a.no_sheet and len(shots) > 1:
        for s in sheets(shots, folder):
            print(f"  {os.path.basename(s)}: the frames in a grid, numbered, with their times")
    for i, (t, _) in enumerate(shots, 1):
        print(f"  f{i:02d}_{stamp(t).replace(':', '-')}.jpg  {stamp(t)}")


def scenes(a) -> None:
    """Cuts: a sampled frame whose hue, saturation and brightness differ from the one before by more than the threshold,
    the measure PySceneDetect's content detector uses."""
    import numpy as np

    container, v = open_video(a.file)
    length = duration_of(container, v)
    base = start_of(v)
    start, end = a.start or 0.0, a.end if a.end is not None else length
    if start:
        container.seek(int((base + start) / v.time_base), stream=v, backward=True)
    step = 1 / a.fps
    cuts, prev, next_t = [], None, start
    for frame in container.decode(v):
        if frame.time is None:
            continue
        t = frame.time - base
        if t < next_t:
            continue
        if t > end:
            break
        next_t = t + step
        small = np.asarray(frame.reformat(width=64, height=36, format="rgb24").to_image().convert("HSV"), np.float32)
        if prev is not None:
            score = float(np.mean(np.abs(small - prev[1]))) / 255
            if score > a.threshold and (not cuts or t - cuts[-1][0] >= 0.5):
                cuts.append((t, score))
        prev = (t, small)
    print(f"{len(cuts)} cut{'s' if len(cuts) != 1 else ''} in {stamp(start)}-{stamp(min(end, length))} of {os.path.basename(a.file)} "
          f"(sampled {a.fps:g} times a second, threshold {a.threshold:g}):")
    for t, score in cuts:
        print(f"  {stamp(t)}  change {score:.2f}")
    times = [start] + [t for t, _ in cuts]
    print(f"to see each scene: frames {a.file} --at {','.join(f'{t + 0.3:.1f}' for t in times)}")


def main() -> None:
    p = argparse.ArgumentParser(prog="vidder", description="Look inside a video, offline.")
    sub = p.add_subparsers(dest="cmd", required=True)
    i = sub.add_parser("info", help="duration, size, frame rate, sound and subtitle tracks")
    i.add_argument("file")
    f = sub.add_parser("frames", help="save frames as JPG files and a contact sheet")
    f.add_argument("file")
    f.add_argument("--start", type=seconds, help="window start: seconds or m:ss")
    f.add_argument("--end", type=seconds, help="window end: seconds or m:ss")
    f.add_argument("--count", type=int, default=12, help="frames spread evenly over the window (12)")
    f.add_argument("--fps", type=float, help="frames per second instead of --count, for fast action in a short window")
    f.add_argument("--at", help="exact times, comma separated: 12,1:05,2:30.5")
    f.add_argument("--width", type=int, default=768, help="largest width in pixels (768); 1600 or more to read small text")
    f.add_argument("--max", type=int, default=64, help="most frames to save (64)")
    f.add_argument("--out", help="folder for the images (.fstack/vidder/<video>/<window> by default)")
    f.add_argument("--no-sheet", action="store_true", help="skip the contact sheet")
    s = sub.add_parser("scenes", help="times where the picture cuts to a new shot")
    s.add_argument("file")
    s.add_argument("--start", type=seconds)
    s.add_argument("--end", type=seconds)
    s.add_argument("--threshold", type=float, default=0.1, help="how different a frame must be, 0-1 (0.1); lower finds softer cuts")
    s.add_argument("--fps", type=float, default=4, help="frames compared per second (4)")
    a = p.parse_args()
    {"info": info, "frames": frames, "scenes": scenes}[a.cmd](a)


if __name__ == "__main__":
    main()
