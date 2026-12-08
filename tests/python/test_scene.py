"""The Python bindings return the same scene as the Rust library, and it holds what Perdix drew."""

import bisect
import json
import math
from collections import Counter
from pathlib import Path

import pytest

import lynceus

FIXTURES = Path(__file__).resolve().parents[1] / "fixtures" / "perdix"
GOLDEN = Path(__file__).resolve().parents[1] / "golden" / "scene_line_000003.txt"
KINDS = ["line", "markers", "hist1d", "scatter"]


# the same test figures drawn by matplotlib and by ROOT: (fixture folder, golden suffix)
RENDERERS = {"matplotlib": (FIXTURES, ""), "root": (FIXTURES.parent / "perdix-root", "_root")}
# kinds whose extractors are verified on ROOT-drawn figures too (all, eventually)
ROOT_KINDS = ["line", "markers", "hist1d", "scatter", "hist_stacked"]


def on(renderer, kind):
    if renderer == "root" and kind not in ROOT_KINDS:
        pytest.skip(f"{kind}: not yet verified on ROOT-drawn figures")


def bundle(kind, renderer="matplotlib"):
    return RENDERERS[renderer][0] / f"plot_{kind}_000003"


@pytest.mark.parametrize("kind", KINDS)
def test_scene_has_labels_and_series_colours(kind):
    b = bundle(kind)
    s = lynceus.scene(b / "figures" / "fig01.pdf")
    truth = json.loads((b / "truth.json").read_text())
    spec = json.loads((b / "specs" / "fig01.json").read_text())
    assert s["schema"] == "lynceus/scene/1"
    text = lynceus.scene_text(s)
    assert spec["x"]["label"] in text and spec["y"]["label"] in text
    ch = truth["figure"]["style_choices"]
    colours = [x["color"] for x in ch.get("series", [])] or [ch["color"]]
    used = Counter()
    for p in s["primitives"]:
        if p["type"] == "path":
            for k in ("fill", "stroke"):
                if p.get(k):
                    used[(p[k].get("paint") or p[k])["color"]] += 1
    for c in colours:
        assert used[c] > 0, f"{kind}: colour {c} not drawn"


def test_bytes_and_path_agree():
    pdf = bundle("line") / "figures" / "fig01.pdf"
    assert lynceus.scene(pdf.read_bytes()) == lynceus.scene(pdf)


def test_matches_rust_golden():
    assert lynceus.scene_dump(bundle("line") / "figures" / "fig01.pdf") == GOLDEN.read_text()


def test_errors_carry_codes():
    with pytest.raises(ValueError, match=r"\[unsupported_format\]"):
        lynceus.scene(b"not a pdf")


def test_inventory_lists_every_perdix_kind():
    inv = lynceus.inventory()
    kinds = {k["kind"] for k in inv["plots"]}
    assert {"line", "markers", "hist1d", "scatter"} <= kinds
    assert inv["lynceus_version"] == lynceus.__version__


@pytest.mark.parametrize("kind", KINDS)
def test_layout_axes_match_truth(kind):
    b = bundle(kind)
    lay = lynceus.layout(b / "figures" / "fig01.pdf")
    spec = json.loads((b / "specs" / "fig01.json").read_text())
    (frame,) = lay["frames"]
    axes = {a["side"]: a for a in frame["axes"]}
    for side, key in (("bottom", "x"), ("left", "y")):
        ax = axes[side]
        assert ax["calibration"]["scale"] == spec[key]["scale"]
        assert ax["title"] == spec[key]["label"]
        assert ax["lim"] == pytest.approx(spec[key]["lim"], rel=1e-6, abs=1e-6 * abs(spec[key]["lim"][1]))


def test_layout_summary_matches_rust_golden():
    golden = (GOLDEN.parent / "layout_000003.txt").read_text()
    got = "".join(f"# {k}\n" + lynceus.layout_summary(bundle(k) / "figures" / "fig01.pdf") for k in KINDS)
    assert got == golden


EXTRACTORS = {"line": "line/polyline", "markers": "markers/errorbar"}


@pytest.mark.parametrize("renderer", RENDERERS)
@pytest.mark.parametrize("kind", EXTRACTORS)
def test_extract_matches_truth(kind, renderer):
    import csv

    on(renderer, kind)
    b = bundle(kind, renderer)
    ext = lynceus.extract(b / "figures" / "fig01.pdf", kind)
    assert ext["schema"] == "lynceus/extraction/1"
    assert ext["extractor"] == EXTRACTORS[kind]
    (panel,) = ext["panels"]
    got = {s["label"]: s["points"] for s in panel["series"]}
    with open(b / "data" / "fig01.csv", newline="") as f:
        rows = list(csv.DictReader(f))
    names = [c for c in rows[0] if c not in ("x", "xerr") and ":" not in c]
    assert sorted(got) == sorted(names)
    def close(axis):  # within 1e-4 of the axis span (in log10 on a log axis)
        lo, hi = axis["lim"]
        if axis["scale"] == "log":
            span = math.log10(hi / lo)
            return lambda v: pytest.approx(float(v), rel=1e-4 * span * math.log(10))
        return lambda v: pytest.approx(float(v), rel=1e-9, abs=1e-4 * abs(hi - lo))

    ax, ay = close(panel["x"]), close(panel["y"])
    ey = lambda v: pytest.approx(float(v), abs=1e-4 * abs(panel["y"]["lim"][1] - panel["y"]["lim"][0]))  # noqa: E731
    for n in names:
        want = [r for r in rows if r[n]]
        assert len(got[n]) == len(want)
        for p, r in zip(got[n], want):
            assert p["x"] == ax(r["x"]) and p["y"] == ay(r[n])
            if f"{n}:yerr" in r and panel["y"]["scale"] == "linear":
                assert p["yerr"] == [ey(r[f"{n}:yerr"])] * 2
            if "xerr" in r and panel["x"]["scale"] == "linear":
                assert p["xerr"] == [pytest.approx(float(r["xerr"]), abs=1e-4 * abs(panel["x"]["lim"][1] - panel["x"]["lim"][0]))] * 2


