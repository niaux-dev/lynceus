"""Build the Lynceus site (GitHub Pages): extractor inventory and, per plot kind, what
Lynceus reads from the committed test figures.

    python tools/build_site.py --out _site/ --commit "$GITHUB_SHA" --run-url "$RUN_URL"

Needs the `lynceus` Python package (pip install .). The look is shared with the other Daedalus
component sites. For every test figure the page shows the figure's PNG next
to the scene Lynceus read from the vector PDF, redrawn as SVG: if the two look alike, the scene
layer has every primitive. Scores per kind are added once the extractors exist (PLAN.md, M3+).
"""

from __future__ import annotations

import argparse
import html
import json
import shutil
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path

import lynceus
import site_axes  # tools/site_axes.py: the Axes category

try:  # flip cards with the Mneme record (site build only; see the `site` extra)
    import polyidus
except ImportError:  # pragma: no cover - the site still builds, without cards
    polyidus = None
try:  # the extraction laid over its source figure, with a fader (polyidus[overlay])
    from polyidus import overlay
except ImportError:  # pragma: no cover - extractions are then redrawn on their own
    overlay = None

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "site" / "assets"
FIXTURES = ROOT / "tests" / "fixtures" / "perdix"
REPO = "https://github.com/niaux-dev/lynceus"
TESTGEN = "https://github.com/niaux-dev/perdix"  # test-figure generator, testing only


def _e(s) -> str:
    return html.escape(str(s))


def _n(v: float) -> str:
    return f"{v:.3f}".rstrip("0").rstrip(".")


def scene_svg(s: dict) -> str:
    """Redraw a scene as SVG (page y up -> SVG y down)."""
    w, h = s["size"]
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {_n(w)} {_n(h)}" '
           f'width="{_n(w)}" height="{_n(h)}"><rect width="100%" height="100%" fill="#fff"/>']
    clip_ids = set()
    for i, c in enumerate(s["clips"]):
        if c["is_rect"]:
            x0, y0, x1, y1 = c["bbox"]
            out.append(f'<clipPath id="c{i}"><rect x="{_n(x0)}" y="{_n(h - y1)}" '
                       f'width="{_n(x1 - x0)}" height="{_n(y1 - y0)}"/></clipPath>')
            clip_ids.add(i)

    def rect_clip(i):
        while i is not None and i not in clip_ids:
            i = s["clips"][i]["parent"]
        return i

    def y(v):
        return _n(h - v)

    for p in s["primitives"]:
        c = rect_clip(p.get("clip"))
        cl = f' clip-path="url(#c{c})"' if c is not None else ""
        if p["type"] == "path":
            d = []
            for seg in p["segs"]:
                if seg == "Z":
                    d.append("Z")
                    continue
                (op, v), = seg.items()
                pts = " ".join(f"{_n(v[k])} {y(v[k + 1])}" for k in range(0, len(v), 2))
                d.append(f"{op}{pts}")
            f, st = p.get("fill"), p.get("stroke")
            attrs = f'fill="{f["color"]}" fill-opacity="{f["alpha"]}"' if f else 'fill="none"'
            if st:
                attrs += (f' stroke="{st["paint"]["color"]}" stroke-opacity="{st["paint"]["alpha"]}"'
                          f' stroke-width="{_n(st["width"])}"')
                if st["dash"]:
                    attrs += f' stroke-dasharray="{" ".join(_n(x) for x in st["dash"])}"'
            out.append(f'<path d="{" ".join(d)}" {attrs}{cl}/>')
        elif p["type"] == "glyph" and p["text"].strip():
            x0, y0 = p["origin"]
            rot = f' transform="rotate({_n(-p["angle"])} {_n(x0)} {y(y0)})"' if p["angle"] else ""
            out.append(f'<text x="{_n(x0)}" y="{y(y0)}" font-size="{_n(p["size"])}" '
                       f'font-family="DejaVu Sans, sans-serif" fill="{p["paint"]["color"]}"{rot}>'
                       f'{_e(p["text"])}</text>')
    out.append("</svg>")
    return "".join(out)


def fixtures(out: Path) -> dict:
    """Per kind: [{seed, png, svg, stats}] for the committed fixtures."""
    found: dict = {}
    for b in sorted(p for p in FIXTURES.iterdir() if p.is_dir()):
        truth = json.loads((b / "truth.json").read_text())
        fig = truth["figure"]
        s = lynceus.scene(b / fig["files"]["vector"])
        dest = out / "fixtures" / b.name
        dest.mkdir(parents=True, exist_ok=True)
        shutil.copy(b / fig["files"]["raster"], dest / "input.png")
        (dest / "scene.svg").write_text(scene_svg(s))
        (dest / "scene.json").write_text(json.dumps(s))
        types = Counter(p["type"] for p in s["primitives"])
        found.setdefault(fig["kind"], []).append({
            "bundle": b.name, "seed": truth["seed"], "dir": f"fixtures/{b.name}",
            "stats": {"paths": types["path"], "glyphs": types["glyph"], "clips": len(s["clips"])},
            "choices": fig.get("style_choices", {})})
    return found


PALETTE = ["#282C30", "#F57816", "#3A7CA5", "#6A994E", "#9B5DE5", "#BC4749"]


def _ticks(a: float, b: float, log: bool) -> list:
    """A few round tick values inside [a, b] (decades on a log axis)."""
    import math
    if log and a > 0 and b > 0:
        return [10.0 ** k for k in range(math.ceil(math.log10(a) - 1e-9), math.floor(math.log10(b) + 1e-9) + 1)]
    span = abs(b - a) or 1.0
    raw = span / 5
    mag = 10 ** math.floor(math.log10(raw))
    step = next(m * mag for m in (1, 2, 2.5, 5, 10) if m * mag >= raw)
    lo, hi = min(a, b), max(a, b)
    t = math.ceil(lo / step - 1e-9) * step
    out = []
    while t <= hi + step * 1e-9:
        out.append(0.0 if abs(t) < step * 1e-9 else t)
        t += step
    return out


def _tick_fmt(v: float) -> str:
    return f"{v:.4g}"


