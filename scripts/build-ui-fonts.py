#!/usr/bin/env python3
"""Rebuilds the Inter files in assets/fonts from the official TrueType release.

    python3 scripts/build-ui-fonts.py <folder with Inter-*.ttf>

Two changes, both allowed by the OFL (Inter has no reserved font name):

- digits map to their tabular glyphs. iced 0.13 has no OpenType features, so this is the only way
  to line up times, counts and prices in the interface;
- the TrueType hinting is removed. At 12 to 14 px it made the letters taller and narrower, and
  each platform showed a different font.

Needs `fonttools`. The app does not run this script: the results are in the repository.
"""
import pathlib
import sys

from fontTools.ttLib import TTFont

DIGITS = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"]
HINTING = ["fpgm", "prep", "cvt ", "gasp", "hdmx", "LTSH", "VDMX"]


def main() -> None:
    source = pathlib.Path(sys.argv[1])
    target = pathlib.Path(__file__).resolve().parent.parent / "assets" / "fonts"
    for weight in ["Regular", "Medium", "SemiBold", "Bold"]:
        name = f"Inter-{weight}.ttf"
        font = TTFont(source / name)
        for tag in HINTING:
            if tag in font:
                del font[tag]
        glyf = font["glyf"]
        for glyph in glyf.glyphs.values():
            glyph.expand(glyf)
            glyph.removeHinting()
        for table in font["cmap"].tables:
            for value, glyph_name in enumerate(DIGITS):
                if ord("0") + value in table.cmap:
                    table.cmap[ord("0") + value] = f"{glyph_name}.tf"
        font.save(target / name)
        print(name, (target / name).stat().st_size)


if __name__ == "__main__":
    main()
