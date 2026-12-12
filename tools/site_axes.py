"""Axes category of the Lynceus site: what the layout step reads from the committed test
figures (frames, ticks, tick labels, calibration, axis titles), from the vector PDF and from the
PNG, laid over the figure with the Polyidus overlay. Used by tools/build_site.py.

Each input's axes become a Mneme plot item with no series (stage ``extracted``): its locator
places the frames on the page, as for an extraction. The overlay's redraw layer is drawn here
from the layout itself: the frame, every tick where Lynceus found it, and at each labelled major
tick the value the calibration gives there, written over the label it was read from. A misread
label or a wrong calibration shows as a value that differs from the figure's own.

An axis counts as right when it is found, its scale is right and its limits are within 0.5 % of
the span (log10 span for log axes), as in tools/eval_raster_axes.py.
"""

from __future__ import annotations

import io
import json
import math
import re
import shutil
from dataclasses import dataclass, field
from pathlib import Path

import lynceus

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "fixtures"
#: committed figure sets: (folder, renderer, what they vary)
SETS = [("perdix", "matplotlib", "one figure per kind"), ("perdix-root", "ROOT", "one figure per kind"),
        ("perdix-axes", "matplotlib", "log axes and variable bins"),
        ("perdix-axes-root", "ROOT", "log axes and variable bins")]
INPUTS = [("vector", "PDF"), ("raster", "PNG")]
LIM_OK = 5e-3
COLOR = "#D6006F"   # the overlay's check colour (polyidus.overlay.COLOR)
INK = "#14171A"
EXAMPLES_PER_SET = 2


@dataclass
class Read:
    """One input of one test figure: what the layout step read and how it scores."""
    input: str                       # "vector" | "raster"
    path: Path
    layout: dict
    page_size: tuple[float, float]
    sha256: str
    fmt: str
    error: str | None = None
    score: dict = field(default_factory=dict)  # per truth axis "x"/"y": {found, scale_ok, lim_err, ok}

    @property
    def ok(self) -> bool:
        return not self.error and all(r["ok"] for r in self.score.values())


@dataclass
class Figure:
    set: str
    renderer: str
    bundle: str
    kind: str
    spec: dict
    reads: dict                      # input -> Read

    @property
    def ok(self) -> bool:
        return all(r.ok for r in self.reads.values())

    @property
    def scored(self) -> bool:
        """The truth has a numeric x or y axis to score (not a pie, a bar chart's or a matrix's
        categories)."""
        return any(r.score for r in self.reads.values())

    @property
    def log(self) -> bool:
        return any((self.spec.get(k) or {}).get("scale") == "log" for k in ("x", "y"))


# --- reading and scoring --------------------------------------------------------------------------

def _pick(lay: dict, side: str, label: str | None) -> dict | None:
    """The calibrated axis on ``side`` with the truth's title, else the first calibrated one."""
    axes = [a for f in lay["frames"] for a in f["axes"] if a["side"] == side and a["calibration"]]
    for a in axes:
        if a["title"] == label:
            return a
    return axes[0] if axes else None


def _lim_error(got, want, scale) -> float:
    t = (lambda v: math.log10(v) if v > 0 else float("nan")) if scale == "log" else (lambda v: v)
    span = abs(t(want[1]) - t(want[0])) or 1.0
    e = max(abs(t(got[0]) - t(want[0])), abs(t(got[1]) - t(want[1]))) / span
    return e if math.isfinite(e) else 1.0


def score(lay: dict, spec: dict) -> dict:
    res = {}
    for key, side in (("x", "bottom"), ("y", "left")):
        want = spec.get(key)
        if not want:
            continue
        ax = _pick(lay, side, want.get("label"))
        r = {"found": ax is not None, "ok": False}
        if ax:
            r["scale_ok"] = ax["calibration"]["scale"] == want["scale"]
            r["lim_err"] = _lim_error(ax["lim"], want["lim"], want["scale"])
            r["ok"] = r["scale_ok"] and r["lim_err"] < LIM_OK
        res[key] = r
    return res


