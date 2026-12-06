<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/lynceus-logo-dark.svg">
  <img alt="Lynceus, Daedalus extraction and resolution" src="site/assets/lynceus-logo-light.svg" height="160">
</picture>

# Lynceus

[![ci](https://github.com/niaux-dev/lynceus/actions/workflows/ci.yml/badge.svg)](https://github.com/niaux-dev/lynceus/actions/workflows/ci.yml)
[![scoreboard](https://img.shields.io/badge/scoreboard-niaux--dev.github.io%2Flynceus-F57816)](https://niaux-dev.github.io/lynceus/)

Lynceus was the Argonaut who could see through walls and into the earth.
Here he looks through a figure and reads the numbers behind it.

Lynceus is the inverse of [Perdix](https://github.com/niaux-dev/perdix): Perdix draws plots from
known numbers and saves them as truth; Lynceus reads the plots and gives the numbers back,
deterministically, and measures how well it does that against Perdix's truth.

See [PLAN.md](PLAN.md) for the plan.

## Status

Milestone 1 of the plan: the Rust workspace, the Scene layer (every path, colour, clip and glyph
of a vector PDF, in page coordinates) and the `lynceus` CLI and Python package. The extractors
themselves (layout, then `line`, `markers`, `hist1d`) come next; see
[docs/extractors.md](docs/extractors.md).

## Layout

| Path | What |
|---|---|
| `crates/lynceus-scene` | Scene IR (schema `lynceus/scene/1`, [schemas/scene-1.json](schemas/scene-1.json)) |
| `crates/lynceus-pdf` | PDF page -> Scene, via [hayro-interpret](https://crates.io/crates/hayro-interpret) |
| `crates/lynceus` | the library an orchestrator links against |
| `crates/lynceus-cli` | the `lynceus` command |
| `crates/lynceus-py`, `python/lynceus` | Python bindings (PyO3 + maturin) |
| `tests/fixtures/perdix` | Perdix bundles the tests read (no Perdix install needed) |
| `tools/build_site.py` | the GitHub Pages site |

## Quick start

Needs Rust 1.88+ and, for the Python package, Python 3.10+.

```bash
cargo test                                             # Rust tests on the Perdix fixtures
cargo run -p lynceus-cli -- scene tests/fixtures/perdix/plot_line_000003/figures/fig01.pdf --pretty
cargo run -p lynceus-cli -- list                       # extractor status per Perdix kind
pip install ".[dev]" && pytest                         # Python bindings + tests
python tools/build_site.py --out _site/                # the site, locally
```

```python
import lynceus
scene = lynceus.scene("fig01.pdf")   # dict, same JSON as `lynceus scene`
```
