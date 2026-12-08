"""The Python bindings return the same scene as the Rust library, and it holds what Perdix drew."""

import json
from collections import Counter
from pathlib import Path

import pytest

import lynceus

FIXTURES = Path(__file__).resolve().parents[1] / "fixtures" / "perdix"
GOLDEN = Path(__file__).resolve().parents[1] / "golden" / "scene_line_000003.txt"
KINDS = ["line", "markers", "hist1d", "scatter"]


def bundle(kind):
    return FIXTURES / f"plot_{kind}_000003"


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


def test_extract_line_matches_truth():
    import csv

    b = bundle("line")
    ext = lynceus.extract(b / "figures" / "fig01.pdf", "line")
    assert ext["schema"] == "lynceus/extraction/1"
    assert ext["extractor"] == "line/polyline"
    (panel,) = ext["panels"]
    got = {s["label"]: s["points"] for s in panel["series"]}
    with open(b / "data" / "fig01.csv", newline="") as f:
        rows = list(csv.DictReader(f))
    names = [c for c in rows[0] if c != "x" and ":" not in c]
    assert sorted(got) == sorted(names)
    for n in names:
        want = [(float(r["x"]), float(r[n])) for r in rows if r[n]]
        assert len(got[n]) == len(want)
        for p, (x, y) in zip(got[n], want):
            assert p["x"] == pytest.approx(x, rel=1e-5) and p["y"] == pytest.approx(y, rel=1e-5)


def test_extract_text_matches_rust_golden():
    got = lynceus.extract_text(bundle("line") / "figures" / "fig01.pdf", "line")
    assert got == (GOLDEN.parent / "extract_line_000003.txt").read_text()


def test_extract_unknown_kind():
    with pytest.raises(ValueError, match="unknown_kind"):
        lynceus.extract(bundle("line") / "figures" / "fig01.pdf", "nope")