def item_svg(item: dict, w: float = 400, h: float = 300) -> str:
    """Redraw a Mneme plot item (description + data) as a small SVG, from the item alone.

    This is what a reader of the record gets back: the numbers Lynceus extracted, drawn on
    the axes it recovered. It is not a styled plot (that is Polyidus' job)."""
    import math
    desc, data = item["description"], item["data"]
    panels = desc.get("panels", [])
    n = len(data.get("series", []))
    col = lambda c: data.get(c) or [None] * n  # noqa: E731
    xs, ys, xlo, xhi, eylo, eyhi, exlo, exhi, ylo, yhi = (
        col(c) for c in ("x", "y", "x_lo", "x_hi", "ey_lo", "ey_hi", "ex_lo", "ex_hi", "y_lo", "y_hi"))
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" '
           f'font-family="IBM Plex Mono, monospace" font-size="10"><rect width="100%" height="100%" fill="#fff"/>']
    if desc.get("series") and all(se.get("mark") == "wedge" for se in desc["series"]):
        # a pie: the shares in drawing order, clockwise from the top, each wedge named
        labels, ys = data.get("label") or [None] * n, data.get("y") or [0] * n
        tot = sum(v for v in ys if v) or 1.0
        r = min(w / 2, h) / 2 - 14
        cx, cy = r + 14, h / 2
        a = -math.pi / 2
        for k in range(n):
            da = 2 * math.pi * (ys[k] or 0) / tot
            x0, y0 = cx + r * math.cos(a), cy + r * math.sin(a)
            x1, y1 = cx + r * math.cos(a + da), cy + r * math.sin(a + da)
            c = PALETTE[k % len(PALETTE)]
            out.append(f'<path d="M{cx:.1f} {cy:.1f}L{x0:.1f} {y0:.1f}A{r:.1f} {r:.1f} 0 {int(da > math.pi)} 1 {x1:.1f} {y1:.1f}Z" '
                       f'fill="{c}" stroke="#fff" stroke-width="1"/>')
            ty = cy - 7 * n + 14 * k + 4
            out.append(f'<rect x="{2 * cx + 6:.1f}" y="{ty - 8:.1f}" width="9" height="9" fill="{c}"/>'
                       f'<text x="{2 * cx + 20:.1f}" y="{ty:.1f}" fill="#282C30">{_e(labels[k] or "")} '
                       f'{100 * (ys[k] or 0) / tot:.1f}%</text>')
            a += da
        out.append("</svg>")
        return "".join(out)
    np_ = max(len(panels), 1)
    L, R, T, B = 52, 12, 10, 30
    if any(pan.get("y2") for pan in panels):
        R = 52  # room for the second y axis on the right
    ph = (h - T - B) / np_
    for pi, pan in enumerate(panels):
        ax, ay = pan.get("x", {}), pan.get("y", {})
        cats = ax.get("categories") or []
        x0, x1 = ax.get("lim") or ([-0.5, len(cats) - 0.5] if cats else [0, 1])
        ycats = ay.get("categories") or []
        top_first = (desc.get("extra") or {}).get("y_origin") == "top"
        y0, y1 = ay.get("lim") or ((([len(ycats) - 0.5, -0.5] if top_first else [-0.5, len(ycats) - 0.5])
                                    if ycats else [0, 1]))
        pan_y = [y0, y1]
        logx, logy = ax.get("scale") == "log", ay.get("scale") == "log"
        top = T + pi * ph
        bot = top + ph - (6 if pi < np_ - 1 else 0)

        def f(v, a, b, lg):
            if v is None:
                return None
            if lg:
                if v <= 0 or a <= 0 or b <= 0:
                    return None
                v, a, b = math.log10(v), math.log10(a), math.log10(b)
            return (v - a) / (b - a) if b != a else 0.5

        def X(v):
            t = f(v, x0, x1, logx)
            return None if t is None else L + t * (w - L - R)

        def Y(v):
            t = f(v, y0, y1, logy)
            return None if t is None else bot - t * (bot - top)

        out.append(f'<clipPath id="p{pi}"><rect x="{L}" y="{top:.1f}" width="{w - L - R}" height="{bot - top:.1f}"/></clipPath>')
        out.append(f'<rect x="{L}" y="{top:.1f}" width="{w - L - R}" height="{bot - top:.1f}" fill="none" stroke="#282C30" stroke-width="0.8"/>')
        for i, cname in enumerate(ycats):
            out.append(f'<text x="{L - 5}" y="{Y(i) + 3.5:.1f}" text-anchor="end" fill="#5F676F">{_e(cname)}</text>')
        for v in ([] if ycats else _ticks(y0, y1, logy)):
            yy = Y(v)
            if yy is not None:
                out.append(f'<line x1="{L - 3}" x2="{L}" y1="{yy:.1f}" y2="{yy:.1f}" stroke="#282C30" stroke-width="0.8"/>'
                           f'<text x="{L - 5}" y="{yy + 3.5:.1f}" text-anchor="end" fill="#5F676F">{_e(_tick_fmt(v))}</text>')
        if ay.get("label"):
            out.append(f'<text transform="translate(12 {(top + bot) / 2:.1f}) rotate(-90)" text-anchor="middle" fill="#282C30">{_e(ay["label"])}</text>')
        a2 = pan.get("y2")
        if a2 and a2.get("lim"):
            # the second y axis, on the right, with its own range and scale
            v0, v1 = a2["lim"]
            lg2 = a2.get("scale") == "log"
            for v in _ticks(v0, v1, lg2):
                t = f(v, v0, v1, lg2)
                if t is None:
                    continue
                yy = bot - t * (bot - top)
                out.append(f'<line x1="{w - R}" x2="{w - R + 3}" y1="{yy:.1f}" y2="{yy:.1f}" stroke="#282C30" stroke-width="0.8"/>'
                           f'<text x="{w - R + 5}" y="{yy + 3.5:.1f}" fill="#5F676F">{_e(_tick_fmt(v))}</text>')
            if a2.get("label"):
                out.append(f'<text transform="translate({w - 8} {(top + bot) / 2:.1f}) rotate(90)" text-anchor="middle" fill="#282C30">{_e(a2["label"])}</text>')
        if pi == np_ - 1 and cats:
            for i, cname in enumerate(cats):
                out.append(f'<text x="{X(i):.1f}" y="{bot + 13:.1f}" text-anchor="middle" fill="#5F676F">{_e(cname)}</text>')
        if pi == np_ - 1 and not cats:
            for v in _ticks(x0, x1, logx):
                xx = X(v)
                if xx is not None:
                    out.append(f'<line x1="{xx:.1f}" x2="{xx:.1f}" y1="{bot:.1f}" y2="{bot + 3:.1f}" stroke="#282C30" stroke-width="0.8"/>'
                               f'<text x="{xx:.1f}" y="{bot + 13:.1f}" text-anchor="middle" fill="#5F676F">{_e(_tick_fmt(v))}</text>')
        if pi == np_ - 1:
            if ax.get("label"):
                out.append(f'<text x="{(L + w - R) / 2:.1f}" y="{h - 4}" text-anchor="middle" fill="#282C30">{_e(ax["label"])}</text>')
        g = [f'<g clip-path="url(#p{pi})" fill="none">']
        extra = desc.get("extra") or {}
        stacked = bool(extra.get("stacked"))
        bar_series = [i for i, se in enumerate(desc.get("series", [])) if se.get("mark") == "bar" and se.get("panel", 0) == pi]
        labels = data.get("label") or [None] * n
        on_bar: dict[str, float] = {}  # stacked bars: running sum per category
        below: dict[float, float] = {}  # stacked: running sum per bin (by low edge)
        for si, se in enumerate(desc.get("series", [])):
            if se.get("panel", 0) != pi:
                continue
            # Y() reads y0, y1, logy: the series' own y axis (a second one on the right)
            ya = pan.get("y2") if se.get("y_axis") == "y2" and pan.get("y2") else ay
            y0, y1 = ya.get("lim") or (pan_y if ya is ay else [0, 1])
            logy = ya.get("scale") == "log"
            c = _e((se.get("style") or {}).get("color") or PALETTE[si % len(PALETTE)])
            rows = [r for r in range(n) if data["series"][r] == si]
            mark = se.get("mark")
            if mark == "contour":
                # a sampled function (generator truth): its lines at the levels in extra
                import contourpy
                import numpy as np
                zs = data.get("z") or [None] * n
                gx = sorted({xs[r] for r in rows})
                gy = sorted({ys[r] for r in rows})
                grid = np.full((len(gy), len(gx)), np.nan)
                for r in rows:
                    grid[gy.index(ys[r]), gx.index(xs[r])] = zs[r]
                gen = contourpy.contour_generator(np.asarray(gx), np.asarray(gy), grid)
                for k, lv in enumerate(extra.get("levels") or []):
                    for ln in gen.lines(lv):
                        pts = [(X(u), Y(v)) for u, v in ln]
                        pts = [q for q in pts if None not in q]
                        g.append('<polyline points="' + " ".join(f"{a:.1f},{b:.1f}" for a, b in pts)
                                 + f'" stroke="{PALETTE[k % len(PALETTE)]}" stroke-width="1.3"/>')
                continue
            if mark == "line" and se.get("name") in (extra.get("contour_levels") or []):
                # contour lines: coloured by level, as the truth's levels are
                c = PALETTE[extra["contour_levels"].index(se["name"]) % len(PALETTE)]
            if mark == "cells":
                # a value per cell, as a grey-to-orange scale over the colour axis (extra.z_*)
                zs = data.get("z") or [None] * n
                zl = extra.get("z_lim") or [min((zs[r] for r in rows if zs[r]), default=0),
                                            max((zs[r] or 0 for r in rows), default=1)]
                lz = extra.get("z_scale") == "log"
                for r in rows:
                    t = f(zs[r], zl[0], zl[1], lz) if zs[r] else None
                    a, b, yy0, yy1 = X(xlo[r]), X(xhi[r]), Y(ylo[r]), Y(yhi[r])
                    if t is None or None in (a, b, yy0, yy1):
                        continue
                    t = min(max(t, 0.0), 1.0)
                    rgb = [round(u + (v - u) * t) for u, v in ((246, 196), (242, 70), (236, 10))]
                    g.append(f'<rect x="{min(a, b):.1f}" y="{min(yy0, yy1):.1f}" width="{abs(b - a):.1f}" '
                             f'height="{abs(yy1 - yy0):.1f}" fill="rgb({rgb[0]},{rgb[1]},{rgb[2]})" '
                             f'stroke="rgb({rgb[0]},{rgb[1]},{rgb[2]})" stroke-width="0.4"/>')
                continue
            if mark == "hist":
                d = []
                for r in sorted(rows, key=lambda r: xlo[r]):
                    v = ys[r]
                    if stacked:  # each component on top of the ones below it
                        k = round(xlo[r], 9)
                        v = below.get(k, 0.0) + ys[r]
                        below[k] = v
                    a, b, yy, base = X(xlo[r]), X(xhi[r]), Y(v), Y(y0 if logy else max(y0, 0))
                    if None in (a, b, yy):
                        continue
                    d.append(f"M{a:.1f} {base:.1f}V{yy:.1f}H{b:.1f}V{base:.1f}")
                g.append(f'<path d="{"".join(d)}" stroke="{c}" stroke-width="1.2"/>')
                continue
            if mark == "bar":
                # categories at 0, 1, ...; grouped bars side by side, stacked bars on each other
                k, nb = bar_series.index(si), len(bar_series)
                st = extra.get("mode") == "stacked"
                bw = 0.8 if st else 0.8 / nb
                for r in rows:
                    if labels[r] not in cats:
                        continue
                    i = cats.index(labels[r])
                    lo = on_bar.get(labels[r], 0.0) if st else 0.0
                    hi = lo + ys[r]
                    if st:
                        on_bar[labels[r]] = hi
                    left = i - 0.4 + (0 if st else k * bw)
                    a, b = X(left), X(left + bw)
                    yl, yh = Y(lo) if lo > 0 or not logy else bot, Y(hi)
                    if None in (a, b, yl, yh):
                        continue
                    g.append(f'<rect x="{a:.1f}" y="{min(yl, yh):.1f}" width="{b - a:.1f}" height="{abs(yl - yh):.1f}" fill="{c}" fill-opacity="0.8"/>')
                continue
            if mark == "band":
                rs = sorted(rows, key=lambda r: xs[r])
                up = [(X(xs[r]), Y(yhi[r])) for r in rs]
                dn = [(X(xs[r]), Y(ylo[r])) for r in reversed(rs)]
                poly = [p for p in up + dn if None not in p]
                g.append('<polygon points="' + " ".join(f"{a:.1f},{b:.1f}" for a, b in poly)
                         + f'" fill="{c}" fill-opacity="0.3" stroke="none"/>')
                continue
            pts = [(X(xs[r]), Y(ys[r]), r) for r in rows]
            pts = [p for p in pts if None not in p[:2]]
            if mark == "line":
                g.append('<polyline points="' + " ".join(f"{a:.1f},{b:.1f}" for a, b, _ in pts)
                         + f'" stroke="{c}" stroke-width="1.3"/>')
            else:
                for a, b, r in pts:
                    lo = Y(ys[r] - eylo[r]) if eylo[r] is not None else None
                    hi = Y(ys[r] + eyhi[r]) if eyhi[r] is not None else None
                    if lo is not None and hi is not None:
                        g.append(f'<line x1="{a:.1f}" x2="{a:.1f}" y1="{lo:.1f}" y2="{hi:.1f}" stroke="{c}" stroke-width="0.8"/>')
                    le = X(xs[r] - exlo[r]) if exlo[r] is not None else None
                    re_ = X(xs[r] + exhi[r]) if exhi[r] is not None else None
                    if le is not None and re_ is not None:
                        g.append(f'<line x1="{le:.1f}" x2="{re_:.1f}" y1="{b:.1f}" y2="{b:.1f}" stroke="{c}" stroke-width="0.8"/>')
                    g.append(f'<circle cx="{a:.1f}" cy="{b:.1f}" r="2.2" fill="{c}"/>')
        g.append("</g>")
        out.extend(g)
    out.append("</svg>")
    return "".join(out)


