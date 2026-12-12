"""Extraction evaluation (testing only): how well each Lynceus extractor recovers the data of
the test figures, per plot kind, against the truth saved with them.

Test figures and their truth come from Perdix (pinned in tests/eval/perdix-commit.txt):

    pip install "perdix @ git+https://github.com/niaux-dev/perdix@$(cat tests/eval/perdix-commit.txt)"
    python tools/eval_extract.py --kinds line --seeds 1-20 --out eval/

Per figure it runs `lynceus.extract(figure, kind)` and compares with the truth table:
every truth series must be found under its legend label, with the right number of points,
and every point within TOL of the truth (error relative to the axis span, in log10 for log
axes; error bars likewise). Writes eval/extract.json (schema lynceus/eval-extract/1) and
prints a Markdown table.

Truth readers (one per data layout of the truth tables) live in TRUTH below.
"""

from __future__ import annotations

import argparse
import csv
import json
import math
import os
import sys
import tempfile
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from eval_axes import wilson  # noqa: E402

import lynceus  # noqa: E402

SCHEMA = "lynceus/eval-extract/1"
TOL = 1e-4  # values count as right within 1e-4 of the axis span


# ---------------------------------------------------------------- truth readers

def _num(v: str) -> float:
    try:
        return float(v)
    except ValueError:
        return math.nan


def columns_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """Table with an x column (and an optional shared "xerr" column) and one column per series
    ("<name>:yerr" for its error bars)."""
    with open(bundle / truth["figure"]["data"], newline="") as f:
        rows = list(csv.DictReader(f))
    names = [c for c in rows[0] if c not in ("x", "xerr") and ":" not in c]
    out = []
    for n in names:
        pts = []
        for r in rows:
            p = {"x": _num(r["x"]), "y": _num(r[n])}
            if f"{n}:yerr" in r:
                e = _num(r[f"{n}:yerr"])
                p["yerr"] = [e, e]
            if "xerr" in r:
                e = _num(r["xerr"])
                p["xerr"] = [e, e]
            if not math.isnan(p["y"]):
                pts.append(p)
        out.append({"name": n, "points": pts})
    return out


def hist_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with bin `edges` and `counts` of one histogram, labelled if a legend is drawn."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    named = truth["figure"]["style_choices"].get("legend", True)
    return [{"name": spec["series"][0]["name"] if named else None, "edges": d["edges"], "counts": d["counts"]}]


def groups_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with per group arrays "<name>:x" and "<name>:y"; the points have no order."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    return [{"name": s["name"], "unordered": True,
             "points": [{"x": x, "y": y} for x, y in zip(d[f"{s['name']}:x"], d[f"{s['name']}:y"])]}
            for s in spec["series"]]


def stacked_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with bin `edges` and `components` {name: counts}, bottom of the stack first; each
    component's own counts (not the cumulative sums the drawing shows). Values are compared
    as drawn: the cumulative sum up to each component (`stacked`), so a small component on
    top of large ones is held to the precision of the drawing, not to its own size."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    return [{"name": n, "edges": d["edges"], "counts": c, "stacked": True} for n, c in d["components"].items()]


def band_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """Table with x, per curve "<name>", "<name>:lo", "<name>:hi", optional "points" and
    "points:err". A curve and its band form one series, under the band's legend label."""
    with open(bundle / truth["figure"]["data"], newline="") as f:
        rows = list(csv.DictReader(f))
    label = spec["extra"]["band_label"]
    out = []
    for s in spec["series"]:
        n = s["name"]
        out.append({"name": f"{n} ({label})",
                    "points": [{"x": _num(r["x"]), "y": _num(r[n])} for r in rows],
                    "band": [{"x": _num(r["x"]), "lo": _num(r[f"{n}:lo"]), "hi": _num(r[f"{n}:hi"])} for r in rows]})
    if spec["extra"].get("points_name"):
        out.append({"name": spec["extra"]["points_name"],
                    "points": [{"x": _num(r["x"]), "y": _num(r["points"]),
                                "yerr": [_num(r["points:err"])] * 2} for r in rows]})
    return out


def profile_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """Table with bins x_lo, x_hi and per sample "<name>:mean", "<name>:err": a point per bin
    at its centre, the bin as x error, the error of the mean as y error."""
    with open(bundle / truth["figure"]["data"], newline="") as f:
        rows = list(csv.DictReader(f))
    out = []
    for s in spec["series"]:
        n = s["name"]
        pts = []
        for r in rows:
            lo, hi = _num(r["x_lo"]), _num(r["x_hi"])
            e = _num(r[f"{n}:err"])
            pts.append({"x": 0.5 * (lo + hi), "y": _num(r[f"{n}:mean"]), "xerr": [0.5 * (hi - lo)] * 2,
                        "yerr": [e, e]})
        out.append({"name": n, "points": pts})
    return out


