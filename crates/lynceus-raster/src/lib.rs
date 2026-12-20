//! Lynceus raster input: resolve a PNG figure into Scene primitives, so the layout step and the
//! extractors run on it unchanged (PLAN 7b: the Scene is the boundary between input type and
//! extraction).
//!
//! - **Frame**: long dark horizontal and vertical lines that close a rectangle, emitted as one
//!   stroked rectangle at the lines' sub-pixel centres (darkness-weighted). Frame lines and
//!   ticks are black or grey: coloured pixels are never taken for them.
//! - **Ticks**: short runs of ink perpendicular to a frame side, outside or inside, emitted as
//!   two-point line segments starting on the side.
//! - **Tick labels**: ink components outside the frames, grouped into lines and read digit by
//!   digit against templates (`templates.txt`, see `tools/gen_glyph_templates.py`); `.`, `−` and
//!   raised exponents are read from their shape and position. A line with anything that is not
//!   one of those (an axis title) is left out. Recognised characters become glyphs.
//! - **Inside the frame** ([`data`]): coloured inks are separated, and an ink drawing a
//!   histogram as stairs (step outline, filled area with its outline) becomes one stroked
//!   stairs path, not clipped (cut to the frame as drawn), with the 1σ uncertainty of its
//!   vertices (`sigma`). Anything not resolved is one `Image` primitive, so the layout sees a
//!   frame that holds data.
//!
//! Deterministic: no ML, no randomness; the same bytes give the same scene.

use lynceus_scene::{Paint, Primitive, Scene, Seg, Source, Stroke, round};

pub mod band;
pub mod cloud;
pub mod curve;
pub mod data;
pub mod glyphs;
pub mod heat;
pub mod points;
pub mod stack;

/// Options for reading a raster figure.
#[derive(Debug, Clone, Default)]
pub struct RasterOptions {
    /// Pixels per inch. `None`: the PNG's pHYs chunk, else estimated from the tick labels.
    pub dpi: Option<f64>,
}

#[derive(Debug, thiserror::Error)]
pub enum RasterError {
    #[error("not a readable PNG: {0}")]
    Png(String),
}

/// A greyscale image as darkness 0 (white) .. 1 (black), alpha composited on white.
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub d: Vec<f32>,
    /// Colour per pixel, 0..1 per channel, alpha composited on white (for the data colours).
    pub rgb: Vec<[f32; 3]>,
    /// Pixels per metre from pHYs, if given in metres.
    pub ppm: Option<f64>,
}

impl Gray {
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.d[y * self.w + x]
    }

    /// Darkness of black or grey ink (frame lines, ticks): 0 for coloured pixels, which are
    /// data (a filled histogram along the frame, a line running down to the floor).
    #[inline]
    pub fn ink(&self, x: usize, y: usize) -> f32 {
        if self.chroma(x, y) > data::MIN_CHROMA {
            0.0
        } else {
            self.at(x, y)
        }
    }

    /// Chroma (max − min channel) of a pixel: 0 for black, grey and white.
    #[inline]
    pub fn chroma(&self, x: usize, y: usize) -> f32 {
        let p = self.rgb[y * self.w + x];
        p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])
    }
}

/// Decode a PNG into darkness values.
pub fn decode_png(bytes: &[u8]) -> Result<Gray, RasterError> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec
        .read_info()
        .map_err(|e| RasterError::Png(e.to_string()))?;
    let ppm = r.info().pixel_dims.and_then(|p| match p.unit {
        png::Unit::Meter => Some(p.xppu as f64),
        _ => None,
    });
    let mut buf = vec![0; r.output_buffer_size().unwrap_or(0)];
    let fi = r
        .next_frame(&mut buf)
        .map_err(|e| RasterError::Png(e.to_string()))?;
    let (w, h) = (fi.width as usize, fi.height as usize);
    let ch = fi.color_type.samples();
    let mut d = Vec::with_capacity(w * h);
    let mut rgb = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = &buf[y * fi.line_size..y * fi.line_size + w * ch];
        for x in 0..w {
            let p = &row[x * ch..x * ch + ch];
            let (lum, a) = match ch {
                1 => (p[0] as f32, 255.0),
                2 => (p[0] as f32, p[1] as f32),
                3 => (lum(p), 255.0),
                _ => (lum(p), p[3] as f32),
            };
            let a = a / 255.0;
            let l = lum * a + 255.0 * (1.0 - a);
            d.push(1.0 - l / 255.0);
            let c = |v: u8| (v as f32 * a + 255.0 * (1.0 - a)) / 255.0;
            rgb.push(match ch {
                1 | 2 => [c(p[0]); 3],
                _ => [c(p[0]), c(p[1]), c(p[2])],
            });
        }
    }
    Ok(Gray { w, h, d, rgb, ppm })
}

fn lum(p: &[u8]) -> f32 {
    0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32
}

/// Ink threshold for lines and text.
const INK: f32 = 0.3;

/// A straight horizontal or vertical line found in the image (pixel units, y down).
#[derive(Debug, Clone, Copy)]
pub struct Band {
    /// Sub-pixel centre across the line (y for horizontal, x for vertical), pixel centres at +0.5.
    pub c: f64,
    /// First and last pixel row/column across the line.
    pub a0: usize,
    pub a1: usize,
    /// Extent along the line, [start, end) pixels.
    pub s0: usize,
    pub s1: usize,
}

impl Band {
    pub fn thick(&self) -> usize {
        self.a1 - self.a0 + 1
    }
}