def read(path: Path, inp: str, spec: dict) -> Read:
    try:
        lay = lynceus.layout(path)
        sc = lynceus.scene(path)
        r = Read(inp, path, lay, tuple(sc["size"]), sc["source"]["sha256"], sc["source"]["format"])
    except ValueError as e:
        r = Read(inp, path, {"frames": [], "texts": []}, (0.0, 0.0), "", path.suffix[1:], error=str(e))
    r.score = score(r.layout, spec)
    return r


def figures() -> list[Figure]:
    out = []
    for s, renderer, _ in SETS:
        for b in sorted((FIXTURES / s).glob("plot_*")):
            truth = json.loads((b / "truth.json").read_text())
            fig = truth["figure"]
            spec = json.loads((b / fig["spec"]).read_text())
            pdf = b / fig["files"]["vector"]
            png = pdf.with_suffix(".png")
            reads = {"vector": read(pdf, "vector", spec)}
            if png.is_file():
                reads["raster"] = read(png, "raster", spec)
            out.append(Figure(s, renderer, b.name, spec["kind"], spec, reads))
    return out


def reason(r: Read) -> str:
    """Why an input's axes do not count as right, in a few words."""
    if r.error:
        return f"not read: {r.error}"
    if not r.layout["frames"]:
        return "no frame found"
    out = []
    for key, s in r.score.items():
        if not s["found"]:
            out.append(f"no calibrated {key} axis")
        elif not s["scale_ok"]:
            out.append(f"{key} scale wrong")
        elif s["lim_err"] >= LIM_OK:
            out.append(f"{key} limits off by {100 * s['lim_err']:.2g} % of the span")
    return "; ".join(out) or "right"


# --- the axes as a Mneme item --------------------------------------------------------------------

_KEYS = {"bottom": "x", "top": "x", "left": "y", "right": "y2"}


def _item_axes(frame: dict) -> dict:
    """Item axes of one frame: x (bottom, else top), y (left, else right), y2 (right, if left)."""
    cal = {a["side"]: a for a in frame["axes"] if a["calibration"]}
    out = {}
    for key, sides in (("x", ("bottom", "top")), ("y", ("left", "right"))):
        side = next((s for s in sides if s in cal), None)
        if side:
            out[key] = (side, cal[side])
    if "left" in cal and "right" in cal:
        out["y2"] = ("right", cal["right"])
    return out


def axes_item(r: Read, kind: str):
    """The axes Lynceus read, as a Mneme plot item without series; its locator places every
    frame with a calibrated horizontal and vertical axis on the page."""
    import mneme

    panels, frames = [], []
    for i, f in enumerate(r.layout["frames"]):
        axes = _item_axes(f)
        panel, loc = {}, {}
        for key, (side, a) in axes.items():
            d = {"label": a["title"] or "", "lim": list(a["lim"]), "scale": a["calibration"]["scale"]}
            if a.get("name"):
                d["symbol"] = a["name"]
            if a.get("unit"):
                d["unit"] = a["unit"]
            panel[key] = d
            loc[key] = {"along": "x" if side in ("bottom", "top") else "y",
                        "scale": a["calibration"]["scale"], "edges": list(a["lim"])}
        panels.append(panel)
        if "x" in loc and "y" in loc:
            frames.append({"panel": i, "bbox": list(f["bbox"]), **loc})
    desc = {"schema": "mneme/plot/1", "kind": kind, "panels": panels or [{}], "series": [], "extra": {}}
    source = {"kind": "document", "format": r.fmt, "page": 0, "sha256": r.sha256,
              "locator": {"page": 0, "page_size": list(r.page_size), "frames": frames}}
    return mneme.plot_item(
        desc, {"series": []}, stage="extracted",
        producer={"tool": "lynceus", "version": lynceus.__version__},
        confidentiality={"level": "open", "groups": []},
        method={"name": "direct", "detail": "lynceus layout: frames, ticks, tick labels and axis "
                "titles only (no data read)"},
        sources=[source], by="lynceus-site", at="2026-01-01T00:00:00Z")


