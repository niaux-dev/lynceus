"""Axis-recovery evaluation (testing only): how well Lynceus's layout reads the axes of the
test figures, per plot kind, against the truth saved with them.

Test figures and their truth come from Perdix (pinned in tests/eval/perdix-commit.txt):

    pip install "perdix @ git+https://github.com/niaux-dev/perdix@$(cat tests/eval/perdix-commit.txt)"
    python tools/eval_axes.py --seeds 1-20 --out eval/

For every figure and every axis the truth describes (x, y), it checks that the axis is found
and calibrated, the scale (linear/log), the limits (error relative to the axis span, in log10
for log axes) and the title. Writes eval/axes.json (schema lynceus/eval-axes/1) and prints a
Markdown table.
"""

from __future__ import annotations

import argparse
import json
import math
import re
import statistics
import sys
import tempfile
from pathlib import Path

import lynceus

SCHEMA = "lynceus/eval-axes/1"
LIM_TOL = 1e-4  # limits count as right within 1e-4 of the axis span
# PAW (HIGZ) writes PostScript coordinates in steps of 0.25 pt, a few 1e-4 of an axis
LIM_TOL_STYLE = {"paw": 2.5e-3}
GREEK = {"a": "α", "b": "β", "g": "γ", "d": "δ", "e": "ε", "h": "η", "q": "θ", "l": "λ", "m": "μ",
         "n": "ν", "p": "π", "r": "ρ", "s": "σ", "t": "τ", "f": "φ", "c": "χ", "y": "ψ", "w": "ω",
         "D": "Δ", "S": "Σ", "F": "Φ", "W": "Ω"}


def wilson(k: int, n: int, z: float = 1.96) -> list[float]:
    if n == 0:
        return [0.0, 1.0]
    p = k / n
    d = 1 + z * z / n
    c = (p + z * z / (2 * n)) / d
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return [round(max(0.0, c - h), 4), round(min(1.0, c + h), 4)]


def pick_axis(lay: dict, side: str, label: str | None) -> dict | None:
    """The calibrated axis on `side` whose title is `label`, else the first calibrated one."""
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


def _plain(t):
    """Title without script markup: ROOT draws "V_bias" with a real subscript, which reads
    back as "V_{bias}"."""
    return None if t is None else t.replace("{", "").replace("}", "")


def _higz(t: str) -> str:
    """Text as HIGZ draws it: '[s!' Greek, '?x!' subscript, '^x!' superscript."""
    t = re.sub(r"\[(\w)!", lambda m: GREEK.get(m.group(1), m.group(1)), t)
    t = re.sub(r"\?([^!]*)!", r"_{\1}", t)
    return re.sub(r"\^([^!]*)!", r"^{\1}", t)


def drawn_labels(fig: dict, spec: dict) -> dict:
    """Axis titles as drawn: the spec's, unless the renderer wrote them differently (PAW
    writes '(GeV)' for '[GeV]', 'percent' for '%' in its software font)."""
    want = {k: (spec.get(k) or {}).get("label") for k in ("x", "y")}
    drawn = (fig.get("style_choices") or {}).get("labels_drawn")
    if isinstance(drawn, list):            # per panel: the x title of the bottom row
        drawn = {"x": next((d["x"] for d in drawn if d.get("x", "").strip()), None)}
    if isinstance(drawn, dict):
        for k, v in drawn.items():
            if k in want and v and v.strip():
                want[k] = _higz(v)
    return want


def evaluate(bundle: Path, style: str = "matplotlib") -> dict:
    truth = json.loads((bundle / "truth.json").read_text())
    fig = truth["figure"]
    spec = json.loads((bundle / fig["spec"]).read_text())
    lay = lynceus.layout(bundle / fig["files"]["vector"])
    res = {"seed": truth["seed"], "frames": len(lay["frames"]), "axes": {}}
    labels = drawn_labels(fig, spec)
    tol = LIM_TOL_STYLE.get(style, LIM_TOL)
    for key, side in (("x", "bottom"), ("y", "left")):
        want = spec.get(key)
        if not want:
            continue
        ax = pick_axis(lay, side, labels[key])
        r = {"found": ax is not None}
        if ax:
            cal = ax["calibration"]
            r["scale_ok"] = cal["scale"] == want["scale"]
            r["lim_err"] = lim_error(ax["lim"], want["lim"], want["scale"])
            r["lim_ok"] = r["lim_err"] < tol
            r["title_ok"] = _plain(ax["title"]) == _plain(labels[key])
            r["residual_pt"] = cal["residual_pt"]
        res["axes"][key] = r
    return res


