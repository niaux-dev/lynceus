"""Generate the stroke-font table of lynceus-layout (crates/lynceus-layout/src/stroke_font.txt).

Some plotting systems draw text with a stroke (vector) font: every character is a few
polylines, and the PDF holds no glyphs. CERNLIB's HIGZ does this by default (its software
font, used by PAW). Lynceus reads such text back by matching stroked paths against the
character shapes of the font, which this tool takes from HIGZ itself: it draws every
character, once alone and once doubled ("A" and "AA", for the advance), with PAW in
batch mode, turns the PostScript into PDF and reads the strokes back with Lynceus.

Needs Docker (the jeffersonlab/cernlib image, pinned below), an X server for PAW (Xvfb on
DISPLAY, its socket in /tmp/.X11-unix) and Ghostscript, and the lynceus Python package:

    Xvfb :99 &  DISPLAY=:99 python tools/gen_stroke_font.py

Output, one character per line: name, code points (hex), advance, strokes; a stroke is
"x,y x,y ..." in units of the character height (cap height 1), origin at the baseline start,
strokes separated by ";". Characters HIGZ draws as another one's shape (it draws characters
it has no shape for as "z") are left out.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

import lynceus

IMAGE = "jeffersonlab/cernlib@sha256:53324ed92644e3d001dd5d525387971c7e5c6bf55b728a5ccc853861652befff"
OUT = Path(__file__).resolve().parent.parent / "crates/lynceus-layout/src/stroke_font.txt"
CM = 72 / 2.54
# HIGZ escapes: [ Greek, ] special characters, ? subscript, ^ superscript, ! back; ' ends the text
SKIP = set("[]?^!'")
GREEK = {"a": "α", "b": "β", "g": "γ", "d": "δ", "e": "ε", "h": "η", "q": "θ", "l": "λ", "m": "μ",
         "n": "ν", "p": "π", "r": "ρ", "s": "σ", "t": "τ", "f": "φ", "c": "χ", "y": "ψ", "w": "ω",
         "D": "Δ", "S": "Σ", "F": "Φ", "W": "Ω"}
PAGE_W, PAGE_H = 30, 54


def characters() -> list[tuple[str, str]]:
    """(HIGZ code, Unicode character)."""
    chars = [(c, c) for c in map(chr, range(33, 127)) if c not in SKIP]
    return chars + [(f"[{k}!", v) for k, v in GREEK.items()]


def macros(chars) -> list[tuple[str, list[dict]]]:
    out = []
    for p in range(0, len(chars), 100):
        page = chars[p:p + 100]
        lines = [f"macro p{p}", f" fortran/file 66 p{p}.eps", " graphics/metafile 66 -113",
                 f" set xsiz {PAGE_W}", f" set ysiz {PAGE_H}", " set *fon 0", " igset txfp 2", " opt nbox",
                 " null 0 1 0 1 'AB'", " selnt 1", " igset chhe 1", " igset txal 11", " igset txci 1",
                 # reference box: page cm -> PDF points
                 " igset fais 0", f" box 0.2 {PAGE_W - 0.2} 0.2 {PAGE_H - 0.2}"]
        cells = []
        for i, (code, uni) in enumerate(page):
            # TXAL 11: the point is the top left of the text; the baseline is 1 (CHHE) lower
            x, y = 0.5 + 3 * (i % 10), PAGE_H - 1 - 5 * (i // 10 + 1)
            lines += [f" itx {x} {y + 3} '{code}'", f" itx {x} {y + 0.5} '{code}{code}'"]
            cells.append({"code": code, "char": uni, "x": x, "top1": y + 3, "top2": y + 0.5})
        if p + 100 >= len(chars):          # the space: 'a a' against 'aa' (drawn above)
            lines += [" itx 20 2 'a a'"]
            cells.append({"code": " ", "char": " ", "x": 20, "top1": 2, "top2": None})
        lines += [" close 66", "return"]
        out.append(("\n".join(lines) + "\n", cells))
    return out


def run_paw(work: Path, name: str) -> None:
    disp = os.environ.get("DISPLAY", ":99")
    subprocess.run(["docker", "run", "--rm", "-e", f"DISPLAY={disp}", "-v", "/tmp/.X11-unix:/tmp/.X11-unix",
                    "-v", f"{work}:/w", "-w", "/w", "-u", f"{os.getuid()}:{os.getgid()}", IMAGE,
                    "pawX11", "-w", "1", "-b", f"{name}.kumac"], check=True, capture_output=True)
    subprocess.run(["gs", "-q", "-sDEVICE=pdfwrite", "-dEPSCrop", "-o", f"{name}.pdf", f"{name}.eps"],
                   cwd=work, check=True)


def strokes_cm(pdf: Path) -> list[list[tuple[float, float]]]:
    prims = lynceus.scene(str(pdf))["primitives"]
    b = prims[0]["bbox"]                                  # the reference box
    sx, sy = (b[2] - b[0]) / (PAGE_W - 0.4), (b[3] - b[1]) / (PAGE_H - 0.4)
    ox, oy = b[0] - 0.2 * sx, b[1] - 0.2 * sy
    out = []
    for q in prims[1:]:
        pts = [(v[-2], v[-1]) for seg in q["segs"] if isinstance(seg, dict) for v in seg.values()]
        out.append([((x - ox) / sx, (y - oy) / sy) for x, y in pts])
    return out


def in_cell(stroke, x, top) -> bool:
    return all(x - 0.4 <= px <= x + 2.9 and top - 1.7 <= py <= top + 0.3 for px, py in stroke)


def same_shape(a, b, tol=0.03) -> bool:
    return len(a) == len(b) and all(
        len(s) == len(t) and all(abs(p[0] - q[0]) < tol and abs(p[1] - q[1]) < tol for p, q in zip(s, t))
        for s, t in zip(a, b))


def main() -> int:
    chars = characters()
    table: dict[str, dict] = {}
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        for k, (text, cells) in enumerate(macros(chars)):
            name = text.split()[1]
            (work / f"{name}.kumac").write_text(text)
            run_paw(work, name)
            strokes = strokes_cm(work / f"{name}.pdf")
            for c in cells:
                one = [s for s in strokes if in_cell(s, c["x"], c["top1"])]
                if c["char"] == " ":
                    # 'a a': the second a starts one a-advance plus one space after the first
                    n = len(one) // 2
                    a_adv = table["a"]["advance"]
                    table[" "] = {"strokes": [], "advance": one[n][0][0] - one[0][0][0] - a_adv}
                    continue
                two = [s for s in strokes if in_cell(s, c["x"], c["top2"])]
                if not one or len(two) != 2 * len(one):
                    print(f"skipped {c['code']!r}: {len(one)} strokes alone, {len(two)} doubled", file=sys.stderr)
                    continue
                base = c["top1"] - 1.0
                table[c["char"]] = {
                    "strokes": [[(px - c["x"], py - base) for px, py in s] for s in one],
                    "advance": two[len(one)][0][0] - two[0][0][0],
                }
    z = table["z"]["strokes"]
    lines = ["# Stroke font: HIGZ software font (CERNLIB PAW), generated by tools/gen_stroke_font.py; do not edit.",
             "# char<TAB>advance<TAB>strokes ('x,y x,y ...' separated by ';'), cap height 1, origin at the baseline"]
    for ch, t in table.items():
        if ch != "z" and same_shape(t["strokes"], z):
            continue                                       # no shape of its own: drawn as z
        strokes = ";".join(" ".join(f"{x:.3f},{y:.3f}" for x, y in s) for s in t["strokes"])
        lines.append(f"{ord(ch):04x}\t{t['advance']:.3f}\t{strokes}")
    OUT.write_text("\n".join(lines) + "\n")
    print(f"{len(lines) - 2} characters -> {OUT}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