/// Long lines: runs of ink at least `min_len` long in rows (`vertical` false) or columns,
/// grouped over neighbouring rows into bands.
fn bands(g: &Gray, vertical: bool, min_len: usize, grey_only: bool) -> Vec<Band> {
    let (n_across, n_along) = if vertical { (g.w, g.h) } else { (g.h, g.w) };
    let dark = |x: usize, y: usize| if grey_only { g.ink(x, y) } else { g.at(x, y) };
    let px = |a: usize, s: usize| if vertical { dark(a, s) } else { dark(s, a) };
    // long runs per row/column
    let mut runs: Vec<Vec<(usize, usize)>> = vec![vec![]; n_across];
    for (a, row_runs) in runs.iter_mut().enumerate() {
        let mut s = 0;
        while s < n_along {
            if px(a, s) > INK {
                let s0 = s;
                loop {
                    while s < n_along && px(a, s) > INK {
                        s += 1;
                    }
                    // grey ink: a coloured line or marker crossing (data drawn over the
                    // frame line) of up to 16 px does not end the line
                    if !grey_only {
                        break;
                    }
                    let col = |s: usize| {
                        let (x, y) = if vertical { (a, s) } else { (s, a) };
                        g.chroma(x, y) > data::MIN_CHROMA
                    };
                    let mut e = s;
                    while e < n_along && e - s < 17 && col(e) {
                        e += 1;
                    }
                    if e > s && e - s <= 16 && e < n_along && px(a, e) > INK {
                        s = e;
                    } else {
                        break;
                    }
                }
                if s - s0 >= min_len {
                    row_runs.push((s0, s));
                }
            } else {
                s += 1;
            }
        }
    }
    // group overlapping runs in consecutive rows
    let mut out: Vec<Band> = Vec::new();
    let mut open: Vec<(Band, usize)> = Vec::new(); // band, last row
    for (a, row_runs) in runs.iter().enumerate() {
        let mut next_open = Vec::new();
        let mut used = vec![false; row_runs.len()];
        for (b, last) in open.drain(..) {
            let hit = row_runs
                .iter()
                .enumerate()
                .find(|(i, r)| !used[*i] && last + 1 == a && r.0 < b.s1 && r.1 > b.s0);
            if let Some((i, r)) = hit {
                used[i] = true;
                let nb = Band {
                    c: 0.0,
                    a0: b.a0,
                    a1: a,
                    s0: b.s0.min(r.0),
                    s1: b.s1.max(r.1),
                };
                next_open.push((nb, a));
            } else {
                out.push(b);
            }
        }
        for (i, r) in row_runs.iter().enumerate() {
            if !used[i] {
                next_open.push((
                    Band {
                        c: 0.0,
                        a0: a,
                        a1: a,
                        s0: r.0,
                        s1: r.1,
                    },
                    a,
                ));
            }
        }
        open = next_open;
    }
    out.extend(open.into_iter().map(|(b, _)| b));
    // a line drawn next to a filled area (a histogram bar on the frame) merges with it:
    // keep the rows around the darkest one that are at least half as dark (and of the line's
    // colour: dark cells of a 2D histogram along a black frame line are as dark, not as
    // colourless); a wide merge (lines at both ends of a run of dark cells) keeps every line
    // in it, each around its own darkest rows
    let mut split: Vec<Band> = Vec::new();
    for b in out.iter_mut() {
        if b.thick() <= 2 {
            continue;
        }
        let mean =
            |a: usize| (b.s0..b.s1).map(|s| px(a, s) as f64).sum::<f64>() / (b.s1 - b.s0) as f64;
        let rows: Vec<f64> = (b.a0..=b.a1).map(mean).collect();
        let peak = rows.iter().cloned().fold(0.0, f64::max);
        let colour = |a: usize| {
            let mut c = [0.0f64; 3];
            for s in b.s0..b.s1 {
                let (x, y) = if vertical { (a, s) } else { (s, a) };
                let p = g.rgb[y * g.w + x];
                for k in 0..3 {
                    c[k] += p[k] as f64;
                }
            }
            c.map(|v| v / (b.s1 - b.s0) as f64)
        };
        // the darkest rows: one (a narrow band), or every run of near-darkest ones
        let seeds: Vec<usize> = if b.thick() <= 6 {
            vec![
                rows.iter()
                    .enumerate()
                    .fold((0, 0.0), |m, (i, v)| if *v > m.1 { (i, *v) } else { m })
                    .0,
            ]
        } else {
            (0..rows.len())
                .filter(|&i| {
                    rows[i] >= 0.9 * peak
                        && rows[i] >= rows[i.saturating_sub(1)]
                        && (i + 1 >= rows.len() || rows[i] >= rows[i + 1])
                })
                .collect()
        };
        let mut parts: Vec<(usize, usize)> = Vec::new();
        for pk in seeds {
            if parts.iter().any(|(lo, hi)| (*lo..=*hi).contains(&pk)) {
                continue;
            }
            let pc = colour(b.a0 + pk);
            let like = |i: usize| {
                let c = colour(b.a0 + i);
                (0..3).all(|k| (c[k] - pc[k]).abs() <= 0.08)
            };
            let (mut lo, mut hi) = (pk, pk);
            while lo > 0 && rows[lo - 1] >= 0.5 * rows[pk] && like(lo - 1) {
                lo -= 1;
            }
            while hi + 1 < rows.len() && rows[hi + 1] >= 0.5 * rows[pk] && like(hi + 1) {
                hi += 1;
            }
            parts.push((lo, hi));
        }
        let Some(&(lo, hi)) = parts.first() else {
            continue;
        };
        for &(l, h) in &parts[1..] {
            split.push(Band {
                c: 0.0,
                a0: b.a0 + l,
                a1: b.a0 + h,
                ..*b
            });
        }
        let (a0, a1) = (b.a0 + lo, b.a0 + hi);
        b.a0 = a0;
        b.a1 = a1;
    }
    out.extend(split);
    // sub-pixel centre: darkness-weighted over the band's rows (one pixel of margin on both
    // sides for the anti-aliased edges), sampled along the middle of the band
    for b in out.iter_mut() {
        let lo = b.a0.saturating_sub(1);
        let hi = (b.a1 + 1).min(n_across - 1);
        let len = b.s1 - b.s0;
        let (m0, m1) = (b.s0 + len / 10, b.s1 - len / 10);
        let (mut sw, mut swa) = (0.0f64, 0.0f64);
        for a in lo..=hi {
            for s in m0..m1 {
                let v = px(a, s) as f64;
                sw += v;
                swa += v * (a as f64 + 0.5);
            }
        }
        b.c = if sw > 0.0 {
            swa / sw
        } else {
            (b.a0 + b.a1) as f64 / 2.0 + 0.5
        };
    }
    // lines, not filled areas
    out.retain(|b| b.thick() <= 6);
    out.sort_by(|p, q| p.a0.cmp(&q.a0).then(p.s0.cmp(&q.s0)));
    out
}

/// A frame found in the image (pixel units, y down).
#[derive(Debug, Clone, Copy)]
pub struct PxFrame {
    pub left: Band,
    pub right: Band,
    pub top: Band,
    pub bottom: Band,
}

impl PxFrame {
    /// [x0, y0, x1, y1] of the line centres, pixels, y down.
    pub fn bbox(&self) -> [f64; 4] {
        [self.left.c, self.top.c, self.right.c, self.bottom.c]
    }
}

/// Bands of grey ink (a frame line stays apart from a coloured fill drawn against it), plus
/// bands of any ink that no grey band already covers (90 % along it) (an axis drawn in its series' colour), by centre.
fn all_bands(g: &Gray, vertical: bool, min_len: usize) -> Vec<Band> {
    let mut out = bands(g, vertical, min_len, true);
    let extra: Vec<Band> = bands(g, vertical, min_len, false)
        .into_iter()
        .filter(|b| {
            !out.iter().any(|o| {
                let along = o.s1.min(b.s1).saturating_sub(o.s0.max(b.s0));
                o.a0 <= b.a1 && b.a0 <= o.a1 && along * 10 >= (b.s1 - b.s0) * 9
            })
        })
        .collect();
    out.extend(extra);
    out.sort_by(|a, b| a.c.total_cmp(&b.c));
    out
}

