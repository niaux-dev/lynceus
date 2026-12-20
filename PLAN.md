# Lynceus — plan for a deterministic plot extractor

*Plan agreed 2026-12-06 (Rust core + Python bindings). Updated 2026-12-06 after review of PR #1: Perdix is a test tool only.*

## 1. Purpose

Lynceus reads plots and gives back the numbers behind them. In operation the figures come from
unknown authors and tools, so Lynceus knows nothing about who drew a figure.

To develop and measure it, the tests use [Perdix](https://github.com/niaux-dev/perdix), a generator
of plots with known numbers (truth). Perdix appears only in the tests and the evaluation harness,
never in the library, CLI or output formats. The evaluation measures, statistically and per plot
kind, how well Lynceus recovers the truth.

Scope of this plan:

- **Vector figures first** (PDF, then SVG). Raster and scanned figures come later.
- **Deterministic extractors only**: no ML, no LLM, no randomness. The same input bytes and the
  same Lynceus version give byte-identical output.
- **One extractor per plot kind.** The kinds follow the plots Perdix can generate, so each has a test source. The first three are `line`, `markers` and `hist1d`.
- **Runs inside a Rust orchestrator later**, so the core is a Rust library with a JSON contract.

```
Lynceus: figure.pdf ──parse──▶ scene ──layout──▶ axes + legend ──extract──▶ numbers (lynceus/extraction/1)
Tests:   Perdix numbers (truth) ──draw──▶ figure ──Lynceus──▶ numbers ──compare with truth──▶ scores
                                                                        └──▶ eval vs truth ──▶ scores
```

## 2. Language and interfaces (recommendation)

**Rust core, Python on top.** The extractors are written in Rust. Python is used only where it is
strongest: the evaluation harness, which calls Perdix (Python) to make truth and numpy/scipy to
score.

Three ways in, all calling the same Rust code:

| Consumer | Interface |
|---|---|
| Rust orchestrator (later) | the `lynceus` crate: `lynceus::extract(&bytes, &Options) -> Result<Extraction, Error>` |
| Anything else, agents, shell | the `lynceus` CLI: JSON on stdout, typed error codes, `--json-lines` for batches |
| Python (eval harness, notebooks) | `pip install lynceus` wheel built with PyO3 + maturin; returns plain dicts |

The JSON outputs have versioned schemas (`schemas/*.json`), so a non-Rust consumer never depends on
Rust types.

Why Rust now rather than Python first: a Python prototype would be rewritten once the orchestrator
arrives, and the hard part (geometry and layout heuristics) is exactly what would have to be ported.
The library spike in section 4 shows the Rust PDF stack already gives what we need.

## 3. Repository layout

```
lynceus/
  Cargo.toml                 # workspace
  crates/
    lynceus-scene/           # the Scene IR: paths, glyphs, clips, colours (serde); format-agnostic
    lynceus-pdf/             # PDF -> Scene (hayro-interpret Device implementation)
    lynceus-svg/             # SVG -> Scene (usvg)
    lynceus-layout/          # text assembly, axes frames, ticks, axis calibration, legend
    lynceus-extract/         # Extractor trait, registry, kinds/{line,markers,hist1d}.rs
    lynceus/                 # facade crate: extract(), classify(), list(); what the orchestrator uses
    lynceus-cli/             # `lynceus` binary
    lynceus-py/              # PyO3 bindings (maturin)
  python/lynceus/            # Python package: bindings re-export + eval harness
    eval/                    # corpus, matching, metrics, report
  schemas/                   # scene/1, extraction/1, eval-report/1 (JSON Schema)
  tests/fixtures/            # a few committed Perdix bundles (golden tests, no Perdix needed)
  tools/build_site.py        # GitHub Pages: extractor inventory + per-kind scoreboard + examples
  site/assets/               # lynceus logos from niaux-dev/daedalus logos/{light,dark}
  docs/extractors.md         # `lynceus list --markdown`, CI checks it is current
  PLAN.md  README.md
  .github/workflows/ci.yml
```

## 4. Libraries

| Need | Choice | Notes |
|---|---|---|
| PDF content (paths, colours, glyphs + Unicode, clips) | **hayro-interpret** 0.9 (Apache-2.0/MIT) | Pure Rust, no C deps. Implement its `Device` trait to collect primitives. Young (0.x), so it sits behind `lynceus-pdf` and can be swapped. |
| PDF fallback | lopdf (MIT) or pdfium-render | Only if hayro falls short on real papers. |
| SVG | **usvg** 0.50 (Apache-2.0/MIT) | Resolves CSS, transforms and `<use>` into simple paths and text. |
| Geometry | kurbo (comes with hayro) | Bounding boxes, path flattening, affine transforms. |
| JSON | serde, serde_json, schemars | schemars generates the JSON schemas from the Rust types. |
| Python bindings | PyO3 + maturin | One wheel per platform in CI. |
| Eval | numpy, scipy; Perdix from git | Perdix pinned to a commit so truth stays reproducible. |

Avoided: **PyMuPDF** (AGPL-3.0); it would pull the whole project under AGPL.

**Spike (done today).** A 60-line `hayro-interpret` device on Perdix `line`, `hist1d` and `scatter`
PDFs (seed 3) recovered:
- every data primitive with its exact colour: 4 line series of 19 points, the 25-bin stairs path,
  and all 960 scatter markers (plus 1 legend marker);
- every glyph with its Unicode value and page position: tick labels, axis labels, legend names,
  including the superscript in `10⁻¹` (separate glyphs at a raised baseline and smaller size).

matplotlib writes PDF coordinates with high precision and draws ticks at round values, so vector
extraction should come close to exact. The eval harness will tell us how close.

## 5. Pipeline

### 5.1 Scene (`lynceus-scene`, `-pdf`, `-svg`)
A flat, ordered list of primitives in page coordinates (points, y up):
- `Path`: segments, fill and/or stroke paint (RGBA incl. opacity), line width, dash, the active clip,
  z-order index.
- `Glyph`: Unicode text, origin, font size, rotation, font name, fill colour.
- `Image`: bounding box only (raster content is out of scope here).

`lynceus scene fig.pdf` dumps it as JSON (`lynceus/scene/1`) for debugging and for other tools.

### 5.2 Layout (`lynceus-layout`), shared by all kinds
1. **Text**: glyphs → words → lines, by baseline, size and rotation. Superscripts and the
   Unicode minus are folded into numbers (`10⁻¹` → 0.1, `−2` → -2, `1e15` in labels kept as text).
   matplotlib's axis offset text (`×10³`, `1e3` at the axis end) is detected and applied.
2. **Axes frames**: the data clip rectangles (matplotlib clips every data artist to its axes) plus
   the spines. One figure can have several frames (ratio, multipanel, twin y come later).
3. **Ticks**: short strokes perpendicular to a spine; minor vs major by length.
4. **Calibration**: match each numeric tick label to its tick, then fit page→data for linear and for
   log10, keep the one with near-zero residual. The residual is reported as a quality number.
5. **Axis titles**: rotated text left of the y axis, text under the x labels; split into name and
   `[unit]`.
6. **Legend**: a box (or a block of text without a box) of swatch + label pairs; each swatch gives a
   style key (colour, dash, marker shape, fill) that names the matching data series.
7. **Data primitives**: everything inside a data clip that is not grid, frame or legend, grouped by
   style key.

### 5.3 Extractors (`lynceus-extract`)
```rust
trait Extractor {
    fn name(&self) -> &'static str;                       // "<kind>/<variant>", e.g. "line/polyline"
    fn kind(&self) -> &'static str;                       // plot kind name
    fn description(&self) -> &'static str;
    fn extract(&self, s: &Scene, l: &Layout) -> Result<Extraction, ExtractError>;
}
```
A kind can have several extractors (one per way of drawing it); the registry tries them in
order and the first success wins. Shared tooling in the crate root: `Mapper` (page → data via
the layout's calibrations), `shapes` (polyline, segment, closed shape, marker centre),
`errorbars` (vertical/horizontal bars and caps through point centres), `bins` (stairs
outlines, completing equal-width bin grids),
`group_by` / `series_style` (split a frame's data primitives into series), `assign_labels`
(series ↔ legend entries by colour, dash and marker). Kind detection (`--kind auto`) comes later.
Kinds register in a table; `lynceus list` prints every plot kind
with the status of its vector and raster extractors.

**First three extractors** (in Perdix's order of building, swapping `scatter` for `hist1d` because
`hist1d` adds a new primitive type, while `scatter` mostly reuses the marker code from `markers`):

| Kind | What it reads | Output data | Test variations to cover (Perdix style choices) |
|---|---|---|---|
| `line` | One open polyline per series; vertices → data coordinates. Markers on the line, if drawn, confirm the vertices. Series named from the legend by colour + dash. | CSV columns `x`, one per series | 1-4 series, linear/log x and y, 4 line styles, markers or none, legend frame on/off, 3 palettes, grid |
| `markers` | Repeated small closed paths with the same shape → centres. Vertical error-bar segments through a centre → `yerr` (half length); horizontal → `xerr`; caps optional. | CSV `x`, `xerr?`, per series value + `<series>:yerr` | 1-3 series, 5 marker shapes, open/filled, cap size 0/2/3, optional x errors, log axes |
| `hist1d` | Three modes: **step** (one stairs path → edges + heights), **filled** (filled polygon + outline), **points** (markers at bin centres with √N bars). Counts rounded to integers; in points mode the √N bar length is a consistency check; empty bins are recovered from the equal bin width. | JSON `edges`, `counts` | 10-80 bins, 3 modes, log y, legend on/off |

Next in line: `scatter`, `hist_stacked`, `band`, `profile`, `ratio`, then the rest of Perdix's 15
kinds.

### 5.4 Output contract (`lynceus/extraction/1`)
```json
{
  "schema": "lynceus/extraction/1",
  "kind": "line", "extractor": "line/polyline",
  "source": {"format": "pdf", "page": 0, "sha256": "sha256:…"},
  "panels": [{"frame": 0,
              "x": {"side": "bottom", "scale": "log", "lim": [0.1, 10.0],
                    "title": "Phi [1e15 neq/cm2]", "name": "Phi", "unit": "1e15 neq/cm2"},
              "y": {"…": "…"},
              "series": [{"label": "Layout B", "style": {"stroke": "#1b9e77", "…": "…"},
                          "z": [117, 118], "points": [{"x": 0.1, "y": 5.386, "yerr": [0.2, 0.2]}]}]}],
  "notes": []
}
```
Schema in `schemas/extraction-1.json`; `lynceus extract --format text` gives a line dump for
reading by eye. Binned series (histograms) carry `bins` ({lo, hi, value, err?}) in addition
to, or instead of, `points`.
`data` is Lynceus's own per-kind format, documented with the schema. The evaluation harness converts
Perdix truth into it before comparing; nothing in the output refers to Perdix.
Input hash, version and parameter hash are there for Ariadne (provenance) later.

**Determinism rules**: no hash-map iteration order in outputs (BTreeMap / sorted), fixed tolerances
recorded in `params`, stable tie-breaking by z-order, floats serialised with shortest round-trip
form. A golden test checks that the extraction of each committed fixture, as a Mneme item, keeps
its content id.

**Committed data files follow the Daedalus rule (Andi, PR #12 review)**: numbers are Mneme items,
JSON up to 1000 cells (rows × columns) and Parquet above (`lynceus::file_suffix`, as Mneme's
`save`). The fixtures keep Perdix's truth item (`mneme/fig01.mneme.*`), not Perdix's own data
files, and the extraction goldens are Mneme items (`tests/golden/extract_<kind>[_root]_000003.mneme.*`).

### 5.5 Mneme items (Andi, 2026-12-08)

Everything Lynceus produces for others is also available as a Mneme plot item (`mneme/plot/1`,
Mneme pinned in `Cargo.toml` to the commit Polyidus uses): `lynceus extract --format mneme
--confidentiality …`, `lynceus.extract_item(…)`, `lynceus::extract_item_file`. Mapping:

- panels → Mneme panels (axis title, name, unit, scale, limits); series → Mneme series (legend
  label, mark `line` / `markers` / `hist`, colour, dash, marker); points and bins → the long table
  (`x`, `y`, `ey_lo`/`ey_hi`, `ex_lo`/`ex_hi`; `x_lo`/`x_hi` for bins).
- record core: stage `extracted`, method `direct` with detail `lynceus extractor <name>` and, when
  some bins are approximate, which ones; producer `lynceus <version>`; source = the input
  document (format, page, sha256).
- confidentiality is required from the caller (open, internal:<groups>, restricted:<groups>).
- The evaluation links each extraction `compared_with` the generator's truth item; the site shows
  both as Polyidus flip cards (record on the back).

## 6. Evaluation harness (`python/lynceus/eval`)

`lynceus-eval --kind line --seeds 1-1000 --out eval/` (and `--corpus <dir>` for fixed Perdix bundles):

1. Make (or read) Perdix bundles: `perdix.items.generate_plot(seed, kind)`.
2. Run the extractor on `figures/fig01.pdf` with the kind given and, separately, with `--kind auto`.
3. Score against `data/fig01.*` and `specs/fig01.json`.
4. Write `eval-report/1` JSON and an HTML page.

Metrics per kind:

| Level | Metric |
|---|---|
| Outcome | success / error / wrong-structure rate, with Wilson 95% intervals |
| Classification | `--kind auto` accuracy; confusion matrix once there are several kinds |
| Axes | scale (lin/log) correct; limits relative error; label and unit exact match |
| Structure | series count and names exact; point count / bin count exact |
| Values | per value, error normalised to the axis span (log span for log axes): median, 95th percentile, max; fraction within 1e-3, 1e-4, 1e-6 |
| Error bars | `yerr`/`xerr` relative error, same summary |
| Histograms | edges relative error; fraction of bins with the exact integer count; χ²/ndf |

Every metric is also **split by Perdix's `style_choices`** (palette, marker, mode, log axes, legend
frame, number of series, …), so a weakness shows up as "fails on open markers with log y" rather
than as a lower average. Bootstrap intervals on the medians.

CI gate (proposal): on a fixed set of 200 seeds per kind, success ≥ 99 % and the 95th-percentile
normalised error ≤ 1e-4; a regression against `main` fails the PR.

## 7. CI, site and look (matching Perdix)

- `ci.yml`: `cargo fmt --check`, `clippy -D warnings`, `cargo test`; `maturin develop` + `pytest`;
  eval on the fixed seeds; inventory current (`lynceus list --markdown | diff - docs/extractors.md`);
  strict check that every registered extractor has an eval test that exports 5 gallery examples.
- `pages` job on push to `main`, same shape as Perdix's: `tools/build_site.py` builds
  niaux-dev.github.io/lynceus with the same CSS and layout as the Perdix gallery. Per kind: the
  5 examples (Perdix PNG with the extracted points drawn over it), the scoreboard from section 6, and
  the worst cases.
- Logo: `logos/{light,dark}/lynceus-logo.svg` and `lynceus-icon.svg` from niaux-dev/daedalus, copied
  to `site/assets/` and inlined in the README and the site, as in Perdix.
- Badges: tests, gallery/scoreboard.

## 7b. Shared tooling and raster input (Andi, 2026-12-08)

- One PR per extractor. Renderers (matplotlib, ROOT, office tools, …) draw the same plot kind
  differently, so a kind may get several extractors over time.
- Any sub-task an extractor needs (read an axis, find or ignore the legend, map page points to
  data, group a series' marks by style, …) is first looked for in the shared crates
  (`lynceus-layout`, `lynceus-extract`'s common module) and added there if missing, so every
  extractor and every input type uses it.
- Raster input will first be resolved into Scene primitives (lines, marks, text boxes), so
  the layout step and the extractors run on it unchanged. The Scene is the boundary between
  input type and extraction.
  - First step (2026-12-12, `lynceus-raster`): axes from PNG. Frame lines at their sub-pixel
    centres, tick marks (also over filled bars; a tick hidden at a frame corner is put back
    where a label is centred on it), tick-label digits by template matching (DejaVu Sans,
    Liberation Sans/Serif; touching digits split at equal pitch), exponents, minus and dots.
    The layout accepts a calibration only if the labelled ticks form an even linear or log
    sequence (fit within a tenth of the label spacing; with four labels or more one misread
    label may be dropped). Tracing to vector first (vtracer) was tried and found no frame:
    the frame, its ticks and touching data merge into one filled outline, and text becomes
    outlines that still need reading. Open: reading axis titles (more templates, Tesseract,
    or an ML OCR, which section 1 rules out so far).
- Every extractor reads figures drawn by matplotlib **and by ROOT** (Andi, 2026-12-08), and is
  scored on both. What ROOT does differently, and where the shared tooling handles it:
  - no clip path around the data (ROOT cuts the data itself): frames are also found as stroked
    rectangles with ticks on two sides or more; data = unclipped primitives centred inside;
    tick marks, legend handles and anything drawn on the legend box are taken out again
    (`lynceus-layout`);
  - ticks inside the frame, drawn twice, mirrored on top/right; error bars ending on the frame
    edge are not ticks (tick colour, shared lengths, longest mostly-labelled length);
  - exponents drawn before their base (`10^{-1}`): text runs are joined geometrically;
  - log axes labelled only at 1 and 10: the minor ticks at 2..9 × 10^n decide the scale;
  - legends: handle further left of the label, inside the data, drawn right after the label;
  - error bars as two arms leaving the marker free (`errorbars`); a bar cut at the frame edge,
    or left out because it is shorter than the marker, is read as drawn and the point is
    marked `err_partial` (the true error may be larger);
  - empty bins on a log axis drawn on the frame floor read as 0 (`Mapper::y_value`).

## 7c. Data from raster input: hist1d first (Andi, 2026-12-12)

The first plot kind read from PNG is `hist1d`, then `line`. A histogram has one series (no
legend label to read, which the raster front-end cannot do yet), only flat plateaus and
vertical risers, and a strong prior: bin edges lie on one grid and every plateau spans many
pixel columns, so a fraction of a pixel is reachable. Its axes were already read right 19 of
20 times at 150 and 300 dpi.

- **Colour classes** (`lynceus-raster::data`): the coloured inks inside a frame are found from
  a chroma-weighted hue histogram; each pixel is a blend `a·ink + (1−a)·background`, which gives
  its coverage. A translucent fill has the hue of its outline and shows as one coverage level
  below one. Black and grey (frame, ticks, text, grid, legend boxes) are no class, and frame
  and tick detection now ignore coloured pixels (a histogram along the frame, a riser on the
  floor). Data drawn in black or grey is not read yet.
- **Stairs tracing**: plateaus are chains of short vertical ink runs across columns, risers
  chains of short horizontal runs across rows (gaps of a tick mark bridged), centred by
  coverage across the line and averaged along it. Edges come from risers, from plateaus that
  meet without a riser, and from plateau ends. Where the sure edges fit one equal-width grid
  and most plateaus (off the floor) are one cell wide, with no tall plateau over three cells
  or more, every grid point is an edge (equal neighbours, empty bins on the floor) up to the
  frame sides that lie on it; otherwise the binning is variable. Small legend handles that
  touch neither the floor nor a side are left out. Output: one stroked stairs path per ink,
  not clipped, so `hist1d/stairs` reads it unchanged.
- **Uncertainty**: Scene paths carry `sigma` [x, y] (1σ of the vertices, page points; empty
  for vector input): the spread of the line centre along each plateau and riser, a pixel's
  uniform 0.29 px where the renderer snapped the line to the pixel grid, and the grid fit's
  residual for edges. `Mapper::x_sigma/y_sigma` turn it into data units and `Bin.read_err`
  {lo, hi, value} carries it (kept apart from `err`, a drawn error bar). Mneme rows have no
  column for it yet; the item's method detail states the largest values.
- **Bins not seen**: for raster input the extractor completes the bin grid to the frame edges
  on linear axes too (empty bins hidden behind the frame line); a stretch of a variable
  binning that is not drawn stays one bin, flagged approximate, as for vector input.
- **Evaluation** (`tools/eval_raster_extract.py`, tests and eval only): generated test figures
  (seeds 1-100, step and filled modes) of both renderers, as the native PNG and re-rasterised
  with pdftoppm at 72, 100, 150 and 300 dpi, scored in pixels: right number of bins, edges
  within 1 px, values within 1.5 px; plus the share of truth values within 2σ of `read_err`.
  First numbers (right / read_err coverage): matplotlib native 69 % / 56 %, 150 dpi 80 % /
  97 %, 300 dpi 72 % / 95 %; ROOT native 34 % / 64 %, 150 dpi 53 % / 93 %, 300 dpi 49 % / 91 %.
  CI checks `tests/eval/raster-extract-thresholds.json`; goldens of the committed fixtures'
  native PNGs are Mneme items in `tests/golden/raster/`.
- **Known gaps**: bins within a pixel or two of the floor, narrow bins where the step is
  smaller than the line width, tick marks inside the frame (ROOT) that interrupt plateaus near
  the floor, and the axis calibration error, which `read_err` does not include yet (hence the
  low coverage on native PNGs, whose renderers snap every line to the pixel grid). Next:
  `hist1d/points` (markers and error bars from PNG), then `line`.
- **Scoreboard** (Andi, 2026-12-15): plots read from PNG get their own category, "Plots from
  PNG", with its own Failed section, apart from the vector scores: the scoreboard is there to
  develop each input path systematically, and in the end the path with the fewest errors is the
  one to take. Every further raster extractor adds its kind there.

## 7d. Next kinds from PNG: hist_stacked, markers, line (Andi, 2026-12-16)

One PR each, in this order. `hist_stacked` first:

- **Stack reader** (`lynceus-raster::stack`, tried before the stairs tracer): flat fill colours
  are exact colours with solid interiors (not the background, which is read under the frame
  top, not black or grey, not a blend of the background with another fill such as a
  translucent legend box). Each column is walked from the floor up to the background: the
  lowest run of each colour, dark outline rows, blend rows. The stacking order is the one most
  columns agree with; a colour seen only in the legend is put where its legend row says.
  Per column, every component's cumulative top: the centre of an outline between colours, else
  the 1-D unmix of the blend rows (thin bands under a pixel). Runs of columns with the same
  profile are bins; edges lie in the middle of an outline riser or where each boundary crosses
  half its step. Columns of a tick on the floor, ticks and risers about a frame line wide, and
  runs split by a minor tick are not bins. Equal bins: a grid through the edges (a coarser grid
  wins over a sub-multiple that leaves grid points without an edge; from frame side to frame
  side when every edge fits, as ROOT snaps bins to its own pixels), applied as for hist1d.
  Output: one filled stairs path per component, bottom first, with `sigma`, read by the
  unchanged `hist_stacked/stairs`. A frame with fewer than two components of some height is
  left to the stairs tracer (a hist1d filled in one colour with an edge in another).
- **Evaluation**: `tools/eval_raster_extract.py --kind hist_stacked` scores each component's
  cumulative top (edges 1 px, tops 1.5 px). First numbers (right): matplotlib native 40 %,
  100 dpi 41 %, 150 dpi 58 %, 300 dpi 30 %; ROOT native 29 %, 100 dpi 13 %, 150 dpi 26 %,
  300 dpi 3 %. CI checks `tests/eval/raster-extract-hist_stacked-thresholds.json`.
- **Known gaps**: ROOT strokes each fill in its own colour, which lifts every top by about
  half a line width (~1.3 px at 300 dpi), past the tolerance at high resolution; ROOT frames
  not found at all (18 of 100 at 150 dpi, an axes issue); bands of a pixel or less over many
  components; a legend over the stack.

`markers` second:

- **Points reader** (`lynceus-raster::points`, per coloured ink): holes of the ink mask are
  filled (open markers count with their inside), the chessboard distance to the outside is
  taken, and blobs deeper than half the ink's line width plus one are marker cores (the ink's
  line width is the most common width of long runs of constant width, so bars and caps are not
  cores). Cores much smaller than most of the ink's (where a cap crosses its bar) and blobs
  with dark text right of them (legend handles) are dropped. Each marker's extent comes from
  the ink near its core (an opening, so bars and caps through it are cut off), to a fraction
  of a pixel from the edge coverage; a triangle's tip, which the opening cuts, comes from a
  straight-line fit of the widths across it. Error bars are followed along the centre row and
  column from the marker's edge, also under another series' ink (dense series draw over each
  other), to the line's end or to the middle of the cap across it. An ink whose blobs are few,
  mostly without bars or much longer than wide draws stairs, not markers. Output: per marker a
  box of the series' median size around its centre (one size per series, so its markers group
  as one) and bar segments through the centre, read by the unchanged `markers/errorbar`.
- **Evaluation**: `tools/eval_raster_extract.py --kind markers` pairs series and points with
  the truth and scores centres (1 px) and bar ends (1.5 px); points under a legend box are left
  out. Few figures have every point right, so the share of points right is checked (CI,
  `min_points_right`). First numbers (points right, CI): matplotlib native 54 %, 100 dpi 47 %,
  150 dpi 57 %, 300 dpi 33 %; ROOT native 34 %, 100 dpi 27 %, 150 dpi 50 %, 300 dpi 46 %.
- **Known gaps**: markers and bars hidden under another series (not readable; could be
  flagged); triangles drawn with an outline read about 0.3 of the outline width towards the tip
  (0.6 px at 150 dpi); small ROOT triangles; overlapping markers of one series; y axes not
  calibrated (21 of 100 matplotlib figures at 150 dpi, an axes issue); 72 dpi.

`line` third:

- **Line reader** (`lynceus-raster::curve`, per coloured ink that the stack and points readers
  did not take): per column the runs of the ink (coverage at least 0.2); a dynamic programme
  picks one run per column along the line (cost: the vertical gap between runs, plus a penalty
  per skipped column, so crossings, markers and short gaps are bridged), then extends past gaps
  at either end unless the extension is a legend sample (a short stroke with dark text right of
  it). An ink is a line when its path spans a quarter of the frame and moves in a fifth of its
  columns, is drawn in most columns it spans (away from markers too: markers joined by error
  bars are not a line) and does not stand on the floor (a filled area). The line width is the median slope-corrected run mass away from markers. Vertices:
  a Douglas-Peucker simplification of the run centres, least-squares fits per stretch, clusters
  of short stretches replaced by the crossing of the fits around them; markers found by the
  points reader on the path become vertices, refined by crossing the fits on either side. Ends
  snap to the frame side when the line reaches it or stops within a few line widths of it
  (matplotlib clips lines at the frame). Output: one stroked polyline per ink with `sigma`,
  read by the unchanged `line/polyline`.
- **Ticks**: coloured ink inside the frame is not a tick unless the side line itself is
  coloured (a twin axis), and ticks much shorter than the side's other ticks are dropped after
  the data are read (line ends touching the frame).
- **Evaluation**: `tools/eval_raster_extract.py --kind line` pairs series with the truth and
  checks each truth point's distance to the polyline read (1.5 px) and the line ends; points
  outside the axis limits or under a legend box are left out. First numbers (points right,
  CI): matplotlib native 87 %, 100 dpi 75 %, 150 dpi 86 %, 300 dpi 76 %; ROOT native 62 %,
  100 dpi 51 %, 150 dpi 85 %, 300 dpi 83 %. Figures right at 150 dpi: matplotlib 30 %, ROOT
  15 %. CI checks `min_points_right`.
- **Known gaps**: dashed and dotted lines (gaps longer than the bridge split them); line ends
  off by more than 1.5 px (a quarter of the misses); an extra black series where a ROOT line
  end meets the frame (about 9 of 100 at 150 dpi); lines that run along each other or along
  the frame; 72 dpi; series names (legend letters are not read).

## 7e. Next kinds from PNG: scatter, profile, ratio (Andi, 2026-12-19)

One PR each, in this order. `scatter` first:

- **Cloud reader** (`lynceus-raster::cloud`, per coloured ink that is no line): the coverage
  map thresholded at half the coverage of one marker (the most common peak coverage of the
  ink's blobs: a translucent marker covers less than the ink, which is read where markers
  overlap); the area and ink mass of one marker are the most common among the blobs, and the
  mean of those single markers is the shape of one marker. A blob of one marker gives the
  middle of its extent (a triangle's centre is not its centroid); a blob of several is taken
  apart one marker at a time by matching that shape and taking it away (as in CLEAN). Not
  clouds: specks of one pixel (antialiased edges), filled areas whose large blobs stand on the
  floor, markers more than twice as long as wide (error bar caps), dots on a lattice (fill
  patterns, gaps of dotted grid lines), inks with few single markers. Two inks of about the
  same colour that read the same markers keep the more used one. A cloud replaces what the
  markers reader read for the same ink (neighbours in a dense cloud look like error bars)
  when it holds twice as many points, or 40 or more, of about the same marker size. Output:
  one box of the series' marker size per point, read by the unchanged `scatter/markers`.
- **Lines**: an ink whose best path holds less than half of its ink is no line (a path can
  link the points of a cloud from side to side).
- **Evaluation**: `tools/eval_raster_extract.py --kind scatter` matches truth and read points
  one to one (closest first, within 1 px in x and y) and reports extra points. First numbers
  (points right, local): matplotlib native 36 %, 100 dpi 32 %, 150 dpi 43 %, 300 dpi 44 %;
  ROOT native 33 %, 100 dpi 23 %, 150 dpi 53 %, 300 dpi 45 %. CI checks `min_points_right`,
  0.03 below CI's share (matplotlib 37/30/44/45 %, ROOT 33/23/53/45 % native/100/150/300 dpi).
  Markers from PNG, ROOT at 100 dpi, drop from 27 % to 23 % of points (dense neighbours now read
  as a cloud); its threshold follows CI.
- **Known gaps**: markers hidden under others (dense opaque clouds: not readable); points read
  in dense cores where the shape match guesses (extra points); light translucent colours below
  the ink chroma threshold (not found); axes not calibrated (26 of 100 matplotlib figures at
  150 dpi, mostly log axes with 10^n labels, an axes issue); 72 dpi.

`profile` second (read by the markers reader, scored as markers):

- **Markers reader**: a bar whose antialiased edges make it a pixel wider than the line width
  reaches a marker core's depth along its middle, so the core ran along the bar and the marker
  swallowed it (no error bar read): thin rows or columns of an elongated core (less than half
  its widest) are cut off. Horizontal bars that run into the neighbour's bar (bins tiling the
  axis) end halfway between the two markers. An ink is markers also when most of its markers
  share one size (a profile's errors of the mean hide inside its markers), not only when most
  carry bars. This lifts markers from PNG too (matplotlib 56 % to 60 % of points at 150 dpi).
- **Lines**: markers joined by flat bars (each bin's x bar running to the next) hold still
  between the markers: not a line (an ink with markers on it must bend off them).
- **Evaluation**: `tools/eval_raster_extract.py --kind profile`, scored as markers. First
  numbers (points right, local): matplotlib native 56 %, 100 dpi 28 %, 150 dpi 55 %, 300 dpi
  30 %; ROOT native 41 %, 100 dpi 23 %, 150 dpi 55 %, 300 dpi 46 %. CI (matplotlib): 60/29/55/
  26 %; thresholds 0.03 below. hist1d from PNG, matplotlib at 300 dpi, drops to 43 of 64 right
  (threshold 0.64).
- **Known gaps**: series drawn on the same bins hide each other's markers; matplotlib
  triangles about 1 px high in small PNGs; errors of the mean shorter than the marker (not
  drawn by ROOT, hidden by matplotlib); 300 dpi (thick bars and caps); 72 dpi.

`ratio` third (read by the unchanged `ratio/panels`, scored per part):

- **Frames**: a ratio panel's sides are a sixteenth of the image high at least (an eighth
  before); one tick between two labelled corners is enough (0.5, 1, 1.5); inward runs much
  longer than a side's outward ticks are error bars standing on the floor, not ticks; layout
  takes an unclipped frame with three ticks on one side and two on another. A lone tall
  "digit" (a word of the rotated axis title read as a 1) no longer joins the tick labels.
- **Main panel**: the background is the most common colourless colour when a fill covers most
  of the frame (tall bins on a log axis). Black markers are read (colourless pixels only, a
  bar run on under a fill stops inside the frame) where no coloured line or markers are drawn;
  one flat fill alone is read as a stack under them, its columns whose top a marker or its bar
  hides left out (the fill's top goes on under them).
- **Extractor** (raster input only): main-panel points with no ratio point under them are
  dropped (legend handles and letters read as markers), and a bin holding several data points
  is split so that each point is the middle of its part (steps smaller than a pixel).
- **Evaluation**: `tools/eval_raster_extract.py --kind ratio` scores the prediction as hist1d
  and the data and ratio points as markers. First numbers (data and ratio points right,
  local): matplotlib native 56 %, 100 dpi 45 %, 150 dpi 68 %, 300 dpi 48 %; ROOT native 25 %,
  100 dpi 0 %, 150 dpi 28 %, 300 dpi 29 %. Other kinds from PNG at 150 dpi stay or improve
  (markers 61/57 %, profile 56/57 %, scatter 48/53 % of points), ROOT hist_stacked 27 of 100.
- **Known gaps**: ROOT ratio panels (labels like 2.4667 misread, small black markers, panels
  not found); dense binnings (50-80 bins: markers hide the prediction's tops, touching
  markers); empty bins outside the fill; the prediction's bins right in few figures (22 of 100
  matplotlib at 150 dpi).

## 7f. Next kinds from PNG: band, twin_y, hist2d (Andi, 2026-12-20)

One PR each, in this order. `band` first (read by the unchanged `band/fill`):

- **Band reader** (`lynceus-raster::band`, before the stack and the other readers): the
  background is the most common colourless colour; each coloured ink is refined to its most
  saturated pixels and its alpha read from the fill level (0.08 to 0.7: a band is translucent).
  The fill colour is the ink over the background at that alpha; pixels are told apart as fill,
  fill over a grey grid line, a grey line over the fill, a line or marker of the same ink over
  the fill, the ink itself, and the fill's antialiased edge. The band is tracked column by
  column from its best column (runs of fill joined through lines and markers drawn over it,
  up to four tries taking away what was tracked). It must span 30 % of the frame, be 5 px high
  at the median, stand off the floor, and either change smoothly from column to column or be
  one connected piece (translucent marker clouds are neither). Edges are read to sub-pixel
  from the antialiased edge pixels where the neighbour is the background, another band or the
  frame, and interpolated where a line or marker covers them; an outline in the band's colour
  moves both edges out by its inner half. Legend patches (flat boxes of the fill away from the
  band) become legend handles. The band is then taken out of the image, so lines and markers
  over it are read on the background (a band's colour is not a series).
- **Scene**: one filled polygon per band (top edge left to right, bottom edge back), with its
  fill colour, alpha and reading uncertainty. `band/fill` (raster input) allows 1 in 5 of the
  central line's vertices outside the band and a tolerance of 3σ.
- **On the way**: tick labels like 6×10^1 (the × sign read), axis titles no longer join the
  tick labels (components taller than 2.5 times the digits), straight dashed lines read as
  lines (a slow steady slope is no step), dash pieces not taken as markers, data point
  legend handles taken only from marker series.
- **Evaluation**: `tools/eval_raster_extract.py --kind band` (filled and outlined bands;
  hatched ROOT bands are not scored) checks both edges at every truth sample (1.5 px), the
  central line's points (1.5 px) and the data points as markers. First numbers (points right,
  local): matplotlib native 76 %, 100 dpi 61 %, 150 dpi 75 %, 300 dpi 57 %; ROOT native 44 %,
  100 dpi 41 %, 150 dpi 75 %, 300 dpi 67 %. CI: matplotlib 66/58/75/59 %, ROOT 44/39/72/67 %; thresholds 0.03 below CI. Other kinds
  from PNG at 150 dpi stay or improve (markers 73/58 %, line 88/87 %, scatter 55/53 %,
  profile 56/57 %, ratio 70/29 % of points), hist1d ROOT 40 of 77 right (42 before).
- **Known gaps**: hatched bands; 300 dpi (thick outlines, edges read inside); ROOT native PNGs
  (axes); data points hidden by the central line; ROOT labels like 10^2 with a touching
  exponent.

`twin_y` second (read by the unchanged `twin_y/lines`):

- **Axis colours**: tick labels are read by their strongest channel (a light orange or blue
  label is as solid as black there), and each line of text gets the colour of the series its
  pixels fit as blends with white (clearly better than black), so `twin_y/lines` puts a
  series on the axis coloured like it.
- **Drawing order** (axes not coloured): the series of the second axis is drawn over the
  first's. Where two solid lines cross, the crossing shows the one on top (a dash gap there
  says nothing); else the legend's order (handles in one column, the first entry first).
  Neither: the order is a guess.
- **Frames**: frames open at the top (the box not closed, two y axes drawn as their own
  axes); a side under a legend box drawn over it goes on above the box; a box overlapping a
  larger frame (a legend over a side) is no frame; a marker or coloured line over a side
  (up to 16 px) does not break it.
- **On the way**: small fonts' decimal points (one solid pixel with a light halo) are read;
  short strokes standing on the frame's sides that the layout left over are ticks, not a
  line; markers read from the pixels join their line within 1 pt of its vertices.
- **Evaluation**: `tools/eval_raster_extract.py --kind twin_y` scores each truth series as a
  line against the series read on its own axis (a series on the wrong axis is not right).
  First numbers (points right, local): matplotlib native 65 %, 100 dpi 55 %, 150 dpi 67 %,
  300 dpi 50 %; ROOT native 37 %, 100 dpi 30 %, 150 dpi 55 %, 300 dpi 46 % (from 32 % and 16 %
  at 150 dpi before). CI: matplotlib 56/56/65/50 %, ROOT 37/30/54/46 %; thresholds 0.03
  below CI. Other kinds from PNG at 150 dpi stay
  or improve (ROOT line 87 to 92 %, ROOT ratio 29 to 32 %, ROOT markers 58 to 61 % of points;
  raster axes 3 more read right at 72-100 dpi).
- **Known gaps**: which series is on which axis when the axes are not coloured, no legend is
  drawn and the lines do not cross solidly (a guess); ROOT log axes with one labelled decade;
  legends over a side's labels; a line's markers read as error bars where it is steep.

`hist2d` third (read by the unchanged `hist2d/cells`):

- **Colour bar** (`lynceus-raster::heat`): the widest run of columns right of a frame whose
  rows change colour along half the frame's height or more (8 colours or more) and match the
  neighbouring column row by row; the grey outline around it (if drawn) and the ticks along
  it are read like a frame's. The strip becomes an image of one pixel column (its colours
  from the top) with its outline and ticks, so the layout finds the colour bar and its axis
  as in a vector figure.
- **Cells**: edges are the columns (rows) where the colour changes on many lines across,
  away from the frame's sides and from ticks drawn inward over the cells, to a sub-pixel
  position from the blend of the two colours (one boundary read on both sides of a blend
  counts once); the frame's lines close the grid; where the edges keep one spacing, gaps of
  several spacings (neighbouring cells of one colour) get the edges between. Each cell takes
  the median colour of its middle; background-coloured cells (white) are not drawn (empty).
  A frame with a colour bar is read for cells only.
- **Frames**: a wide run of dark columns (dark cells along a black frame line) keeps every
  line in it (each around its own darkest columns, of its own colour) instead of the darkest
  only.
- **Evaluation**: `tools/eval_raster_extract.py --kind hist2d` scores each truth bin: the
  cell over its middle must have its edges within 1 px and the count inside its colour level
  give or take one level; a bin with no cell must be empty. First numbers (bins right,
  local): matplotlib native 73 %, 100 dpi 55 %, 150 dpi 76 %, 300 dpi 55 %; ROOT native 27 %,
  100 dpi 11 %, 150 dpi 37 %, 300 dpi 12 %. CI: matplotlib 72/62/76/44 %, ROOT
  27/11/36/12 %; thresholds 0.03 below CI. Other kinds
  from PNG at 150 dpi stay or improve (hist1d matplotlib 53 of 64, hist_stacked ROOT 30 of
  100; raster axes ROOT 2 more right per input).
- **Known gaps**: ROOT cells drawn over the frame lines (no frame found); dark ends of a
  colour map whose levels differ by a unit (inferno, viridis near black); 100 and 300 dpi
  (blends of the strip's levels); colour bars not to the right of the frame.

## 8. Milestones (one PR each, stacked like Perdix's kinds)

1. **Scaffold**: workspace, Scene IR, `lynceus-pdf`, `lynceus scene` CLI, Python wheel skeleton,
   CI, README with logo, empty site, committed fixtures from Perdix.
2. **Layout** (`lynceus-layout`): text runs, frames, ticks, calibration, titles, legend. Its own
   eval (`tools/eval_axes.py`): axis recovery on all 15 test plot kinds (scale, limits, titles),
   run in CI with per-kind thresholds and shown on the site.
3. **`line`** + the shared extraction tooling (`lynceus-extract`) + the data eval
   (`tools/eval_extract.py`, CI thresholds) + data scores on Pages.
4. **`markers`** (`markers/errorbar`) + shared error-bar reader (`errorbars`), used later by
   hist1d points mode, profile and scatter.
5. **`hist1d`**: `hist1d/stairs` (step outline, filled area) and `hist1d/points` (markers with
   √N bars), on a shared `bins` module (stairs outlines, equal-width grid completion for bins
   that are not drawn).
6. **The next five kinds**, one PR each, each reading figures drawn by matplotlib and by ROOT:
   - `scatter` (`scatter/markers`): marker clouds, sharing the markers extractor's series reading
     (`markers::marker_panels`, without error bars); `shapes::marker` also reads "x" and "+"
     crosses (two strokes through a common centre). Points have no order; the eval matches
     them one to one by nearest neighbour.
   - `hist_stacked` (`hist_stacked/stairs`): filled stairs areas, one colour per component.
     matplotlib draws each component as the band between its base and its top, ROOT (`THStack`)
     each cumulative sum as an area from zero, largest first; either way the upper outline of
     each colour is a cumulative sum, and sorted from low to high their differences are the
     components' own counts (bottom of the stack first). Areas painted over by an identical
     later area (ROOT clears them in white first) are left out (`shapes::hidden`). The per-frame
     driver of the binned extractors (`frame_panels`) and the per-bin heights of stairs drawn
     by several primitives (`bins::bin_heights`) moved into the shared tooling. The eval holds
     stacked components to the precision of the drawing: it compares the cumulative sums.
   - `band` (`band/fill`): filled (or hatched) band polygons; the lower and upper edge at each x
     are the lowest and highest polygon vertex there. Each band is paired with the stroked
     polyline inside it (its central curve), preferring its own colour (hatched bands have a
     pattern, not a colour), and labelled from the legend; data points on top are read with the
     shared marker reader (`markers::read_markers`). Series carry `band` ({x, lo, hi}); a Mneme
     item gives the central curve as a `line` series and the band as a `band` series. Layout:
     legend boxes may be narrower than long labels (ROOT), and everything drawn between a
     handle's first and last primitive is part of it (the error-bar arms of a ROOT "lep"
     handle). ROOT leaves out a data point at the upper edge of a log x axis (5 of 100 test
     figures); it is not drawn, so it cannot be read.
   - `profile` (`profile/errorbar`): a marker per bin with the bin as horizontal and the error
     of the mean as vertical error bar, read by the shared marker reader. A profile always has
     errors (`markers::ErrorBars::ExpectY`): a point without a vertical bar has an error
     shorter than its marker, which ROOT leaves out, and is flagged `err_partial`. That is most
     ROOT profiles (87 of 100 test figures: means and bins right, errors not drawn).
   - `ratio` (`ratio/panels`): a main panel over a ratio panel sharing the x axis. Each panel
     is read on its own (`frame_panels`): stairs with the hist1d reader, then markers with
     error bars with the shared marker reader (`ErrorBars::ExpectY`). Shared tooling added:
     `Mapper::for_frame_in` takes the x calibration of a panel without x tick labels from the
     panel with the same x span; legends label only the series of their own frame; error bars
     drawn in another colour than the marker (ROOT: #000099 bars, black markers) are found by
     a second pass without colour. Layout: a grid line must lie at a tick (a full-height error
     bar is data), and bottom/top tick labels must reach into the frame's x span (the y labels
     of the panel below are not the x labels of the panel above). ROOT leaves out short error
     bars as in profiles (86 of 100 test figures, all flagged).
   - `bar` (`bar/rect`): filled rectangles over a categorical axis, vertical or horizontal;
     single, grouped or stacked. A categorical axis maps category i to value i (`Mapper`), so
     bars go through the shared tooling like any other drawing. Bars at the same category and
     position form a stack; sorted far ends are running sums in both ways of drawing a stack
     (parts on each other, matplotlib; running sums from zero, largest first, ROOT), and each
     bar keeps its own value and its base. Mneme items put the categories on x, also for
     horizontal bars (`extra.orientation`, `extra.mode`). Layout: ROOT labels category bins
     between ticks at the bin edges (`Axis.categories`); a legend label is drawn after its
     box (value labels under a legend are data); bars standing on a frame edge are neither
     legend boxes nor handles; segments on a frame edge (tick marks) are not handles. Text
     runs: the glyph drawn next continues a run first, and a number does not go on after its
     exponent (colliding tick labels). One figure in 100 has category labels that run into
     each other ("timingluminosity"); it is not read.
   - `twin_y` (`twin_y/lines`): line series over one x axis, each against the left or the
     right y axis (`Mapper::second_y`, `Panel.y2`, `Series.y2`; Mneme `y2` axis and
     `y_axis: "y2"`). The series are the line reader's (`line::find_lines`). Which axis a
     series belongs to: the axis whose text (tick labels, title) has the series' colour, else
     the drawing order (the left axis' plot is drawn first).
   - `multipanel` (`multipanel/lines`): line series in two or more panels, each with its
     own axes; one legend (in one panel) names the series of every panel
     (`assign_labels_shared`). Layout: text inside a frame (legends, panel labels "(a)") is
     no axis title; bottom and left axes take their titles before top and right ones (the
     right axis of one panel and the left axis of the next look into the same gap); a box
     holding a whole frame (a ROOT pad background) is no legend box; a marker on a data
     curve's vertex is no legend handle (a panel label next to the last point). Text runs:
     a gap between two digits parts two numbers (crowded ROOT tick labels "900" "1000").
   - `hist2d` (`hist2d/cells`): filled rectangles on an equal-width grid, each cell's value
     from its fill colour through the colour bar (`colours::ZMap`, shared with matrix and
     filled contours). Layout finds colour bars (`Layout.colour_bars`): a small image whose
     pixels the scene keeps (`Primitive::Image.pixels`, matplotlib) or a run of filled
     rectangles (ROOT's palette), outside the frames, with their own calibrated axis and
     title; an image strip's levels are put back on the equal-width grid (the image is
     resampled to whole pixels). Colours quantise values, so each cell carries the value
     interval of its colour level (`Cell.z_range`, z = its middle); undrawn bins are empty.
     Mneme items: mark `cells`, `extra.z_label/z_scale/z_lim`.
   - `matrix` (`matrix/text`): a grid over two categorical axes with the value printed in
     every cell; the printed number is the value (exact to its digits), whatever the cells
     are drawn with (a matplotlib image, ROOT rectangles). A cell without a printed number
     takes its colour's value through the colour bar (flagged approximate). Layout: rotated
     category labels under a frame (matplotlib 45°, hanging from the tick by their upper
     end; ROOT's slanted bin labels), and ROOT bin labels of one axis share their angle (a
     horizontal axis title under the last bin is no label). Mneme items: mark `cells` in
     category units, rows from the top (`extra.y_origin: "top"`, y categories top first).
   - `pie` (`pie/wedges`): filled wedges of a disc or ring, outside any axes frame. A drawing
     shows shares, so a wedge's value is its angle over the full turn. The centre is the
     vertex every wedge shares (else, for a ring, the middle of the wedges); a wedge's
     angle comes from its radial edges (their direction holds where the page edge cuts the
     pie), else from its vertices on the rim. ROOT draws a pie as an ellipse on a wide pad:
     angles are read with the two radii. Names: the legend by fill colour, else the names
     placed outside the rim, which go round the pie in the wedges' order. Mneme items: mark
     `wedge` (label, y = share), `extra.normalised: true`.
7. SVG input (needs Perdix to also save `figures/fig01.svg`, a small Perdix PR) and running the
   same eval on SVG.
8. **Raster data** (section 7c), one PR each: R1+R2 colour classes, interior clean-up and
   `hist1d` stairs from PNG with `read_err`, eval and thresholds; R3 "Plots from PNG" scoreboard
   category with the overlay (both in PR #37); R4 `hist1d/points` from PNG (markers and error bars, shared with `markers`,
   `profile`, `scatter`); R5 `line` from PNG (PR after #39; series names wait for reading legend letters).

## 9. Changes needed in Perdix

- Save an SVG next to the PDF and PNG (`--formats`), for SVG input.
- Perdix's PLAN section 6 puts scoring (`perdix score`) in Perdix. With this plan it moves to
  Lynceus; Perdix stays the generator and owns the truth format. Section 6 of Perdix's PLAN would be
  updated to point here.

## 10. Choices

Decided (2026-12-06):
- **Core language**: Rust core + Python bindings.

Open:
2. **First three kinds**: `line`, `markers`, `hist1d` (recommended), or `line`, `markers`, `scatter`
   (Perdix's literal first three).
3. **Where scoring lives**: in Lynceus (recommended, section 9), or as `perdix score`.
4. **CI gate thresholds**: proposal in section 6.

Out of scope for now: raster/scanned input, figures inside full paper pages (figure region
detection, needed for Perdix papers), text drawn as outlines (no glyphs), the `hep` and `office`
styles (the eval will show what breaks once Perdix has them).