def gallery(eval_dir: Path | None, sub: str = "") -> dict:
    """Per kind: [{seed, dir, truth, extracted, result}] from tools/eval_extract.py --gallery
    (in `eval_dir/sub/gallery`)."""
    found: dict = {}
    root = eval_dir / sub / "gallery" if eval_dir else None
    if not root or not root.is_dir():
        return found
    rel = f"eval/{sub}/gallery" if sub else "eval/gallery"
    for kd in sorted(p for p in root.iterdir() if p.is_dir()):
        for ex in sorted(p for p in kd.iterdir() if (p / "result.json").is_file()):
            xf = ex / "extracted.mneme.json"
            found.setdefault(kd.name, []).append({
                "seed": int(ex.name), "dir": f"{rel}/{kd.name}/{ex.name}",
                "truth": json.loads((ex / "truth.mneme.json").read_text()),
                "extracted": json.loads(xf.read_text()) if xf.is_file() else None,
                "result": json.loads((ex / "result.json").read_text())})
    return found


def overlay_files(g: dict, out: Path) -> bool:
    """Write the source page (source.png) and the redraw of the extraction (redraw.svg) next to
    a gallery example's source.pdf, for a Polyidus overlay; False if it cannot have one (no
    source kept, polyidus without the overlay, or a drawing without axes such as a pie)."""
    d = out / g["dir"]
    if overlay is None or g["extracted"] is None or not (d / "source.pdf").is_file():
        return False
    try:
        red = overlay.redraw(g["extracted"], verify=False)
    except overlay.OverlayError:
        return False
    page = overlay.placement(g["extracted"]["record"]).page
    (d / "source.png").write_bytes(overlay.render_source(d / "source.pdf", page=page))
    (d / "redraw.svg").write_bytes(red.data)
    # the redraw's own axes (shown as the source fades out) and the redraw in the original's
    # style (a click on the fader's handle at the redraw end)
    for layer in ("axes", "styled"):
        (d / f"redraw-{layer}.svg").write_bytes(overlay.redraw(g["extracted"], layer=layer, verify=False).data)
    return True


def clean(g: dict) -> bool:
    """A gallery example read right and not flagged approximate by the extractor."""
    return bool(g["result"].get("ok")) and not g["result"].get("flagged")


def failure(res: dict) -> str:
    """Why a gallery example is in the Failed section, in a few words."""
    out = []
    if res.get("error"):
        return "nothing read (the extractor gave up on the figure)"
    if "value_tol_px" in res:  # read from PNG: scored in pixels (tools/eval_raster_extract.py)
        return _raster_failure(res)
    n = res.get("series")
    if n is not None and res.get("found") is not None and res["found"] < n:
        out.append(f"found {res['found']} of {n} series")
    elif n is not None and res.get("count_ok") is not None and res["count_ok"] < n:
        out.append(f"point count wrong in {n - res['count_ok']} of {n} series")
    if res.get("spurious"):
        out.append(f"{res['spurious']} extra series")
    if not res.get("ok") and not out:
        out.append(f"values off by up to {res.get('max_err', 0):.2g} of the axis span")
    if res.get("flagged"):
        out.append("flagged approximate by the extractor itself")
    return "; ".join(out)