/// A vertical band lengthened at its ends through coloured pixels (chroma above the data
/// limit) in its columns: where an opaque fill covers that part of the line.
fn filled_on(g: &Gray, mut b: Band) -> Band {
    let coloured = |y: usize| (b.a0..=b.a1).all(|x| g.chroma(x, y) > data::MIN_CHROMA);
    let mut s0 = b.s0;
    while s0 > 0 && coloured(s0 - 1) {
        s0 -= 1;
    }
    let mut s1 = b.s1;
    while s1 < g.h && coloured(s1) {
        s1 += 1;
    }
    // only a long stretch of fill counts (not a coloured line crossing the side)
    if b.s0 - s0 >= 8 {
        b.s0 = s0;
    }
    if s1 - b.s1 >= 8 {
        b.s1 = s1;
    }
    b
}

/// Rectangles closed by two horizontal and two vertical bands: each band covers at least 90 %
/// of its side and ends near the corners. Rectangles inside another are dropped.
fn frames(g: &Gray) -> Vec<PxFrame> {
    let hb = all_bands(g, false, (g.w / 8).max(20));
    // a vertical side under a fill drawn over it (a stacked histogram over the frame's left
    // side): the band goes on through the column where the fill takes its place
    // (a sixteenth of the height: a ratio panel under a main panel can be that short)
    let vb: Vec<Band> = all_bands(g, true, (g.h / 16).max(20))
        .into_iter()
        .map(|b| filled_on(g, b))
        .collect();
    // a side under a legend box drawn over it: the side's line goes on above the box (its
    // upper end at the box's bottom edge, the box's top edge crossing the side too)
    let crossing = |h: &Band, v: &Band| h.s0 + 2 < v.a0 && v.a1 + 2 < h.s1;
    let mut more: Vec<Band> = Vec::new();
    for v in &vb {
        let Some(low) = hb
            .iter()
            .find(|h| crossing(h, v) && (h.c - v.s0 as f64).abs() <= 3.0)
        else {
            continue;
        };
        let Some(high) = hb.iter().find(|h| {
            crossing(h, v)
                && h.c + 10.0 < low.c
                && (h.s0 as i64 - low.s0 as i64).abs() <= 3
                && (h.s1 as i64 - low.s1 as i64).abs() <= 3
        }) else {
            continue;
        };
        let x = ((v.a0 + v.a1) / 2).min(g.w - 1);
        let mut y = high.a0;
        while y > 0 && g.at(x, y - 1) > INK {
            y -= 1;
        }
        if y + 2 < high.a0 {
            more.push(Band { s0: y, ..*v });
        }
    }
    let vb: Vec<Band> = vb.into_iter().chain(more).collect();
    let near = |a: usize, b: f64| (a as f64 - b).abs() <= 4.0;
    let covers = |b: &Band, lo: f64, hi: f64| {
        near(b.s0, lo) || (b.s0 as f64) < lo
    } && (near(b.s1, hi) || (b.s1 as f64) > hi)
        && (b.s1 - b.s0) as f64 >= 0.9 * (hi - lo);
    let mut out: Vec<PxFrame> = Vec::new();
    for (i, l) in vb.iter().enumerate() {
        for r in vb.iter().skip(i + 1) {
            if r.c - l.c < 20.0 {
                continue;
            }
            for (j, t) in hb.iter().enumerate() {
                for b in hb.iter().skip(j + 1) {
                    if b.c - t.c < 20.0 {
                        continue;
                    }
                    if covers(t, l.c, r.c)
                        && covers(b, l.c, r.c)
                        && covers(l, t.c, b.c)
                        && covers(r, t.c, b.c)
                    {
                        out.push(PxFrame {
                            left: *l,
                            right: *r,
                            top: *t,
                            bottom: *b,
                        });
                    }
                }
            }
        }
    }
    // a frame open at the top (two y axes drawn as their own axes, the box not closed): two
    // tall sides of the same extent standing on one bottom line; the top runs between their
    // upper ends
    let closed = out.len();
    {
        for (i, l) in vb.iter().enumerate() {
            for r in vb.iter().skip(i + 1) {
                if r.c - l.c < g.w as f64 / 3.0
                    || !near(l.s0, r.s0 as f64)
                    || !near(l.s1, r.s1 as f64)
                    || ((l.s1 - l.s0) as f64) < g.h as f64 / 3.0
                {
                    continue;
                }
                // a closed frame on these sides has its top already
                let has =
                    |f: &PxFrame| (f.left.c - l.c).abs() < 1.0 && (f.right.c - r.c).abs() < 1.0;
                if out[..closed].iter().any(has) {
                    continue;
                }
                let top = l.s0.min(r.s0);
                for b in &hb {
                    if covers(b, l.c, r.c) && near(l.s1, b.c) && b.c - top as f64 > 20.0 {
                        let t = Band {
                            c: top as f64 + 0.5,
                            a0: top,
                            a1: top,
                            s0: l.a0,
                            s1: r.a1 + 1,
                        };
                        out.push(PxFrame {
                            left: *l,
                            right: *r,
                            top: t,
                            bottom: *b,
                        });
                    }
                }
            }
        }
    }
    // keep the outermost; then drop any whose sides cross another frame's inside
    let inside = |a: [f64; 4], b: [f64; 4]| {
        a[0] >= b[0] - 1.0 && a[1] >= b[1] - 1.0 && a[2] <= b[2] + 1.0 && a[3] <= b[3] + 1.0
    };
    let boxes: Vec<[f64; 4]> = out.iter().map(|f| f.bbox()).collect();
    // a smaller box overlapping a larger one (a legend box sticking out over a side) is no
    // frame either
    let area = |b: [f64; 4]| (b[2] - b[0]) * (b[3] - b[1]);
    let overlaps = |a: [f64; 4], b: [f64; 4]| {
        a[0] < b[2] - 1.0 && b[0] < a[2] - 1.0 && a[1] < b[3] - 1.0 && b[1] < a[3] - 1.0
    };
    let keep: Vec<bool> = (0..out.len())
        .map(|i| {
            !(0..out.len()).any(|j| {
                j != i
                    && boxes[i] != boxes[j]
                    && (inside(boxes[i], boxes[j])
                        || (overlaps(boxes[i], boxes[j]) && area(boxes[i]) < 0.5 * area(boxes[j])))
            })
        })
        .collect();
    let mut res: Vec<PxFrame> = Vec::new();
    for (i, f) in out.into_iter().enumerate() {
        if keep[i] && !res.iter().any(|q| q.bbox() == f.bbox()) {
            res.push(f);
        }
    }
    // reading order: rows of panels top to bottom, then left to right
    res.sort_by(|a, b| {
        let (pa, pb) = (a.bbox(), b.bbox());
        let same_row = pa[1] < pb[3] && pb[1] < pa[3];
        if same_row {
            pa[0].total_cmp(&pb[0])
        } else {
            pa[1].total_cmp(&pb[1])
        }
    });
    res
}