@pytest.mark.parametrize("renderer", RENDERERS)
@pytest.mark.parametrize("kind", [*EXTRACTORS, "hist1d", "scatter", "hist_stacked"])
def test_extract_text_matches_rust_golden(kind, renderer):
    on(renderer, kind)
    got = lynceus.extract_text(bundle(kind, renderer) / "figures" / "fig01.pdf", kind)
    suffix = RENDERERS[renderer][1]
    assert got == (GOLDEN.parent / f"extract_{kind}{suffix}_000003.txt").read_text()


@pytest.mark.parametrize("renderer", RENDERERS)
def test_extract_hist1d_matches_truth(renderer):
    on(renderer, "hist1d")
    b = bundle("hist1d", renderer)
    ext = lynceus.extract(b / "figures" / "fig01.pdf", "hist1d")
    truth = json.loads((b / "data" / "fig01.json").read_text())
    (series,) = ext["panels"][0]["series"]
    bins = series["bins"]
    assert [round(x["value"]) for x in bins] == truth["counts"]
    assert [x["lo"] for x in bins] + [bins[-1]["hi"]] == pytest.approx(truth["edges"], abs=1e-6)


@pytest.mark.parametrize("renderer", RENDERERS)
def test_extract_scatter_matches_truth(renderer):
    on(renderer, "scatter")
    b = bundle("scatter", renderer)
    ext = lynceus.extract(b / "figures" / "fig01.pdf", "scatter")
    assert ext["extractor"] == "scatter/markers"
    truth = json.loads((b / "data" / "fig01.json").read_text())
    (panel,) = ext["panels"]
    got = {s["label"]: s["points"] for s in panel["series"]}
    assert sorted(f"{k}:x" for k in got) == sorted(k for k in truth if k.endswith(":x"))
    sx = abs(panel["x"]["lim"][1] - panel["x"]["lim"][0])
    sy = abs(panel["y"]["lim"][1] - panel["y"]["lim"][0])
    for name, pts in got.items():
        want = list(zip(truth[f"{name}:x"], truth[f"{name}:y"]))
        assert len(pts) == len(want)
        # no order: every truth point has its own extracted point within 1e-4 of the spans
        have = sorted((p["x"], p["y"]) for p in pts)
        xs = [h[0] for h in have]
        free = [True] * len(have)
        for x, y in want:
            i = bisect.bisect_left(xs, x - 1e-4 * sx)
            while i < len(have) and have[i][0] <= x + 1e-4 * sx:
                if free[i] and abs(have[i][1] - y) <= 1e-4 * sy:
                    free[i] = False
                    break
                i += 1
            else:
                raise AssertionError(f"{name}: no point at ({x}, {y})")


@pytest.mark.parametrize("renderer", RENDERERS)
def test_extract_hist_stacked_matches_truth(renderer):
    on(renderer, "hist_stacked")
    b = bundle("hist_stacked", renderer)
    ext = lynceus.extract(b / "figures" / "fig01.pdf", "hist_stacked")
    truth = json.loads((b / "data" / "fig01.json").read_text())
    series = ext["panels"][0]["series"]
    # bottom of the stack first, each component with its own counts
    assert [s["label"] for s in series] == list(truth["components"])
    for s in series:
        assert [round(x["value"]) for x in s["bins"]] == truth["components"][s["label"]]
        assert [x["lo"] for x in s["bins"]] + [s["bins"][-1]["hi"]] == pytest.approx(truth["edges"], abs=1e-6)


def test_extract_hist1d_text_matches_rust_golden():
    got = lynceus.extract_text(bundle("hist1d") / "figures" / "fig01.pdf", "hist1d")
    assert got == (GOLDEN.parent / "extract_hist1d_000003.txt").read_text()


def test_extract_unknown_kind():
    with pytest.raises(ValueError, match="unknown_kind"):
        lynceus.extract(bundle("line") / "figures" / "fig01.pdf", "nope")


@pytest.mark.parametrize("kind", ["line", "markers", "hist1d", "scatter", "hist_stacked"])
def test_extract_item_is_a_valid_mneme_item(kind, tmp_path):
    mneme = pytest.importorskip("mneme")
    out = tmp_path / "x.mneme.json"
    d = lynceus.extract_item(bundle(kind) / "figures" / "fig01.pdf", kind,
                             confidentiality="open", out=out, at="2026-12-08T00:00:00Z")
    core = d["record"]["core"]
    assert core["stage"] == "extracted"
    assert core["method"]["name"] == "direct"
    assert core["method"]["detail"].startswith("lynceus extractor ")
    item = mneme.read(out)  # verifies the id and the record's log
    assert item.id == d["record"]["id"]
    n = len(lynceus.extract(bundle(kind) / "figures" / "fig01.pdf", kind)["panels"][0]["series"])
    assert len(d["description"]["series"]) == n


def test_extract_item_needs_confidentiality():
    pdf = bundle("line") / "figures" / "fig01.pdf"
    with pytest.raises(TypeError):
        lynceus.extract_item(pdf, "line")  # no default: Lynceus cannot know who may see it
    with pytest.raises(ValueError):
        lynceus.extract_item(pdf, "line", confidentiality="restricted")  # groups missing
