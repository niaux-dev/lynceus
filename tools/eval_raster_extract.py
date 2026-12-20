"""Raster data evaluation (testing only): read hist1d (or, with --kind hist_stacked, stacked
histogram; with --kind markers, points with error bars; with --kind line, lines; with --kind
scatter, point clouds; with --kind profile, profiles) data from PNG
renderings of the test figures and score them against the truth saved with them, in pixels.

Test figures and their truth come from Perdix (pinned in tests/eval/perdix-commit.txt), as
for tools/eval_extract.py. Inputs per figure: the PNG the plotting library wrote itself
("native") and the vector PDF re-rasterised with pdftoppm (poppler-utils) at several
resolutions; the PDF itself is run for reference.

    cargo build --release -p lynceus-cli
    python tools/eval_raster_extract.py --style matplotlib --seeds 1-100 --out eval/raster-extract/ \
        --check tests/eval/raster-extract-thresholds.json

Errors are measured in pixels of the input (log10 for log axes), because a raster pins a value
down to a fraction of a pixel, not to the 1e-4 of the span the vector eval asks for:

- a figure is right when it has the truth's number of bins, every bin edge within EDGE_PX
  and every value within VALUE_PX of the truth;
- coverage: the share of bins whose value lies within 2 x the extracted `read_err` of the
  truth (about 95 % if the reading uncertainty is honest);
- "axes right": both axis limits within 0.5 % of the span (as tools/eval_raster_axes.py);
  data scores are also given for those figures alone, so data errors are not hidden behind
  axis errors.

hist1d: only the stairs modes (step, filled) are scored; points mode is counted, not scored
(reading markers from PNG comes later). hist_stacked: every figure (outlined or flat fills);
each component's cumulative top is scored as a hist1d, and the number of components must match.
markers: every figure (filled or open markers); series are paired with the truth's by the
pairing of least centre distance, each truth point with the nearest point read within 3 px. A
point is right when its centre lies within POINT_PX and each error bar end within VALUE_PX of
the truth (a bar the truth has inside the marker may be missing); a figure is right when every
point is. Points under a legend box are left out on both sides (a legend may hide them). The
share of points read right is reported too and can be checked (`min_points_right`).
line: every figure (with or without markers, any dash); lines are paired with the truth's by
the pairing of least distance; a truth point is right when it lies within VALUE_PX of the
polyline read (the vertices need not be the truth's points), a figure is right when every point
is, the ends lie within VALUE_PX of the first and last points along x, and the number of lines
is right. Points under a legend box are left out; the share of points right can be checked.
profile: every figure, scored as markers: a point per bin at its centre, the bin as x error
bar, the error of the mean as y error bar.
scatter: every figure (any marker, opaque or translucent); series are paired with the truth's
by the pairing of least mean nearest-neighbour distance, and within a pair truth and read
points are matched one to one, closest first. A truth point is right when its match lies
within POINT_PX in x and y; a figure is right when every point is, no extra point is read and
the number of series is right (markers hidden under others make that rare). Points under a
legend box are left out; the share of points right and the extra points are reported.

With --gallery DIR, a few figures read from one input (--gallery-src, pdftoppm@150 by default)
are kept for the site's "Plots from PNG" category: the PNG Lynceus read, the generator's truth
item and Lynceus's extracted item linked to it, both Mneme items (needs the `lynceus` and
`mneme` Python packages). The first clean ones (read right, not flagged; one per drawing mode
and y scale) and the first ones that failed or that the extractor flagged.
"""

from __future__ import annotations

import argparse
import json
import math
import struct
import subprocess
import sys
import tempfile
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def wilson(k: int, n: int, z: float = 1.96) -> list[float]:
    """95 % Wilson interval of a rate (as tools/eval_axes.py, which needs the Python package)."""
    if n == 0:
        return [0.0, 1.0]
    p = k / n
    d = 1 + z * z / n
    c = (p + z * z / (2 * n)) / d
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return [round(max(0.0, c - h), 4), round(min(1.0, c + h), 4)]


CLI = ROOT / "target/release/lynceus"
SCHEMA = "lynceus/eval-raster-extract/1"
EDGE_PX = 1.0
VALUE_PX = 1.5
LIM_OK = 5e-3
KINDS = ("hist1d", "hist_stacked", "markers", "line", "scatter", "profile", "ratio", "band", "twin_y", "hist2d")
# the drawing modes scored per kind (hist1d points mode is not read from PNG yet)
MODES = {"hist1d": ("step", "filled"), "hist_stacked": ("outlined", "flat"), "markers": ("filled", "open"),
         "line": ("plain", "markers"), "scatter": ("filled", "cross"),
         "profile": ("filled", "open"), "ratio": ("plain", "grid"),
         # hatched bands (ROOT) are not read from PNG yet
         "band": ("filled", "edged"),
         "twin_y": ("plain", "coloured"),
         "hist2d": ("linear", "log")}
# markers: a centre is right within POINT_PX (x and y), an error bar end within VALUE_PX
POINT_PX = 1.0


def mode_of(kind: str, choices: dict) -> str | None:
    if kind == "hist_stacked":
        return "outlined" if choices.get("outline") else "flat"
    if kind in ("markers", "profile"):
        return "open" if choices.get("open_markers") else "filled"
    if kind == "line":
        return "markers" if (choices.get("marker") or choices.get("markers")) else "plain"
    if kind == "scatter":
        return "cross" if choices.get("marker") in ("+", "x") else "filled"
    if kind == "ratio":
        return "grid" if choices.get("grid") else "plain"
    if kind == "hist2d":
        return "log" if choices.get("z_scale") == "log" else "linear"
    if kind == "twin_y":
        return "coloured" if choices.get("color_axes") else "plain"
    if kind == "band":
        return "hatched" if choices.get("hatched") else "edged" if choices.get("band_edges") else "filled"
    return choices.get("mode")