/// A tick found on a frame side (pixel units, y down).
#[derive(Debug, Clone, Copy)]
pub struct PxTick {
    /// 0 bottom, 1 left, 2 top, 3 right.
    pub side: u8,
    /// Sub-pixel position along the side.
    pub pos: f64,
    /// Length from the side's line centre, pixels.
    pub len: f64,
    /// Points away from the frame's inside.
    pub outward: bool,
    /// Pixels the tick covers, [x0, y0, x1, y1] inclusive, for masking.
    pub px: [usize; 4],
}

/// Ticks along every side of a frame: groups of neighbouring columns (rows) where ink runs
/// perpendicular from the side's line, outward or inward, for 2 px or more but less than
/// `max_len` (a longer run is a line of the data or a bar, not a tick).
fn ticks(g: &Gray, f: &PxFrame, max_len: usize) -> Vec<PxTick> {
    let mut out = Vec::new();
    // (side, band, perpendicular is vertical?, outward sign)
    let sides: [(u8, Band, bool, i64, f64, f64); 4] = [
        (0, f.bottom, true, 1, f.left.c, f.right.c),
        (1, f.left, false, -1, f.top.c, f.bottom.c),
        (2, f.top, true, -1, f.left.c, f.right.c),
        (3, f.right, false, 1, f.top.c, f.bottom.c),
    ];
    for (side, b, vertical_tick, sign, lo, hi) in sides {
        // positions along the side, away from the corners (the other sides' lines)
        let (s_lo, s_hi) = ((lo + 3.0).ceil() as usize, (hi - 3.0).floor() as usize);
        // a side drawn in colour (an axis in its series' colour) may have coloured ticks
        let coloured_side = {
            let n = s_hi.saturating_sub(s_lo) + 1;
            let col = (s_lo..=s_hi)
                .filter(|s| {
                    let (x, y) = if vertical_tick {
                        (*s, b.a0)
                    } else {
                        (b.a0, *s)
                    };
                    x < g.w && y < g.h && g.chroma(x, y) > data::MIN_CHROMA
                })
                .count();
            col * 2 >= n
        };
        for outward in [true, false] {
            let dir = if outward { sign } else { -sign };
            let start = if dir > 0 {
                b.a1 as i64 + 1
            } else {
                b.a0 as i64 - 1
            };
            let mut runs: Vec<(usize, usize, f64)> = Vec::new(); // (s, run len, weight)
            for s in s_lo..=s_hi {
                let mut k = 0usize;
                let mut wsum = 0.0f64;
                loop {
                    let a = start + dir * k as i64;
                    let (x, y) = if vertical_tick {
                        (s as i64, a)
                    } else {
                        (a, s as i64)
                    };
                    if x < 0 || y < 0 || x >= g.w as i64 || y >= g.h as i64 {
                        break;
                    }
                    // darker than the ink three pixels to both sides along the side, so a
                    // tick drawn over a filled area (a histogram bar) still stands out
                    // inside the frame, coloured ink is data (a histogram edge running down
                    // to the floor, a line or marker touching a side), not a tick, unless
                    // the side itself is drawn in colour; outside, an axis may be drawn in
                    // its series' colour (twin y axes)
                    let dark = |px: usize, py: usize| {
                        if outward || (coloured_side && side != 0) {
                            g.at(px, py)
                        } else {
                            g.ink(px, py)
                        }
                    };
                    let v = dark(x as usize, y as usize);
                    let (sa, sb) = if vertical_tick {
                        ((x - 3, y), (x + 3, y))
                    } else {
                        ((x, y - 3), (x, y + 3))
                    };
                    let at = |(px, py): (i64, i64)| {
                        if px < 0 || py < 0 || px >= g.w as i64 || py >= g.h as i64 {
                            0.0
                        } else {
                            dark(px as usize, py as usize)
                        }
                    };
                    let bg = at(sa).min(at(sb));
                    if v - bg <= INK || k > max_len {
                        break;
                    }
                    wsum += v as f64;
                    k += 1;
                }
                runs.push((s, k, wsum));
            }
            // group neighbouring positions with a run of 2 px or more
            let mut i = 0;
            while i < runs.len() {
                if runs[i].1 < 2 {
                    i += 1;
                    continue;
                }
                let j0 = i;
                while i < runs.len() && runs[i].1 >= 1 && (runs[i].1 >= 2 || i == j0) {
                    i += 1;
                }
                let grp = &runs[j0..i];
                let longest = grp.iter().map(|r| r.1).max().unwrap_or(0);
                if grp.len() > 4 || longest > max_len {
                    continue;
                }
                // the tick's own columns: those within one pixel of the longest run
                let core: Vec<&(usize, usize, f64)> =
                    grp.iter().filter(|r| r.1 + 1 >= longest).collect();
                let w: f64 = grp.iter().map(|r| r.2).sum();
                let pos = grp.iter().map(|r| (r.0 as f64 + 0.5) * r.2).sum::<f64>() / w;
                // length: from the line centre to the far end of the run, where the ink of
                // the last pixel tells how much of it is covered
                let edge = if dir > 0 {
                    b.a1 as f64 + 1.0
                } else {
                    b.a0 as f64
                };
                let half = (edge - b.c).abs();
                let len = half + core.iter().map(|r| r.2).sum::<f64>() / core.len() as f64;
                let (s0, s1) = (grp[0].0, grp[grp.len() - 1].0);
                let a_end = start + dir * longest as i64;
                let (a0, a1) = (
                    start.min(a_end).max(0) as usize,
                    start.max(a_end).max(0) as usize,
                );
                let px = if vertical_tick {
                    [s0, a0, s1, a1]
                } else {
                    [a0, s0, a1, s1]
                };
                out.push(PxTick {
                    side,
                    pos,
                    len,
                    outward,
                    px,
                });
            }
        }
    }
    // where a side's outward ticks share their length more often than its inward runs do,
    // inward runs much longer than them are data reaching the side (error bars standing on
    // a ratio panel's floor), not ticks drawn both ways
    let alike = |ls: &[f64]| -> usize {
        let mut v = ls.to_vec();
        v.sort_by(f64::total_cmp);
        let med = v.get(v.len() / 2).copied().unwrap_or(0.0);
        v.iter().filter(|l| (*l - med).abs() <= 1.0).count()
    };
    for side in 0u8..4 {
        let lens = |o: bool| -> Vec<f64> {
            out.iter()
                .filter(|t| t.side == side && t.outward == o)
                .map(|t| t.len)
                .collect()
        };
        let (outs, ins) = (lens(true), lens(false));
        if outs.len() < 2 || alike(&outs) < alike(&ins) {
            continue;
        }
        let top = outs.iter().copied().fold(0.0, f64::max);
        out.retain(|t| t.side != side || t.outward || t.len <= 1.25 * top + 1.5);
    }
    out
}