def _raster_failure(res: dict) -> str:
    out = []
    if not res.get("found"):
        what = {"markers/errorbar": "markers", "line/polyline": "line",
                "scatter/markers": "points", "profile/errorbar": "markers",
                "ratio/panels": "two panels"}.get(res.get("extractor"), "histogram")
        return f"nothing read (no {what} found in the frame)"
    pts = res.get("extractor") in ("markers/errorbar", "profile/errorbar")
    if res.get("extractor") == "ratio/panels":
        out = []
        if not res.get("axes_ok"):
            out.append("axis limits off by more than 0.5 % of the span")
        if res.get("n_got") is not None and res.get("bins") and res["n_got"] != res["bins"]:
            out.append(f"{res['n_got']} bins read, {res['bins']} drawn")
        if res.get("pts"):
            out.append(f"{res.get('pts_ok', 0)} of {res['pts']} data and ratio points right")
        return "; ".join(out) or "differs from the truth"
    if res.get("extractor") == "scatter/markers":
        out = []
        if res.get("series") and res.get("series_got") != res.get("series"):
            out.append(f"{res.get('series_got')} series read, {res.get('series')} drawn")
        if not res.get("axes_ok"):
            out.append("axis limits off by more than 0.5 % of the span")
        if res.get("pts"):
            out.append(f"{res.get('pts_ok', 0)} of {res['pts']} points right")
        if res.get("n_got") is not None and res.get("pts_ok") is not None and res["n_got"] > res["pts_ok"]:
            out.append(f"{res['n_got'] - res['pts_ok']} points read that match none drawn")
        return "; ".join(out) or "differs from the truth"
    if res.get("extractor") == "line/polyline" and res.get("found"):
        out = []
        if res.get("series") and res.get("series_got") != res.get("series"):
            out.append(f"{res.get('series_got')} lines read, {res.get('series')} drawn")
        if not res.get("axes_ok"):
            out.append("axis limits off by more than 0.5 % of the span")
        if res.get("value_px") is not None and res["value_px"] > res["value_tol_px"]:
            out.append(f"points up to {res['value_px']:.1f} px off the line read")
        if res.get("edge_px") is not None and res["edge_px"] > res["value_tol_px"]:
            out.append(f"line ends off by up to {res['edge_px']:.1f} px")
        return "; ".join(out) or "differs from the truth"
    if res.get("series") and res.get("series_got") != res.get("series"):
        what = "series" if pts else "components"
        out.append(f"{res.get('series_got')} {what} read, {res.get('series')} drawn")
    elif not res.get("count_ok"):
        what = "points" if pts else "bins"
        out.append(f"{res.get('n_got')} {what} read, {res.get('bins')} drawn")
    if not res.get("axes_ok"):
        out.append("axis limits off by more than 0.5 % of the span")
    if res.get("count_ok"):
        if res.get("edge_px") is None or res.get("value_px") is None:
            out.append("a value read at the floor of a log axis")
        else:
            if res["edge_px"] > res["edge_tol_px"]:
                what = "point centres" if pts else "bin edges"
                out.append(f"{what} off by up to {res['edge_px']:.1f} px")
            if res["value_px"] > res["value_tol_px"]:
                what = "error bar ends" if pts else "values"
                out.append(f"{what} off by up to {res['value_px']:.1f} px")
    if res.get("flagged"):
        out.append("flagged approximate by the extractor itself")
    return "; ".join(out) or "differs from the truth"


def raster_gallery(eval_dir: Path | None) -> dict:
    """Per renderer key, per kind: [{seed, dir, truth, extracted, result}] from
    tools/eval_raster_extract.py --gallery (in `eval_dir/raster-extract/gallery/<style>`)."""
    found: dict = {}
    for key, _, _ in STYLES:
        root = eval_dir / "raster-extract" / "gallery" / key if eval_dir else None
        if not root or not root.is_dir():
            continue
        for kd in sorted(p for p in root.iterdir() if p.is_dir()):
            for ex in sorted(p for p in kd.iterdir() if (p / "result.json").is_file()):
                xf = ex / "extracted.mneme.json"
                found.setdefault(key, {}).setdefault(kd.name, []).append({
                    "seed": int(ex.name), "dir": f"eval/raster-extract/gallery/{key}/{kd.name}/{ex.name}",
                    "figure": "source.png",
                    "truth": json.loads((ex / "truth.mneme.json").read_text()),
                    "extracted": json.loads(xf.read_text()) if xf.is_file() else None,
                    "result": json.loads((ex / "result.json").read_text())})
    return found


def raster_overlay_files(g: dict, out: Path) -> bool:
    """The redraw of an extraction read from PNG, next to that PNG (source.png), for the overlay."""
    d = out / g["dir"]
    if overlay is None or g["extracted"] is None or not (d / "source.png").is_file():
        return False
    try:
        (d / "redraw.svg").write_bytes(overlay.redraw(g["extracted"], verify=False).data)
        for layer in ("axes", "styled"):
            (d / f"redraw-{layer}.svg").write_bytes(overlay.redraw(g["extracted"], layer=layer, verify=False).data)
    except overlay.OverlayError:
        return False
    return True


def _raster_table(rep: dict) -> str:
    """Data recovery from PNG of one renderer, per input (eval/raster-extract/raster-extract-<style>.json)."""
    sm = rep.get("summary") or {}
    if not sm:
        return '<p class="empty">No scores in this build.</p>'
    skipped = sum((rep.get("skipped_modes") or {}).values())
    a, b = rep.get("seeds", ["?", "?"])
    if rep.get("kind") in ("markers", "line", "scatter", "profile", "ratio"):
        return _raster_points_table(rep)
    if rep.get("kind", "hist1d") == "hist_stacked":
        drawn = "drawn as flat fills, outlined or not"
        right = "the number of components and bins, every edge within"
        what = "every cumulative top"
    else:
        drawn = (f"drawn as steps or filled ({skipped} drawn as points are not read from PNG yet)")
        right = "the bin count, every edge within"
        what = "every value"
    head = (f'<p class="evalhead">Data recovery from PNG on test figures {a}-{b} {drawn}. Right: {right} '
            f'{rep.get("edge_px", 1)} px and {what} within {rep.get("value_px", 1.5)} px of the truth. '
            'Coverage: share of bins whose truth lies within twice the reading uncertainty Lynceus gives '
            '(<code>read_err</code>, about 95 % if honest).</p>')
    hs = ("<tr><th>input</th><th>figures</th><th>right</th><th>right, axes right</th><th>bin count</th>"
          "<th>value error median / p95 (px)</th><th>coverage (2σ)</th><th>flagged</th></tr>")
    rows = ""
    for src, v in sm.items():
        if src == "vector":
            continue
        cls = "ok" if v["right"] == v["n"] else "bad"
        cov = v.get("coverage_2sigma")
        rows += (f'<tr><th>{_e(src)}</th><td>{v["n"]}</td><td class="{cls}">{v["right"]} ({v["rate"]:.0%})</td>'
                 f'<td>{v["right_given_axes"]}/{v["axes_right"]}</td><td>{v["bins_found"]}</td>'
                 f'<td class="num">{v["value_px_median"]:.2f} / {v["value_px_p95"]:.2f}</td>'
                 f'<td>{"-" if cov is None else f"{cov:.0%}"}</td><td>{v["flagged"]}</td></tr>')
    ref = sm.get("vector")
    tail = (f'<p class="evalhead">Same figures from the vector PDF: {ref["right"]} of {ref["n"]} right.</p>'
            if ref else "")
    return head + f'<table class="eval">{hs}{rows}</table>' + tail


