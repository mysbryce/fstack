# /// script
# requires-python = ">=3.10,<3.14"
# dependencies = ["faster-whisper==1.2.1", "av>=11,<19", "numpy"]
#
# [tool.uv.sources]
# faster-whisper = { path = "../vendor/faster-whisper" }
# ///
"""audier: speech to text and a loudness map for an audio or video file, on this computer.

Speech runs OpenAI's open-weight Whisper models (https://github.com/openai/whisper) through faster-whisper
(https://github.com/SYSTRAN/faster-whisper). The model downloads once from Hugging Face; the audio never leaves
the machine. Run with uv (https://github.com/astral-sh/uv): `uv run audier.py FILE`.
"""

import argparse
import glob
import importlib.util
import json
import os
import shutil
import subprocess
import sys

os.environ.setdefault("HF_HUB_DISABLE_SYMLINKS_WARNING", "1")
GPU_LIBS = ["nvidia-cublas-cu12", "nvidia-cudnn-cu12==9.*"]
RATE = 16000


def stamp(t: float) -> str:
    h, rest = divmod(max(t, 0), 3600)
    m, s = divmod(rest, 60)
    return f"{int(h)}:{int(m):02d}:{s:04.1f}" if h else f"{int(m):02d}:{s:04.1f}"


def clock(t: float, sep: str) -> str:
    """Subtitle time: 00:01:02,500 for SRT, 00:01:02.500 for VTT."""
    ms = round(max(t, 0) * 1000)
    return f"{ms // 3600000:02d}:{ms // 60000 % 60:02d}:{ms // 1000 % 60:02d}{sep}{ms % 1000:03d}"


def seconds(text: str) -> float:
    """75, 1:15 or 0:01:15.5."""
    total = 0.0
    for part in text.split(":"):
        total = total * 60 + float(part)
    return total


def add_cuda_libs() -> bool:
    """pip's NVIDIA wheels keep cuBLAS and cuDNN in site-packages, where CTranslate2 does not look on its own."""
    found = False
    for mod in ("nvidia.cublas", "nvidia.cudnn"):
        try:
            spec = importlib.util.find_spec(mod)
        except ModuleNotFoundError:
            spec = None
        for root in (spec.submodule_search_locations or []) if spec else []:
            if os.name == "nt" and os.path.isdir(os.path.join(root, "bin")):
                os.add_dll_directory(os.path.join(root, "bin"))
                os.environ["PATH"] = os.path.join(root, "bin") + os.pathsep + os.environ["PATH"]
                found = True
            elif os.path.isdir(os.path.join(root, "lib")):
                import ctypes

                # Lt first: cublas needs it loaded.
                for lib in sorted(glob.glob(os.path.join(root, "lib", "lib*.so*")), key=lambda p: "Lt" not in p):
                    try:
                        ctypes.CDLL(lib, mode=ctypes.RTLD_GLOBAL)
                        found = True
                    except OSError:
                        pass
    return found


def rerun_with_gpu_libs() -> None:
    """Runs this script again once with NVIDIA's CUDA libraries added; uv keeps them cached after the first time.
    Returns only if that run failed."""
    if os.environ.get("AUDIER_GPU_LIBS") or not shutil.which("uv"):
        return
    os.environ["AUDIER_GPU_LIBS"] = "1"
    extra = [a for lib in GPU_LIBS for a in ("--with", lib)]
    sys.stdout.flush()
    # Layered on this interpreter, so the re-run keeps the packages this run resolved, wherever they came from.
    cmd = ["uv", "run", "-q", "--no-project", "--python", sys.executable, *extra, "python", os.path.abspath(__file__)]
    if subprocess.call([*cmd, *sys.argv[1:]]) == 0:
        sys.exit(0)


def levels(audio, step: float, offset: float) -> None:
    """Loudness per window, merged into spans, so sounds that are not speech can be found too."""
    import numpy as np

    n = max(1, int(step * RATE))
    spans: list[list] = []
    for i in range(0, len(audio), n):
        chunk = audio[i : i + n]
        db = max(20 * np.log10(max(float(np.sqrt(np.mean(chunk**2))), 1e-10)), -99)
        kind = "silent" if db < -50 else "quiet" if db < -30 else "loud" if db > -12 else "sound"
        end = offset + (i + len(chunk)) / RATE
        if spans and spans[-1][2] == kind:
            spans[-1][1] = end
            spans[-1][3] = max(spans[-1][3], db)
        else:
            spans.append([offset + i / RATE, end, kind, db])
    print("# loudness: silent < -50 dB, quiet < -30, sound, loud > -12 (peak dB of each span)")
    for start, end, kind, peak in spans:
        print(f"[{stamp(start)} - {stamp(end)}] {kind} {peak:.0f} dB")


