"""Lynceus: deterministic extraction of the numbers behind plots.

The work is done in Rust (crates/); this package exposes it to Python with the same JSON the
`lynceus` CLI prints, as plain dicts:

    import lynceus
    scene = lynceus.scene("figures/fig01.pdf")      # schema lynceus/scene/1
    layout = lynceus.layout("figures/fig01.pdf")    # axes, ticks, calibration, legends
    lynceus.inventory()                              # extractor status per plot kind
"""

from __future__ import annotations

import json
import os

from lynceus import _lynceus

__version__ = _lynceus.__version__
__all__ = ["__version__", "extract", "extract_item", "extract_text", "inventory", "layout", "layout_summary", "scene", "scene_dump", "scene_text"]


def scene(source: str | os.PathLike | bytes, page: int = 0) -> dict:
    """Vector primitives of a figure (path or PDF bytes) as a dict (schema lynceus/scene/1)."""
    if isinstance(source, (bytes, bytearray)):
        return json.loads(_lynceus.scene_json_bytes(bytes(source), page))
    return json.loads(_lynceus.scene_json(os.fspath(source), page))


def scene_dump(path: str | os.PathLike, page: int = 0) -> str:
    """The scene as text, one line per clip and primitive (same as `lynceus scene --format text`)."""
    return _lynceus.scene_text(os.fspath(path), page)


def scene_text(s: dict) -> str:
    """All glyph texts of a scene in drawing order."""
    return "".join(p["text"] for p in s["primitives"] if p["type"] == "glyph")


def layout(path: str | os.PathLike, page: int = 0) -> dict:
    """Axes frames, ticks, axis calibration and legends of a figure (schema lynceus/layout/1)."""
    return json.loads(_lynceus.layout_json(os.fspath(path), page))


def layout_summary(path: str | os.PathLike, page: int = 0) -> str:
    """Short text summary of the layout (same as `lynceus layout --format text`)."""
    return _lynceus.layout_text(os.fspath(path), page)


def extract(path: str | os.PathLike, kind: str, page: int = 0) -> dict:
    """Data of a plot of `kind`: panels, series and points (schema lynceus/extraction/1)."""
    return json.loads(_lynceus.extract_json(os.fspath(path), kind, page))


def extract_text(path: str | os.PathLike, kind: str, page: int = 0) -> str:
    """Line-oriented dump of the extraction (same as `lynceus extract --format text`)."""
    return _lynceus.extract_text(os.fspath(path), kind, page)


def extract_item(path: str | os.PathLike, kind: str, *, confidentiality: str, page: int = 0,
                 out: str | os.PathLike | None = None, at: str | None = None) -> dict:
    """The extraction as a Mneme plot item (stage "extracted", method "direct"), as the parsed
    Mneme JSON file (keys mneme, record, description, data). `confidentiality` is "open",
    "internal:<groups>" or "restricted:<groups>" (groups comma-separated); Lynceus cannot know
    who may see a figure, so it has no default. `out` also writes the item (.mneme.json or
    .mneme.parquet); read it with `mneme.read`.
    """
    text = _lynceus.extract_item_json(os.fspath(path), kind, confidentiality, page,
                                      None if out is None else os.fspath(out), at)
    return json.loads(text)


def inventory() -> dict:
    """Which plot kinds Lynceus can extract (same as `lynceus list --format json`)."""
    return json.loads(_lynceus.inventory_json())
