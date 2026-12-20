<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/lynceus-logo-dark.svg">
  <img alt="Lynceus, Daedalus extraction and resolution" src="site/assets/lynceus-logo-light.svg" height="160">
</picture>

# Lynceus

[![ci](https://github.com/niaux-dev/lynceus/actions/workflows/ci.yml/badge.svg)](https://github.com/niaux-dev/lynceus/actions/workflows/ci.yml)
[![scoreboard](https://img.shields.io/badge/scoreboard-niaux--dev.github.io%2Flynceus-F57816)](https://niaux-dev.github.io/lynceus/)

Lynceus was the Argonaut who could see through walls and into the earth.
Here he looks through a figure and reads the numbers behind it.

Lynceus reads plots, from vector figures (PDF, then SVG) first and raster images later, and
gives back the numbers behind them, deterministically: the same input and the same Lynceus
version always give the same output.

See [PLAN.md](PLAN.md) for the plan.

## Status

- **Scene** (milestone 1): every path, colour, clip and glyph of a vector PDF, in page
  coordinates (`lynceus scene`).
- **Layout** (milestone 2): text runs, axes frames, ticks and their labels, the page→data
  calibration of each axis (linear or log), axis titles and legends (`lynceus layout`).
  Shared by all extractors.
- **Extractors** (milestone 3 on): one or more per plot kind, all on shared tooling (page→data
  mapping, primitive shapes, error bars, bin grids, series grouping, legend matching).
  Available: `line`, `markers`, `hist1d`, `scatter`, `hist_stacked`, `band`, `profile`, `ratio`, `bar`, `twin_y`, `multipanel`, `hist2d`, `matrix` and `pie` (`lynceus extract --kind hist1d`); see
  [docs/extractors.md](docs/extractors.md).
- **Raster input** (first step): a PNG is resolved into Scene primitives (frame, tick marks,
  tick-label digits), so the same layout reads and calibrates its axes (`lynceus layout fig.png`).
  Tick labels are read by matching digits against templates of free fonts (no ML). Inside the
  frame, coloured inks are separated (each pixel a blend of one ink with the background) and
  histograms drawn as stairs (step or filled) become stairs paths, so `lynceus extract --kind
  hist1d fig.png` reads them with the same extractor as a PDF; every bin then carries its
  reading uncertainty (`read_err`, 1σ in data units). Stacked histograms drawn as flat fills
  (outlined or not) are read too: the fill colours, their stacking order and each component's
  cumulative top per bin become one filled stairs path per component, read by
  `hist_stacked/stairs`. Markers with error bars become small marker boxes and bar segments
  through their centres, read by `markers/errorbar` (the marker shapes are not told apart).
  Lines (with or without markers on them) become one stroked polyline per colour, read by
  `line/polyline`. Point clouds (scatter plots, opaque or translucent markers, overlapping
  where dense) become one small box per marker, read by `scatter/markers`; markers hidden
  under others cannot be read. Profiles (markers with bin-wide x error bars) are read by
  `profile/errorbar`. Ratio plots (a filled prediction under black data points, over a
  ratio panel) are read by `ratio/panels`; steps of the prediction too small to see are split
  at the data points (each sits in the middle of its bin). ROOT's ratio panels are mostly not
  read from PNG yet. Bands (a translucent fill between two edges, with or without an
  outline, a central line and data points over it) become one filled polygon each, read by
  `band/fill`; hatched bands are not read yet. Lines against two y axes are read by
  `twin_y/lines`: each goes on the axis coloured like it (the tick labels' colour is read),
  else by drawing order (where lines cross, or the legend's order). 2D histograms are read
  by `hist2d/cells`: the colour bar strip next to the frame becomes an image with its own
  axis, and the grid of coloured cells inside the frame one filled rectangle per cell. Axis
  titles, legend labels and the other plot
  kinds are not read from PNG yet.
- **Mneme items**: an extraction can be written as a [Mneme](https://github.com/niaux-dev/mneme)
  plot item, the common data format of the Daedalus libraries (`--format mneme`,
  `lynceus.extract_item`). Its record says stage `extracted`, the method (`direct`, with the
  extractor and any approximate bins), the source document's hash and who may see it; the
  caller must give the confidentiality, since Lynceus cannot know it for a figure.
  The source's `locator` also says where each panel sits on the page, so a viewer can lay a
  redraw of the item exactly over the source drawing:
  ```json
  "locator": {"page": 0, "page_size": [460.8, 345.6],
              "frames": [{"panel": 0, "bbox": [57.6, 38.0, 414.7, 304.1],
                          "x": {"along": "x", "scale": "linear", "edges": [0, 10]},
                          "y": {"along": "y", "scale": "log", "edges": [0.1, 1000]}}]}
  ```
  Page points, origin at the bottom-left corner; `edges` are the axis values at the frame's
  lower and upper edge along the page direction `along` (a horizontal bar chart's item x axis
  runs along the page's y). A categorical axis is linear in the category index, as in the
  item. A drawing without axes (a pie) has no frame.

## Layout

| Path | What |
|---|---|
| `crates/lynceus-scene` | Scene IR (schema `lynceus/scene/1`, [schemas/scene-1.json](schemas/scene-1.json)) |
| `crates/lynceus-pdf` | PDF page -> Scene, via [hayro-interpret](https://crates.io/crates/hayro-interpret) |
| `crates/lynceus-raster` | PNG -> Scene: frame, ticks and tick labels read from the pixels; colour classes and stairs inside the frame; stacks of flat fills; markers and error bars (profiles too, black ones in ratio plots); lines; point clouds; translucent bands; tick label colours (two y axes); colour bar strips and 2D histogram cells |
| `crates/lynceus-layout` | Scene -> Layout: text runs, frames, axes, calibration, legends (schema `lynceus/layout/1`) |
| `crates/lynceus-extract` | Scene + Layout -> data: shared extraction tooling and the extractors (schema `lynceus/extraction/1`, [schemas/extraction-1.json](schemas/extraction-1.json)) |
| `crates/lynceus` | the library an orchestrator links against |
| `crates/lynceus-cli` | the `lynceus` command |
| `crates/lynceus-py`, `python/lynceus` | Python bindings (PyO3 + maturin) |
| `tests/fixtures` | test figures with their known numbers (see [Testing](#testing)) |
| `tools/build_site.py`, `tools/site_axes.py` | the GitHub Pages site (scoreboard: axes, plots, plots from PNG, failed figures) |

## Quick start

Needs Rust 1.88+ and, for the Python package, Python 3.10+.

```bash
cargo test                                             # Rust tests on the test figures
cargo run -p lynceus-cli -- scene tests/fixtures/perdix/plot_line_000003/figures/fig01.pdf --format text
cargo run -p lynceus-cli -- layout tests/fixtures/perdix/plot_line_000003/figures/fig01.pdf --format text
cargo run -p lynceus-cli -- extract --kind line tests/fixtures/perdix/plot_line_000003/figures/fig01.pdf --format text
cargo run -p lynceus-cli -- extract --kind line fig01.pdf --format mneme --confidentiality open --out fig01.mneme.json
cargo run -p lynceus-cli -- list                       # extractor status per plot kind
pip install ".[dev]" && pytest                         # Python bindings + tests
pip install ".[site]" && python tools/build_site.py --out _site/   # the site, locally
```

```python
import lynceus
scene = lynceus.scene("fig01.pdf")            # dict, same JSON as `lynceus scene`
data = lynceus.extract("fig01.pdf", "line")    # panels -> series -> points
item = lynceus.extract_item("fig01.pdf", "line", confidentiality="internal:my-group",
                            out="fig01.mneme.json")   # Mneme plot item (read with mneme.read)
```

## Testing

The test figures, and the numbers they were drawn from, are generated with
[Perdix](https://github.com/niaux-dev/perdix), a generator of plots with known truth. Perdix is
used only in the tests and the evaluation; Lynceus itself does not depend on it or know who drew
a figure. The fixtures in `tests/fixtures/perdix` (drawn by matplotlib) and
`tests/fixtures/perdix-root` (the same figures drawn by ROOT) are committed, so the tests need no
Perdix or ROOT install. Every extractor must read both. `tests/fixtures/perdix-axes` and
`tests/fixtures/perdix-axes-root` add figures with log axes and variable or log-spaced bins. Their truth is Perdix's Mneme item of
each figure (`mneme/fig01.mneme.json`, or `.parquet` when large), and the extraction goldens are
Mneme items too (`tests/golden/extract_*.mneme.*`, refreshed with `LYNCEUS_UPDATE_GOLDEN=1 cargo test`):
committed numbers are JSON up to 1000 cells and Parquet above.

The evaluation generates fresh test figures (Perdix pinned in `tests/eval/perdix-commit.txt`) and
scores Lynceus against their truth; CI runs it on every PR and the site shows the results:

```bash
pip install "perdix[root] @ git+https://github.com/niaux-dev/perdix@$(cat tests/eval/perdix-commit.txt)"
python tools/eval_axes.py --seeds 1-50 --out eval/      # axis recovery per plot kind
python tools/eval_extract.py --seeds 1-100 --out eval/ --gallery eval/gallery  # data recovery per extractor
python tools/eval_axes.py --style root --seeds 1-50 --out eval/root/ --kinds line,markers,hist1d  # ROOT-drawn
python tools/eval_extract.py --style root --seeds 1-100 --out eval/root/ --gallery eval/root/gallery
python tools/build_site.py --out _site/ --eval eval/
```

Raster axes are scored on the committed fixtures, as PNG (the one the plotting library saved,
and the PDF re-rasterised with pdftoppm at 72, 100, 150 and 300 dpi):

```bash
cargo build --release -p lynceus-cli
python tools/eval_raster_axes.py --out eval/raster-axes.json --check tests/eval/raster-axes-thresholds.json
```

hist1d data from PNG is scored on generated test figures (stairs modes) of both renderers, in
pixels of the input: right number of bins, edges within 1 px, values within 1.5 px, and how
often the truth lies within 2σ of the reported `read_err`:

```bash
python tools/eval_raster_extract.py --style matplotlib --seeds 1-100 --out eval/raster-extract/ \
    --check tests/eval/raster-extract-thresholds.json
python tools/eval_raster_extract.py --style root --seeds 1-100 --out eval/raster-extract/ \
    --check tests/eval/raster-extract-thresholds.json
```

hist_stacked data from PNG the same way (`--kind hist_stacked`): right number of components and
bins, edges within 1 px and every cumulative top within 1.5 px, checked against
`tests/eval/raster-extract-hist_stacked-thresholds.json`.

markers data from PNG (`--kind markers`): a point is right when its centre lies within 1 px and
each error bar end within 1.5 px of the truth; points under a legend are left out. Few figures
have every point right yet (dense series hide each other's markers and bars), so CI checks the
share of points read right (`min_points_right` in
`tests/eval/raster-extract-markers-thresholds.json`).

line data from PNG (`--kind line`): a truth point is right when it lies within 1.5 px of the
polyline read for its series; points outside the axis limits or under a legend are left out. A
figure is right when every series is found, every point is right and the line ends are within
1.5 px; few are yet, so CI checks the share of points read right
(`tests/eval/raster-extract-line-thresholds.json`).

scatter data from PNG (`--kind scatter`): truth and read points are matched one to one, and a
truth point is right when its match lies within 1 px in x and y; extra points read are
reported. Markers hidden under others cannot be read, so CI checks the share of points read
right (`tests/eval/raster-extract-scatter-thresholds.json`).

profile data from PNG (`--kind profile`) is scored as markers (centre within 1 px, bar ends
within 1.5 px; a bar shorter than the marker may be missing), checked against
`tests/eval/raster-extract-profile-thresholds.json`.

ratio data from PNG (`--kind ratio`): the prediction histogram is scored as hist1d (edges
within 1 px, values within 1.5 px), the data and ratio points as markers on their own panels;
CI checks the share of data and ratio points read right
(`tests/eval/raster-extract-ratio-thresholds.json`).

band data from PNG (`--kind band`, filled and outlined bands; hatched ones are not scored):
both edges of the band at every truth sample within 1.5 px, the central line's points within
1.5 px of the line read, the data points as markers; CI checks the share of all three read
right (`tests/eval/raster-extract-band-thresholds.json`).

twin_y data from PNG (`--kind twin_y`): each truth series scored as a line (points within
1.5 px) against the series read on its own y axis; CI checks the share of points read right
(`tests/eval/raster-extract-twin_y-thresholds.json`).

hist2d data from PNG (`--kind hist2d`): per truth bin, the cell read over its middle must have
its edges within 1 px and the count inside its colour level, give or take one level; CI
checks the share of bins read right (`tests/eval/raster-extract-hist2d-thresholds.json`).

`--gallery` keeps the first test figures of each kind that are read right and not flagged, up to
two more with log axes or non-equal bins the first ones do not show (`--gallery-axes`), and the
first two that failed or that the extractor flagged approximate (`--gallery-failed`; the site's
Failed section of the plots), as Mneme items: the generator's truth item
(stage `generated`) and Lynceus's extraction (stage `extracted`), linked `compared_with` the truth.
The site shows each pair as [Polyidus](https://github.com/niaux-dev/polyidus) flip cards whose
back is the item's record. The extraction's card lays its redraw over the PDF Lynceus read
(kept as `source.pdf`), placed by the item's locator, with a fader from the source through both
to the redraw alone (Polyidus overlay).

The site's Axes category reads the committed fixtures at build time, from the vector PDF and from
the PNG, and lays what the layout step found over each figure with the same overlay: the frame,
every tick, and at each labelled major tick the value the calibration gives there, written over
the label it was read from. Each input's axes are a Mneme item without series (its locator places
the frames). Figures whose axes are not read right from either input go to the Axes' Failed
section; `eval/raster-axes.json` adds the CI raster scores (pdftoppm at 72-300 dpi).

Plots read from PNG have their own category, "Plots from PNG", apart from the vector scores, so
each input path is scored and developed on its own: per kind and renderer the pixel-based scores
of `tools/eval_raster_extract.py` (native PNG and pdftoppm at 72-300 dpi), and the figures it keeps
with `--gallery` (read from pdftoppm at 150 dpi by default), clean ones and a Failed section, with
the overlay laid over the PNG that was read.