def _raster_points_table(rep: dict) -> str:
    """Markers or lines read from PNG: figures and points right per input."""
    sm = rep["summary"]
    a, b = rep.get("seeds", ["?", "?"])
    if rep.get("kind") == "scatter":
        head = (f'<p class="evalhead">Point clouds read from PNG on test figures {a}-{b}: markers of any '
                'shape and size, opaque or translucent, overlapping where the cloud is dense. Truth and read '
                f'points are matched one to one; a point is right when its match lies within '
                f'{rep.get("point_px", 1)} px in x and y. A figure is right when every point is right, no '
                'point is read twice and the number of series is right. Points under a legend are left out. '
                'Markers hidden under others cannot be seen, so dense clouds are never all right.</p>')
        hs = ("<tr><th>input</th><th>figures</th><th>right</th><th>right, axes right</th><th>points right</th>"
              "<th>extra points read</th><th>series count right</th></tr>")
        rows = ""
        for src, v in sm.items():
            if src == "vector":
                continue
            cls = "ok" if v["right"] == v["n"] else "bad"
            pr = f'{v["points_right"]} of {v["points"]} ({v["points_right"] / max(v["points"], 1):.0%})'
            rows += (f'<tr><th>{_e(src)}</th><td>{v["n"]}</td><td class="{cls}">{v["right"]} ({v["rate"]:.0%})</td>'
                     f'<td>{v["right_given_axes"]}/{v["axes_right"]}</td><td>{pr}</td><td>{v.get("extra", 0)}</td>'
                     f'<td>{v["bins_found"]}</td></tr>')
        ref = sm.get("vector")
        tail = (f'<p class="evalhead">Same figures from the vector PDF: {ref["right"]} of {ref["n"]} right, '
                f'{ref["points_right"]} of {ref["points"]} points.</p>' if ref else "")
        return head + f'<table class="eval">{hs}{rows}</table>' + tail
    if rep.get("kind") == "line":
        head = (f'<p class="evalhead">Lines read from PNG on test figures {a}-{b}, with or without markers, '
                f'any dash. A point of the truth is right when it lies within {rep.get("value_px", 1.5)} px of '
                'the line read; a figure is right when every point is, the line\'s ends lie within as much of '
                'the first and last points, and the number of lines is right. Points under a legend are left '
                'out.</p>')
        hs = ("<tr><th>input</th><th>figures</th><th>right</th><th>right, axes right</th><th>points right</th>"
              "<th>line count right</th><th>worst point median / p95 (px)</th><th>flagged</th></tr>")
    elif rep.get("kind") == "ratio":
        head = (f'<p class="evalhead">Ratio plots read from PNG on test figures {a}-{b}: a filled prediction '
                'histogram and black data points with √N error bars over a panel of their ratio. A figure is '
                f'right when the prediction\'s bins are (every edge within {rep.get("edge_px", 1)} px, every '
                f'value within {rep.get("value_px", 1.5)} px) and every data and ratio point is (centre within '
                f'{rep.get("point_px", 1)} px, bar ends within {rep.get("value_px", 1.5)} px; a bar shorter '
                'than the marker may be missing). Points right count over both panels. Data points under a '
                'legend are left out.</p>')
        hs = ("<tr><th>input</th><th>figures</th><th>right</th><th>right, axes right</th><th>points right</th>"
              "<th>all parts counted right</th><th>worst bar end median / p95 (px)</th><th>flagged</th></tr>")
    elif rep.get("kind") == "profile":
        head = (f'<p class="evalhead">Profiles read from PNG on test figures {a}-{b}, filled or open markers: '
                'a point per bin at its centre, the bin as x error bar, the error of the mean as y error bar. '
                f'A point is right when its centre lies within {rep.get("point_px", 1)} px and each error bar end '
                f'within {rep.get("value_px", 1.5)} px of the truth (a bar shorter than the marker may be '
                'missing); a figure is right when every point is. Points under a legend are left out.</p>')
        hs = ("<tr><th>input</th><th>figures</th><th>right</th><th>right, axes right</th><th>points right</th>"
              "<th>point count right</th><th>worst bar end median / p95 (px)</th><th>flagged</th></tr>")
    else:
        head = (f'<p class="evalhead">Points with error bars read from PNG on test figures {a}-{b}, filled or '
                f'open markers. A point is right when its centre lies within {rep.get("point_px", 1)} px and '
                f'each error bar end within {rep.get("value_px", 1.5)} px of the truth; a figure is right when '
                'every point is. Points under a legend are left out.</p>')
        hs = ("<tr><th>input</th><th>figures</th><th>right</th><th>right, axes right</th><th>points right</th>"
              "<th>point count right</th><th>worst bar end median / p95 (px)</th><th>flagged</th></tr>")
    rows = ""
    for src, v in sm.items():
        if src == "vector":
            continue
        cls = "ok" if v["right"] == v["n"] else "bad"
        pr = f'{v["points_right"]} of {v["points"]} ({v["points_right"] / max(v["points"], 1):.0%})'
        rows += (f'<tr><th>{_e(src)}</th><td>{v["n"]}</td><td class="{cls}">{v["right"]} ({v["rate"]:.0%})</td>'
                 f'<td>{v["right_given_axes"]}/{v["axes_right"]}</td><td>{pr}</td><td>{v["bins_found"]}</td>'
                 f'<td class="num">{v["value_px_median"]:.2f} / {v["value_px_p95"]:.2f}</td>'
                 f'<td>{v["flagged"]}</td></tr>')
    ref = sm.get("vector")
    tail = (f'<p class="evalhead">Same figures from the vector PDF: {ref["right"]} of {ref["n"]} right, '
            f'{ref["points_right"]} of {ref["points"]} points.</p>' if ref else "")
    return head + f'<table class="eval">{hs}{rows}</table>' + tail


def raster_section(kinds: list, reports: dict, gal: dict) -> tuple[str, str]:
    """The "Plots from PNG" category and its Failed section: per kind with a raster extractor,
    the scores per renderer and input resolution, and the gallery read from PNG."""
    cards, failed, n_bad = "", [], 0
    for k in kinds:
        if k["raster"] == "planned":
            continue
        score = ""
        for key, _, label in STYLES:
            rep = (reports.get(key) or {}).get(k["kind"])
            ex = (gal.get(key) or {}).get(k["kind"], [])
            if not (rep or ex):
                continue
            src = ex[0]["result"].get("src", "") if ex else ""
            shown = f' · gallery read from <code>{_e(src)}</code>' if src else ""
            score += (f'<h4 class="renderer">Figures drawn by {_e(label)}{shown}</h4>'
                      + (_raster_table(rep) if rep else "")
                      + _gallery_block(k["kind"], [g for g in ex if clean(g)], f"png-{key}"))
            bad = [g for g in ex if not clean(g)]
            if bad:
                n_bad += len(bad)
                failed.append(f'<h4 class="renderer" id="png-failed-{_e(key)}-{_e(k["kind"])}"><code>{_e(k["kind"])}</code>'
                              f' · figures drawn by {_e(label)}</h4>'
                              + _gallery_block(k["kind"], bad, f"png-failed-{key}", intro=False))
        chips = _chip("raster", k["raster"])
        cards += (f'<article class="kind" id="png-{_e(k["kind"])}"><header><h3><code>{_e(k["kind"])}</code></h3>'
                  f'<div class="chips">{chips}</div></header><p class="desc">{_e(k["description"]).capitalize()}, '
                  f'read from a PNG.</p>{score or "<p class=empty>No scores in this build.</p>"}</article>')
    planned = [k["kind"] for k in kinds if k["raster"] == "planned"]
    if planned:
        cards += ('<p class="empty">Not read from PNG yet: '
                  + ", ".join(f"<code>{_e(x)}</code>" for x in planned) + ".</p>")
    if not failed:
        fail = '<p class="empty">No failed or flagged figures read from PNG in this build.</p>'
    else:
        fail = (f'<p class="blurb">{n_bad} figures read from PNG that Lynceus did not read right, or read '
                'with values it flags approximate itself, with the same overlay over the PNG. The first few '
                'per kind and renderer are kept; the scores above count all of them.</p>' + "".join(failed))
    return cards, fail


GALLERY_INTRO = ('<p class="evalhead">Test figures and what Lynceus read from them, as Mneme items. '
                 'Turn a card with its icon to see the record: the truth item is stage '
                 '<code>generated</code>; the extraction is stage <code>extracted</code> with its '
                 'method and a <code>compared_with</code> link to the truth. The extraction is drawn '
                 'over the figure Lynceus read: move its fader from the source (left) through both '
                 '(middle) to the redraw alone (right) to check the numbers against the drawing; at the '
                 'right end, click the handle to see the redraw in the original style.</p>')