def ratio_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with `edges`, `data`, `prediction`, `ratio`, `ratio_err`: the prediction histogram
    and the data points (bins with data, √N errors) in the main panel, the ratio points (bins
    with data and a ratio) in the lower panel, which has no legend entry and its own y axis."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    ex, e = spec["extra"], d["edges"]
    centres = [0.5 * (a + b) for a, b in zip(e, e[1:])]
    data = [{"x": c, "y": n, "yerr": [math.sqrt(n)] * 2} for c, n in zip(centres, d["data"]) if n > 0]
    ratio = [{"x": c, "y": r, "yerr": [re, re]} for c, n, r, re in zip(centres, d["data"], d["ratio"], d["ratio_err"])
             if n > 0 and r is not None]
    return [{"name": ex["prediction_name"], "edges": e, "counts": d["prediction"]},
            {"name": ex["data_name"], "points": data},
            {"name": None, "points": ratio, "y_axis": {"scale": "linear", "lim": ex["ratio_axis"]["lim"]}}]


def bar_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with `categories` and `groups` {name: values}: a bar per category and group, each
    group's own values (stacked bars: not the running sums the drawing shows)."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    return [{"name": g, "bars": dict(zip(d["categories"], v))} for g, v in d["groups"].items()]


def twin_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """Table with x, "left", "right": a line on the left y axis and one on the right (second)
    y axis, named by their quantities (the legend labels, when a legend is drawn)."""
    with open(bundle / truth["figure"]["data"], newline="") as f:
        rows = list(csv.DictReader(f))
    y2 = spec["extra"]["y2"]
    return [{"name": spec["y"]["quantity"]["name"], "y2": False,
             "points": [{"x": _num(r["x"]), "y": _num(r["left"])} for r in rows]},
            {"name": y2["quantity"]["name"], "y2": True, "y_axis": y2,
             "points": [{"x": _num(r["x"]), "y": _num(r["right"])} for r in rows]}]


