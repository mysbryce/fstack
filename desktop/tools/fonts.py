"""Builds the fonts the desktop app embeds, from the @fontsource packages the page uses.

GPUI on Windows (DirectWrite) cannot set variation axes, and it falls back only to system fonts, so the page's CSS font
stack (Google Sans Flex, then Sarabun for Thai) becomes one static family per weight: the variable font cut at that
weight, with Sarabun's Thai glyphs merged in. The same goes for JetBrains Mono.

The page loads Google Sans Flex's `full` files and Chrome sets its optical-size axis (opsz) to the font size, which makes
12px text about 6% wider than 18px text. GPUI cannot vary an axis per size, so each size the page uses gets its own
family, `fstack Sans <size>`, cut at that opsz. Keep SIZES in step with `SIZES` in crates/app/src/fonts.rs.

    pip install fonttools brotli
    python desktop/tools/fonts.py

Writes desktop/crates/app/fonts/*.ttf and their licenses. Needs `bun install` first (the sources are in node_modules).
"""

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
# Font sizes in px the page sets text in (Tailwind text-xs to text-xl and the arbitrary sizes, to the nearest px).
SIZES = [10, 11, 12, 13, 14, 15, 16, 18, 20]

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


def build(family: str, sources: list[Path], weight: int, axes: dict[str, float], tmp: Path, out: Path) -> None:
    parts = [instance(src, axes, tmp) for src in sources]
    upem = ttLib.TTFont(parts[0])["head"].unitsPerEm
    parts.append(thai(weight, upem, tmp))
    merged = merge.Merger(merge.Options(drop_tables=["DSIG"])).merge([str(p) for p in parts])
    drop_thai_locl(merged)
    rename(merged, family, weight)
    merged.save(out)
    print(out.relative_to(ROOT), out.stat().st_size // 1024, "KB")


def main() -> None:
    if not NODE.exists():
        sys.exit("node_modules is missing: run `bun install` first")
    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob("*.ttf"):
        old.unlink()
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        for w, style in WEIGHTS.items():
            gsf = [Path(str(GSF).format(s=s)) for s in GSF_SUBSETS]
            for size in SIZES:
                axes = {"wght": w, "opsz": size, "wdth": 100, "ROND": 0, "slnt": 0}
                build(f"{SANS} {size}", gsf, w, axes, tmp, OUT / f"fstack-sans-{size}-{style}.ttf")
            jbm = [Path(str(JBM).format(s=s)) for s in JBM_SUBSETS]
            build(MONO, jbm, w, {"wght": w}, tmp, OUT / f"fstack-mono-{style}.ttf")
    for name, src in LICENSES.items():
        shutil.copyfile(src, OUT / name)


if __name__ == "__main__":
    main()
