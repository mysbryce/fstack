"""Builds the fonts the app embeds, from the @fontsource packages.

GPUI on Windows (DirectWrite) cannot set variation axes, and it falls back only to system fonts, so the page's CSS font
stack (Google Sans Flex, then Sarabun for Thai) becomes one static family per weight: the variable font cut at that
weight, with Sarabun's Thai glyphs merged in. The same goes for JetBrains Mono.

The page loads Google Sans Flex's `full` files and Chrome sets its optical-size axis (opsz) to the font size, which makes
12px text about 6% wider than 18px text. GPUI cannot vary an axis per size, so each size the page uses gets its own
family, `fstack Sans <size>`, cut at that opsz. Keep SIZES in step with `SIZES` in crates/app/src/fonts.rs.

Chrome also sets `letter-spacing: -0.025em` where the page says `tracking-tight` (its headings), and GPUI has no letter
spacing, so those headings get `fstack Sans Tight <size>`: SemiBold with every advance 0.025em shorter.

    pip install fonttools brotli
    python desktop/tools/fonts.py [--force]

Writes desktop/crates/app/fonts/*.ttf and their licenses; a font that is already there is kept unless `--force` (a build
stamps the time into the file, so a rebuild changes every font). The sources are npm packages; at the top of the repo:

    npm install --no-save --no-package-lock @fontsource-variable/google-sans-flex@5.3.5 \
        @fontsource-variable/jetbrains-mono@5.3.1 @fontsource/sarabun@5.3.1
"""

import math
import shutil
import sys
import tempfile
from pathlib import Path

from fontTools import merge, ttLib
from fontTools.ttLib import scaleUpem
from fontTools.varLib import instancer

ROOT = Path(__file__).resolve().parents[2]
NODE = ROOT / "node_modules"
OUT = ROOT / "desktop" / "crates" / "app" / "fonts"

WEIGHTS = {400: "Regular", 500: "Medium", 600: "SemiBold"}  # the weights the page uses
# Font sizes in px the page sets text in: Tailwind text-xs to text-2xl and the arbitrary sizes at the default 16px root (to
# the nearest px), then the fractions the same sizes come to at the other text sizes' roots of 14, 18 and 20px.
SIZES = [10, 11, 12, 13, 14, 15, 16, 18, 20, 24]
SIZES += [9.625, 10.5, 11.2, 12.25, 13.125, 15.75, 21]  # 14px
SIZES += [12.375, 13.5, 14.4, 16.875, 20.25, 27]  # 18px
SIZES += [13.75, 17.5, 18.75, 22.5, 30]  # 20px
# text-xs at the 20px root: 15px as at the default size, on a line whose text sits a pixel higher (see RAISE).
SIZES += [15.01]
# How much higher than its metrics a face sets its text, in px. A quarter by default (see line_metrics); more where GPUI's whole
# line height leaves a whole pixel above the text and the browser's 17.48px and 19.98px lines leave just under one.
RAISE = {12.25: 0.75, 15.01: 0.75}
# The sizes of `tracking-tight` text (text-[0.9375rem], text-lg, text-2xl) at each root, in SemiBold.
TIGHT_SIZES = [15, 18, 24, 13.125, 15.75, 21, 16.875, 20.25, 27, 18.75, 22.5, 30]
TIGHT = "fstack Sans Tight"
TRACKING = 0.025

SANS = "fstack Sans"
MONO = "fstack Mono"
SARABUN_THAI = NODE / "@fontsource/sarabun/files/sarabun-thai-{w}-normal.woff2"
GSF = NODE / "@fontsource-variable/google-sans-flex/files/google-sans-flex-{s}-full-normal.woff2"
JBM = NODE / "@fontsource-variable/jetbrains-mono/files/jetbrains-mono-{s}-wght-normal.woff2"
GSF_SUBSETS = ["latin", "latin-ext", "vietnamese", "symbols"]
JBM_SUBSETS = ["latin", "latin-ext", "vietnamese", "cyrillic", "cyrillic-ext", "greek"]
LICENSES = {
    "OFL-Google-Sans-Flex.txt": NODE / "@fontsource-variable/google-sans-flex/LICENSE",
    "OFL-JetBrains-Mono.txt": NODE / "@fontsource-variable/jetbrains-mono/LICENSE",
    "OFL-Sarabun.txt": NODE / "@fontsource/sarabun/LICENSE",
}


def instance(path: Path, axes: dict[str, float], tmp: Path) -> Path:
    font = ttLib.TTFont(path)
    instancer.instantiateVariableFont(font, axes, inplace=True)
    out = tmp / f"{path.stem}-{'-'.join(map(str, axes.values()))}.ttf"
    font.flavor = None
    font.save(out)
    return out


def thai(weight: int, upem: int, tmp: Path) -> Path:
    font = ttLib.TTFont(Path(str(SARABUN_THAI).format(w=weight)))
    if font["head"].unitsPerEm != upem:
        scaleUpem.scale_upem(font, upem)
    out = tmp / f"sarabun-thai-{weight}.ttf"
    font.flavor = None
    font.save(out)
    return out