# --- the redraw layer: what the layout step found, on a page of the source's size ----------------

def _fmt(v: float, log: bool, read: str) -> str:
    """The calibrated value ``v`` at a tick, as precise as the label read there (``read``): a
    right calibration then writes the label's own text, a wrong one a different number. On a
    log axis, a value within 1 % of a decade is written as that decade."""
    if log and v > 0:
        k = math.log10(v)
        if abs(k - round(k)) < 0.0043:
            # as the label writes it: 10^k, or plainly (ROOT: 1, 10, 100)
            return f"$10^{{{int(round(k))}}}$" if "^" in read else f"{10.0 ** round(k):g}"
        return f"{v:.2g}"
    m = re.search(r"\.(\d+)", read)
    s = f"{v:.{len(m.group(1)) if m else 0}f}"
    return "0" if s.lstrip("-").strip("0.") == "" else s.replace("-", "−")


def _value(cal: dict, pos: float) -> float:
    t = (pos - cal["offset"]) / cal["slope"]
    return 10.0 ** t if cal["scale"] == "log" else t


def layer_svg(r: Read, color: str) -> bytes:
    """Frames, ticks (where found, major ones longer), at each labelled major tick the value the
    calibration gives there (over the label it was read from; the read text, in italics, on an
    axis without calibration) and the axis titles read, in ``color`` on a transparent page."""
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    W, H = r.page_size
    texts = {t["id"]: t for t in r.layout.get("texts", [])}
    rc = {"svg.hashsalt": "lynceus-axes", "svg.fonttype": "path", "path.simplify": False}
    with plt.rc_context(rc):
        fig = plt.figure(figsize=(max(W, 1) / 72, max(H, 1) / 72), dpi=72)
        fig.patch.set_alpha(0)
        ax = fig.add_axes([0, 0, 1, 1])
        ax.set_axis_off()
        ax.set_xlim(0, W)
        ax.set_ylim(0, H)
        for f in r.layout["frames"]:
            x0, y0, x1, y1 = f["bbox"]
            ax.add_patch(plt.Rectangle((x0, y0), x1 - x0, y1 - y0, fill=False, ec=color, lw=0.9))
            for a in f["axes"]:
                side, cal = a["side"], a["calibration"]
                log = bool(cal) and cal["scale"] == "log"
                edge = {"bottom": y0, "top": y1, "left": x0, "right": x1}[side]
                out = {"bottom": -1, "left": -1, "top": 1, "right": 1}[side]
                for t in a["ticks"]:
                    n = max(t["length"], 3.0 if t["major"] else 1.8)
                    d = -out * n if t["inward"] else out * n
                    if side in ("bottom", "top"):
                        ax.plot([t["pos"], t["pos"]], [edge, edge + d], color=color, lw=1.0, solid_capstyle="butt")
                    else:
                        ax.plot([edge, edge + d], [t["pos"], t["pos"]], color=color, lw=1.0, solid_capstyle="butt")
                    lab = texts.get(t["label"]) if t["label"] is not None else None
                    if not (t["major"] and lab):
                        continue
                    bx0, by0, bx1, by1 = lab["bbox"]
                    if cal:
                        s, style = _fmt(_value(cal, t["pos"]), log, lab["text"]), "normal"
                    else:
                        s, style = lab["text"].replace("^{", "").replace("}", ""), "italic"
                    ax.text((bx0 + bx1) / 2, (by0 + by1) / 2, s, color=color, fontsize=lab["size"] or 8,
                            ha="center", va="center", style=style)
                tr = texts.get(a["title_run"]) if a.get("title_run") is not None else None
                if tr:
                    bx0, by0, bx1, by1 = tr["bbox"]
                    ax.text((bx0 + bx1) / 2, (by0 + by1) / 2, tr["text"], color=color,
                            fontsize=tr["size"] or 8, ha="center", va="center", rotation=tr["angle"])
        buf = io.BytesIO()
        fig.savefig(buf, format="svg", transparent=True, metadata={"Date": None})
        plt.close(fig)
    return buf.getvalue()


