"""Generate the digit templates of lynceus-raster (crates/lynceus-raster/src/templates.txt).

Each template is a digit drawn large in one font, cropped to its ink and averaged down to a
GW x GH grid of darkness levels 0..15 (one hex digit per cell, row by row from the top), with
the ink box's width/height ratio. Fonts (both free): DejaVu Sans (Bitstream Vera licence) and
Liberation Sans and Liberation Serif (SIL OFL,
metric twins of Arial/Helvetica and Times).

    python tools/gen_glyph_templates.py /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf \
        /usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf
"""

import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

GW, GH = 10, 14
CHARS = "0123456789"


def template(font, ch):
    im = Image.new("L", (400, 400), 0)
    ImageDraw.Draw(im).text((50, 50), ch, fill=255, font=font)
    box = im.getbbox()
    crop = im.crop(box)
    w, h = crop.size
    small = crop.resize((GW, GH), Image.Resampling.BOX)
    cells = "".join("%x" % min(15, round(v / 255 * 15)) for v in small.getdata())
    return w / h, cells


def main():
    out = ["# lynceus-raster digit templates: font char aspect cells (generated, do not edit)"]
    for path in sys.argv[1:]:
        font = ImageFont.truetype(path, 240)
        name = Path(path).stem
        for ch in CHARS:
            a, cells = template(font, ch)
            out.append(f"{name} {ch} {a:.4f} {cells}")
    dst = Path(__file__).resolve().parent.parent / "crates/lynceus-raster/src/templates.txt"
    dst.write_text("\n".join(out) + "\n")
    print(f"wrote {dst} ({len(out) - 1} templates)")


if __name__ == "__main__":
    main()