def summarise(kind: str, results: list[dict]) -> dict:
    checks: dict[str, list[bool]] = {}
    errs: dict[str, list[float]] = {"x": [], "y": []}
    fails: list[int] = []
    for r in results:
        # figures without x/y axes in their truth (pie) need no frame
        ok_all = r["frames"] > 0 or not r["axes"]
        if r["axes"]:
            checks.setdefault("frame", []).append(r["frames"] > 0)
        for key, a in r["axes"].items():
            checks.setdefault(f"{key}_found", []).append(a["found"])
            ok = a["found"]
            if a["found"]:
                checks.setdefault(f"{key}_scale", []).append(a["scale_ok"])
                checks.setdefault(f"{key}_lim", []).append(a["lim_ok"])
                checks.setdefault(f"{key}_title", []).append(a["title_ok"])
                errs[key].append(a["lim_err"])
                ok = ok and a["scale_ok"] and a["lim_ok"] and a["title_ok"]
            ok_all = ok_all and ok
        checks.setdefault("all", []).append(ok_all)
        if not ok_all:
            fails.append(r["seed"])
    out = {"plots": len(results), "checks": {}, "lim_err": {}, "failed_seeds": fails[:10]}
    for name, v in checks.items():
        k = sum(v)
        out["checks"][name] = {"pass": k, "n": len(v), "rate": round(k / len(v), 4), "ci95": wilson(k, len(v))}
    for key, e in errs.items():
        if e:
            s = sorted(e)
            out["lim_err"][key] = {"median": s[len(s) // 2], "p95": s[min(len(s) - 1, int(0.95 * len(s)))],
                                   "max": s[-1]}
    return out


def markdown(report: dict) -> str:
    cols = ["frame", "x_found", "x_scale", "x_lim", "x_title", "y_found", "y_scale", "y_lim", "y_title", "all"]
    s = "| kind | plots | " + " | ".join(cols) + " |\n|" + "---|" * (len(cols) + 2) + "\n"
    for kind, k in report["kinds"].items():
        cells = []
        for c in cols:
            v = k["checks"].get(c)
            cells.append(f"{v['pass']}/{v['n']}" if v else "–")
        s += f"| `{kind}` | {k['plots']} | " + " | ".join(cells) + " |\n"
    return s


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--seeds", default="1-20", help="range a-b")
    ap.add_argument("--kinds", default="", help="comma-separated; default: every Perdix plot kind")
    ap.add_argument("--out", type=Path, default=Path("eval"))
    ap.add_argument("--style", default="matplotlib",
                    help="renderer of the test figures (matplotlib, root, paw); root needs PyROOT, paw "
                         "PAW (Docker)")
    ap.add_argument("--check", type=Path, help="thresholds JSON; exit 1 if a kind falls below")
    args = ap.parse_args(argv)
    from perdix.items import generate_plot
    from perdix.plots.registry import all_plot_generators

    a, b = (int(x) for x in args.seeds.split("-"))
    kinds = [k for k in args.kinds.split(",") if k] or [g.kind for g in all_plot_generators()]
    report = {"schema": SCHEMA, "lynceus_version": lynceus.__version__,
              "perdix_commit": (Path(__file__).resolve().parent.parent / "tests/eval/perdix-commit.txt").read_text().strip(),
              "style": args.style, "seeds": [a, b],
              "lim_tolerance": LIM_TOL_STYLE.get(args.style, LIM_TOL), "kinds": {}}
    with tempfile.TemporaryDirectory() as tmp:
        for kind in kinds:
            results = [evaluate(generate_plot(seed, kind, Path(tmp), style=args.style), args.style)
                       for seed in range(a, b + 1)]
            report["kinds"][kind] = summarise(kind, results)
            print(f"{kind}: {report['kinds'][kind]['checks']['all']['pass']}/{len(results)}", file=sys.stderr)
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "axes.json").write_text(json.dumps(report, indent=1) + "\n")
    md = markdown(report)
    (args.out / "axes.md").write_text(md)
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
    raise SystemExit(main())