/// A tick at a frame corner lies on the other side's line, so it cannot be seen. Where a tick
/// label is centred on a corner (log axes are labelled at their limits), the tick is put back
/// with the side's longest tick length and direction.
fn corner_ticks(f: &PxFrame, ts: &mut Vec<PxTick>, labels: &[glyphs::Line]) {
    for side in 0u8..4 {
        let on: Vec<PxTick> = ts.iter().filter(|t| t.side == side).cloned().collect();
        // one tick between two labelled corners is enough (a ratio panel: 0.5, 1, 1.5)
        if on.is_empty() {
            continue;
        }
        let outward = on.iter().filter(|t| t.outward).count() * 2 >= on.len();
        let len = on
            .iter()
            .filter(|t| t.outward == outward)
            .map(|t| t.len)
            .fold(0.0, f64::max);
        let horizontal = side == 0 || side == 2;
        let corners = if horizontal {
            [f.left.c, f.right.c]
        } else {
            [f.top.c, f.bottom.c]
        };
        for c in corners {
            if on.iter().any(|t| (t.pos - c).abs() < 3.0) {
                continue;
            }
            let labelled = labels.iter().any(|l| {
                let (x0, x1) = (l.chars[0].x0, l.right());
                let (y1, y0) = (l.chars[0].baseline, l.chars[0].baseline - l.digit_h);
                let tol = 0.5 * l.digit_h;
                match side {
                    0 => ((x0 + x1) / 2.0 - c).abs() < tol && y0 > f.bottom.c,
                    2 => ((x0 + x1) / 2.0 - c).abs() < tol && y1 < f.top.c,
                    1 => ((y0 + y1) / 2.0 - c).abs() < tol && x1 < f.left.c,
                    _ => ((y0 + y1) / 2.0 - c).abs() < tol && x0 > f.right.c,
                }
            });
            if labelled {
                ts.push(PxTick {
                    side,
                    pos: c,
                    len,
                    outward,
                    px: [0, 0, 0, 0],
                });
            }
        }
    }
}

/// What the raster front-end found, in pixels, for debugging and evaluation.
pub struct Found {
    pub frames: Vec<PxFrame>,
    pub ticks: Vec<Vec<PxTick>>,
    pub labels: Vec<glyphs::Line>,
    pub dpi: f64,
    /// Per frame, the stairs outlines read inside it.
    pub stairs: Vec<Vec<data::Stairs>>,
    /// Per frame, the markers (with error bars) read inside it, per ink.
    pub points: Vec<Vec<points::Series>>,
    /// Per frame, the lines read inside it, per ink.
    pub curves: Vec<Vec<curve::Curve>>,
    /// Per frame, the translucent bands read inside it.
    pub bands: Vec<Vec<band::Band>>,
    /// Colour bar strips (each next to its frame), with the ticks along them.
    pub strips: Vec<(heat::Strip, Vec<PxTick>)>,
    /// Per frame, the cells of a 2D histogram read inside it (frames with a colour bar).
    pub cells: Vec<Vec<heat::Cell>>,
}