def blank_svg(r: Read) -> bytes:
    W, H = r.page_size
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W:g}pt" height="{H:g}pt" '
            f'viewBox="0 0 {W:g} {H:g}"/>').encode()


# --- site files and HTML -------------------------------------------------------------------------

def write_files(fig: Figure, r: Read, out: Path) -> str:
    """Source image, layers and the axes item of one input under ``out``; returns its folder,
    relative to the site root."""
    import mneme
    from polyidus import overlay

    rel = f"axes/{fig.set}/{fig.bundle}/{r.input}"
    d = out / rel
    d.mkdir(parents=True, exist_ok=True)
    if r.fmt == "pdf":
        (d / "source.png").write_bytes(overlay.render_source(r.path))
    else:
        shutil.copy(r.path, d / "source.png")
    (d / "axes.svg").write_bytes(layer_svg(r, COLOR))
    (d / "axes-ink.svg").write_bytes(layer_svg(r, INK))
    (d / "blank.svg").write_bytes(blank_svg(r))
    mneme.write(axes_item(r, fig.kind), d / "axes.mneme.json")
    return rel


def _verdict(r: Read) -> str:
    if r.ok:
        parts = []
        for key, s in r.score.items():
            parts.append(f"{key} limits within {100 * s['lim_err']:.1g} % of the span")
        return "right: " + ", ".join(parts)
    return reason(r)


def card(fig: Figure, r: Read, out: Path) -> str:
    import mneme
    import polyidus
    from polyidus import overlay

    rel = write_files(fig, r, out)
    label = dict(INPUTS)[r.input]
    item = mneme.read(out / rel / "axes.mneme.json")
    view = overlay.view(item, source=f"{rel}/source.png", redraw_src=f"{rel}/axes.svg",
                        axes_src=f"{rel}/blank.svg", styled_src=f"{rel}/axes-ink.svg",
                        alt=f"{fig.kind} test figure ({fig.renderer}) as {label}", verify=False)
    return polyidus.card(item, figure_html=view,
                         title=f"{label} · {fig.kind} · {fig.renderer}",
                         note=f"Axes read from the {label}: {_verdict(r)}.",
                         downloads=[("axes item", f"{rel}/axes.mneme.json")],
                         attrs={"id": f"axes-{fig.set}-{fig.bundle}-{r.input}"})


def pick_examples(figs: list[Figure]) -> list[Figure]:
    """Per figure set, up to EXAMPLES_PER_SET figures read right from both inputs: a log-axis
    one first where the set has one, then other kinds."""
    out = []
    for s, _, _ in SETS:
        good = [f for f in figs if f.set == s and f.ok]
        good.sort(key=lambda f: (not f.log, f.bundle))
        kinds = set()
        for f in good:
            if f.kind in kinds:
                continue
            out.append(f)
            kinds.add(f.kind)
            if len([g for g in out if g.set == s]) >= EXAMPLES_PER_SET:
                break
    return out


def _summary(figs: list[Figure]) -> str:
    rows = []
    for s, renderer, what in SETS:
        cells = []
        for inp, _ in INPUTS:
            axes = [a for f in figs if f.set == s and inp in f.reads for a in f.reads[inp].score.values()]
            k = sum(a["ok"] for a in axes)
            cls = "ok" if k == len(axes) else "bad"
            cells.append(f'<td class="{cls}">{k}/{len(axes)}</td>')
        rows.append(f"<tr><th>{renderer}, {what}</th>{''.join(cells)}</tr>")
    return ('<p class="evalhead">Axes read right from the committed test figures with numeric axes (pies, bar and matrix categories are not scored) '
            '(found, scale right, limits within 0.5 % of the span)</p><table class="eval">'
            '<tr><th></th><th>vector (PDF)</th><th>raster (PNG)</th></tr>' + "".join(rows) + "</table>")


