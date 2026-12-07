"""Builds App Hub's icon fonts from the Material Symbols Rounded variable font (Apache-2.0).

Usage (fonttools in a venv; the source font is never committed):
    python -I tools/icons/subset.py <path to MaterialSymbolsRounded[FILL,GRAD,opsz,wght].ttf> <its .codepoints file>

Writes crates/ui/assets/AppHubSymbols.ttf (FILL 0) and AppHubSymbolsFill.ttf (FILL 1), both wght 400, GRAD 0,
opsz 24, only the icons in icons.txt, no layout tables or hinting, renamed so they never clash with an installed
Material Symbols font. Prints the Rust code-point table for crates/ui/src/icons.rs. Output is byte-identical on re-runs.
"""

import io
import pathlib
import sys

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = pathlib.Path(__file__).resolve().parents[2]
OUT = ROOT / "crates" / "ui" / "assets"
FIXED_TIME = 3_850_000_000  # head.created/modified (seconds since 1904): fixed so output is reproducible


def names() -> list[str]:
    lines = (ROOT / "tools" / "icons" / "icons.txt").read_text(encoding="utf-8").splitlines()
    return [n.strip() for n in lines if n.strip() and not n.startswith("#")]


def codepoints(path: pathlib.Path) -> dict[str, int]:
    out = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        parts = line.split()
        if len(parts) == 2:
            out[parts[0]] = int(parts[1], 16)
    return out


def build(src: pathlib.Path, fill: int, family: str, cps: list[int]) -> bytes:
    font = TTFont(src)
    font = instancer.instantiateVariableFont(font, {"FILL": fill, "wght": 400, "GRAD": 0, "opsz": 24})
    opts = subset.Options()
    opts.layout_features = []
    opts.hinting = False
    opts.glyph_names = False
    opts.name_IDs = [1, 2, 3, 4, 6]
    opts.name_languages = [0x409]
    opts.notdef_outline = True
    opts.drop_tables += ["GSUB", "GPOS", "GDEF", "STAT", "fvar", "gvar", "avar", "HVAR", "MVAR", "DSIG", "meta"]
    sub = subset.Subsetter(opts)
    sub.populate(unicodes=cps)
    sub.subset(font)
    ps = family.replace(" ", "") + "-Regular"
    name = font["name"]
    name.names = []
    for nid, text in [(1, family), (2, "Regular"), (3, ps), (4, family), (6, ps)]:
        name.setName(text, nid, 3, 1, 0x409)
    font["OS/2"].fsType = 0
    font["head"].created = FIXED_TIME
    font["head"].modified = FIXED_TIME
    buf = io.BytesIO()
    font.recalcTimestamp = False
    font.save(buf)
    return buf.getvalue()


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    src, cp_file = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    table = codepoints(cp_file)
    wanted = names()
    missing = [n for n in wanted if n not in table]
    if missing:
        print("not in the codepoints file:", ", ".join(missing))
        return 1
    cps = [table[n] for n in wanted]
    OUT.mkdir(parents=True, exist_ok=True)
    for fill, family, file in [(0, "AppHub Symbols", "AppHubSymbols.ttf"), (1, "AppHub Symbols Fill", "AppHubSymbolsFill.ttf")]:
        data = build(src, fill, family, cps)
        (OUT / file).write_bytes(data)
        print(f"{file}: {len(data)} bytes")
    print("// Rust variants and code points (crates/ui/src/icons.rs):")
    for n in wanted:
        variant = "".join(p.capitalize() for p in n.split("_"))
        print(f"    {variant} = 0x{table[n]:04X},")
    return 0


if __name__ == "__main__":
    sys.exit(main())
