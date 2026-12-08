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


def _kind_card(k: dict, fx: list, ev: dict | None = None, ex: dict | None = None) -> str:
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
    score = _axes_table(ev) + _extract_table(k, ex)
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
           extracts: dict | None = None) -> str:
    inv = lynceus.inventory()
    kinds = inv["plots"]
    nav = "".join(f'<a href="#plots-{_e(k["kind"])}">{_e(k["kind"])}</a>' for k in kinds)
    ev = (evals or {}).get("kinds", {})
    ex = (extracts or {}).get("kinds", {})
    cards = "".join(_kind_card(k, found.get(k["kind"], []), ev.get(k["kind"]), ex.get(k["kind"])) for k in kinds)
    n_avail = sum(k["vector"] == "available" for k in kinds)
    built = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    short = commit[:7] if commit else "local"
    commit_link = f'<a href="{REPO}/commit/{_e(commit)}">{_e(short)}</a>' if commit else short
    run_link = f' · <a href="{_e(run_url)}">CI run</a>' if run_url else ""
    return TEMPLATE.format(logo=_logo(), nav=nav, cards=cards, kinds=len(kinds), avail=n_avail,
                           fixtures=sum(len(v) for v in found.values()), version=_e(inv["lynceus_version"]),
                           built=built, commit=commit_link, run=run_link, repo=REPO, testgen=TESTGEN)


def build(out: Path, commit: str = "", run_url: str = "", eval_dir: Path | None = None) -> Path:
    out.mkdir(parents=True, exist_ok=True)
    shutil.copytree(ASSETS, out / "assets", dirs_exist_ok=True)
    found = fixtures(out)
    evals = extracts = None
    if eval_dir and eval_dir.is_dir():
        if (eval_dir / "axes.json").is_file():
            evals = json.loads((eval_dir / "axes.json").read_text())
        if (eval_dir / "extract.json").is_file():
            extracts = json.loads((eval_dir / "extract.json").read_text())
        shutil.copytree(eval_dir, out / "eval", dirs_exist_ok=True)
    (out / "index.html").write_text(render(found, commit, run_url, evals, extracts))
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
</style>
</head>
<body>
<div class="top"><div class="inner">
  {logo}
  <div>
    <h1>Extractor scoreboard</h1>
    <p>Which plot kinds Lynceus can read back into numbers, and how well, scored on test figures
       whose numbers are known. Until the extractors land, each kind shows what the scene layer
       reads from a test figure's vector PDF, redrawn next to the figure's PNG.</p>
    <div class="stats"><div><b>{kinds}</b>plot kinds</div><div><b>{avail}</b>vector extractors</div>
      <div><b>{fixtures}</b>fixtures</div><span class="rule"></span>
      <div><a href="{repo}">niaux-dev/lynceus</a> {version}<br><a href="{repo}/blob/main/docs/extractors.md">inventory</a> · <a href="{repo}/blob/main/PLAN.md">plan</a></div></div>
  </div>
</div></div>
<div class="layout">
<nav><a class="navtitle" href="#plots">Plots</a><div class="navkinds">{nav}</div></nav>
<main><section id="plots"><div class="cathead"><h2>Plots</h2><span class="catcount">{kinds} kinds</span></div>
<p class="blurb">One extractor per plot kind and input type. Hover a figure pair for the
style choices behind the test figure. Test figures are generated with
<a href="{testgen}">Perdix</a>, which is used for testing only.</p>{cards}</section></main>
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