/// Analyse a decoded image.
pub fn analyse(g: &Gray, opts: &RasterOptions) -> Found {
    let frames = frames(g);
    // tick lengths: the dpi is not known yet, so bound by the image size (ROOT draws major
    // ticks 3 % of the pad long)
    let max_len = (g.w.min(g.h) / 10).max(6);
    let ticks: Vec<Vec<PxTick>> = frames.iter().map(|f| ticks(g, f, max_len)).collect();
    // colour bars next to the frames, with the ticks along them
    let strips: Vec<(heat::Strip, Vec<PxTick>)> = frames
        .iter()
        .enumerate()
        .filter_map(|(i, f)| heat::strip(g, f, i))
        .map(|st| {
            let ts = crate::ticks(g, &st.as_frame(), max_len);
            (st, ts)
        })
        .collect();
    // mask: frame lines, ticks and every frame's inside are not text
    let mut mask = vec![false; g.w * g.h];
    for (st, ts) in &strips {
        // the strip and its outline
        let [l, r, t, b] = st.outline;
        for y in t.0.saturating_sub(1)..=(b.1 + 1).min(g.h - 1) {
            for x in l.0.saturating_sub(1)..=(r.1 + 1).min(g.w - 1) {
                mask[y * g.w + x] = true;
            }
        }
        for t in ts {
            for y in t.px[1].saturating_sub(1)..=(t.px[3] + 1).min(g.h - 1) {
                for x in t.px[0].saturating_sub(1)..=(t.px[2] + 1).min(g.w - 1) {
                    mask[y * g.w + x] = true;
                }
            }
        }
    }
    for (f, ts) in frames.iter().zip(&ticks) {
        let x0 = f.left.a0.saturating_sub(1);
        let x1 = (f.right.a1 + 1).min(g.w - 1);
        let y0 = f.top.a0.saturating_sub(1);
        let y1 = (f.bottom.a1 + 1).min(g.h - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                mask[y * g.w + x] = true;
            }
        }
        // the frame lines over their whole length: they overshoot the corners where a tick
        // sits at the limit of the other axis
        for b in [f.left, f.right] {
            for y in b.s0..b.s1 {
                for x in b.a0.saturating_sub(1)..=(b.a1 + 1).min(g.w - 1) {
                    mask[y * g.w + x] = true;
                }
            }
        }
        for b in [f.top, f.bottom] {
            for y in b.a0.saturating_sub(1)..=(b.a1 + 1).min(g.h - 1) {
                for x in b.s0..b.s1 {
                    mask[y * g.w + x] = true;
                }
            }
        }
        for t in ts {
            for y in t.px[1].saturating_sub(1)..=(t.px[3] + 1).min(g.h - 1) {
                for x in t.px[0].saturating_sub(1)..=(t.px[2] + 1).min(g.w - 1) {
                    mask[y * g.w + x] = true;
                }
            }
        }
    }
    // coloured tick labels (an axis coloured like its series) read by their strongest channel:
    // a light orange or blue is as solid as black there
    let tg = Gray {
        w: g.w,
        h: g.h,
        d: g.d
            .iter()
            .zip(&g.rgb)
            .map(|(d, c)| d.max(1.0 - c[0].min(c[1]).min(c[2])))
            .collect(),
        rgb: g.rgb.clone(),
        ppm: g.ppm,
    };
    let labels = glyphs::read_lines(&tg, &mask);
    let mut ticks = ticks;
    for (f, ts) in frames.iter().zip(ticks.iter_mut()) {
        corner_ticks(f, ts, &labels);
    }
    let dpi = opts
        .dpi
        .or(g.ppm.map(|p| p * 0.0254))
        .or_else(|| glyphs::estimate_dpi(&labels))
        .unwrap_or(150.0);
    // a stack of flat fills (stacked histogram) if there is one, else stairs outlines
    // and markers of the inks that draw some (their bars are no stairs)
    let mut stairs = Vec::new();
    let mut points = Vec::new();
    let mut curves = Vec::new();
    let mut bands = Vec::new();
    let mut cells = Vec::new();
    for (fi, (f, ts)) in frames.iter().zip(ticks.iter_mut()).enumerate() {
        // a frame with a colour bar: a grid of coloured cells (2D histogram)
        if strips.iter().any(|(st, _)| st.frame == fi) {
            let cs = heat::cells(g, f, ts);
            if cs.len() >= 4 {
                cells.push(cs);
                bands.push(vec![]);
                stairs.push(vec![]);
                points.push(vec![]);
                curves.push(vec![]);
                continue;
            }
        }
        cells.push(vec![]);
        // translucent bands: read, then taken out of the image, so what is drawn over them
        // is read on a plain background
        let (bnds, without) = band::bands(g, f);
        let banded = !bnds.is_empty();
        let patches: Vec<[f64; 4]> = bnds.iter().flat_map(|b| b.handles.clone()).collect();
        bands.push(bnds);
        let g = without.as_ref().unwrap_or(g);
        // black data points drawn over fills (a ratio plot's main panel)
        let dark: Vec<points::Series> = points::dark_points(g, f)
            .into_iter()
            .filter(|p| p.markers())
            .collect();
        let hide: Vec<[f64; 4]> = dark
            .iter()
            .flat_map(|p| {
                p.marks.iter().map(|m| {
                    let [x0, y0, x1, y1] = m.bbox;
                    let [b0, b1] = m.ybar.unwrap_or([y0, y1]);
                    [x0, y0.min(b0), x1, y1.max(b1)]
                })
            })
            .collect();
        // a stack of two or more fills as it is; one fill only under black markers, read
        // between them
        if !banded && let Some(st) = stack::stack(g, f, &[]) {
            stairs.push(st);
            points.push(vec![]);
            curves.push(vec![]);
            continue;
        }
        if !banded
            && !hide.is_empty()
            && let Some(st) = stack::stack(g, f, &hide)
        {
            stairs.push(st);
            points.push(dark);
            curves.push(vec![]);
            continue;
        }
        // an ink draws a line (a chain across much of the frame that bends gradually), or
        // markers or stairs: markers when most of them carry error bars and they are about as
        // wide as tall (else they are corners and steps of the stairs)
        let mut cvs = curve::curves(g, f);
        curve::drawing_order(g, f, &mut cvs);
        let mut pts: Vec<points::Series> = points::points(
            g,
            f,
            &patches,
            &cvs.iter().map(|c| c.colour.clone()).collect::<Vec<_>>(),
        )
        .into_iter()
        .filter(|p| {
            p.markers()
                    && !cvs.iter().any(|c| c.colour == p.colour)
                    // (a band's dashed curve that was not read as a line)
                    && !(banded && bands.last().is_some_and(|bs: &Vec<band::Band>| {
                        bs.iter().any(|b| data::near_hex(&b.colour, &p.colour))
                    }))
        })
        .collect();
        // black markers only where no coloured line or markers are drawn (a ratio panel: in
        // other plots black blobs are the letters of a legend whose handles are lines)
        // (bands carry black data points over them)
        if !banded && (!cvs.is_empty() || pts.iter().any(|p| !p.dark)) {
            pts.retain(|p| !p.dark);
        }
        // inks of many small blobs: point clouds (scatter plots), also where the markers
        // reader saw error bars (the neighbouring points of a dense cloud) but the cloud
        // holds many more points than it read markers, or more points than plots with error
        // bars draw (40)
        let taken: Vec<String> = cvs.iter().map(|c| c.colour.clone()).collect();
        for cl in cloud::clouds(g, f, &taken) {
            match pts.iter().position(|p| p.colour == cl.colour) {
                // the same marker either way (a blob of a marker with its error bars is much
                // larger than the marker; specks much smaller)
                Some(i)
                    if (cl.marks.len() >= 2 * pts[i].marks.len() || cl.marks.len() >= 40)
                        && (0.4..=1.5).contains(
                            &(cl.size[0].max(cl.size[1]) / pts[i].size[0].max(pts[i].size[1])),
                        ) =>
                {
                    pts[i] = cl
                }
                Some(_) => {}
                None => pts.push(cl),
            }
        }
        let st: Vec<data::Stairs> = data::stairs(g, f)
            .into_iter()
            .filter(|s| {
                !pts.iter().any(|p| p.colour == s.colour)
                    && !cvs.iter().any(|c| c.colour == s.colour)
            })
            .collect();
        // a much shorter tick than the side's others is data touching the side (a marker
        // or a line's end blended with the side's line), not a tick
        let short: Vec<bool> = ts
            .iter()
            .map(|t| {
                let mut ls: Vec<f64> = ts
                    .iter()
                    .filter(|u| u.side == t.side)
                    .map(|u| u.len)
                    .collect();
                ls.sort_by(f64::total_cmp);
                ls.len() >= 3 && t.len < 0.3 * ls[ls.len() / 2]
            })
            .collect();
        let mut k = 0;
        ts.retain(|_| {
            k += 1;
            !short[k - 1]
        });
        stairs.push(st);
        points.push(pts);
        curves.push(cvs);
    }
    Found {
        frames,
        ticks,
        labels,
        dpi,
        stairs,
        points,
        curves,
        bands,
        strips,
        cells,
    }
}

/// Read a PNG figure into a Scene.
pub fn read_png(bytes: &[u8], opts: &RasterOptions, sha256: String) -> Result<Scene, RasterError> {
    let g = decode_png(bytes)?;
    let found = analyse(&g, opts);
    Ok(to_scene(&g, &found, sha256))
}