def read_truth(bundle: Path, fig: dict, kind: str):
    """The truth data of a figure: JSON for histograms, the CSV table of points for markers
    (as tools/eval_extract.py reads it)."""
    if kind == "ratio":
        # the prediction histogram and the data points (√N errors) of the main panel, the
        # ratio points of the lower panel (as tools/eval_extract.py reads them)
        d = json.loads((bundle / fig["data"]).read_text())
        e = d["edges"]
        cs = [0.5 * (a + b) for a, b in zip(e, e[1:])]
        return {"edges": e, "counts": d["prediction"],
                "data": [{"x": c, "y": n, "yerr": math.sqrt(n)} for c, n in zip(cs, d["data"]) if n > 0],
                "ratio": [{"x": c, "y": r, "yerr": re} for c, n, r, re in zip(cs, d["data"], d["ratio"], d["ratio_err"])
                          if n > 0 and r is not None]}
    if kind == "band":
        # per curve its points and band, the data points (as tools/eval_extract.py reads them)
        import csv

        with open(bundle / fig["data"], newline="") as f:
            rows = list(csv.DictReader(f))
        names = [c[:-3] for c in rows[0] if c.endswith(":lo")]
        out = {"bands": [{"curve": [{"x": float(r["x"]), "y": float(r[n])} for r in rows],
                          "band": [{"x": float(r["x"]), "lo": float(r[f"{n}:lo"]), "hi": float(r[f"{n}:hi"])}
                                   for r in rows]} for n in names], "data": []}
        if "points" in rows[0]:
            out["data"] = [{"x": float(r["x"]), "y": float(r["points"]), "yerr": float(r["points:err"])}
                           for r in rows if r["points"] not in ("", None)]
        return out
    if kind == "twin_y":
        # the series of the left y axis, then the one of the right (second) y axis
        import csv

        with open(bundle / fig["data"], newline="") as f:
            rows = list(csv.DictReader(f))
        return [[{"x": float(r["x"]), "y": float(r[c])} for r in rows if r[c] not in ("", None)]
                for c in ("left", "right")]
    if kind == "scatter":
        d = json.loads((bundle / fig["data"]).read_text())
        names = [k[:-2] for k in d if k.endswith(":x")]
        return [[{"x": x, "y": y} for x, y in zip(d[f"{n}:x"], d[f"{n}:y"])] for n in names]
    if kind == "profile":
        # a point per bin at its centre, the bin as x error, the error of the mean as y error
        import csv

        with open(bundle / fig["data"], newline="") as f:
            rows = list(csv.DictReader(f))
        names = [c[:-5] for c in rows[0] if c.endswith(":mean")]
        return [[{"x": 0.5 * (float(r["x_lo"]) + float(r["x_hi"])), "y": float(r[f"{n}:mean"]),
                  "xerr": 0.5 * (float(r["x_hi"]) - float(r["x_lo"])), "yerr": float(r[f"{n}:err"])}
                 for r in rows if r[f"{n}:mean"] not in ("", None)] for n in names]
    if kind not in ("markers", "line"):
        return json.loads((bundle / fig["data"]).read_text())
    import csv

    def num(v):
        return float(v) if v not in ("", None) else math.nan

    with open(bundle / fig["data"], newline="") as f:
        rows = list(csv.DictReader(f))
    names = [c for c in rows[0] if c not in ("x", "xerr") and ":" not in c]
    out = []
    for n in names:
        pts = []
        for r in rows:
            q = {"x": num(r["x"]), "y": num(r[n])}
            if f"{n}:yerr" in r:
                q["yerr"] = num(r[f"{n}:yerr"])
            if "xerr" in r:
                q["xerr"] = num(r["xerr"])
            if not math.isnan(q["y"]):
                pts.append(q)
        out.append(pts)
    return out


def legend_boxes(pdf: Path) -> list[list[float]]:
    """Boxes (page points, y up) of the legends the vector figure draws, from its layout:
    points under them cannot be seen in a PNG (an opaque legend hides them, a translucent one
    all but hides them)."""
    lay = subprocess.run([str(CLI), "layout", str(pdf)], capture_output=True, text=True)
    scn = subprocess.run([str(CLI), "scene", str(pdf)], capture_output=True, text=True)
    if lay.returncode != 0 or scn.returncode != 0:
        return []
    prims = json.loads(scn.stdout)["primitives"]
    out = []
    for lg in json.loads(lay.stdout).get("legends", []):
        z = lg.get("box_z")
        if z is not None and z < len(prims) and prims[z].get("bbox"):
            out.append(prims[z]["bbox"])
    return out


def under_legend(spec: dict, vec: dict | None, boxes: list):
    """Whether a point (data units) lies under a legend box, placed on the page with the
    vector figure's own panel box; None if there is no legend."""
    if not boxes or not vec:
        return None
    panels = [p for p in vec.get("panels", []) if p.get("bbox")]
    if not panels:
        return None
    bb = panels[0]["bbox"]
    xs, ys = spec["x"]["scale"], spec["y"]["scale"]
    tx, ty = t_of(xs), t_of(ys)
    xl, yl = spec["x"]["lim"], spec["y"]["lim"]

    def page(q):
        u = bb[0] + (tx(q["x"]) - tx(xl[0])) / (tx(xl[1]) - tx(xl[0])) * (bb[2] - bb[0])
        v = bb[1] + (ty(q["y"]) - ty(yl[0])) / (ty(yl[1]) - ty(yl[0])) * (bb[3] - bb[1])
        return u, v

    def hidden(q):
        u, v = page(q)
        return any(b[0] <= u <= b[2] and b[1] <= v <= b[3] for b in boxes)

    return hidden


def score_markers(ext: dict | None, truth: list, spec: dict, px_per_pt: float, hidden=None) -> dict:
    """Every truth series matched to one read series (the pairing with the smallest mean
    distance): the same number of points, every centre within POINT_PX and every error bar
    end within VALUE_PX of the truth. A bar not read is right if its truth end lies inside the
    marker (hidden by it). Points under a legend (`hidden`) are left out on both sides."""
    import itertools

    if hidden:
        truth = [[q for q in t if not hidden(q)] for t in truth]
    r = {"found": False, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": sum(len(t) for t in truth), "flagged": False, "ok": False,
         "series": len(truth), "series_got": 0, "pts": sum(len(t) for t in truth), "pts_ok": 0}
    if not ext:
        return r
    panels = [p for p in ext["panels"] if p["series"] and p["series"][0].get("points")]
    if not panels:
        return r
    p = panels[0]
    r["found"] = True
    r["series_got"] = len(p["series"])
    xs, ys = spec["x"]["scale"], spec["y"]["scale"]
    r["axes_ok"] = (p["x"]["scale"] == xs and p["y"]["scale"] == ys
                    and lim_err(p["x"]["lim"], spec["x"]["lim"], xs) < LIM_OK
                    and lim_err(p["y"]["lim"], spec["y"]["lim"], ys) < LIM_OK)
    if len(p["series"]) != len(truth):
        return r
    bb = p.get("bbox") or [0, 0, 1, 1]
    tx, ty = t_of(xs), t_of(ys)
    xl, yl = spec["x"]["lim"], spec["y"]["lim"]
    x_px = (bb[2] - bb[0]) * px_per_pt / abs(tx(xl[1]) - tx(xl[0]))
    y_px = (bb[3] - bb[1]) * px_per_pt / abs(ty(yl[1]) - ty(yl[0]))

    def dist(t, g):
        if not g:
            return math.inf
        return sum(min(math.hypot((tx(a["x"]) - tx(b["x"])) * x_px, (ty(a["y"]) - ty(b["y"])) * y_px)
                       for b in g) for a in t) / max(len(t), 1)

    got = [[q for q in s["points"] if not (hidden and hidden(q))] for s in p["series"]]
    best = min(itertools.permutations(range(len(got))),
               key=lambda perm: sum(dist(t, got[i]) for t, i in zip(truth, perm)))
    pos_err, bar_err = 0.0, 0.0
    counts_ok = True
    n_ok = 0
    for t, i in zip(truth, best):
        g = got[i]
        if len(g) != len(t):
            counts_ok = False
        size = (p["series"][i].get("style") or {}).get("marker") or ""
        try:
            mw, mh = (float(v) for v in size.split(":")[1].split("x"))
        except (IndexError, ValueError):
            mw = mh = 0.0
        half = {"x": 0.5 * mw * px_per_pt + 1.0, "y": 0.5 * mh * px_per_pt + 1.0}
        free = list(g)
        for a in t:
            # the nearest read point within 3 px
            d = [math.hypot((tx(a["x"]) - tx(b["x"])) * x_px, (ty(a["y"]) - ty(b["y"])) * y_px) for b in free]
            if not d or min(d) > 3.0:
                pos_err = math.inf
                continue
            b = free.pop(d.index(min(d)))
            pe = max(abs(tx(a["x"]) - tx(b["x"])) * x_px, abs(ty(a["y"]) - ty(b["y"])) * y_px)
            be = 0.0
            for ax, tf, scale in (("y", ty, y_px), ("x", tx, x_px)):
                e = a.get(f"{ax}err")
                if e is None or math.isnan(e):
                    continue
                c = a[ax]
                ends = [(tf(c - e) - tf(c)) * scale, (tf(c + e) - tf(c)) * scale]
                ge = b.get(f"{ax}err")
                if ge is None:
                    # not read: right if the bar lies inside the marker
                    fin = [abs(v) for v in ends if math.isfinite(v)]
                    be = max(be, max(0.0, max(fin) - half[ax]) if fin else 0.0)
                    continue
                gc = b[ax]
                gends = [(tf(gc - ge[0]) - tf(gc)) * scale, (tf(gc + ge[1]) - tf(gc)) * scale]
                for w, h in zip(ends, gends):
                    if math.isfinite(w) and math.isfinite(h):
                        # within the marker either way: hidden
                        if abs(w) <= half[ax] and abs(h) <= half[ax]:
                            continue
                        be = max(be, abs(w - h))
                    elif math.isfinite(w) != math.isfinite(h):
                        be = math.inf
            pos_err, bar_err = max(pos_err, pe), max(bar_err, be)
            n_ok += pe <= POINT_PX and be <= VALUE_PX
        if any(q.get("err_partial") for q in g):
            r["flagged"] = True
    r["pts"], r["pts_ok"] = sum(len(t) for t in truth), n_ok
    r["n_got"] = sum(len(g) for g in got)
    if not counts_ok:
        return r
    r["count_ok"] = True
    r["edge_px"] = round(pos_err, 3) if math.isfinite(pos_err) else None
    r["value_px"] = round(bar_err, 3) if math.isfinite(bar_err) else None
    r["ok"] = math.isfinite(pos_err) and math.isfinite(bar_err) and pos_err <= POINT_PX and bar_err <= VALUE_PX
    return r