def _gallery_block(kind: str, items: list, style: str = "matplotlib", intro: bool = True) -> str:
    """Truth and extraction side by side as Polyidus flip cards: the back of each card is the
    item's Mneme record (stage, method, sources, links)."""
    if not items:
        return ""
    if polyidus is None:
        return '<p class="empty">Flip cards need the polyidus package (pip install ".[site]").</p>'
    anchors = {}
    for g in items:
        anchors[g["truth"]["record"]["id"]] = f'#truth-{style}-{kind}-{g["seed"]}'
        if g["extracted"] is not None:
            anchors[g["extracted"]["record"]["id"]] = f'#extr-{style}-{kind}-{g["seed"]}'

    def link_href(rel, target):
        return anchors.get(target)

    rows = []
    for g in items:
        res = g["result"]
        if clean(g):
            verdict = "matches the truth"
        elif res.get("ok"):
            verdict = f"matches the truth, but {failure(res)}"
        else:
            verdict = f"differs from the truth: {failure(res)}"
        t = polyidus.card(g["truth"], figure=f'{g["dir"]}/{g.get("figure", "figure.png")}',
                          alt=f"{kind} test figure, seed {g['seed']}",
                          title=f"Test figure, seed {g['seed']} · truth"
                          + "".join(f" · {a}" for a in res.get("axes", [])),
                          downloads=[("truth item", f'{g["dir"]}/truth.mneme.json')],
                          link_href=link_href, attrs={"id": f'truth-{style}-{kind}-{g["seed"]}'})
        if g["extracted"] is None:
            e = (f'<div class="noread"><p><b>Lynceus extraction</b></p><p>{_e(verdict)}.</p></div>')
            rows.append(f'<div class="pair cards">{t}{e}</div>')
            continue
        if g.get("overlay"):
            # the extraction redrawn over the PDF it was read from; the fader checks the match
            fig = overlay.view(g["extracted"], source=f'{g["dir"]}/source.png',
                               redraw_src=f'{g["dir"]}/redraw.svg',
                               axes_src=f'{g["dir"]}/redraw-axes.svg',
                               styled_src=f'{g["dir"]}/redraw-styled.svg',
                               alt=f"{kind} test figure, seed {g['seed']}, as Lynceus read it",
                               verify=False)
            how = ("Redrawn over the PNG it was read from (fader: source, both, redraw)" if g.get("figure")
                   else "Redrawn over the source figure (fader: source, both, redraw)")
        else:
            fig, how = item_svg(g["extracted"]), "Redrawn from the extracted item"
        e = polyidus.card(g["extracted"], figure_html=fig,
                          title=f"Lynceus extraction ({res.get('extractor', '?')})",
                          note=f"{how}: {verdict}.",
                          downloads=[("extracted item", f'{g["dir"]}/extracted.mneme.json')],
                          link_href=link_href, attrs={"id": f'extr-{style}-{kind}-{g["seed"]}'})
        rows.append(f'<div class="pair cards">{t}{e}</div>')
    return (GALLERY_INTRO if intro else "") + "".join(rows)


def _failed_plots(kinds: list, present: list, gal: dict) -> str:
    """The Failed section of the plots: gallery examples that differ from the truth or that the
    extractor flagged approximate, per kind and renderer."""
    parts, n = [], 0
    for k in kinds:
        for key, _, label in present:
            bad = [g for g in (gal.get(key) or {}).get(k["kind"], []) if not clean(g)]
            if not bad:
                continue
            n += len(bad)
            parts.append(f'<h4 class="renderer" id="failed-{_e(key)}-{_e(k["kind"])}"><code>{_e(k["kind"])}</code> · '
                         f'figures drawn by {_e(label)}</h4>' + _gallery_block(k["kind"], bad, f"failed-{key}", intro=False))
    if not parts:
        return '<p class="empty">No failed or flagged test figures in this build.</p>'
    return (f'<p class="blurb">{n} test figures from the evaluation that Lynceus did not read right, '
            'or read with values it flags approximate itself (e.g. merged steps, error bars cut at '
            'the frame or hidden by the marker), with the same overlay: the fader shows where the '
            'redraw leaves the drawing. The first few per kind and renderer are kept; the scores '
            'above count all of them.</p>' + "".join(parts))


def _chip(label: str, status: str) -> str:
    cls = "chip" if status == "available" else "chip planned"
    return f'<span class="{cls}" title="{_e(label)}: {_e(status)}">{_e(label)} · {_e(status)}</span>'


def _axes_table(ev: dict | None) -> str:
    """Axis recovery of one kind from eval/axes.json."""
    if not ev:
        return ""
    head = (f'<p class="evalhead">Axis recovery on {ev["plots"]} test figures '
            f'(layout step, shared by all extractors)</p>')
    rows = []
    for key in ("x", "y"):
        cells = []
        for c in ("found", "scale", "lim", "title"):
            v = ev["checks"].get(f"{key}_{c}")
            if not v:
                continue
            cls = "ok" if v["pass"] == v["n"] else "bad"
            cells.append(f'<td class="{cls}">{v["pass"]}/{v["n"]}</td>')
        if cells:
            err = ev.get("lim_err", {}).get(key)
            e = f'<td class="num">{err["p95"]:.1e}</td>' if err else "<td></td>"
            rows.append(f"<tr><th>{key}</th>{''.join(cells)}{e}</tr>")
    if not rows:
        return head.replace("</p>", ": no x/y axes in this kind's truth.</p>")
    return (head + '<table class="eval"><tr><th></th><th>found</th><th>scale</th><th>limits</th>'
            '<th>title</th><th>limit error p95</th></tr>' + "".join(rows) + "</table>")


def _extract_table(k: dict, ex: dict | None) -> str:
    """Data recovery of one kind from eval/extract.json."""
    if not ex:
        if k["extractors"]:
            return '<p class="empty">No data scores in this build.</p>'
        return ('<p class="empty">Data scores against the known numbers of the test figures '
                'appear here once the extractor exists.</p>')
    used = ex.get("extractors", {})
    names = ", ".join(f"<code>{_e(n)}</code>" + (f" {used[n]}" if n in used else "") for n in k["extractors"])
    head = f'<p class="evalhead">Data recovery on {ex["plots"]} test figures ({names})</p>'
    labels = {"extracted": "read", "series_found": "series found", "point_count": "point count",
              "no_spurious": "no extra series", "values": "values", "all": "all"}
    hs, cs = "", ""
    for c, lab in labels.items():
        v = ex["checks"][c]
        cls = "ok" if v["pass"] == v["n"] else "bad"
        hs += f"<th>{lab}</th>"
        cs += f'<td class="{cls}">{v["pass"]}/{v["n"]}</td>'
    p95 = ex.get("max_err", {}).get("p95")
    hs += "<th>error p95</th>"
    cs += f'<td class="num">{p95:.1e}</td>' if p95 is not None else "<td></td>"
    tail = ""
    mf, fc = ex.get("misses_flagged"), ex.get("flagged_correct")
    if mf and mf[1]:
        tail = (f'<p class="evalhead">Self-check without truth: {mf[0]} of {mf[1]} misses carry '
                f'approximate-value flags; {fc[0]} of {fc[1]} correct figures are flagged too.</p>')
    return head + f'<table class="eval"><tr>{hs}</tr><tr>{cs}</tr></table>' + tail


STYLES = [("matplotlib", "", "matplotlib"), ("root", "root", "ROOT")]  # (key, eval subdir, label)
RASTER_KINDS = ["hist1d", "hist_stacked", "markers", "line", "scatter", "profile", "ratio", "band", "twin_y", "hist2d"]  # kinds read from PNG (tools/eval_raster_extract.py --kind)