/// Turn what was found into Scene primitives (points, y up).
pub fn to_scene(g: &Gray, found: &Found, sha256: String) -> Scene {
    let s = 72.0 / found.dpi;
    let hpt = g.h as f64 * s;
    let x = |px: f64| round(px * s);
    let y = |py: f64| round(hpt - py * s);
    let black = Paint {
        color: "#000000".into(),
        alpha: 1.0,
    };
    let mut prims: Vec<Primitive> = Vec::new();
    let mut push = |p: Primitive| prims.push(p);
    let stroke = |w: f64| Stroke {
        paint: black.clone(),
        width: round(w),
        dash: vec![],
        dash_offset: 0.0,
    };
    let mut z = 0usize;
    for ((((((f, ts), stairs), pts), cvs), bnds), cells) in found
        .frames
        .iter()
        .zip(&found.ticks)
        .zip(&found.stairs)
        .zip(&found.points)
        .zip(&found.curves)
        .zip(&found.bands)
        .zip(&found.cells)
    {
        let [x0, y0, x1, y1] = f.bbox();
        let (px0, py0, px1, py1) = (x(x0), y(y1), x(x1), y(y0));
        let lw = ((f.left.thick() + f.top.thick()) as f64 / 2.0 * s).max(0.1);
        // the cells of a 2D histogram: filled rectangles
        for c in cells {
            let (a, b) = ([x(c.x0), y(c.y1)], [x(c.x1), y(c.y0)]);
            push(Primitive::Path {
                z,
                clip: None,
                segs: vec![
                    Seg::M(a),
                    Seg::L([b[0], a[1]]),
                    Seg::L(b),
                    Seg::L([a[0], b[1]]),
                    Seg::Z,
                ],
                bbox: [a[0], a[1], b[0], b[1]],
                fill: Some(Paint {
                    color: c.colour.clone(),
                    alpha: 1.0,
                }),
                stroke: None,
                sigma: None,
            });
            z += 1;
        }
        // the data read inside: stairs outlines, not clipped (cut to the frame, as drawn)
        for st in stairs {
            let pts: Vec<[f64; 2]> = st.vertices.iter().map(|v| [x(v[0]), y(v[1])]).collect();
            let segs: Vec<Seg> = pts
                .iter()
                .enumerate()
                .map(|(i, p)| if i == 0 { Seg::M(*p) } else { Seg::L(*p) })
                .collect();
            let bbox = pts.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |b, p| {
                    [
                        b[0].min(p[0]),
                        b[1].min(p[1]),
                        b[2].max(p[0]),
                        b[3].max(p[1]),
                    ]
                },
            );
            let paint = Paint {
                color: st.colour.clone(),
                alpha: 1.0,
            };
            push(Primitive::Path {
                z,
                clip: None,
                segs,
                bbox,
                fill: st.fill_alpha.map(|a| Paint {
                    color: st.colour.clone(),
                    alpha: round(a),
                }),
                // a stacked area's fill has no outline of its own
                stroke: (st.width > 0.0).then(|| Stroke {
                    paint,
                    width: round(st.width * s),
                    dash: vec![],
                    dash_offset: 0.0,
                }),
                sigma: Some([round(st.sigma[0] * s), round(st.sigma[1] * s)]),
            });
            z += 1;
        }
        // bands: one filled polygon each, along the upper edge and back along the lower one
        for b in bnds {
            let v: Vec<[f64; 2]> = b
                .cols
                .iter()
                .map(|c| [x(c[0]), y(c[1])])
                .chain(b.cols.iter().rev().map(|c| [x(c[0]), y(c[2])]))
                .collect();
            let bbox = v.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |b, p| {
                    [
                        b[0].min(p[0]),
                        b[1].min(p[1]),
                        b[2].max(p[0]),
                        b[3].max(p[1]),
                    ]
                },
            );
            let mut segs: Vec<Seg> = v
                .iter()
                .enumerate()
                .map(|(i, p)| if i == 0 { Seg::M(*p) } else { Seg::L(*p) })
                .collect();
            segs.push(Seg::Z);
            push(Primitive::Path {
                z,
                clip: None,
                segs,
                bbox,
                fill: Some(Paint {
                    color: b.colour.clone(),
                    alpha: round(b.alpha),
                }),
                stroke: None,
                sigma: Some([round(b.sigma[0] * s), round(b.sigma[1] * s)]),
            });
            z += 1;
        }
        // markers as small filled boxes, error bars as segments through their centres
        for ser in pts {
            let paint = Paint {
                color: ser.colour.clone(),
                alpha: 1.0,
            };
            let sig = Some([round(ser.sigma[0] * s), round(ser.sigma[1] * s)]);
            for m in &ser.marks {
                // one size per series (the shape is not read): its markers group as one
                let (hw, hh) = (0.5 * ser.size[0], 0.5 * ser.size[1]);
                let b = [
                    x(m.centre[0] - hw),
                    y(m.centre[1] + hh),
                    x(m.centre[0] + hw),
                    y(m.centre[1] - hh),
                ];
                push(Primitive::Path {
                    z,
                    clip: None,
                    segs: vec![
                        Seg::M([b[0], b[1]]),
                        Seg::L([b[2], b[1]]),
                        Seg::L([b[2], b[3]]),
                        Seg::L([b[0], b[3]]),
                        Seg::Z,
                    ],
                    bbox: b,
                    fill: Some(paint.clone()),
                    stroke: None,
                    sigma: sig,
                });
                z += 1;
                let (cx, cy) = (x(m.centre[0]), y(m.centre[1]));
                let bars = [
                    m.ybar.map(|[t, u]| ([cx, y(u)], [cx, y(t)])),
                    m.xbar.map(|[l, r]| ([x(l), cy], [x(r), cy])),
                ];
                for (a, b) in bars.into_iter().flatten() {
                    if (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6 {
                        continue;
                    }
                    push(Primitive::Path {
                        z,
                        clip: None,
                        segs: vec![Seg::M(a), Seg::L(b)],
                        bbox: [
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[0].max(b[0]),
                            a[1].max(b[1]),
                        ],
                        fill: None,
                        stroke: Some(Stroke {
                            paint: paint.clone(),
                            width: round(ser.width * s),
                            dash: vec![],
                            dash_offset: 0.0,
                        }),
                        sigma: sig,
                    });
                    z += 1;
                }
            }
        }
        // lines: one stroked polyline each
        for cv in cvs {
            let v: Vec<[f64; 2]> = cv.vertices.iter().map(|p| [x(p[0]), y(p[1])]).collect();
            let bbox = v.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |b, p| {
                    [
                        b[0].min(p[0]),
                        b[1].min(p[1]),
                        b[2].max(p[0]),
                        b[3].max(p[1]),
                    ]
                },
            );
            push(Primitive::Path {
                z,
                clip: None,
                segs: v
                    .iter()
                    .enumerate()
                    .map(|(i, p)| if i == 0 { Seg::M(*p) } else { Seg::L(*p) })
                    .collect(),
                bbox,
                fill: None,
                stroke: Some(Stroke {
                    paint: Paint {
                        color: cv.colour.clone(),
                        alpha: 1.0,
                    },
                    width: round(cv.width * s),
                    dash: vec![],
                    dash_offset: 0.0,
                }),
                sigma: Some([round(cv.sigma[0] * s), round(cv.sigma[1] * s)]),
            });
            z += 1;
        }
        // the unresolved inside: one image, inset from the frame line
        let ins = lw * 1.5;
        if stairs.is_empty() && pts.is_empty() && cvs.is_empty() {
            push(Primitive::Image {
                z,
                clip: None,
                bbox: [
                    round(px0 + ins),
                    round(py0 + ins),
                    round(px1 - ins),
                    round(py1 - ins),
                ],
                pixels: None,
            });
            z += 1;
        }
        push(Primitive::Path {
            z,
            clip: None,
            segs: vec![
                Seg::M([px0, py0]),
                Seg::L([px1, py0]),
                Seg::L([px1, py1]),
                Seg::L([px0, py1]),
                Seg::Z,
            ],
            bbox: [px0, py0, px1, py1],
            fill: None,
            stroke: Some(stroke(lw)),
            sigma: None,
        });
        z += 1;
        for t in ts {
            let l = t.len * s;
            let (a, b) = match t.side {
                0 => {
                    let d = if t.outward { -l } else { l };
                    ([x(t.pos), py0], [x(t.pos), round(py0 + d)])
                }
                2 => {
                    let d = if t.outward { l } else { -l };
                    ([x(t.pos), py1], [x(t.pos), round(py1 + d)])
                }
                1 => {
                    let d = if t.outward { -l } else { l };
                    ([px0, y(t.pos)], [round(px0 + d), y(t.pos)])
                }
                _ => {
                    let d = if t.outward { l } else { -l };
                    ([px1, y(t.pos)], [round(px1 + d), y(t.pos)])
                }
            };
            let bbox = [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[0].max(b[0]),
                a[1].max(b[1]),
            ];
            push(Primitive::Path {
                z,
                clip: None,
                segs: vec![Seg::M(a), Seg::L(b)],
                bbox,
                fill: None,
                stroke: Some(stroke(0.6)),
                sigma: None,
            });
            z += 1;
        }
    }
    // colour bars: the strip as an image of one pixel column, its outline and its ticks
    for (st, ts) in &found.strips {
        let (px0, py0, px1, py1) = (
            x(st.x0 as f64),
            y(st.y1 as f64),
            x(st.x1 as f64),
            y(st.y0 as f64),
        );
        push(Primitive::Image {
            z,
            clip: None,
            bbox: [px0, py0, px1, py1],
            pixels: Some(lynceus_scene::ImagePixels {
                width: 1,
                height: st.rows.len() as u32,
                rgb: st.rows.clone(),
            }),
        });
        z += 1;
        // the outline (where one is drawn: else the strip's own edges)
        let [l, r, t, b] = st.outline;
        let mid = |(a, b): (usize, usize)| (a + b + 1) as f64 / 2.0;
        let (px0, py0, px1, py1) = (x(mid(l)), y(mid(b)), x(mid(r)), y(mid(t)));
        push(Primitive::Path {
            z,
            clip: None,
            segs: vec![
                Seg::M([px0, py0]),
                Seg::L([px1, py0]),
                Seg::L([px1, py1]),
                Seg::L([px0, py1]),
                Seg::Z,
            ],
            bbox: [px0, py0, px1, py1],
            fill: None,
            stroke: Some(stroke(0.6)),
            sigma: None,
        });
        z += 1;
        for t in ts {
            let l = t.len * s;
            let (a, b) = match t.side {
                0 => {
                    let d = if t.outward { -l } else { l };
                    ([x(t.pos), py0], [x(t.pos), round(py0 + d)])
                }
                2 => {
                    let d = if t.outward { l } else { -l };
                    ([x(t.pos), py1], [x(t.pos), round(py1 + d)])
                }
                1 => {
                    let d = if t.outward { -l } else { l };
                    ([px0, y(t.pos)], [round(px0 + d), y(t.pos)])
                }
                _ => {
                    let d = if t.outward { l } else { -l };
                    ([px1, y(t.pos)], [round(px1 + d), y(t.pos)])
                }
            };
            push(Primitive::Path {
                z,
                clip: None,
                segs: vec![Seg::M(a), Seg::L(b)],
                bbox: [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[0].max(b[0]),
                    a[1].max(b[1]),
                ],
                fill: None,
                stroke: Some(stroke(0.6)),
                sigma: None,
            });
            z += 1;
        }
    }
    // tick labels coloured like a series (twin y axes): the colour of that series, else black
    let colours: Vec<String> = found
        .stairs
        .iter()
        .flatten()
        .map(|st| st.colour.clone())
        .chain(found.points.iter().flatten().map(|p| p.colour.clone()))
        .chain(found.curves.iter().flatten().map(|c| c.colour.clone()))
        .collect();
    for line in &found.labels {
        let paint = text_colour(g, line, &colours).map_or(black.clone(), |c| Paint {
            color: c,
            alpha: 1.0,
        });
        for c in &line.chars {
            push(Primitive::Glyph {
                z,
                clip: None,
                text: c.text.to_string(),
                origin: [x(c.x0), y(c.baseline)],
                size: round(c.size_px * s),
                advance: Some(round(c.advance_px * s)),
                angle: 0.0,
                paint: paint.clone(),
            });
            z += 1;
        }
    }
    Scene {
        schema: lynceus_scene::SCENE_SCHEMA.into(),
        source: Source {
            format: "png".into(),
            page: 0,
            sha256,
        },
        size: [round(g.w as f64 * s), round(hpt)],
        clips: vec![],
        primitives: prims,
    }
}