def rename(font: ttLib.TTFont, family: str, weight: int) -> None:
    style = WEIGHTS[weight]
    name = font["name"]
    for rec in list(name.names):
        if rec.nameID in (1, 2, 3, 4, 6, 16, 17, 21, 22, 25):
            name.removeNames(nameID=rec.nameID)
    ps = f"{family.replace(' ', '')}-{style}"
    for nid, value in {1: family, 2: style, 3: f"{ps};merged", 4: f"{family} {style}", 6: ps, 16: family, 17: style}.items():
        name.setName(value, nid, 3, 1, 0x409)
    font["OS/2"].usWeightClass = weight
    # Windows groups by RIBBI: bold bit only for 700, regular bit for 400.
    os2 = font["OS/2"]
    os2.fsSelection = (os2.fsSelection & ~0b1100001) | (0b1000000 if weight == 400 else 0)
    font["head"].macStyle = 0


def drop_thai_locl(font: ttLib.TTFont) -> None:
    """The merge leaves Sarabun's Thai `locl` (it swaps the space for Sarabun's) on the Thai script. Chrome takes the
    space from the first font that has it, so the Latin face's space stays and so do the line widths."""
    table = font["GSUB"].table
    locl = {i for i, rec in enumerate(table.FeatureList.FeatureRecord) if rec.FeatureTag == "locl"}
    for rec in table.ScriptList.ScriptRecord:
        if rec.ScriptTag != "thai":
            continue
        for lang in [rec.Script.DefaultLangSys, *(r.LangSys for r in rec.Script.LangSysRecord)]:
            if lang:
                lang.FeatureIndex = [i for i in lang.FeatureIndex if i not in locl]
                lang.FeatureCount = len(lang.FeatureIndex)


def set_metrics(font: ttLib.TTFont, ascent: float, descent: float) -> None:
    """The same line metrics in hhea, OS/2 typo and OS/2 win, so DirectWrite takes the same whichever it reads."""
    ascent, descent = round(ascent), round(descent)
    hhea, os2 = font["hhea"], font["OS/2"]
    hhea.ascent, hhea.descent, hhea.lineGap = ascent, -descent, 0
    os2.sTypoAscender, os2.sTypoDescender, os2.sTypoLineGap = ascent, -descent, 0
    os2.usWinAscent, os2.usWinDescent = ascent, descent
    os2.fsSelection |= 0b10000000  # USE_TYPO_METRICS


def line_metrics(font: ttLib.TTFont, size: float | None) -> tuple[float, float]:
    """The ascent and descent of the first font, which is what the browser sets the baseline from: the merge keeps the
    larger of every font's (Sarabun's are taller), and the browser takes them from the first font alone.

    The browser rounds each to whole px, then centres the pair in the line box and rounds down. GPUI keeps them as they
    are and rounds the glyph position to the nearest pixel, so for a size the page uses the metrics become the browser's
    whole px with a quarter px moved from the ascent to the descent: that puts the baseline half a pixel higher, which
    the rounding takes to the same pixel row for an odd and an even gap between the line and the pair."""
    upem = font["head"].unitsPerEm
    ascent, descent = font["hhea"].ascent, -font["hhea"].descent
    if size is None:
        return ascent, descent
    a, d = math.floor(ascent / upem * size + 0.5), math.floor(descent / upem * size + 0.5)
    up = RAISE.get(size, 0.25)
    return (a - up) / size * upem, (d + up) / size * upem


def build(
    family: str, sources: list[Path], weight: int, axes: dict[str, float], tmp: Path, out: Path, size: float | None = None
) -> None:
    parts = [instance(src, axes, tmp) for src in sources]
    first = ttLib.TTFont(parts[0])
    upem = first["head"].unitsPerEm
    parts.append(thai(weight, upem, tmp))
    merged = merge.Merger(merge.Options(drop_tables=["DSIG"])).merge([str(p) for p in parts])
    drop_thai_locl(merged)
    set_metrics(merged, *line_metrics(first, size))
    rename(merged, family, weight)
    merged.save(out)
    print(out.relative_to(ROOT), out.stat().st_size // 1024, "KB")


def tighten(path: Path) -> None:
    """Letter-spacing of -0.025em: each glyph that moves the pen moves it a little less."""
    font = ttLib.TTFont(path)
    delta = round(TRACKING * font["head"].unitsPerEm)
    hmtx = font["hmtx"]
    for name, (advance, lsb) in list(hmtx.metrics.items()):
        if advance > delta:
            hmtx.metrics[name] = (advance - delta, lsb)
    font.save(path)


def main() -> None:
    if not NODE.exists():
        sys.exit("node_modules is missing: run the npm install above first")
    force = "--force" in sys.argv
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        gsf = [Path(str(GSF).format(s=s)) for s in GSF_SUBSETS]
        jbm = [Path(str(JBM).format(s=s)) for s in JBM_SUBSETS]

        def wanted(out: Path) -> bool:
            return force or not out.exists()

        for w, style in WEIGHTS.items():
            for size in SIZES:
                out = OUT / f"fstack-sans-{size}-{style}.ttf"
                if wanted(out):
                    axes = {"wght": w, "opsz": size, "wdth": 100, "ROND": 0, "slnt": 0}
                    build(f"{SANS} {size}", gsf, w, axes, tmp, out, size)
            out = OUT / f"fstack-mono-{style}.ttf"
            if wanted(out):
                build(MONO, jbm, w, {"wght": w}, tmp, out)
        for size in TIGHT_SIZES:
            out = OUT / f"fstack-sans-tight-{size}-SemiBold.ttf"
            if wanted(out):
                axes = {"wght": 600, "opsz": size, "wdth": 100, "ROND": 0, "slnt": 0}
                build(f"{TIGHT} {size}", gsf, 600, axes, tmp, out, size)
                tighten(out)
    for name, src in LICENSES.items():
        shutil.copyfile(src, OUT / name)


if __name__ == "__main__":
    main()