def multipanel_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with a shared `x` and `panels` [{label, series {name: y}}]: the same line series in
    every panel, each panel with its own y axis (in the spec's extra.panels)."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    out = []
    for i, (p, ps) in enumerate(zip(d["panels"], spec["extra"]["panels"])):
        for n, ys in p["series"].items():
            out.append({"name": n, "panel": i, "y_axis": ps["y"],
                        "points": [{"x": x, "y": y} for x, y in zip(d["x"], ys)]})
    return out


def hist2d_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with x_edges, y_edges and counts[ix][iy]: one grid of cells, the colour scale in
    the spec's extra (z_label, z_scale)."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    return [{"name": spec["series"][0]["name"], "cells": d}]


def matrix_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with labels and values[row][col] (rounded to the printed decimals): one value per
    (row label, column label), rows on the y axis and columns on the x axis."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    labels = d["labels"]
    return [{"name": spec["series"][0]["name"], "matrix": {
        (r, c): v for r, row in zip(labels, d["values"]) for c, v in zip(labels, row)},
        "span": abs(spec["extra"]["vrange"][1] - spec["extra"]["vrange"][0])}]


def pie_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with labels and values: a pie shows each value's share of the total, so the
    truth is the shares."""
    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    total = sum(d["values"])
    return [{"name": spec["series"][0]["name"], "wedges": {
        lab: v / total for lab, v in zip(d["labels"], d["values"])}}]


def contour_truth(bundle: Path, truth: dict, spec: dict) -> list[dict]:
    """JSON with the grid x, y, z[ix][iy], levels, level_names and best_fit: the lines of each
    level (contourpy on the grid: linear between grid points, as plotting libraries draw them)
    and the best-fit point. The grid itself is not drawn, so the lines are the truth."""
    import contourpy
    import numpy as np

    d = json.loads((bundle / truth["figure"]["data"]).read_text())
    gen = contourpy.contour_generator(np.asarray(d["x"]), np.asarray(d["y"]), np.asarray(d["z"]).T)
    out = [{"name": nm, "contour": [np.asarray(ln) for ln in gen.lines(lv) if len(ln) >= 2]}
           for lv, nm in zip(d["levels"], d["level_names"])]
    bx, by = d["best_fit"]
    return out + [{"name": "best fit", "points": [{"x": bx, "y": by}]}]


TRUTH = {
    "line": columns_truth,
    "markers": columns_truth,
    "hist1d": hist_truth,
    "scatter": groups_truth,
    "hist_stacked": stacked_truth,
    "band": band_truth,
    "profile": profile_truth,
    "ratio": ratio_truth,
    "bar": bar_truth,
    "twin_y": twin_truth,
    "multipanel": multipanel_truth,
    "hist2d": hist2d_truth,
    "matrix": matrix_truth,
    "pie": pie_truth,
    "contour": contour_truth,
}


# ---------------------------------------------------------------- comparison

def _t(scale: str):
    return (lambda v: math.log10(v) if v > 0 else math.nan) if scale == "log" else (lambda v: v)


def _clamp(v: float, lim: list[float]) -> float:
    lo, hi = min(lim), max(lim)
    return min(max(v, lo), hi) if math.isfinite(v) else v


def _err(got: float, want: float, scale: str, lim: list[float]) -> float:
    # what lies outside the axis range is not in view (on a log axis, not even drawable at
    # or below 0): only "beyond this edge" can be read there
    if scale == "log":
        lo = min(lim)
        got, want = (lo if v <= 0 else v for v in (got, want))
    got, want = _clamp(got, lim), _clamp(want, lim)
    t = _t(scale)
    span = abs(t(lim[1]) - t(lim[0])) or 1.0
    e = abs(t(got) - t(want)) / span
    return e if math.isfinite(e) else 1.0


def _count_err(got: float, want: float, axis: dict) -> float:
    """Error of a bin content; on a log axis an empty bin must read exactly 0."""
    if axis["scale"] == "log" and (got <= 0 or want <= 0):
        # nothing drawn on a log axis reads 0: right if the truth is 0 or below the axis
        w_hidden = want <= 0 or want < min(axis["lim"])
        g_hidden = got <= 0 or got < min(axis["lim"])
        return 0.0 if w_hidden and g_hidden else 1.0
    return _err(got, want, axis["scale"], axis["lim"])


def cloud_err(want: list[dict], have: list[dict], xs: dict, ys: dict) -> float:
    """Largest error of a one-to-one matching of two point sets without order: each truth
    point takes the nearest free extracted point (axis-span units), searched on a grid."""
    tx, ty = _t(xs["scale"]), _t(ys["scale"])
    sx = abs(tx(xs["lim"][1]) - tx(xs["lim"][0])) or 1.0
    sy = abs(ty(ys["lim"][1]) - ty(ys["lim"][0])) or 1.0
    cell = 10 * TOL
    norm = lambda p: (tx(p["x"]) / sx, ty(p["y"]) / sy)  # noqa: E731
    grid: dict[tuple[int, int], list[int]] = {}
    hv = [norm(p) for p in have]
    for i, (u, v) in enumerate(hv):
        grid.setdefault((math.floor(u / cell), math.floor(v / cell)), []).append(i)
    free = [True] * len(hv)
    worst = 0.0
    for p in want:
        u, v = norm(p)
        gu, gv = math.floor(u / cell), math.floor(v / cell)
        best, bi = math.inf, -1
        for du in (-1, 0, 1):
            for dv in (-1, 0, 1):
                for i in grid.get((gu + du, gv + dv), ()):
                    if free[i]:
                        d = max(abs(hv[i][0] - u), abs(hv[i][1] - v))
                        if d < best:
                            best, bi = d, i
        if bi < 0:
            return 1.0
        free[bi] = False
        worst = max(worst, best)
    return worst


def compare(series_truth: list[dict], ext: dict | None, spec: dict) -> dict:
    res = {"series": len(series_truth), "found": 0, "count_ok": 0, "spurious": 0, "max_err": 0.0}
    if ext is None:
        res["error"] = True
        res["max_err"] = 1.0
        return res
    every = [s for p in ext["panels"] for s in p["series"]]
    got = {s["label"]: s for s in every}
    if len(series_truth) == 1 and list(got) == [None]:
        # one series without a legend entry
        got = {series_truth[0]["name"]: got[None]}
    if any("y2" in st for st in series_truth) and all(s["label"] is None for s in every):
        # no legend: the series of each y axis
        got = {}
        for st in series_truth:
            hits = [s for s in every if bool(s.get("y2")) == st["y2"]]
            if len(hits) == 1:
                got[st["name"]] = hits[0]
    names = {s["name"] for s in series_truth}
    res["spurious"] = sum(1 for k in got if k not in names)
    if any("panel" in st for st in series_truth):
        return compare_panels(series_truth, ext, spec, res)
    if any("wedges" in st for st in series_truth):
        return compare_pie(series_truth, ext, res)
    if any("contour" in st for st in series_truth):
        return compare_contour(series_truth, got, spec, res)
    if any("matrix" in st for st in series_truth):
        return compare_matrix(series_truth, got, ext, res)
    if any("cells" in st for st in series_truth):
        return compare_cells(series_truth, got, ext, spec, res)
    if any("bars" in st for st in series_truth):
        return compare_bars(series_truth, got, ext, res)
    xs, ys = spec["x"], spec["y"]
    below_want, below_got = None, None  # running sums of stacked components, in truth order
    y_main = ys
    for st in series_truth:
        ys = st.get("y_axis") or y_main  # a series in a panel of its own (ratio panel)
        s = got.get(st["name"])
        if s is None:
            res["max_err"] = 1.0
            continue
        res["found"] += 1
        if "edges" in st:
            bins = s.get("bins") or []
            if len(bins) != len(st["counts"]):
                res["max_err"] = 1.0
                continue
            res["count_ok"] += 1
            want_v, got_v = list(st["counts"]), [b["value"] for b in bins]
            if st.get("stacked"):
                if below_want is not None:
                    want_v = [a + w for a, w in zip(below_want, want_v)]
                    got_v = [a + g for a, g in zip(below_got, got_v)]
                below_want, below_got = want_v, got_v
            for b, lo, hi, c, v in zip(bins, st["edges"], st["edges"][1:], want_v, got_v):
                e = max(_err(b["lo"], lo, xs["scale"], xs["lim"]), _err(b["hi"], hi, xs["scale"], xs["lim"]))
                e = max(e, _count_err(v, c, ys))
                res["max_err"] = max(res["max_err"], e)
            continue
        if len(st["points"]) != len(s["points"]):
            res["max_err"] = 1.0
            continue
        res["count_ok"] += 1
        if st.get("unordered"):
            res["max_err"] = max(res["max_err"], cloud_err(st["points"], s["points"], xs, ys))
            continue
        if "band" in st:
            band = sorted(s.get("band") or [], key=lambda p: p["x"])
            if len(band) != len(st["band"]):
                res["max_err"] = 1.0
                continue
            for w, h in zip(sorted(st["band"], key=lambda p: p["x"]), band):
                e = max(_err(h["x"], w["x"], xs["scale"], xs["lim"]), _err(h["lo"], w["lo"], ys["scale"], ys["lim"]),
                        _err(h["hi"], w["hi"], ys["scale"], ys["lim"]))
                res["max_err"] = max(res["max_err"], e)
        want = sorted(st["points"], key=lambda p: p["x"])
        have = sorted(s["points"], key=lambda p: p["x"])
        for w, h in zip(want, have):
            e = max(_err(h["x"], w["x"], xs["scale"], xs["lim"]), _err(h["y"], w["y"], ys["scale"], ys["lim"]))
            if "yerr" in w:
                he = h.get("yerr") or [math.inf, math.inf]
                e = max(e, _err(h["y"] - he[0], w["y"] - w["yerr"][0], ys["scale"], ys["lim"]),
                        _err(h["y"] + he[1], w["y"] + w["yerr"][1], ys["scale"], ys["lim"]))
            if "xerr" in w:
                he = h.get("xerr") or [math.inf, math.inf]
                e = max(e, _err(h["x"] - he[0], w["x"] - w["xerr"][0], xs["scale"], xs["lim"]),
                        _err(h["x"] + he[1], w["x"] + w["xerr"][1], xs["scale"], xs["lim"]))
            res["max_err"] = max(res["max_err"], e)
    return res


def compare_panels(series_truth: list[dict], ext: dict, spec: dict, res: dict) -> dict:
    """Series in several panels: each truth panel is matched with the extracted panel of the
    same y-axis title (else the next one in order), then each panel is compared on its own."""
    panels = ext["panels"]
    n = max(st["panel"] for st in series_truth) + 1
    free = list(range(len(panels)))
    pick = {}
    for i in range(n):
        want = next(st["y_axis"] for st in series_truth if st["panel"] == i)
        same = [j for j in free if (panels[j]["y"].get("title") or "").replace("{", "").replace("}", "")
                == want["label"].replace("{", "").replace("}", "")]
        j = same[0] if len(same) == 1 else (free[0] if free else None)
        if j is not None:
            free.remove(j)
            pick[i] = j
    res["spurious"] = 0
    for i in range(n):
        sts = [dict(st) for st in series_truth if st["panel"] == i]
        for st in sts:
            del st["panel"]
        if i not in pick:
            res["max_err"] = 1.0
            continue
        sub = compare(sts, {"panels": [panels[pick[i]]]}, {"x": spec["x"], "y": sts[0]["y_axis"]})
        for k in ("found", "count_ok", "spurious"):
            res[k] += sub[k]
        res["max_err"] = max(res["max_err"], sub["max_err"])
    res["spurious"] += sum(len(panels[j]["series"]) for j in free)
    return res


def compare_bars(series_truth: list[dict], got: dict, ext: dict, res: dict) -> dict:
    """Bars: the same categories, values within TOL of the value axis span. Bar charts have no
    axis truth: the span is that of the value axis as read (checked by the axis evaluation
    for the other kinds)."""
    p = ext["panels"][0]
    val = p["y"] if p["x"].get("categories") else p["x"]
    for st in series_truth:
        s = got.get(st["name"])
        if s is None:
            res["max_err"] = 1.0
            continue
        res["found"] += 1
        have = {b["category"]: b["value"] for b in s.get("bars") or []}
        if set(have) != set(st["bars"]):
            res["max_err"] = 1.0
            continue
        res["count_ok"] += 1
        for c, w in st["bars"].items():
            res["max_err"] = max(res["max_err"], _count_err(have[c], w, val))
    return res


def compare_pie(series_truth: list[dict], ext: dict, res: dict) -> dict:
    """A pie: every label with its share of the whole, within TOL. The series name (what is
    broken down) is not drawn: the one extracted series stands for it."""
    st = series_truth[0]
    every = [s for p in ext["panels"] for s in p["series"]]
    if len(every) != 1:
        res["max_err"] = 1.0
        return res
    res["found"] += 1
    res["spurious"] = 0
    have = {w["label"]: w["value"] for w in every[0].get("wedges") or []}
    if set(have) != set(st["wedges"]):
        res["max_err"] = 1.0
        return res
    res["count_ok"] += 1
    for k, w in st["wedges"].items():
        res["max_err"] = max(res["max_err"], abs(have[k] - w))
    return res


CONTOUR_COVER = 0.99  # share of the truth line (where no label hides it) an extracted level lies along


def _seg_dist(pts, lines):
    """Distance of each point to the nearest segment of `lines` (arrays of vertices)."""
    import numpy as np

    segs = [np.stack([ln[:-1], ln[1:]], axis=1) for ln in lines if len(ln) >= 2]
    if not segs or len(pts) == 0:
        return np.full(len(pts), np.inf)
    s = np.concatenate(segs)                         # (S, 2, 2)
    a, b = s[:, 0], s[:, 1]
    ab = b - a
    n2 = np.maximum((ab ** 2).sum(1), 1e-300)
    out = np.empty(len(pts))
    for i in range(0, len(pts), 256):
        p = pts[i:i + 256, None, :]                  # (P, 1, 2)
        t = np.clip(((p - a) * ab).sum(2) / n2, 0.0, 1.0)
        q = a + t[..., None] * ab
        out[i:i + 256] = np.sqrt(((p - q) ** 2).sum(2)).min(1)
    return out


def compare_contour(series_truth: list[dict], got: dict, spec: dict, res: dict) -> dict:
    """Contours: each level by its name, every extracted vertex on that level's truth lines
    (within TOL of the axis spans), and the extracted lines along at least CONTOUR_COVER of the
    truth vertices not under a gap the extraction reports (an inline label); the best fit as a point."""
    import numpy as np

    xs, ys = spec["x"], spec["y"]
    tx, ty = _t(xs["scale"]), _t(ys["scale"])
    sx = abs(tx(xs["lim"][1]) - tx(xs["lim"][0])) or 1.0
    sy = abs(ty(ys["lim"][1]) - ty(ys["lim"][0])) or 1.0
    norm = lambda a: np.column_stack([np.vectorize(tx)(a[:, 0]) / sx, np.vectorize(ty)(a[:, 1]) / sy])  # noqa: E731
    for st in series_truth:
        s = got.get(st["name"])
        if s is None:
            res["max_err"] = 1.0
            continue
        res["found"] += 1
        if "points" in st:
            if len(s.get("points") or []) != 1:
                res["max_err"] = 1.0
                continue
            res["count_ok"] += 1
            w, h = st["points"][0], s["points"][0]
            res["max_err"] = max(res["max_err"], _err(h["x"], w["x"], xs["scale"], xs["lim"]),
                                 _err(h["y"], w["y"], ys["scale"], ys["lim"]))
            continue
        pieces = [norm(np.asarray(p, dtype=float)) for p in s.get("pieces") or [] if len(p) >= 2]
        want = [norm(ln) for ln in st["contour"]]
        if not pieces or not want:
            res["max_err"] = 1.0
            continue
        on = _seg_dist(np.concatenate(pieces), want)
        tv = np.concatenate(want)
        # where the extraction says a label hides the line, the truth is not drawn
        hidden = np.zeros(len(tv), dtype=bool)
        for g in s.get("gaps") or []:
            lo, hi = norm(np.asarray([g[:2], g[2:]], dtype=float))
            m = 0.005
            hidden |= ((tv[:, 0] >= min(lo[0], hi[0]) - m) & (tv[:, 0] <= max(lo[0], hi[0]) + m)
                       & (tv[:, 1] >= min(lo[1], hi[1]) - m) & (tv[:, 1] <= max(lo[1], hi[1]) + m))
        cover = _seg_dist(tv[~hidden], pieces)
        frac = float((cover < 10 * TOL).mean()) if len(cover) else 0.0
        if frac >= CONTOUR_COVER:
            res["count_ok"] += 1
        res["cover"] = min(res.get("cover", 1.0), round(frac, 4))
        res["max_err"] = max(res["max_err"], float(on.max()))
    return res


def compare_matrix(series_truth: list[dict], got: dict, ext: dict, res: dict) -> dict:
    """A matrix: a value for every (row, column) label pair, within TOL of the value range.
    The series name (the matrix type) is not printed in the figure: the one extracted series
    stands for it."""
    st = series_truth[0]
    every = [s for p in ext["panels"] for s in p["series"]]
    if len(every) != 1:
        res["max_err"] = 1.0
        return res
    res["found"] += 1
    res["spurious"] = 0
    p = ext["panels"][0]
    xc, yc = p["x"].get("categories") or [], p["y"].get("categories") or []
    have = {}
    for c in every[0].get("cells") or []:
        i, j = round(c["x_lo"] + 0.5), round(c["y_lo"] + 0.5)
        if 0 <= i < len(xc) and 0 <= j < len(yc) and not c.get("empty"):
            have[(yc[j], xc[i])] = c["z"]
    if set(have) != set(st["matrix"]):
        res["max_err"] = 1.0
        return res
    res["count_ok"] += 1
    for k, w in st["matrix"].items():
        res["max_err"] = max(res["max_err"], abs(have[k] - w) / st["span"])
    return res


def compare_cells(series_truth: list[dict], got: dict, ext: dict, spec: dict, res: dict) -> dict:
    """A grid of cells: the same bins (edges within TOL of the axis span), and each value inside
    the colour level the extractor read for it (colours quantise values, so only the level is
    known): the error is how far outside the level the true value lies, in units of the colour
    axis span (0 inside). Undrawn cells must be empty in the truth."""
    st = series_truth[0]
    s = got.get(st["name"])
    if s is None:
        res["max_err"] = 1.0
        return res
    res["found"] += 1
    d = st["cells"]
    xe, ye, counts = d["x_edges"], d["y_edges"], d["counts"]
    nx, ny = len(xe) - 1, len(ye) - 1
    cells = s.get("cells") or []
    if len(cells) != nx * ny:
        res["max_err"] = 1.0
        return res
    res["count_ok"] += 1
    xs, ys = spec["x"], spec["y"]
    z = next((p["z"] for p in ext["panels"] if p.get("z")), None)
    if z is None:
        res["max_err"] = 1.0
        return res
    t = _t(z["scale"])
    span = abs(t(z["lim"][1]) - t(z["lim"][0])) or 1.0
    floor = min(z["lim"])
    # extracted cells in x-major order, as the truth's counts[ix][iy]
    order = sorted(cells, key=lambda c: (c["x_lo"], c["y_lo"]))
    worst = 0.0
    for k, c in enumerate(order):
        ix, iy = divmod(k, ny)
        e = max(_err(c["x_lo"], xe[ix], xs["scale"], xs["lim"]), _err(c["x_hi"], xe[ix + 1], xs["scale"], xs["lim"]),
                _err(c["y_lo"], ye[iy], ys["scale"], ys["lim"]), _err(c["y_hi"], ye[iy + 1], ys["scale"], ys["lim"]))
        w = counts[ix][iy]
        if c.get("empty"):
            # nothing drawn: empty, or below the colour scale's floor
            ez = 0.0 if w <= 0 or w < floor else 1.0
        else:
            lo, hi = c["z_range"]
            if z["scale"] == "log" and w <= 0:
                ez = 1.0
            else:
                ez = max(0.0, t(lo) - t(w), t(w) - t(hi)) / span
        if max(e, ez) > worst:
            res["worst"] = {"cell": c, "truth": w}
        worst = max(worst, e, ez)
    res["max_err"] = max(res["max_err"], worst)
    return res


def evaluate(bundle: Path, kind: str) -> dict:
    truth = json.loads((bundle / "truth.json").read_text())
    spec = json.loads((bundle / truth["figure"]["spec"]).read_text())
    series = TRUTH[kind](bundle, truth, spec)
    try:
        ext = lynceus.extract(bundle / truth["figure"]["files"]["vector"], kind)
    except ValueError:
        ext = None
    r = compare(series, ext, spec)
    r["seed"] = truth["seed"]
    r["extractor"] = ext["extractor"] if ext else None
    # flagged without truth: bins the extractor itself marks as approximate, points whose
    # error bar is not fully drawn
    r["flagged"] = bool(ext) and any(
        any(b.get("approx") for b in s.get("bins", []) + s.get("cells", [])) or any(q.get("err_partial") for q in s.get("points", []))
        for p in ext["panels"] for s in p["series"])
    r["ok"] = (not r.get("error") and r["found"] == r["series"] and r["count_ok"] == r["series"]
               and r["spurious"] == 0 and r["max_err"] < TOL)
    return r


def export_example(bundle: Path, kind: str, result: dict, out: Path) -> None:
    """Keep one test figure for the site: its image, the PDF Lynceus read, the generator's truth
    item, and Lynceus's extracted item linked to it ("compared_with"), both Mneme items."""
    import shutil

    import mneme

    truth = json.loads((bundle / "truth.json").read_text())
    fig = truth["figure"]
    d = out / kind / f"{truth['seed']:06d}"
    d.mkdir(parents=True, exist_ok=True)
    shutil.copy(bundle / fig["files"]["raster"], d / "figure.png")
    # the file Lynceus read: the site lays the extraction over it (Polyidus overlay)
    shutil.copy(bundle / fig["files"]["vector"], d / "source.pdf")
    t_items = sorted((bundle / "mneme").glob(f"{fig['id']}.mneme.*"))
    t_id = None
    if t_items:
        t = mneme.read(t_items[0])
        mneme.write(t, d / "truth.mneme.json")
        t_id = t.id
    try:
        lynceus.extract_item(bundle / fig["files"]["vector"], kind, confidentiality="open",
                             out=d / "extracted.mneme.json")
    except ValueError:
        t_id = None  # nothing read (a failed example): the site shows the error instead
    if t_id and (d / "extracted.mneme.json").is_file():
        x = mneme.read(d / "extracted.mneme.json").link("compared_with", t_id, by="lynceus-eval")
        mneme.write(x, d / "extracted.mneme.json")
    (d / "result.json").write_text(json.dumps({**{k: result.get(k) for k in
                                                  ("seed", "ok", "max_err", "flagged", "extractor", "error",
                                                   "series", "found", "count_ok", "spurious")},
                                               "axes": list(axis_options(bundle))}) + "\n")


def axis_options(bundle: Path) -> tuple:
    """The figure's log axes and non-equal binnings, e.g. ("x log", "x bins variable")."""
    truth = json.loads((bundle / "truth.json").read_text())
    spec = json.loads((bundle / truth["figure"]["spec"]).read_text())
    extra = spec.get("extra") or {}
    opts = [f"{k} log" for k in ("x", "y") if (spec.get(k) or {}).get("scale") == "log"]
    opts += [f"{k[0]} bins {extra[k]}" for k in ("x_binning", "y_binning") if extra.get(k)]
    if (extra.get("y2") or {}).get("scale") == "log":
        opts.append("y2 log")
    if any(p["y"]["scale"] == "log" for p in extra.get("panels") or []):
        opts.append("panel y log")
    return tuple(opts)


def keep_failed(bundle: Path, kind: str, out: Path, result: dict | None = None) -> None:
    """Copy a failing test figure's bundle, with Lynceus's extraction of it."""
    import shutil

    truth = json.loads((bundle / "truth.json").read_text())
    d = out / kind / f"{truth['seed']:06d}"
    if d.exists():
        shutil.rmtree(d)
    shutil.copytree(bundle, d)
    try:
        ext = lynceus.extract(bundle / truth["figure"]["files"]["vector"], kind)
        (d / "extraction.json").write_text(json.dumps(ext, indent=1) + "\n")
    except ValueError as e:
        (d / "extraction.json").write_text(json.dumps({"error": str(e)}) + "\n")
    # CI logs keep this even where the artifact cannot be fetched
    summary = lynceus.layout_summary(bundle / truth["figure"]["files"]["vector"])
    print(f"failed {kind} seed {truth['seed']}: choices {truth['figure'].get('style_choices')}\n  "
          + "\n  ".join(summary.splitlines()[:8])
          + (f"\n  worst: {result.get('worst')}" if result and result.get("worst") else ""), file=sys.stderr)
    if os.environ.get("LYNCEUS_EVAL_DUMP"):
        # the failing figure itself, gzip + base64, for runs whose artifacts cannot be fetched
        import base64
        import gzip
        blob = base64.b64encode(gzip.compress((bundle / truth["figure"]["files"]["vector"]).read_bytes())).decode()
        print(f"pdf {kind} {truth['seed']} {blob}", file=sys.stderr)


def summarise(results: list[dict]) -> dict:
    def rate(k: int, n: int) -> dict:
        return {"pass": k, "n": n, "rate": round(k / n, 4) if n else 0.0, "ci95": wilson(k, n)}

    n_series = sum(r["series"] for r in results)
    errs = sorted(r["max_err"] for r in results if r["found"] == r["series"] == r["count_ok"])
    out = {
        "plots": len(results),
        "checks": {
            "extracted": rate(sum(not r.get("error") for r in results), len(results)),
            "series_found": rate(sum(r["found"] for r in results), n_series),
            "point_count": rate(sum(r["count_ok"] for r in results), n_series),
            "no_spurious": rate(sum(r["spurious"] == 0 for r in results), len(results)),
            "values": rate(sum(r["max_err"] < TOL for r in results), len(results)),
            "all": rate(sum(r["ok"] for r in results), len(results)),
        },
        "max_err": {},
        "failed_seeds": [r["seed"] for r in results if not r["ok"]][:10],
        # self-check: how many misses the extractor flagged itself, and flags on correct plots
        "misses_flagged": [sum(r["flagged"] for r in results if not r["ok"]),
                           sum(not r["ok"] for r in results)],
        "flagged_correct": [sum(r["flagged"] for r in results if r["ok"]), sum(r["ok"] for r in results)],
        "extractors": dict(sorted(Counter(r["extractor"] for r in results if r["extractor"]).items())),
    }
    if errs:
        out["max_err"] = {"median": errs[len(errs) // 2], "p95": errs[min(len(errs) - 1, int(0.95 * len(errs)))],
                          "max": errs[-1]}
    return out


COLS = ["extracted", "series_found", "point_count", "no_spurious", "values", "all"]


def markdown(report: dict) -> str:
    s = "| kind | plots | " + " | ".join(COLS) + " | max error p95 |\n|" + "---|" * (len(COLS) + 3) + "\n"
    for kind, k in report["kinds"].items():
        cells = [f"{k['checks'][c]['pass']}/{k['checks'][c]['n']}" for c in COLS]
        p95 = k["max_err"].get("p95")
        tail = f"{p95:.1e}" if p95 is not None else "–"
        s += f"| `{kind}` | {k['plots']} | " + " | ".join(cells) + f" | {tail} |\n"
    return s


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--seeds", default="1-20", help="range a-b")
    ap.add_argument("--kinds", default="", help="comma-separated; default: every kind with an extractor")
    ap.add_argument("--out", type=Path, default=Path("eval"))
    ap.add_argument("--style", default="matplotlib",
                    help="renderer of the test figures (matplotlib, root); the root style needs PyROOT")
    ap.add_argument("--check", type=Path, help="thresholds JSON; exit 1 if a kind falls below")
    ap.add_argument("--gallery", type=Path, help="keep the first test figures of each kind here, "
                    "with truth and extracted Mneme items, for the site")
    ap.add_argument("--gallery-n", type=int, default=3,
                    help="figures per kind for --gallery (read right, not flagged)")
    ap.add_argument("--gallery-axes", type=int, default=2,
                    help="further gallery figures per kind with log axes or non-equal bins the "
                    "first ones do not show")
    ap.add_argument("--gallery-failed", type=int, default=2,
                    help="further gallery figures per kind that failed or that the extractor "
                    "flagged approximate (the site's Failed section)")
    ap.add_argument("--keep-failed", type=int, default=0,
                    help="keep the first N failing test figures of each kind (bundle and extraction) "
                    "in <out>/failed/, to look at what CI saw")
    args = ap.parse_args(argv)
    from perdix.items import generate_plot

    a, b = (int(x) for x in args.seeds.split("-"))
    kinds = [k for k in args.kinds.split(",") if k] or list(TRUTH)
    report = {"schema": SCHEMA, "lynceus_version": lynceus.__version__,
              "perdix_commit": (Path(__file__).resolve().parent.parent / "tests/eval/perdix-commit.txt").read_text().strip(),
              "style": args.style, "seeds": [a, b], "tolerance": TOL, "kinds": {}}
    with tempfile.TemporaryDirectory() as tmp:
        for kind in kinds:
            results = []
            # gallery: the first clean figures (read right, not flagged), further clean ones
            # with axis options not shown yet, and the first failed or flagged ones
            shown, clean, extra, bad = set(), 0, 0, 0
            for seed in range(a, b + 1):
                bundle = generate_plot(seed, kind, Path(tmp), style=args.style)
                results.append(evaluate(bundle, kind))
                if args.gallery:
                    r = results[-1]
                    opts = axis_options(bundle)
                    if not r["ok"] or r["flagged"]:
                        if bad < args.gallery_failed:
                            export_example(bundle, kind, r, args.gallery)
                            bad += 1
                    elif clean < args.gallery_n:
                        export_example(bundle, kind, r, args.gallery)
                        shown.add(opts)
                        clean += 1
                    elif opts and opts not in shown and extra < args.gallery_axes:
                        export_example(bundle, kind, r, args.gallery)
                        shown.add(opts)
                        extra += 1
                failed = sum(1 for r in results if not r["ok"])
                if not results[-1]["ok"] and failed <= args.keep_failed:
                    keep_failed(bundle, kind, args.out / "failed", results[-1])
            report["kinds"][kind] = summarise(results)
            print(f"{kind}: {report['kinds'][kind]['checks']['all']['pass']}/{len(results)}", file=sys.stderr)
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "extract.json").write_text(json.dumps(report, indent=1) + "\n")
    md = markdown(report)
    (args.out / "extract.md").write_text(md)
    print(md)
    if args.check:
        need = json.loads(args.check.read_text())["all"]
        low = [f"{k}: {report['kinds'][k]['checks']['all']['rate']} < {v}"
               for k, v in need.items() if k in report["kinds"] and report["kinds"][k]["checks"]["all"]["rate"] < v]
        if low:
            print("below threshold: " + "; ".join(low), file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