/// The series colour a line of text is drawn in, if any: its ink pixels read as blends of
/// that colour with white (each pixel `a·C + (1-a)·white`) fit it clearly better than black.
fn text_colour(g: &Gray, line: &glyphs::Line, colours: &[String]) -> Option<String> {
    let c0 = line.chars.first()?;
    let (x0, x1) = (
        c0.x0.floor().max(0.0) as usize,
        line.right().ceil() as usize,
    );
    let size = line.chars.iter().map(|c| c.size_px).fold(0.0, f64::max);
    let y1 = line
        .chars
        .iter()
        .map(|c| c.baseline)
        .fold(0.0, f64::max)
        .ceil() as usize;
    let y0 = (y1 as f64 - 0.9 * size).max(0.0) as usize;
    let mut ink: Vec<[f32; 3]> = Vec::new();
    for y in y0..=y1.min(g.h - 1) {
        for x in x0..=x1.min(g.w - 1) {
            if g.at(x, y) > 0.25 {
                let p = g.rgb[y * g.w + x];
                ink.push([1.0 - p[0], 1.0 - p[1], 1.0 - p[2]]);
            }
        }
    }
    if ink.len() < 6 {
        return None;
    }
    // mean residual of the pixels against blends of white with c (darkness vectors)
    let fit = |c: [f32; 3]| -> f32 {
        let n2: f32 = c.iter().map(|v| v * v).sum();
        if n2 < 1e-6 {
            return f32::INFINITY;
        }
        let mut sum = 0.0;
        for q in &ink {
            let a = (q[0] * c[0] + q[1] * c[1] + q[2] * c[2]) / n2;
            let a = a.clamp(0.0, 1.0);
            sum += (0..3)
                .map(|i| (q[i] - a * c[i]).powi(2))
                .sum::<f32>()
                .sqrt();
        }
        sum / ink.len() as f32
    };
    let black = fit([1.0, 1.0, 1.0]);
    let mut best: Option<(f32, &String)> = None;
    for c in colours {
        let v = |i: usize| {
            u8::from_str_radix(c.get(1 + 2 * i..3 + 2 * i).unwrap_or("00"), 16).unwrap_or(0) as f32
                / 255.0
        };
        let d = [1.0 - v(0), 1.0 - v(1), 1.0 - v(2)];
        // a colourless series is told from black text by nothing
        let chroma = d.iter().cloned().fold(0.0, f32::max) - d.iter().cloned().fold(1.0, f32::min);
        if chroma < 0.15 {
            continue;
        }
        let r = fit(d);
        if best.is_none_or(|(b, _)| r < b) {
            best = Some((r, c));
        }
    }
    let (r, c) = best?;
    (r < 0.6 * black && r < 0.08).then(|| c.clone())
}