def _kind_card(k: dict, fx: list, runs: list) -> str:
    """runs: per renderer (label, axes eval, data eval, gallery examples) of this kind."""
    chips = _chip("vector", k["vector"]) + _chip("raster", k["raster"])
    ms = f'<span class="count">{_e(k["milestone"])}</span>' if k["milestone"] else ""
    body = ""
    for f in fx:
        st = f["stats"]
        tip = "; ".join(f"{a}: {b}" for a, b in f["choices"].items() if a != "series")
        body += (
            f'<div class="pair" title="{_e(tip)}">'
            f'<figure><a class="shot" href="{f["dir"]}/input.png"><img loading="lazy" src="{f["dir"]}/input.png" alt="{_e(k["kind"])} test figure, seed {f["seed"]}"></a>'
            f'<figcaption><span class="seed">test figure, seed {f["seed"]}</span></figcaption></figure>'
            f'<figure><a class="shot" href="{f["dir"]}/scene.svg"><img loading="lazy" src="{f["dir"]}/scene.svg" alt="Lynceus scene"></a>'
            f'<figcaption><span class="seed">Lynceus scene from the PDF</span>'
            f'{st["paths"]} paths · {st["glyphs"]} glyphs · <a href="{f["dir"]}/scene.json">JSON</a></figcaption></figure></div>')
    if not body:
        body = '<p class="empty">No fixture for this kind yet.</p>'
    score = ""
    for key, label, ev, ex, gal in runs:
        if not (ev or ex or gal):
            continue
        part = _axes_table(ev) + _extract_table(k, ex) + _gallery_block(k["kind"], [g for g in gal or [] if clean(g)], key)
        score += f'<h4 class="renderer">Figures drawn by {_e(label)}</h4>{part}' if len(runs) > 1 else part
    return (f'<article class="kind" id="plots-{_e(k["kind"])}"><header><h3><code>{_e(k["kind"])}</code></h3>'
            f'{ms}<div class="chips">{chips}</div></header><p class="desc">{_e(k["description"]).capitalize()}.</p>'
            f'{body}{score}</article>')


def _logo() -> str:
    def svg(theme):
        text = (ASSETS / f"lynceus-logo-{theme}.svg").read_text()
        return text[text.index("<svg"):].replace(
            "<svg ", '<svg role="img" aria-label="Lynceus, Daedalus extraction" ', 1)
    return f'<div class="logo light">{svg("light")}</div><div class="logo dark">{svg("dark")}</div>'


def render(found: dict, commit: str, run_url: str, evals: dict | None = None,
           extracts: dict | None = None, gal: dict | None = None, axes: tuple[str, str] = ("", ""),
           raster: tuple[dict, dict] | None = None) -> str:
    """raster: (reports per renderer key and kind, gallery per renderer key and kind) read from PNG."""
    """evals, extracts, gal: per renderer key (STYLES), the reports and gallery examples."""
    inv = lynceus.inventory()
    kinds = inv["plots"]
    nav = "".join(f'<a href="#plots-{_e(k["kind"])}">{_e(k["kind"])}</a>' for k in kinds)
    evals, extracts, gal = evals or {}, extracts or {}, gal or {}
    present = [st for st in STYLES if st[0] in evals or st[0] in extracts or gal.get(st[0])] or STYLES[:1]

    def runs(kind):
        return [(key, label, (evals.get(key) or {}).get("kinds", {}).get(kind),
                 (extracts.get(key) or {}).get("kinds", {}).get(kind), (gal.get(key) or {}).get(kind))
                for key, _, label in present]

    cards = "".join(_kind_card(k, found.get(k["kind"], []), runs(k["kind"])) for k in kinds)
    failed = _failed_plots(kinds, present, gal)
    png_cards, png_failed = raster_section(kinds, *(raster or ({}, {})))
    png_nav = "".join(f'<a href="#png-{_e(k["kind"])}">{_e(k["kind"])}</a>' for k in kinds if k["raster"] != "planned")
    any_cards = (any(v for g in gal.values() for v in g.values()) or "pcard" in axes[0]
                 or "pcard" in png_cards + png_failed)
    head = polyidus.assets() if polyidus is not None and any_cards else ""
    n_avail = sum(k["vector"] == "available" for k in kinds)
    built = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    short = commit[:7] if commit else "local"
    commit_link = f'<a href="{REPO}/commit/{_e(commit)}">{_e(short)}</a>' if commit else short
    run_link = f' · <a href="{_e(run_url)}">CI run</a>' if run_url else ""
    return TEMPLATE.format(head=head, logo=_logo(), nav=nav, cards=cards, kinds=len(kinds), avail=n_avail,
                           axes=axes[0], axes_failed=axes[1] or '<p class="empty">No axes in this build.</p>',
                           failed=failed, png_cards=png_cards, png_failed=png_failed, png_nav=png_nav,
                           fixtures=sum(len(v) for v in found.values()), version=_e(inv["lynceus_version"]),
                           built=built, commit=commit_link, run=run_link, repo=REPO, testgen=TESTGEN)


def build(out: Path, commit: str = "", run_url: str = "", eval_dir: Path | None = None) -> Path:
    out.mkdir(parents=True, exist_ok=True)
    shutil.copytree(ASSETS, out / "assets", dirs_exist_ok=True)
    found = fixtures(out)
    evals, extracts, gal = {}, {}, {}
    if eval_dir and eval_dir.is_dir():
        for key, sub, _ in STYLES:
            d = eval_dir / sub
            if (d / "axes.json").is_file():
                evals[key] = json.loads((d / "axes.json").read_text())
            if (d / "extract.json").is_file():
                extracts[key] = json.loads((d / "extract.json").read_text())
            gal[key] = gallery(eval_dir, sub)
        shutil.copytree(eval_dir, out / "eval", dirs_exist_ok=True)
        for g in (e for by_kind in gal.values() for es in by_kind.values() for e in es):
            g["overlay"] = overlay_files(g, out)
    reports: dict = {}
    for key, _, _ in STYLES:
        for kind in RASTER_KINDS:
            name = f"raster-extract-{key}.json" if kind == "hist1d" else f"raster-extract-{kind}-{key}.json"
            f = eval_dir / "raster-extract" / name if eval_dir else None
            if f and f.is_file():
                reports.setdefault(key, {})[kind] = json.loads(f.read_text())
    rgal = raster_gallery(eval_dir)
    for g in (e for by_kind in rgal.values() for es in by_kind.values() for e in es):
        g["overlay"] = raster_overlay_files(g, out)
    raster = eval_dir / "raster-axes.json" if eval_dir else None
    axes = site_axes.section(out, json.loads(raster.read_text()) if raster and raster.is_file() else None)
    (out / "index.html").write_text(render(found, commit, run_url, evals, extracts, gal, axes, (reports, rgal)))
    (out / ".nojekyll").write_text("")
    return out / "index.html"