def score_line(ext: dict | None, truth: list, spec: dict, px_per_pt: float, hidden=None) -> dict:
    """line: series paired with the truth's by the pairing of least distance; every truth
    point inside the axis limits (and not under a legend) must lie within VALUE_PX of the
    polyline read (distance in pixels, log10 on log axes), and the line's ends within VALUE_PX
    of the first and last points along x. The vertices need not be the truth's points (a
    bend too small to see is no vertex)."""
    import itertools

    xs, ys = spec["x"]["scale"], spec["y"]["scale"]
    tx, ty = t_of(xs), t_of(ys)
    xl, yl = spec["x"]["lim"], spec["y"]["lim"]

    def inside(q):
        return (min(xl) <= q["x"] <= max(xl) and min(yl) <= q["y"] <= max(yl)
                and math.isfinite(tx(q["x"])) and math.isfinite(ty(q["y"])))

    truth = [[q for q in t if inside(q) and not (hidden and hidden(q))] for t in truth]
    truth = [t for t in truth if t]
    r = {"found": False, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": sum(len(t) for t in truth), "flagged": False, "ok": False,
         "series": len(truth), "series_got": 0, "pts": sum(len(t) for t in truth), "pts_ok": 0,
         "vertices_ok": 0}
    if not ext:
        return r
    panels = [p for p in ext["panels"] if p["series"] and p["series"][0].get("points")]
    if not panels:
        return r
    p = panels[0]
    # lines only (the frame's own strokes are no series)
    got_s = [s for s in p["series"] if len(s.get("points") or []) >= 2]
    r["found"] = True
    r["series_got"] = len(got_s)
    r["axes_ok"] = (p["x"]["scale"] == xs and p["y"]["scale"] == ys
                    and lim_err(p["x"]["lim"], xl, xs) < LIM_OK and lim_err(p["y"]["lim"], yl, ys) < LIM_OK)
    bb = p.get("bbox") or [0, 0, 1, 1]
    x_px = (bb[2] - bb[0]) * px_per_pt / abs(tx(xl[1]) - tx(xl[0]))
    y_px = (bb[3] - bb[1]) * px_per_pt / abs(ty(yl[1]) - ty(yl[0]))

    def px(q):
        return (tx(q["x"]) * x_px, ty(q["y"]) * y_px)

    def seg_dist(a, b, c):
        (ax, ay), (bx, by), (cx, cy) = a, b, c
        dx, dy = bx - ax, by - ay
        L = dx * dx + dy * dy
        t = 0.0 if L == 0 else max(0.0, min(1.0, ((cx - ax) * dx + (cy - ay) * dy) / L))
        return math.hypot(ax + t * dx - cx, ay + t * dy - cy)

    lines = []
    for s in got_s:
        v = [px(q) for q in sorted(s["points"], key=lambda q: q["x"])
             if q["x"] > 0 or xs != "log"]
        v = [q for q in v if all(map(math.isfinite, q))]
        lines.append(v)

    def dist(t, v):
        if len(v) < 2:
            return math.inf
        return min(seg_dist(v[i], v[i + 1], t) for i in range(len(v) - 1))

    if not lines or len(lines) < len(truth):
        return r
    tpx = [[px(q) for q in t] for t in truth]
    best = min(itertools.permutations(range(len(lines)), len(truth)),
               key=lambda perm: sum(sum(min(dist(q, lines[i]), 50.0) for q in t) / len(t)
                                    for t, i in zip(tpx, perm)))
    worst, end_err, n_ok, n_v = 0.0, 0.0, 0, 0
    for t, i in zip(tpx, best):
        v = lines[i]
        for q in t:
            d = dist(q, v)
            worst = max(worst, d)
            n_ok += d <= VALUE_PX
            n_v += min(math.hypot(q[0] - w[0], q[1] - w[1]) for w in v) <= VALUE_PX
        if v:
            end_err = max(end_err, abs(v[0][0] - t[0][0]), abs(v[-1][0] - t[-1][0]))
    r["pts_ok"], r["vertices_ok"] = n_ok, n_v
    r["n_got"] = sum(len(v) for v in lines)
    r["count_ok"] = len(lines) == len(truth)
    r["edge_px"] = round(end_err, 3) if math.isfinite(end_err) else None
    r["value_px"] = round(worst, 3) if math.isfinite(worst) else None
    r["ok"] = r["count_ok"] and worst <= VALUE_PX and end_err <= VALUE_PX
    return r


def twin_specs(spec: dict) -> list[dict]:
    """twin_y: the spec seen from the left and from the right (second) y axis."""
    return [spec, dict(spec, y=spec["extra"]["y2"])]


def score_twin(ext: dict | None, truth: list, spec: dict, px_per_pt: float, hidden=None) -> dict:
    """twin_y: each truth series scored as a line (score_line) against the series read on its
    own y axis: the left one against the series read on the left axis, the right one against
    those read on the right axis (a series put on the wrong axis is not right)."""
    hid = hidden or [None, None]
    panels = [p for p in (ext or {}).get("panels", []) if p["series"] and p["series"][0].get("points")]
    subs = []
    for side, (t, sp) in enumerate(zip(truth, twin_specs(spec))):
        sub = None
        if panels:
            p = panels[0]
            ser = [s for s in p["series"] if bool(s.get("y2")) == bool(side)]
            y = p["y"] if side == 0 else p.get("y2")
            if ser and y:
                sub = {"panels": [dict(p, y=y, series=ser)]}
        subs.append(score_line(sub, [t], sp, px_per_pt, hid[side]))
    r = {k: sum(x[k] for x in subs) for k in ("covered", "bins", "series", "series_got", "pts", "pts_ok", "vertices_ok")}
    r.update({k: all(x[k] for x in subs) for k in ("count_ok", "axes_ok", "ok")})
    r["found"] = any(x["found"] for x in subs)
    r["flagged"] = False
    r["side_ok"] = [x["ok"] for x in subs]
    r["side_pts"] = [[x["pts_ok"], x["pts"]] for x in subs]
    for k in ("edge_px", "value_px"):
        v = [x[k] for x in subs]
        r[k] = None if None in v else max(v)
    return r


