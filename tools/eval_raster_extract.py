"""Raster data evaluation (testing only): read hist1d (or, with --kind hist_stacked, stacked
histogram) data from PNG renderings of the test figures and score them against the truth saved
with them, in pixels.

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
KINDS = ("hist1d", "hist_stacked")
# the drawing modes scored per kind (hist1d points mode is not read from PNG yet)
MODES = {"hist1d": ("step", "filled"), "hist_stacked": ("outlined", "flat")}


def mode_of(kind: str, choices: dict) -> str | None:
    if kind == "hist_stacked":
        return "outlined" if choices.get("outline") else "flat"
    return choices.get("mode")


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


def score(ext: dict | None, truth: dict, spec: dict, px_per_pt: float, kind: str = "hist1d") -> dict:
    """hist1d: one series against truth edges/counts. hist_stacked: every component's
    cumulative outline against the truth's (components bottom first), same tolerances."""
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
                                      "bins", "n_got", "edge_px", "value_px", "series", "series_got")},
        "extractor": f"{kind}/stairs", "edge_tol_px": EDGE_PX, "value_tol_px": VALUE_PX,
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
            truth = json.loads((bundle / fig["data"]).read_text())
            pdf = bundle / fig["files"]["vector"]
            inputs = [("vector", pdf), ("native", bundle / fig["files"]["raster"])]
            for d in dpis:
                stem = tmp / f"{seed}-{d}"
                subprocess.run(["pdftoppm", "-r", str(d), "-png", "-singlefile", str(pdf), str(stem)], check=True)
                inputs.append((f"pdftoppm@{d}", Path(f"{stem}.png")))
            for src, path in inputs:
                ext = extract(path, args.kind)
                if src == "vector":
                    ppt = 1.0
                else:
                    ppt = png_width(path) / ext["page_size"][0] if ext else 1.0
                r = score(ext, truth, spec, ppt, args.kind)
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
        summary[src] = {"n": n, "right": ok, "rate": round(ok / n, 4), "wilson": [lo, hi],
                        "axes_right": len(ax), "right_given_axes": ok_ax, "bins_found": cnt,
                        "value_px_median": med, "value_px_p95": p95,
                        "coverage_2sigma": None if math.isnan(cov) else round(cov, 4), "flagged": flagged}
        cov_s = "-" if src == "vector" or math.isnan(cov) else f"{cov:.0%}"
        lines.append(f"| {src} | {n} | {ok} ({ok / n:.0%}) | {ok_ax}/{len(ax)} | {cnt} | "
                     f"{med:.2f} / {p95:.2f} | {cov_s} | {flagged} |")
    md = "\n".join(lines) + "\n"
    print(md)
    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / f"{out_name(args.kind, args.style)}.json").write_text(json.dumps(
            {"schema": SCHEMA, "kind": args.kind, "style": args.style, "seeds": [a, b], "edge_px": EDGE_PX, "value_px": VALUE_PX,
             "skipped_modes": dict(skipped), "summary": summary, "rows": rows}, indent=1) + "\n")
        (args.out / f"{out_name(args.kind, args.style)}.md").write_text(md)
    if args.check:
        want = json.loads(args.check.read_text())["min_right"].get(args.style, {})
        bad = [f"{src}: {s['rate']:.2f} < {want[src]}" for src, s in summary.items()
               if src in want and s["rate"] < want[src]]
        for x in bad:
            print("BELOW THRESHOLD:", x, file=sys.stderr)
        if bad:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