def main() -> None:
    p = argparse.ArgumentParser(prog="audier", description="Speech to text for an audio or video file, offline.")
    p.add_argument("file", help="audio or video file")
    p.add_argument("--language", help="language code such as en or th; detected when left out")
    p.add_argument("--model", help="Whisper model: large-v3-turbo (GPU default), small (CPU default), tiny, base, medium, large-v3, or a path")
    p.add_argument("--device", choices=["auto", "cuda", "cpu"], default="auto")
    p.add_argument("--start", type=seconds, default=0.0, help="start of the window: seconds or m:ss")
    p.add_argument("--end", type=seconds, help="end of the window: seconds or m:ss")
    p.add_argument("--hint", help="words the speech uses, such as names or jargon, to spell them right")
    p.add_argument("--out", help="also write the transcript to a .txt, .srt, .vtt or .json file")
    p.add_argument("--levels", type=float, nargs="?", const=1.0, metavar="STEP",
                   help="print a loudness map in STEP-second windows (1 by default) instead of a transcript")
    a = p.parse_args()

    from faster_whisper.audio import decode_audio

    audio = decode_audio(a.file, sampling_rate=RATE)
    duration = len(audio) / RATE
    end = min(a.end if a.end is not None else duration, duration)
    if a.start >= end:
        sys.exit(f"audier: the window {stamp(a.start)}-{stamp(end)} is empty; the file is {stamp(duration)} long")
    audio = audio[int(a.start * RATE) : int(end * RATE)]
    if a.levels:
        return levels(audio, a.levels, a.start)

    import ctranslate2
    from faster_whisper import WhisperModel

    libs = add_cuda_libs()
    device = a.device if a.device != "auto" else "cuda" if ctranslate2.get_cuda_device_count() else "cpu"

    def segments(dev: str):
        model = WhisperModel(a.model or ("large-v3-turbo" if dev == "cuda" else "small"), device=dev,
                             compute_type="float16" if dev == "cuda" else "int8")
        gen, info = model.transcribe(audio, language=a.language, vad_filter=True, initial_prompt=a.hint)
        first = next(gen, None)  # CUDA library errors surface here, before any output
        return info, ([first] if first else []), gen, dev

    try:
        info, head, rest, device = segments(device)
    except RuntimeError as err:
        if device != "cuda" or not any(w in str(err).lower() for w in ("cublas", "cudnn", "cuda", "library")):
            raise
        if not libs:
            rerun_with_gpu_libs()
        print(f"# GPU failed ({str(err).strip()[:120]}); using the CPU", file=sys.stderr)
        info, head, rest, device = segments("cpu")

    model_name = a.model or ("large-v3-turbo" if device == "cuda" else "small")
    window = f", window {stamp(a.start)}-{stamp(end)}" if a.start or a.end is not None else ""
    print(f"# {os.path.basename(a.file)}: {stamp(duration)} long{window}; language {info.language} "
          f"({info.language_probability:.2f}); whisper {model_name} on {device}", flush=True)
    done = []
    for s in (*head, *rest):
        s0, s1 = s.start + a.start, s.end + a.start
        done.append((s0, s1, s.text.strip()))
        print(f"[{stamp(s0)} - {stamp(s1)}] {s.text.strip()}", flush=True)
    if not done:
        print("(no speech found)")
    if a.out:
        write(a.out, done, info.language)
        print(f"# written to {a.out}")


def write(path: str, segs: list, language: str) -> None:
    ext = os.path.splitext(path)[1].lower()
    with open(path, "w", encoding="utf-8") as f:
        if ext == ".json":
            json.dump({"language": language, "segments": [{"start": s, "end": e, "text": t} for s, e, t in segs]},
                      f, ensure_ascii=False, indent=1)
        elif ext in (".srt", ".vtt"):
            sep = "," if ext == ".srt" else "."
            if ext == ".vtt":
                f.write("WEBVTT\n\n")
            for i, (s, e, t) in enumerate(segs, 1):
                f.write(f"{i}\n{clock(s, sep)} --> {clock(e, sep)}\n{t}\n\n")
        else:
            f.writelines(f"[{stamp(s)} - {stamp(e)}] {t}\n" for s, e, t in segs)


if __name__ == "__main__":
    main()