def score_hist2d(ext: dict | None, truth: dict, spec: dict, px_per_pt: float, hidden=None) -> dict:
    """hist2d: per truth bin, the cell read over its middle must have its edges within EDGE_PX
    and the true count inside the colour level read for it, give or take one level (colours
    quantise values; a pixel's colour can fall in the neighbouring level); a bin with no cell
    read must be empty (or below the colour scale's floor)."""
    xe, ye, counts = truth["x_edges"], truth["y_edges"], truth["counts"]
    nx, ny = len(xe) - 1, len(ye) - 1
    r = {"found": False, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": nx * ny, "flagged": False, "ok": False, "pts": nx * ny, "pts_ok": 0,
         "series": 1, "series_got": 0}
    panels = [p for p in (ext or {}).get("panels", []) if p["series"] and p["series"][0].get("cells")]
    if not panels:
        return r
    p = panels[0]
    cells = p["series"][0]["cells"]
    r["found"], r["series_got"] = True, 1
    r["count_ok"] = len(cells) == nx * ny
    xs, ys = spec["x"]["scale"], spec["y"]["scale"]
    tx, ty = t_of(xs), t_of(ys)
    xl, yl = spec["x"]["lim"], spec["y"]["lim"]
    r["axes_ok"] = (p["x"]["scale"] == xs and p["y"]["scale"] == ys
                    and lim_err(p["x"]["lim"], xl, xs) < LIM_OK and lim_err(p["y"]["lim"], yl, ys) < LIM_OK)
    z = p.get("z")
    bb = p.get("bbox") or [0, 0, 1, 1]
    x_px = (bb[2] - bb[0]) * px_per_pt / abs(tx(xl[1]) - tx(xl[0]))
    y_px = (bb[3] - bb[1]) * px_per_pt / abs(ty(yl[1]) - ty(yl[0]))
    zt = t_of(z["scale"]) if z else None
    floor = min(z["lim"]) if z else 0.0
    worst_e, n_ok = 0.0, 0
    for ix in range(nx):
        for iy in range(ny):
            w = counts[ix][iy]
            cx, cy = 0.5 * (tx(xe[ix]) + tx(xe[ix + 1])), 0.5 * (ty(ye[iy]) + ty(ye[iy + 1]))
            c = next((c for c in cells if tx(c["x_lo"]) <= cx <= tx(c["x_hi"]) and ty(c["y_lo"]) <= cy <= ty(c["y_hi"])), None)
            if c is None:
                n_ok += w <= 0 or w < floor
                continue
            e = max(abs(tx(c["x_lo"]) - tx(xe[ix])) * x_px, abs(tx(c["x_hi"]) - tx(xe[ix + 1])) * x_px,
                    abs(ty(c["y_lo"]) - ty(ye[iy])) * y_px, abs(ty(c["y_hi"]) - ty(ye[iy + 1])) * y_px)
            worst_e = max(worst_e, e)
            if c.get("empty"):
                ok_z = w <= 0 or w < floor
            elif zt is None or (z["scale"] == "log" and w <= 0):
                ok_z = False
            else:
                lo, hi = c["z_range"]
                if z["scale"] == "log" and (lo <= 0 or hi <= 0):
                    ok_z = False
                else:
                    step = zt(hi) - zt(lo)
                    ok_z = zt(lo) - step - 1e-9 <= zt(w) <= zt(hi) + step + 1e-9
            n_ok += e <= EDGE_PX and ok_z
    r["pts_ok"] = r["covered"] = n_ok
    r["edge_px"] = round(worst_e, 3)
    r["value_px"] = 0.0
    r["ok"] = n_ok == nx * ny
    return r