TEMPLATE = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Lynceus · extractor scoreboard</title>
<link rel="icon" href="assets/lynceus-icon.svg" type="image/svg+xml">
<style>
:root {{ --ink:#282C30; --muted:#5F676F; --line:#D9DDE1; --accent:#F57816; --paper:#FFFFFF;
        --card:#F6F7F8; --mono:"IBM Plex Mono", ui-monospace, SFMono-Regular, Menlo, monospace; }}
@media (prefers-color-scheme: dark) {{
  :root {{ --ink:#F1F3F5; --muted:#AAB4BE; --line:#2A2F36; --accent:#FF891C; --paper:#101318; --card:#171B21; }}
}}
* {{ box-sizing:border-box; }}
body {{ margin:0; background:var(--paper); color:var(--ink);
       font:15px/1.5 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }}
a {{ color:inherit; text-decoration-color:var(--accent); text-underline-offset:2px; }}
code {{ font-family:var(--mono); font-size:.92em; }}
.top {{ border-bottom:1px solid var(--line); }}
.top .inner {{ max-width:1240px; margin:0 auto; padding:28px 24px 22px; display:flex; gap:28px; align-items:center; flex-wrap:wrap; }}
.logo svg {{ height:150px; width:auto; display:block; }}
.logo.dark {{ display:none; }}
@media (prefers-color-scheme: dark) {{ .logo.light {{ display:none; }} .logo.dark {{ display:block; }} }}
.top h1 {{ margin:0 0 6px; font-size:28px; font-weight:600; letter-spacing:.01em; }}
.top p {{ margin:0; color:var(--muted); max-width:640px; }}
.stats {{ display:flex; gap:22px; margin-top:14px; font-family:var(--mono); font-size:13px; color:var(--muted); }}
.stats b {{ color:var(--ink); font-size:20px; display:block; font-weight:500; }}
.stats .rule {{ width:28px; height:2px; background:var(--accent); align-self:center; }}
.layout {{ max-width:1240px; margin:0 auto; padding:0 24px; display:grid; grid-template-columns:200px 1fr; gap:32px; }}
nav {{ position:sticky; top:0; align-self:start; padding:24px 0; max-height:100vh; overflow:auto; font-size:13px; }}
.navtitle {{ display:block; font-weight:600; text-decoration:none; margin-bottom:4px; }}
.navkinds a {{ display:block; font-family:var(--mono); color:var(--muted); text-decoration:none; padding:1px 0 1px 10px; border-left:1px solid var(--line); }}
.navkinds a:hover {{ color:var(--ink); border-left-color:var(--accent); }}
main {{ padding:24px 0 60px; min-width:0; }}
.cathead {{ display:flex; align-items:baseline; gap:14px; border-bottom:2px solid var(--ink); padding-bottom:6px; }}
.cathead h2 {{ margin:0; font-size:22px; }}
.catcount {{ font-family:var(--mono); font-size:13px; color:var(--muted); }}
.blurb {{ color:var(--muted); margin:10px 0 18px; }}
.kind {{ background:var(--card); border:1px solid var(--line); border-radius:8px; padding:16px 18px; margin-bottom:16px; }}
.kind header {{ display:flex; align-items:center; gap:12px; flex-wrap:wrap; }}
.kind h3 {{ margin:0; font-size:17px; }}
.kind h3 code {{ border-left:3px solid var(--accent); padding-left:8px; font-size:16px; }}
.count {{ font-family:var(--mono); font-size:12px; color:var(--muted); }}
.chips {{ margin-left:auto; display:flex; gap:6px; }}
.chip {{ font-family:var(--mono); font-size:11px; border:1px solid var(--ink); border-radius:99px; padding:1px 8px; }}
.chip.planned {{ border-style:dashed; color:var(--muted); border-color:var(--muted); }}
.desc {{ margin:8px 0 12px; }}
.pair {{ display:grid; grid-template-columns:repeat(2, minmax(0,1fr)); gap:10px; max-width:760px; margin-bottom:10px; }}
@media (max-width:1000px) {{ .layout {{ grid-template-columns:1fr; }} nav {{ display:none; }} }}
figure {{ margin:0; }}
.shot {{ display:flex; align-items:center; justify-content:center; background:#fff; border:1px solid var(--line); border-radius:4px; aspect-ratio:4/3; overflow:hidden; }}
.shot:hover {{ border-color:var(--accent); }}
.shot img {{ max-width:100%; max-height:100%; display:block; }}
figcaption {{ font-family:var(--mono); font-size:11px; color:var(--muted); margin-top:4px; display:flex; flex-wrap:wrap; gap:2px 8px; }}
figcaption .seed {{ color:var(--ink); }}
.empty {{ font-size:12px; color:var(--muted); margin:10px 0 0; }}
.evalhead {{ font-size:12px; color:var(--muted); margin:12px 0 4px; }}
table.eval {{ border-collapse:collapse; font-family:var(--mono); font-size:12px; }}
table.eval th, table.eval td {{ border:1px solid var(--line); padding:2px 8px; text-align:center; }}
table.eval th {{ font-weight:500; color:var(--muted); }}
table.eval td.ok {{ color:var(--ink); }}
table.eval td.bad {{ color:var(--accent); font-weight:600; }}
footer {{ border-top:1px solid var(--line); color:var(--muted); font-size:12px; font-family:var(--mono); }}
footer .inner {{ max-width:1240px; margin:0 auto; padding:16px 24px; }}
.pair.cards {{ align-items:start; margin-top:10px; }}
h3.subhead {{ margin:28px 0 4px; font-size:18px; border-bottom:1px solid var(--line); padding-bottom:4px; }}
section#plots, section#png {{ margin-top:40px; }}
.noread {{ border:1px dashed var(--line); border-radius:6px; padding:10px 14px; font-size:13px; color:var(--muted); }}
h4.renderer {{ margin:18px 0 0; font-size:13px; font-family:var(--mono); font-weight:500; border-top:1px solid var(--line); padding-top:10px; }}
</style>
</head>
<body>
{head}
<div class="top"><div class="inner">
  {logo}
  <div>
    <h1>Extractor scoreboard</h1>
    <p>How well Lynceus reads axes (from vector and raster input) and which plot kinds it can
       read back into numbers, from vector files and from PNG, scored on test figures whose numbers are known, drawn both by
       matplotlib and by ROOT. Each kind also shows what the scene layer reads from a test
       figure's vector PDF, redrawn next to the figure's PNG; each category ends with the
       figures it failed on.</p>
    <div class="stats"><div><b>{kinds}</b>plot kinds</div><div><b>{avail}</b>vector extractors</div>
      <div><b>{fixtures}</b>fixtures</div><span class="rule"></span>
      <div><a href="{repo}">niaux-dev/lynceus</a> {version}<br><a href="{repo}/blob/main/docs/extractors.md">inventory</a> · <a href="{repo}/blob/main/PLAN.md">plan</a></div></div>
  </div>
</div></div>
<div class="layout">
<nav><a class="navtitle" href="#axes">Axes</a><div class="navkinds"><a href="#axes">vector &amp; raster</a><a href="#axes-failed">failed</a></div>
<a class="navtitle" href="#plots">Plots</a><div class="navkinds">{nav}<a href="#plots-failed">failed</a></div>
<a class="navtitle" href="#png">Plots from PNG</a><div class="navkinds">{png_nav}<a href="#png-failed">failed</a></div></nav>
<main><section id="axes"><div class="cathead"><h2>Axes</h2><span class="catcount">vector · raster</span></div>
<p class="blurb">Before any data, Lynceus finds each frame and reads its axes: ticks, tick
labels, scale and limits, and axis titles. Every extractor builds on this layout step, from a
vector PDF or SVG and from a PNG. The figures are the committed test
figures, generated with <a href="{testgen}">Perdix</a> (testing only).</p>{axes}
<h3 class="subhead" id="axes-failed">Failed</h3>{axes_failed}</section>
<section id="plots"><div class="cathead"><h2>Plots</h2><span class="catcount">{kinds} kinds</span></div>
<p class="blurb">One extractor per plot kind and input type. Hover a figure pair for the
style choices behind the test figure. Test figures are generated with
<a href="{testgen}">Perdix</a>, which is used for testing only.</p>{cards}
<h3 class="subhead" id="plots-failed">Failed</h3>{failed}</section>
<section id="png"><div class="cathead"><h2>Plots from PNG</h2><span class="catcount">raster</span></div>
<p class="blurb">The same plot kinds read from a PNG instead of a vector file: the image is
turned into the same primitives (frame, ticks, labels, the drawn data with a reading uncertainty
per value) and read by the same layout step and extractors. Each kind is scored per renderer on
the PNG the plotting library saved and on the vector PDF re-rasterised at several resolutions,
in pixels of the image. Kept apart from the vector scores, so each input path is developed and
compared on its own; the path with the fewest errors is the one to take.</p>{png_cards}
<h3 class="subhead" id="png-failed">Failed</h3>{png_failed}</section></main>
</div>
<footer><div class="inner">DAEDALUS · LYNCEUS — built {built} from {commit}{run}</div></footer>
</body>
</html>
"""


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--out", type=Path, default=Path("_site"))
    ap.add_argument("--commit", default="")
    ap.add_argument("--run-url", default="")
    ap.add_argument("--eval", type=Path, help="evaluation folder (axes.json, extract.json from tools/eval_*.py)")
    args = ap.parse_args(argv)
    print(build(args.out, args.commit, args.run_url, args.eval))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