def _raster_eval(report: dict | None) -> str:
    """eval/raster-axes.json (tools/eval_raster_axes.py): right per figure set and input."""
    if not report:
        return ""
    agg: dict = {}
    for r in report["rows"]:
        s = r["set"].replace("perdix-", "").replace("perdix", "mpl") or "mpl"
        src = r["src"] + (f" @{r['dpi']} dpi" if r["dpi"] else "")
        a = agg.setdefault(src, {}).setdefault(s, [0, 0])
        a[0] += r["ok"]
        a[1] += 1
    sets = ["mpl", "root", "axes", "axes-root"]
    names = {"mpl": "matplotlib", "root": "ROOT", "axes": "matplotlib, axis options", "axes-root": "ROOT, axis options"}
    order = sorted(agg, key=lambda s: (s != "vector", s != "native", len(s), s))
    head = "".join(f"<th>{names[s]}</th>" for s in sets)
    rows = []
    for src in order:
        cells = ""
        for s in sets:
            k, n = agg[src].get(s, [0, 0])
            cls = "ok" if k == n else "bad"
            cells += f'<td class="{cls}">{k}/{n}</td>' if n else "<td></td>"
        rows.append(f"<tr><th>{_e(src)}</th>{cells}</tr>")
    return ('<p class="evalhead">Raster evaluation in CI: the same figures as the PNG the '
            'plotting library wrote ("native") and re-rasterised from the PDF with pdftoppm</p>'
            f'<table class="eval"><tr><th>input</th>{head}</tr>' + "".join(rows) + "</table>")


def _e(s) -> str:
    import html
    return html.escape(str(s))


def section(out: Path, raster_report: dict | None = None) -> tuple[str, str]:
    """HTML of the Axes category and its Failed section (empty strings without polyidus)."""
    try:
        import mneme  # noqa: F401
        import polyidus  # noqa: F401
        from polyidus import overlay  # noqa: F401
    except ImportError:
        msg = '<p class="empty">The axes overlays need the site extra (pip install ".[site]").</p>'
        return msg, ""
    figs = [f for f in figures() if f.scored]
    rows = []
    for f in pick_examples(figs):
        cards = "".join(card(f, f.reads[i], out) for i, _ in INPUTS if i in f.reads)
        rows.append(f'<div class="pair cards">{cards}</div>')
    examples = (_summary(figs) + _raster_eval(raster_report)
                + '<p class="evalhead">Each row is one test figure, read from its vector PDF '
                  '(left) and from its PNG (right). The redraw shows what the layout step found: '
                  'the frame, every tick, and at each labelled major tick the value the axis '
                  'calibration gives there, written over the label it was read from (in italics: '
                  'read text on an axis without calibration). Move the fader from the source '
                  '(left) through both (middle) to the redraw alone (right); at the right end, '
                  'click the handle for the redraw in black. Turn a card for its Mneme record: an '
                  'item with the axes and no series.</p>' + "".join(rows))
    failed = [f for f in figs if not f.ok]
    frows = []
    for f in failed:
        bad = ", ".join(dict(INPUTS)[i] for i, r in f.reads.items() if not r.ok)
        cards = "".join(card(f, f.reads[i], out) for i, _ in INPUTS if i in f.reads)
        frows.append(f'<h4 class="renderer">{_e(f.kind)} · {_e(f.renderer)} · '
                     f'<code>{_e(f.set)}/{_e(f.bundle)}</code> · not right from the {bad}</h4>'
                     f'<div class="pair cards">{cards}</div>')
    n_in = sum(len(f.reads) for f in figs)
    n_bad = sum(not r.ok for f in figs for r in f.reads.values())
    fail_html = (f'<p class="blurb">{n_bad} of {n_in} inputs of the committed test figures whose '
                 'axes are not read right: an axis missing (no frame, or its tick labels rejected, '
                 'e.g. by the even-sequence check), a wrong scale or limits off by 0.5 % of the '
                 'span or more. Both inputs of the figure are shown, the one read right as the '
                 'reference.</p>' + ("".join(frows) or '<p class="empty">None.</p>'))
    return examples, fail_html