def score_scatter(ext: dict | None, truth: list, spec: dict, px_per_pt: float, hidden=None) -> dict:
    """scatter: clouds of points without order. Series paired with the truth's by the pairing
    of least mean nearest-neighbour distance; within a pair, truth and read points are matched
    one to one, closest pairs first, and a truth point is right when its match lies within
    POINT_PX in x and y. A figure is right when the series count is right, every truth point
    is right and no extra point is read. Points outside the axis limits or under a legend
    (`hidden`) are left out on both sides."""
    import itertools

    xs, ys = spec["x"]["scale"], spec["y"]["scale"]
    tx, ty = t_of(xs), t_of(ys)
    xl, yl = spec["x"]["lim"], spec["y"]["lim"]

    def inside(q):
        return (min(xl) <= q["x"] <= max(xl) and min(yl) <= q["y"] <= max(yl)
                and math.isfinite(tx(q["x"])) and math.isfinite(ty(q["y"])))

    truth = [[q for q in t if inside(q) and not (hidden and hidden(q))] for t in truth]
    truth = [t for t in truth if t]
    r = {"found": False, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": sum(len(t) for t in truth), "flagged": False, "ok": False,
         "series": len(truth), "series_got": 0, "pts": sum(len(t) for t in truth), "pts_ok": 0,
         "n_got": 0, "extra": 0}
    if not ext:
        return r
    panels = [p for p in ext["panels"] if p["series"] and p["series"][0].get("points")]
    if not panels:
        return r
    p = panels[0]
    r["found"] = True
    r["axes_ok"] = (p["x"]["scale"] == xs and p["y"]["scale"] == ys
                    and lim_err(p["x"]["lim"], xl, xs) < LIM_OK and lim_err(p["y"]["lim"], yl, ys) < LIM_OK)
    bb = p.get("bbox") or [0, 0, 1, 1]
    x_px = (bb[2] - bb[0]) * px_per_pt / abs(tx(xl[1]) - tx(xl[0]))
    y_px = (bb[3] - bb[1]) * px_per_pt / abs(ty(yl[1]) - ty(yl[0]))

    def px(q):
        return (tx(q["x"]) * x_px, ty(q["y"]) * y_px)

    got = [[px(q) for q in s["points"] if inside(q) and not (hidden and hidden(q))] for s in p["series"]]
    got = [g for g in got if g]
    r["series_got"] = len(got)
    r["n_got"] = sum(len(g) for g in got)
    tpx = [[px(q) for q in t] for t in truth]
    cell = 4.0

    def grid(pts):
        gr = defaultdict(list)
        for i, (u, v) in enumerate(pts):
            gr[(int(u // cell), int(v // cell))].append(i)
        return gr

    def near(gr, pts, q, reach):
        cu, cv = int(q[0] // cell), int(q[1] // cell)
        k = int(reach // cell) + 1
        for du in range(-k, k + 1):
            for dv in range(-k, k + 1):
                for i in gr.get((cu + du, cv + dv), ()):
                    d = max(abs(pts[i][0] - q[0]), abs(pts[i][1] - q[1]))
                    if d <= reach:
                        yield d, i

    def nn_mean(t, g):
        gr = grid(g)
        return sum(min((d for d, _ in near(gr, g, q, 8.0)), default=8.0) for q in t) / len(t)

    def matched(t, g):
        gr = grid(g)
        pairs = sorted((d, a, b) for a, q in enumerate(t) for d, b in near(gr, g, q, POINT_PX))
        used_t, used_g, n, worst = set(), set(), 0, 0.0
        for d, a, b in pairs:
            if a in used_t or b in used_g:
                continue
            used_t.add(a)
            used_g.add(b)
            n += 1
            worst = max(worst, d)
        return n, worst

    if not got or not tpx:
        return r
    k = min(len(got), len(tpx))
    cost = [[nn_mean(t, g) for g in got] for t in tpx]
    best = min(((ti, gi) for ti in itertools.permutations(range(len(tpx)), k)
                for gi in itertools.permutations(range(len(got)), k)),
               key=lambda tg: sum(cost[a][b] for a, b in zip(*tg)))
    n_ok, worst = 0, 0.0
    for a, b in zip(*best):
        n, w = matched(tpx[a], got[b])
        n_ok += n
        worst = max(worst, w)
    r["pts_ok"] = n_ok
    r["extra"] = r["n_got"] - n_ok
    r["count_ok"] = len(got) == len(tpx)
    r["edge_px"] = round(worst, 3)
    r["ok"] = r["count_ok"] and n_ok == r["pts"] and r["n_got"] == r["pts"]
    return r


def score_ratio(ext: dict | None, truth: dict, spec: dict, px_per_pt: float, hidden=None) -> dict:
    """ratio: the main panel's prediction histogram (as hist1d), its data points and the lower
    panel's ratio points (as markers, on the ratio axis); right if all three are right. Points
    right count over both panels."""
    r = {"found": False, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": len(truth["counts"]), "flagged": False, "ok": False, "series": 3,
         "series_got": 0, "pts": len(truth["data"]) + len(truth["ratio"]), "pts_ok": 0}
    if not ext or len(ext.get("panels", [])) < 2:
        return r
    main, low = ext["panels"][0], ext["panels"][1]
    r["found"] = True
    r["series_got"] = len(main["series"]) + len(low["series"])
    hist = [s for s in main["series"] if s.get("bins")]
    pts = [s for s in main["series"] if s.get("points")]
    rpts = [s for s in low["series"] if s.get("points")]
    sb = score_bins(hist[0]["bins"], truth, spec, main, px_per_pt) if hist else dict(r, found=False)
    sd = score_markers({"panels": [dict(main, series=pts[:1])]} if pts else None, [truth["data"]], spec,
                       px_per_pt, hidden)
    rspec = dict(spec, y={"scale": "linear", "lim": spec["extra"]["ratio_axis"]["lim"]})
    sr = score_markers({"panels": [dict(low, series=rpts[:1])]} if rpts else None, [truth["ratio"]], rspec,
                       px_per_pt)
    sub = (sb, sd, sr)
    r["pts_ok"] = sd["pts_ok"] + sr["pts_ok"]
    r["n_got"] = sb.get("n_got", len(truth["counts"]))
    r["axes_ok"] = all(x["axes_ok"] for x in sub)
    r["flagged"] = any(x["flagged"] for x in sub)
    r["count_ok"] = all(x["count_ok"] for x in sub)
    r["covered"] = sb["covered"]
    e = [x["edge_px"] for x in sub]
    v = [x["value_px"] for x in sub]
    r["edge_px"] = None if None in e else max(e)
    r["value_px"] = None if None in v else max(v)
    r["ok"] = all(x["ok"] for x in sub)
    r["hist_ok"], r["data_ok"], r["ratio_ok"] = sb["ok"], sd["ok"], sr["ok"]
    return r


def score_band(ext: dict | None, truth: dict, spec: dict, px_per_pt: float, hidden=None) -> dict:
    """band: every truth band paired with a band read (least mean distance); at every truth x
    inside the axis limits (and not under a legend) both band edges within VALUE_PX of the
    band read there (truth clipped to the axis limits, as drawn), every curve point within
    VALUE_PX of the curve read with it; data points as markers. Right if all are right.
    Points right count band samples (both edges), curve points and data points."""
    import itertools

    xs, ys = spec["x"]["scale"], spec["y"]["scale"]
    tx, ty = t_of(xs), t_of(ys)
    xl, yl = spec["x"]["lim"], spec["y"]["lim"]
    lo_y, hi_y = min(yl), max(yl)

    def inside_x(x):
        return min(xl) <= x <= max(xl) and math.isfinite(tx(x))

    def vis(q):
        return not (hidden and hidden(q))

    bands = truth["bands"]
    n_band = sum(sum(1 for b in t["band"] if inside_x(b["x"]) and vis({"x": b["x"], "y": 0.5 * (b["lo"] + b["hi"])}))
                 for t in bands)
    n_curve = sum(sum(1 for q in t["curve"] if inside_x(q["x"]) and lo_y <= q["y"] <= hi_y and vis(q)) for t in bands)
    r = {"found": False, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": n_band, "flagged": False, "ok": False, "series": len(bands) + bool(truth["data"]),
         "series_got": 0, "pts": n_band + n_curve + len([q for q in truth["data"] if vis(q)]), "pts_ok": 0,
         "band_ok": False, "curve_ok": False, "data_ok": not truth["data"],
         "part_pts": [[0, n_band], [0, n_curve], [0, len([q for q in truth["data"] if vis(q)])]]}
    if not ext or not ext.get("panels"):
        return r
    p = ext["panels"][0]
    got = [s for s in p["series"] if s.get("band")]
    rest = [s for s in p["series"] if not s.get("band") and s.get("points")]
    r["found"] = bool(got)
    r["series_got"] = len(p["series"])
    r["axes_ok"] = (p["x"]["scale"] == xs and p["y"]["scale"] == ys
                    and lim_err(p["x"]["lim"], xl, xs) < LIM_OK and lim_err(p["y"]["lim"], yl, ys) < LIM_OK)
    bb = p.get("bbox") or [0, 0, 1, 1]
    x_px = (bb[2] - bb[0]) * px_per_pt / abs(tx(xl[1]) - tx(xl[0]))
    y_px = (bb[3] - bb[1]) * px_per_pt / abs(ty(yl[1]) - ty(yl[0]))

    def ypx(y):
        y = min(max(y, lo_y), hi_y)
        return ty(y) * y_px

    def at(band, x):
        """lo, hi of a band read, interpolated at x (px); None outside it."""
        v = sorted(((tx(b["x"]) * x_px, ypx(b["lo"]), ypx(b["hi"])) for b in band
                    if math.isfinite(tx(b["x"]))), key=lambda t: t[0])
        u = tx(x) * x_px
        for a, c in zip(v, v[1:]):
            if a[0] - 0.5 <= u <= c[0] + 0.5:
                f = 0.0 if c[0] == a[0] else min(max((u - a[0]) / (c[0] - a[0]), 0.0), 1.0)
                return a[1] + f * (c[1] - a[1]), a[2] + f * (c[2] - a[2])
        return None

    def band_errs(t, s):
        errs = []
        for b in t["band"]:
            if not inside_x(b["x"]) or not vis({"x": b["x"], "y": 0.5 * (b["lo"] + b["hi"])}):
                continue
            g = at(s["band"], b["x"])
            if g is None:
                errs.append(math.inf)
                continue
            lo, hi = sorted(g)
            want = sorted((ypx(b["lo"]), ypx(b["hi"])))
            errs.append(max(abs(lo - want[0]), abs(hi - want[1])))
        return errs

    def seg_dist(a, b, c):
        (ax, ay), (bx, by), (cx, cy) = a, b, c
        dx, dy = bx - ax, by - ay
        L = dx * dx + dy * dy
        f = 0.0 if L == 0 else max(0.0, min(1.0, ((cx - ax) * dx + (cy - ay) * dy) / L))
        return math.hypot(ax + f * dx - cx, ay + f * dy - cy)

    def curve_errs(t, s):
        v = [(tx(q["x"]) * x_px, ty(q["y"]) * y_px) for q in sorted(s.get("points") or [], key=lambda q: q["x"])]
        v = [q for q in v if all(map(math.isfinite, q))]
        errs = []
        for q in t["curve"]:
            if not (inside_x(q["x"]) and lo_y <= q["y"] <= hi_y and vis(q)):
                continue
            c = (tx(q["x"]) * x_px, ty(q["y"]) * y_px)
            errs.append(min((seg_dist(v[i], v[i + 1], c) for i in range(len(v) - 1)), default=math.inf))
        return errs

    if len(got) < len(bands):
        return r
    best = min(itertools.permutations(range(len(got)), len(bands)),
               key=lambda perm: sum(sum(min(e, 50.0) for e in band_errs(t, got[i])) for t, i in zip(bands, perm)))
    be, ce = [], []
    for t, i in zip(bands, best):
        be += band_errs(t, got[i])
        ce += curve_errs(t, got[i])
    sd = score_markers({"panels": [dict(p, series=rest[:1])]} if rest else None, [truth["data"]], spec,
                       px_per_pt, hidden) if truth["data"] else None
    r["count_ok"] = len(got) == len(bands) and (sd is None or sd["count_ok"])
    r["band_ok"] = all(e <= VALUE_PX for e in be)
    r["curve_ok"] = bool(ce) and all(e <= VALUE_PX for e in ce) or not ce
    r["data_ok"] = sd["ok"] if sd else True
    r["covered"] = sum(e <= VALUE_PX for e in be)
    r["pts_ok"] = r["covered"] + sum(e <= VALUE_PX for e in ce) + (sd["pts_ok"] if sd else 0)
    r["part_pts"] = [[r["covered"], n_band], [sum(e <= VALUE_PX for e in ce), n_curve],
                     [sd["pts_ok"] if sd else 0, sd["pts"] if sd else 0]]
    worst = max(be + ce, default=0.0)
    r["value_px"] = round(worst, 3) if math.isfinite(worst) else None
    r["edge_px"] = 0.0
    r["ok"] = r["count_ok"] and r["band_ok"] and r["curve_ok"] and r["data_ok"]
    return r


def out_name(kind: str, style: str) -> str:
    return f"raster-extract-{style}" if kind == "hist1d" else f"raster-extract-{kind}-{style}"


def png_width(path: Path) -> int:
    with open(path, "rb") as f:
        head = f.read(24)
    return struct.unpack(">I", head[16:20])[0]


def extract(fig: Path, kind: str = "hist1d") -> dict | None:
    out = subprocess.run([str(CLI), "extract", "--kind", kind, str(fig)], capture_output=True, text=True)
    if out.returncode != 0 or not out.stdout:
        return None
    return json.loads(out.stdout)


def t_of(scale: str):
    return (lambda v: math.log10(v) if v > 0 else math.nan) if scale == "log" else (lambda v: v)


def lim_err(got, want, scale) -> float:
    t = t_of(scale)
    span = abs(t(want[1]) - t(want[0])) or 1.0
    e = max(abs(t(got[0]) - t(want[0])), abs(t(got[1]) - t(want[1]))) / span
    return e if math.isfinite(e) else 1.0


def stacked(series: list) -> list[list[dict]]:
    """Per component (bottom first), its bins with the cumulative value as "value" (and the
    component's own reading uncertainty): a stack is read and drawn as cumulative outlines."""
    out, below = [], None
    for s in series:
        bins = [dict(b) for b in s["bins"]]
        if below is not None and len(below) == len(bins):
            for b, u in zip(bins, below):
                b["value"] = b["value"] + u
        below = [b["value"] for b in bins]
        out.append(bins)
    return out


def score(ext: dict | None, truth: dict, spec: dict, px_per_pt: float, kind: str = "hist1d",
          hidden=None) -> dict:
    """hist1d: one series against truth edges/counts. hist_stacked: every component's
    cumulative outline against the truth's (components bottom first), same tolerances."""
    if kind in ("markers", "profile"):
        return score_markers(ext, truth, spec, px_per_pt, hidden)
    if kind == "line":
        return score_line(ext, truth, spec, px_per_pt, hidden)
    if kind == "scatter":
        return score_scatter(ext, truth, spec, px_per_pt, hidden)
    if kind == "ratio":
        return score_ratio(ext, truth, spec, px_per_pt, hidden)
    if kind == "band":
        return score_band(ext, truth, spec, px_per_pt, hidden)
    if kind == "twin_y":
        return score_twin(ext, truth, spec, px_per_pt, hidden)
    if kind == "hist2d":
        return score_hist2d(ext, truth, spec, px_per_pt, hidden)
    r = {"found": False, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": 0, "flagged": False, "ok": False}
    if not ext:
        return r
    panels = [p for p in ext["panels"] if p["series"] and p["series"][0].get("bins")]
    if not panels:
        return r
    p = panels[0]
    if kind == "hist_stacked":
        comps = list(truth["components"].values())
        r["series"], r["series_got"] = len(comps), len(p["series"])
        if len(p["series"]) != len(comps):
            r["found"] = True
            r["bins"] = len(comps[0]) * len(comps)
            return r
        cum, acc = [], [0] * len(comps[0])
        for c in comps:
            acc = [a + v for a, v in zip(acc, c)]
            cum.append(acc)
        got = stacked(p["series"])
        if any(len(g) != len(cum[0]) for g in got):
            r["found"] = True
            r["bins"] = len(cum[0]) * len(cum)
            r["n_got"] = len(got[0])
            return r
        sub = [score_bins(g, {"edges": truth["edges"], "counts": c}, spec, p, px_per_pt) for g, c in zip(got, cum)]
        r.update({"found": True, "count_ok": True, "axes_ok": sub[0]["axes_ok"],
                  "flagged": any(x["flagged"] for x in sub), "bins": sum(x["bins"] for x in sub),
                  "covered": sum(x["covered"] for x in sub)})
        e = [x["edge_px"] for x in sub]
        v = [x["value_px"] for x in sub]
        r["edge_px"] = None if None in e else max(e)
        r["value_px"] = None if None in v else max(v)
        r["ok"] = all(x["ok"] for x in sub)
        return r
    return score_bins(p["series"][0]["bins"], truth, spec, p, px_per_pt)


def score_bins(bins: list, truth: dict, spec: dict, p: dict, px_per_pt: float) -> dict:
    r = {"found": True, "count_ok": False, "axes_ok": False, "edge_px": None, "value_px": None,
         "covered": 0, "bins": 0, "flagged": False, "ok": False}
    r["flagged"] = any(b.get("approx") for b in bins)
    xs, ys = spec["x"]["scale"], spec["y"]["scale"]
    r["axes_ok"] = (p["x"]["scale"] == xs and p["y"]["scale"] == ys
                    and lim_err(p["x"]["lim"], spec["x"]["lim"], xs) < LIM_OK
                    and lim_err(p["y"]["lim"], spec["y"]["lim"], ys) < LIM_OK)
    edges, counts = truth["edges"], truth["counts"]
    r["bins"] = len(counts)
    if len(bins) != len(counts):
        r["n_got"] = len(bins)
        return r
    r["count_ok"] = True
    bb = p.get("bbox") or [0, 0, 1, 1]
    w_px = (bb[2] - bb[0]) * px_per_pt
    h_px = (bb[3] - bb[1]) * px_per_pt
    tx, ty = t_of(xs), t_of(ys)
    xl, yl = spec["x"]["lim"], spec["y"]["lim"]
    x_px = w_px / abs(tx(xl[1]) - tx(xl[0]))
    y_px = h_px / abs(ty(yl[1]) - ty(yl[0]))
    got_edges = [bins[0]["lo"]] + [b["hi"] for b in bins]
    e_err = max(abs(tx(a) - tx(b)) for a, b in zip(got_edges, edges)) * x_px
    v_err, covered = 0.0, 0
    for b, c in zip(bins, counts):
        v = b["value"]
        if c <= 0 or v <= 0:
            if ys == "log":
                d = 0.0 if (c <= 0 and v <= 0) else math.inf
            else:
                d = abs(v - c) * y_px
        else:
            d = abs(ty(v) - ty(c)) * y_px
        v_err = max(v_err, d)
        re = (b.get("read_err") or {}).get("value")
        if re is not None and abs(v - c) <= 2 * re + 1e-12:
            covered += 1
    r["edge_px"] = round(e_err, 3) if math.isfinite(e_err) else None
    r["value_px"] = round(v_err, 3) if math.isfinite(v_err) else None
    r["covered"] = covered
    r["ok"] = math.isfinite(e_err) and math.isfinite(v_err) and e_err <= EDGE_PX and v_err <= VALUE_PX
    return r


def export_example(bundle: Path, png: Path, kind: str, result: dict, out: Path) -> None:
    """Keep one figure read from PNG for the site: the PNG, the truth item and the extracted
    item linked to it ("compared_with"), and the score (result.json)."""
    import shutil

    import lynceus
    import mneme

    truth = json.loads((bundle / "truth.json").read_text())
    fig = truth["figure"]
    d = out / kind / f"{truth['seed']:06d}"
    d.mkdir(parents=True, exist_ok=True)
    shutil.copy(png, d / "source.png")
    t_items = sorted((bundle / "mneme").glob(f"{fig['id']}.mneme.*"))
    t_id = None
    if t_items:
        t = mneme.read(t_items[0])
        mneme.write(t, d / "truth.mneme.json")
        t_id = t.id
    try:
        lynceus.extract_item(d / "source.png", kind, confidentiality="open", out=d / "extracted.mneme.json")
    except ValueError:
        t_id = None
    if t_id and (d / "extracted.mneme.json").is_file():
        x = mneme.read(d / "extracted.mneme.json").link("compared_with", t_id, by="lynceus-eval")
        mneme.write(x, d / "extracted.mneme.json")
    axes = [f"{k} log" for k in ("x", "y") if result.get(f"{k}scale") == "log"] + [result["mode"]]
    (d / "result.json").write_text(json.dumps({
        **{k: result.get(k) for k in ("seed", "src", "ok", "flagged", "found", "count_ok", "axes_ok",
                                      "bins", "n_got", "edge_px", "value_px", "series", "series_got",
                                      "pts", "pts_ok")},
        "extractor": {"markers": "markers/errorbar", "line": "line/polyline",
                      "scatter": "scatter/markers", "profile": "profile/errorbar",
                      "ratio": "ratio/panels", "band": "band/fill", "twin_y": "twin_y/lines",
                      "hist2d": "hist2d/cells"}.get(kind, f"{kind}/stairs"),
        "edge_tol_px": POINT_PX if kind in ("markers", "scatter", "profile") else EDGE_PX, "value_tol_px": VALUE_PX,
        "axes": axes}) + "\n")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--kind", default="hist1d", choices=KINDS)
    ap.add_argument("--style", default="matplotlib", help="matplotlib or root (root needs PyROOT)")
    ap.add_argument("--seeds", default="1-100", help="range a-b")
    ap.add_argument("--dpi", default="72,100,150,300")
    ap.add_argument("--out", type=Path)
    ap.add_argument("--check", type=Path, help="thresholds JSON: exit 1 below them")
    ap.add_argument("--bundles", type=Path, help="read generated bundles from here instead of generating")
    ap.add_argument("--gallery", type=Path, help="keep a few figures read from PNG here, for the site")
    ap.add_argument("--gallery-src", default="pdftoppm@150", help="the input the gallery shows")
    ap.add_argument("--gallery-n", type=int, default=3, help="clean figures (one per mode and y scale)")
    ap.add_argument("--gallery-failed", type=int, default=2, help="figures failed or flagged")
    args = ap.parse_args(argv)
    dpis = [int(d) for d in args.dpi.split(",") if d]
    a, b = (int(x) for x in args.seeds.split("-"))
    rows = []
    skipped = defaultdict(int)
    shown, n_clean, n_bad = set(), 0, 0
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        for seed in range(a, b + 1):
            if args.bundles:
                bundle = args.bundles / f"plot_{args.kind}_{seed:06d}"
            else:
                from perdix.items import generate_plot
                bundle = generate_plot(seed, args.kind, tmp, style=args.style)
            truth_doc = json.loads((bundle / "truth.json").read_text())
            fig = truth_doc["figure"]
            mode = mode_of(args.kind, fig["style_choices"])
            if mode not in MODES[args.kind]:
                skipped[mode] += 1
                continue
            spec = json.loads((bundle / fig["spec"]).read_text())
            truth = read_truth(bundle, fig, args.kind)
            pdf = bundle / fig["files"]["vector"]
            inputs = [("vector", pdf), ("native", bundle / fig["files"]["raster"])]
            for d in dpis:
                stem = tmp / f"{seed}-{d}"
                subprocess.run(["pdftoppm", "-r", str(d), "-png", "-singlefile", str(pdf), str(stem)], check=True)
                inputs.append((f"pdftoppm@{d}", Path(f"{stem}.png")))
            boxes = legend_boxes(pdf) if args.kind in ("markers", "line", "scatter", "profile", "ratio", "band", "twin_y") else []
            hidden = None
            for src, path in inputs:
                ext = extract(path, args.kind)
                if args.kind in ("markers", "line", "scatter", "profile", "ratio", "band", "twin_y") and src == "vector":
                    hidden = ([under_legend(sp, ext, boxes) for sp in twin_specs(spec)]
                              if args.kind == "twin_y" else under_legend(spec, ext, boxes))
                if src == "vector":
                    ppt = 1.0
                else:
                    ppt = png_width(path) / ext["page_size"][0] if ext else 1.0
                # points under a legend are not scored from PNG (the vector figure scores all)
                r = score(ext, truth, spec, ppt, args.kind, None if src == "vector" else hidden)
                row = {"seed": seed, "mode": mode, "yscale": spec["y"]["scale"],
                       "xscale": spec["x"]["scale"], "src": src, **r}
                rows.append(row)
                if args.gallery and src == args.gallery_src:
                    if r["ok"] and not r["flagged"]:
                        key = (mode, row["yscale"])
                        if n_clean < args.gallery_n and key not in shown:
                            shown.add(key)
                            n_clean += 1
                            export_example(bundle, path, args.kind, row, args.gallery)
                    elif n_bad < args.gallery_failed:
                        n_bad += 1
                        export_example(bundle, path, args.kind, row, args.gallery)
    agg = defaultdict(list)
    for r in rows:
        agg[r["src"]].append(r)
    order = ["vector", "native"] + [f"pdftoppm@{d}" for d in dpis]
    summary = {}
    lines = [f"{args.kind} from PNG, {args.style}, seeds {a}-{b} (modes {', '.join(MODES[args.kind])}; others not scored: "
             f"{sum(skipped.values())} figures)", "",
             "| input | figures | right | right, axes right | bins found | median / p95 value err (px) | read_err coverage (2σ) | flagged |",
             "|---|---|---|---|---|---|---|---|"]
    for src in order:
        rs = agg.get(src, [])
        if not rs:
            continue
        n = len(rs)
        ok = sum(r["ok"] for r in rs)
        ax = [r for r in rs if r["axes_ok"]]
        ok_ax = sum(r["ok"] for r in ax)
        cnt = sum(r["count_ok"] for r in rs)
        errs = sorted(r["value_px"] for r in rs if r["value_px"] is not None)
        med = errs[len(errs) // 2] if errs else math.nan
        p95 = errs[min(len(errs) - 1, int(0.95 * len(errs)))] if errs else math.nan
        nb = sum(r["bins"] for r in rs if r["count_ok"])
        cov = sum(r["covered"] for r in rs if r["count_ok"]) / nb if nb else math.nan
        flagged = sum(r["flagged"] for r in rs)
        lo, hi = wilson(ok, n)
        pts = sum(r.get("pts", 0) for r in rs)
        pts_ok = sum(r.get("pts_ok", 0) for r in rs)
        summary[src] = {"n": n, "right": ok, "rate": round(ok / n, 4), "wilson": [lo, hi],
                        "points": pts, "points_right": pts_ok,
                        "extra": sum(r.get("extra", 0) for r in rs),
                        "points_rate": round(pts_ok / pts, 4) if pts else None,
                        "axes_right": len(ax), "right_given_axes": ok_ax, "bins_found": cnt,
                        "value_px_median": med, "value_px_p95": p95,
                        "coverage_2sigma": None if math.isnan(cov) else round(cov, 4), "flagged": flagged}
        cov_s = "-" if src == "vector" or math.isnan(cov) else f"{cov:.0%}"
        lines.append(f"| {src} | {n} | {ok} ({ok / n:.0%}) | {ok_ax}/{len(ax)} | {cnt} | "
                     f"{med:.2f} / {p95:.2f} | {cov_s} | {flagged} |")
    if args.kind == "line":
        lines += ["", "Points right (truth point within %.1f px of the line read), all figures:" % VALUE_PX, ""]
        lines += [f"- {src}: {s['points_right']} of {s['points']} ({s['points_right'] / max(s['points'], 1):.0%})"
                  for src, s in summary.items()]
    if args.kind == "hist2d":
        lines += ["", "Cells right (edges within %.1f px, count within the colour level read, give or take one level), all figures:" % EDGE_PX, ""]
        lines += [f"- {src}: {s['points_right']} of {s['points']} ({s['points_right'] / max(s['points'], 1):.0%})"
                  for src, s in summary.items()]
    if args.kind == "twin_y":
        lines += ["", "Series right (left axis / right axis) and points right (within %.1f px of the line read on its own axis), all figures:" % VALUE_PX, ""]
        for src in order:
            rs = agg.get(src, [])
            if rs:
                lines.append(f"- {src}: " + " / ".join(f"{sum(r['side_ok'][k] for r in rs)}" for k in range(2))
                             + f" of {len(rs)}; points " + " / ".join(
                                 f"{sum(r['side_pts'][k][0] for r in rs)} of {sum(r['side_pts'][k][1] for r in rs)}" for k in range(2))
                             + f" ({sum(r['pts_ok'] for r in rs) / max(sum(r['pts'] for r in rs), 1):.0%})")
    if args.kind == "scatter":
        lines += ["", "Points right (matched one to one, within %.1f px in x and y), and extra points read, all figures:" % POINT_PX, ""]
        lines += [f"- {src}: {s['points_right']} of {s['points']} ({s['points_right'] / max(s['points'], 1):.0%}), "
                  f"{s['extra']} extra" for src, s in summary.items()]
    if args.kind == "ratio":
        lines += ["", "Parts right (prediction histogram / data points / ratio points), all figures:", ""]
        for src in order:
            rs = agg.get(src, [])
            if rs:
                lines.append(f"- {src}: " + " / ".join(f"{sum(r.get(k, False) for r in rs)}" for k in
                                                       ("hist_ok", "data_ok", "ratio_ok")) + f" of {len(rs)}")
    if args.kind == "band":
        lines += ["", "Parts right (bands / curves / data points), all figures:", ""]
        for src in order:
            rs = agg.get(src, [])
            if rs:
                lines.append(f"- {src}: " + " / ".join(f"{sum(r.get(k, False) for r in rs)}" for k in
                                                       ("band_ok", "curve_ok", "data_ok")) + f" of {len(rs)}; points "
                             + " / ".join(f"{sum(r['part_pts'][k][0] for r in rs)} of {sum(r['part_pts'][k][1] for r in rs)}"
                                          for k in range(3)))
        lines += ["", "Points right (band samples with both edges, curve points within %.1f px; data points as markers), all figures:" % VALUE_PX, ""]
        lines += [f"- {src}: {s['points_right']} of {s['points']} ({s['points_right'] / max(s['points'], 1):.0%})"
                  for src, s in summary.items()]
    if args.kind in ("markers", "profile", "ratio"):
        lines += ["", "Points right (centre within %.1f px, bar ends within %.1f px), all figures:" % (POINT_PX, VALUE_PX), ""]
        lines += [f"- {src}: {s['points_right']} of {s['points']} ({s['points_right'] / max(s['points'], 1):.0%})"
                  for src, s in summary.items()]
    md = "\n".join(lines) + "\n"
    print(md)
    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / f"{out_name(args.kind, args.style)}.json").write_text(json.dumps(
            {"schema": SCHEMA, "kind": args.kind, "style": args.style, "seeds": [a, b], "edge_px": EDGE_PX, "value_px": VALUE_PX, "point_px": POINT_PX,
             "skipped_modes": dict(skipped), "summary": summary, "rows": rows}, indent=1) + "\n")
        (args.out / f"{out_name(args.kind, args.style)}.md").write_text(md)
    if args.check:
        th = json.loads(args.check.read_text())
        want = th.get("min_right", {}).get(args.style, {})
        bad = [f"{src}: {s['rate']:.2f} < {want[src]}" for src, s in summary.items()
               if src in want and s["rate"] < want[src]]
        # markers: also the share of points read right, over all figures
        want_pts = th.get("min_points_right", {}).get(args.style, {})
        bad += [f"{src} points: {s['points_rate']:.2f} < {want_pts[src]}" for src, s in summary.items()
                if src in want_pts and s["points_rate"] < want_pts[src]]
        for x in bad:
            print("BELOW THRESHOLD:", x, file=sys.stderr)
        if bad:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
