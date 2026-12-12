"""The Python bindings return the same scene as the Rust library, and it holds what Perdix drew."""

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
ROOT_KINDS = ["line", "markers", "hist1d", "scatter", "hist_stacked", "band", "profile", "ratio", "bar", "twin_y", "multipanel", "hist2d", "matrix", "pie", "contour"]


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


@pytest.mark.parametrize("renderer", ["matplotlib", "root"])
@pytest.mark.parametrize("kind", ["line", "hist1d"])
def test_layout_axes_from_png(kind, renderer):
    # raster input: axes only (no titles yet), limits within 0.5 % of the span
    b = bundle(kind, renderer)
    lay = lynceus.layout(b / "figures" / "fig01.png")
    spec = json.loads((b / "specs" / "fig01.json").read_text())
    (frame,) = lay["frames"]
    axes = {a["side"]: a for a in frame["axes"]}
    for side, key in (("bottom", "x"), ("left", "y")):
        want = spec[key]
        cal = axes[side]["calibration"]
        assert cal["scale"] == want["scale"]
        t = (lambda v: math.log10(v)) if want["scale"] == "log" else (lambda v: v)
        span = abs(t(want["lim"][1]) - t(want["lim"][0]))
        got = axes[side]["lim"]
        assert max(abs(t(g) - t(w)) for g, w in zip(got, want["lim"])) < 5e-3 * span


def test_layout_summary_matches_rust_golden():
    golden = (GOLDEN.parent / "layout_000003.txt").read_text()
    got = "".join(f"# {k}\n" + lynceus.layout_summary(bundle(k) / "figures" / "fig01.pdf") for k in KINDS)
    assert got == golden


# kinds with an extractor, and the extractor their fixture is read by
EXTRACTORS = {"line": "line/polyline", "markers": "markers/errorbar", "hist1d": "hist1d/stairs",
              "scatter": "scatter/markers", "hist_stacked": "hist_stacked/stairs",
              "band": "band/fill", "profile": "profile/errorbar",
              "ratio": "ratio/panels", "bar": "bar/rect",
              "twin_y": "twin_y/lines",
              "multipanel": "multipanel/lines",
              "hist2d": "hist2d/cells",
              "matrix": "matrix/text",
              "pie": "pie/wedges",
              "contour": "contour/lines"}
AT = "2026-12-08T00:00:00Z"  # fixed creation time (the item id does not depend on it)


def item_file(folder, stem):
    """The Mneme item file (JSON when small, Parquet when large)."""
    (f,) = [p for p in (folder / f"{stem}.mneme.json", folder / f"{stem}.mneme.parquet") if p.is_file()]
    return f


@pytest.mark.parametrize("renderer", RENDERERS)
@pytest.mark.parametrize("kind", EXTRACTORS)
def test_extract_item_matches_rust_golden(kind, renderer, tmp_path):
    """The bindings give the same Mneme item as the Rust library (its golden, whose numbers
    the Rust tests check against the truth)."""
    mneme = pytest.importorskip("mneme")
    on(renderer, kind)
    b = bundle(kind, renderer)
    ext = lynceus.extract(b / "figures" / "fig01.pdf", kind)
    assert ext["schema"] == "lynceus/extraction/1"
    assert ext["extractor"] == EXTRACTORS[kind]
    d = lynceus.extract_item(b / "figures" / "fig01.pdf", kind, confidentiality="open",
                             out=tmp_path / "x.mneme.json", at=AT)
    golden = mneme.read(item_file(GOLDEN.parent, f"extract_{kind}{RENDERERS[renderer][1]}_000003"))
    assert d["record"]["id"] == golden.id


@pytest.mark.parametrize("renderer", RENDERERS)
@pytest.mark.parametrize("kind", EXTRACTORS)
def test_extract_item_has_the_truth_series(kind, renderer, tmp_path):
    """Every series of the truth item (Perdix's Mneme item) comes back with as many rows."""
    mneme = pytest.importorskip("mneme")
    on(renderer, kind)
    b = bundle(kind, renderer)
    truth = mneme.read(item_file(b / "mneme", "fig01"))
    d = lynceus.extract_item(b / "figures" / "fig01.pdf", kind, confidentiality="open",
                             out=tmp_path / "x.mneme.json", at=AT)
    got = mneme.read(tmp_path / "x.mneme.json")

    def counts(item):
        names = [(s["name"], s["mark"], s.get("panel", 0), s.get("y_axis", "y"))
                 for s in item.description["series"]]
        return {names[i]: n for i, n in sorted(Counter(item.data["series"]).items())}

    want, have = counts(truth), counts(got)
    levels = (truth.description.get("extra") or {}).get("level_names") or []
    for (name, mark, panel, y_axis), n in want.items():
        if mark == "contour":
            # a sampled function is not drawn, its level lines are: lines named by level
            assert {k[0] for k in have if k[1] == "line"} == set(levels), (name, mark)
            continue
        hits = [k for k in have if k[:2] == (name, mark)]
        # a series without its own legend entry (a band's central curve) carries the label of
        # the entry it belongs to, which starts with its name
        hits = hits or [k for k in have if k[1] == mark and k[0].startswith(name)]
        # an unlabelled series (no legend): the only one of its mark in its panel (and on its
        # y axis) on both sides
        if not hits and [k[1:] for k in want].count((mark, panel, y_axis)) == 1:
            hits = [k for k in have if k[1:] == (mark, panel, y_axis)]
        assert len(hits) == 1 and have[hits[0]] == n, (name, mark)


def test_extract_unknown_kind():
    with pytest.raises(ValueError, match="unknown_kind"):
        lynceus.extract(bundle("line") / "figures" / "fig01.pdf", "nope")


@pytest.mark.parametrize("kind", EXTRACTORS)
def test_extract_item_is_a_valid_mneme_item(kind, tmp_path):
    mneme = pytest.importorskip("mneme")
    out = tmp_path / "x.mneme.json"
    d = lynceus.extract_item(bundle(kind) / "figures" / "fig01.pdf", kind,
                             confidentiality="open", out=out, at=AT)
    core = d["record"]["core"]
    assert core["stage"] == "extracted"
    assert core["method"]["name"] == "direct"
    assert core["method"]["detail"].startswith("lynceus extractor ")
    item = mneme.read(out)  # verifies the id and the record's log
    assert item.id == d["record"]["id"]
    panels = lynceus.extract(bundle(kind) / "figures" / "fig01.pdf", kind)["panels"]
    series = [s for p in panels for s in p["series"]]
    # a band with its central curve is two Mneme series ("line" and "band")
    n = sum(1 + bool(s.get("band") and s["points"]) for s in series)
    assert len(d["description"]["series"]) == n


def test_extract_item_needs_confidentiality():
    pdf = bundle("line") / "figures" / "fig01.pdf"
    with pytest.raises(TypeError):
        lynceus.extract_item(pdf, "line")  # no default: Lynceus cannot know who may see it
    with pytest.raises(ValueError):
        lynceus.extract_item(pdf, "line", confidentiality="restricted")  # groups missing
