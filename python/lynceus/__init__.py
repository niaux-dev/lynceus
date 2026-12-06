"""Lynceus: deterministic extraction of the numbers behind plots (the inverse of Perdix).

The work is done in Rust (crates/); this package exposes it to Python with the same JSON the
`lynceus` CLI prints, as plain dicts:

    import lynceus
    scene = lynceus.scene("figures/fig01.pdf")      # schema lynceus/scene/1
    lynceus.inventory()                              # extractor status per Perdix kind
"""

from __future__ import annotations

import json
import os

from lynceus import _lynceus

__version__ = _lynceus.__version__
__all__ = ["__version__", "inventory", "scene", "scene_text"]


def scene(source: str | os.PathLike | bytes, page: int = 0) -> dict:
    """Vector primitives of a figure (path or PDF bytes) as a dict (schema lynceus/scene/1)."""
    if isinstance(source, (bytes, bytearray)):
        return json.loads(_lynceus.scene_json_bytes(bytes(source), page))
    return json.loads(_lynceus.scene_json(os.fspath(source), page))


def scene_text(s: dict) -> str:
    """All glyph texts of a scene in drawing order."""
    return "".join(p["text"] for p in s["primitives"] if p["type"] == "glyph")


def inventory() -> dict:
    """Which Perdix plot kinds Lynceus can extract (same as `lynceus list --format json`)."""
    return json.loads(_lynceus.inventory_json())
