"""Raster axes evaluation (testing only): read the axes of the committed test figures from PNG
and score them against the truth saved with them, as tools/eval_axes.py does for vector input.

Inputs per bundle: the PNG the plotting library wrote itself ("native") and the vector PDF
re-rasterised with pdftoppm at several resolutions. Also runs the vector PDF for reference.

    cargo build --release -p lynceus-cli
    python tools/eval_raster_axes.py --out eval/raster-axes.json --check tests/eval/raster-axes-thresholds.json

An axis counts as right when its scale is right and its limits are within 0.5 % of the span
(log10 span for log axes). The thresholds give, per figure set and input, the least fraction
of axes that must be right. pdftoppm (poppler-utils) re-rasterises the PDFs.
"""

from __future__ import annotations

import argparse
import json
import math
import subprocess
import sys
import tempfile
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def pick_axis(lay: dict, side: str, label: str | None) -> dict | None:
    """As in eval_axes.py; the raster prototype reads no titles yet, so the first calibrated."""
    axes = [a for f in lay["frames"] for a in f["axes"] if a["side"] == side and a["calibration"]]
    for a in axes:
        if a["title"] == label:
            return a
    return axes[0] if axes else None


def lim_error(got, want, scale) -> float:
    t = (lambda v: math.log10(v) if v > 0 else float("nan")) if scale == "log" else (lambda v: v)
    span = abs(t(want[1]) - t(want[0])) or 1.0
    e = max(abs(t(got[0]) - t(want[0])), abs(t(got[1]) - t(want[1]))) / span
    return e if math.isfinite(e) else 1.0

CLI = ROOT / "target/release/lynceus"
SETS = ["perdix", "perdix-root", "perdix-axes", "perdix-axes-root"]


def layout(fig: Path) -> dict:
    out = subprocess.run([str(CLI), "layout", str(fig)], capture_output=True, text=True)
    return json.loads(out.stdout) if out.returncode == 0 and out.stdout else {"frames": []}


def score(lay: dict, spec: dict) -> dict:
    res = {}
    for key, side in (("x", "bottom"), ("y", "left")):
        want = spec.get(key)
        if not want:
            continue
        ax = pick_axis(lay, side, want["label"])
        r = {"found": ax is not None, "ok": False}
        if ax:
            r["scale_ok"] = ax["calibration"]["scale"] == want["scale"]
            r["lim_err"] = lim_error(ax["lim"], want["lim"], want["scale"])
            r["ok"] = r["scale_ok"] and r["lim_err"] < LIM_OK
        res[key] = r
    return res


LIM_OK = 5e-3  # raster: limits right within 0.5 % of the span


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dpi", default="72,100,150,300")
    ap.add_argument("--out", type=Path)
    ap.add_argument("--kinds", default="")
    ap.add_argument("--check", type=Path, help="thresholds JSON: fail below them")
    args = ap.parse_args()
    dpis = [int(d) for d in args.dpi.split(",") if d]
    kinds = set(k for k in args.kinds.split(",") if k)
    rows = []
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        for s in SETS:
            for bundle in sorted((ROOT / "tests/fixtures" / s).glob("plot_*")):
                truth = json.loads((bundle / "truth.json").read_text())
                fig = truth["figure"]
                spec = json.loads((bundle / fig["spec"]).read_text())
                kind = spec["kind"]
                if kinds and kind not in kinds:
                    continue
                pdf = bundle / fig["files"]["vector"]
                png = pdf.with_suffix(".png")
                inputs = [("vector", None, layout(pdf))]
                if png.exists():
                    inputs.append(("native", None, layout(png)))
                for d in dpis:
                    stem = tmp / f"{s}-{bundle.name}-{d}"
                    subprocess.run(["pdftoppm", "-r", str(d), "-png", "-singlefile", str(pdf), str(stem)], check=True)
                    inputs.append(("pdftoppm", d, layout(Path(f"{stem}.png"))))
                for src, d, lay in inputs:
                    for axis, r in score(lay, spec).items():
                        rows.append({"set": s, "bundle": bundle.name, "kind": kind, "src": src, "dpi": d, "axis": axis, **r})
    agg = defaultdict(lambda: [0, 0, 0, []])
    for r in rows:
        k = (r["set"].replace("perdix-", "").replace("perdix", "mpl") or "mpl", r["src"] + (f"@{r['dpi']}" if r["dpi"] else ""))
        a = agg[k]
        a[0] += 1
        a[1] += r["found"]
        a[2] += r["ok"]
        if r.get("lim_err") is not None and r.get("scale_ok"):
            a[3].append(r["lim_err"])
    print("| set | input | axes | found | right (scale, lim < 0.5 %) | median lim err |")
    print("|---|---|---|---|---|---|")
    for (s, src), (n, f, ok, errs) in sorted(agg.items()):
        errs.sort()
        med = errs[len(errs) // 2] if errs else float("nan")
        print(f"| {s} | {src} | {n} | {f} | {ok} | {med:.1e} |")
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps({"schema": "lynceus/eval-raster-axes/0", "rows": rows}, indent=1))
    fails = [r for r in rows if not r["ok"] and r["src"] != "vector"]
    print(f"\n{len(fails)} raster axes not right")
    if args.check:
        want = json.loads(args.check.read_text())["min_right"]
        bad = []
        for (s, src), (n, f, ok, errs) in sorted(agg.items()):
            need = want.get(s, {}).get(src)
            if need is not None and ok < need * n:
                bad.append(f"{s} {src}: {ok}/{n} right, need {need:.0%}")
        for b in bad:
            print("BELOW THRESHOLD:", b)
        if bad:
            sys.exit(1)


if __name__ == "__main__":
    main()
