//! Data inside a frame, from raster input: colour classes and stairs traces.
//!
//! - **Colour classes**: every coloured ink inside the frame is found from the hues of its
//!   pixels (chroma-weighted hue histogram). Each pixel is read as a blend of one ink with the
//!   background, `p = a·ink + (1−a)·bg`, which gives its coverage `a` by that ink. Anti-aliased
//!   edges and translucent fills (a fill drawn with opacity has the hue of its outline) are
//!   coverage below one. Black and grey (frame, ticks, text, grid lines, legend boxes) are no
//!   class: data drawn in black or grey is not resolved yet.
//! - **Stairs**: per class, plateaus are chains of short vertical ink runs across neighbouring
//!   columns, risers chains of short horizontal runs across neighbouring rows. The centre of
//!   a line is the coverage-weighted centre across it, averaged along it. Bin edges come from
//!   the risers (and from plateaus that end without a visible riser between them), are fitted
//!   to an equal-width grid where they lie on one, and the plateaus give the heights. What
//!   the frame line hides (bins on the frame floor) is put on the floor.
//! - **Legend handles** (a short line or patch of the series colour next to its label) are
//!   small ink components that touch neither the frame floor nor its sides; they are left out.
//!
//! Everything is in pixels here (y down, pixel centres at +0.5); `to_scene` converts.

use crate::{Gray, PxFrame};

/// One stairs outline found in a frame.
#[derive(Debug, Clone)]
pub struct Stairs {
    /// Vertices in pixels (y down): from the floor up the first edge, along every bin, down
    /// the last edge to the floor.
    pub vertices: Vec<[f64; 2]>,
    /// Ink colour, "#rrggbb".
    pub colour: String,
    /// Opacity of the fill under the outline, if it is filled.
    pub fill_alpha: Option<f64>,
    /// Line width in pixels.
    pub width: f64,
    /// 1σ position uncertainty of the vertices [x, y] in pixels.
    pub sigma: [f64; 2],
    /// Bins that were not visible and were put on the floor (behind the frame line), counted
    /// from the left.
    pub hidden: Vec<usize>,
}

/// Coverage map of one ink over a frame's region.
pub(crate) struct Cover {
    pub(crate) x0: usize,
    pub(crate) y0: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) a: Vec<f32>,
}

/// Hue in degrees and chroma (max − min) of a colour.
pub(crate) fn hue_chroma(p: [f32; 3]) -> (f32, f32) {
    let (r, g, b) = (p[0], p[1], p[2]);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let c = mx - mn;
    if c <= 1e-6 {
        return (0.0, 0.0);
    }
    let h = if mx == r {
        60.0 * (((g - b) / c).rem_euclid(6.0))
    } else if mx == g {
        60.0 * ((b - r) / c + 2.0)
    } else {
        60.0 * ((r - g) / c + 4.0)
    };
    (h, c)
}

pub(crate) fn hue_dist(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

/// Pixels with at least this chroma take part in finding the inks.
pub const MIN_CHROMA: f32 = 0.2;

/// The region of a frame: its lines included (data drawn over the frame floor counts).
pub(crate) fn region(g: &Gray, f: &PxFrame) -> [usize; 4] {
    [
        f.left.a0,
        f.top.a0,
        f.right.a1.min(g.w - 1),
        f.bottom.a1.min(g.h - 1),
    ]
}

/// Background colour of a frame: the most common colour inside it (quantised).
pub(crate) fn background(g: &Gray, r: [usize; 4]) -> [f32; 3] {
    let mut counts = std::collections::BTreeMap::<[u8; 3], (usize, [f32; 3])>::new();
    for y in r[1]..=r[3] {
        for x in r[0]..=r[2] {
            let p = g.rgb[y * g.w + x];
            let k = p.map(|v| (v * 31.0).round() as u8);
            let e = counts.entry(k).or_insert((0, [0.0; 3]));
            e.0 += 1;
            for (a, v) in e.1.iter_mut().zip(p) {
                *a += v;
            }
        }
    }
    let (n, s) = counts
        .values()
        .fold((0usize, [1.0f32; 3]), |m, v| if v.0 > m.0 { *v } else { m });
    // a fill covering most of the frame (a histogram of tall bins on a log axis) is not the
    // background: take the most common colourless one when it holds a tenth of the region
    if n > 0 && hue_chroma(s.map(|v| v / n as f32)).1 >= MIN_CHROMA {
        let area = (r[2] - r[0] + 1) * (r[3] - r[1] + 1);
        let grey = counts
            .values()
            .filter(|v| hue_chroma(v.1.map(|c| c / v.0 as f32)).1 < MIN_CHROMA)
            .fold((0usize, [1.0f32; 3]), |m, v| if v.0 > m.0 { *v } else { m });
        if grey.0 * 10 >= area {
            return grey.1.map(|v| v / grey.0 as f32);
        }
    }
    if n == 0 {
        [1.0; 3]
    } else {
        s.map(|v| v / n as f32)
    }
}

/// The coloured inks of a frame, most used first.
pub(crate) fn inks(g: &Gray, r: [usize; 4]) -> Vec<[f32; 3]> {
    const BINS: usize = 36;
    let mut hist = [0.0f64; BINS];
    let mut px: Vec<(f32, f32, [f32; 3])> = Vec::new();
    for y in r[1]..=r[3] {
        for x in r[0]..=r[2] {
            let p = g.rgb[y * g.w + x];
            let (h, c) = hue_chroma(p);
            if c >= MIN_CHROMA {
                hist[((h / 10.0) as usize).min(BINS - 1)] += c as f64;
                px.push((h, c, p));
            }
        }
    }
    let total: f64 = hist.iter().sum();
    if px.len() < 30 {
        return vec![];
    }
    // smoothed, circular; peaks are local maxima holding enough weight
    let sm: Vec<f64> = (0..BINS)
        .map(|i| hist[(i + BINS - 1) % BINS] + 2.0 * hist[i] + hist[(i + 1) % BINS])
        .collect();
    let mut peaks: Vec<(f64, usize)> = (0..BINS)
        .filter(|&i| {
            sm[i] > 0.0
                && sm[i] >= sm[(i + BINS - 1) % BINS]
                && sm[i] > sm[(i + 1) % BINS]
                && sm[i] >= 0.04 * total
        })
        .map(|i| (sm[i], i))
        .collect();
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut kept: Vec<usize> = Vec::new();
    for (_, i) in peaks {
        let d = |a: usize, b: usize| {
            let d = a.abs_diff(b);
            d.min(BINS - d)
        };
        if kept.iter().all(|&k| d(k, i) > 2) {
            kept.push(i);
        }
    }
    let mut out = Vec::new();
    for k in kept {
        let centre = k as f32 * 10.0 + 5.0;
        let mut mine: Vec<&(f32, f32, [f32; 3])> = px
            .iter()
            .filter(|p| hue_dist(p.0, centre) <= 15.0)
            .collect();
        if mine.len() < 30 {
            continue;
        }
        // the ink itself: the most saturated pixels (line cores; blends with the background
        // and translucent fills are less saturated)
        mine.sort_by(|a, b| b.1.total_cmp(&a.1));
        let n = (mine.len() / 30).max(5).min(mine.len());
        let mut s = [0.0f32; 3];
        for p in &mine[..n] {
            for (a, v) in s.iter_mut().zip(p.2) {
                *a += v;
            }
        }
        out.push(s.map(|v| v / n as f32));
    }
    out
}

/// Coverage of `ink` over the region: the blend factor of each pixel between the background
/// and the ink, 0 where the pixel is not such a blend (another colour, black, grey).
pub(crate) fn cover(g: &Gray, r: [usize; 4], bg: [f32; 3], ink: [f32; 3]) -> Cover {
    let d = [bg[0] - ink[0], bg[1] - ink[1], bg[2] - ink[2]];
    let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let (w, h) = (r[2] - r[0] + 1, r[3] - r[1] + 1);
    let mut a = vec![0.0f32; w * h];
    for y in r[1]..=r[3] {
        for x in r[0]..=r[2] {
            let p = g.rgb[y * g.w + x];
            let q = [bg[0] - p[0], bg[1] - p[1], bg[2] - p[2]];
            let t = (q[0] * d[0] + q[1] * d[1] + q[2] * d[2]) / dd;
            let res = [q[0] - t * d[0], q[1] - t * d[1], q[2] - t * d[2]];
            let rr = (res[0] * res[0] + res[1] * res[1] + res[2] * res[2]).sqrt();
            if t > 0.06 && rr < 0.10 + 0.12 * t.min(1.0) {
                a[(y - r[1]) * w + (x - r[0])] = t.min(1.0);
            }
        }
    }
    Cover {
        x0: r[0],
        y0: r[1],
        w,
        h,
        a,
    }
}

/// Opacity of a translucent fill of this ink, if a large share of its pixels sit at one
/// coverage level below one.
pub(crate) fn fill_level(c: &Cover) -> Option<f32> {
    let mut hist = [0usize; 16];
    let mut n = 0usize;
    for &v in &c.a {
        if v > 0.15 {
            n += 1;
            if v < 0.92 {
                hist[((v * 16.0) as usize).min(15)] += 1;
            }
        }
    }
    let (k, m) = hist
        .iter()
        .enumerate()
        .fold((0, 0), |b, (i, &v)| if v > b.1 { (i, v) } else { b });
    if n < 200 || (m as f64) < 0.3 * n as f64 {
        return None;
    }
    // mean coverage over the peak bin and its neighbours
    let (lo, hi) = (
        (k.saturating_sub(1)) as f32 / 16.0,
        (k + 2).min(16) as f32 / 16.0,
    );
    let (mut s, mut cnt) = (0.0f64, 0usize);
    for &v in &c.a {
        if v >= lo && v < hi {
            s += v as f64;
            cnt += 1;
        }
    }
    (cnt > 0).then(|| (s / cnt as f64) as f32)
}

/// A run of line pixels across a line: its weighted centre and length.
#[derive(Debug, Clone, Copy)]
struct Cross {
    /// Position along the line (column for plateaus, row for risers).
    s: usize,
    /// Weighted centre across the line, pixels (+0.5 convention).
    c: f64,
}

/// A chain of crossings: a plateau (horizontal) or a riser (vertical).
#[derive(Debug, Clone)]
struct Chain {
    xs: Vec<Cross>,
}

impl Chain {
    fn first(&self) -> usize {
        self.xs[0].s
    }
    fn last(&self) -> usize {
        self.xs[self.xs.len() - 1].s
    }
    /// Mean centre and its 1σ, leaving out `trim` crossings at both ends where possible.
    fn centre(&self, trim: usize) -> (f64, f64) {
        let n = self.xs.len();
        let core: &[Cross] = if n > 2 * trim + 2 {
            &self.xs[trim..n - trim]
        } else if n > 2 {
            &self.xs[1..n - 1]
        } else {
            &self.xs[..]
        };
        let m = core.iter().map(|x| x.c).sum::<f64>() / core.len() as f64;
        let var = core.iter().map(|x| (x.c - m).powi(2)).sum::<f64>() / core.len() as f64;
        let sd = (var / core.len() as f64).sqrt();
        // a line snapped to the pixel grid by the renderer (no anti-aliasing across it): its
        // centre is only known to the pixel, uniform over ±0.5 px
        let frac = (m - m.floor() - 0.5).abs();
        if sd < 0.02 && !(0.03..=0.47).contains(&frac) {
            return (m, QUANT);
        }
        (m, sd)
    }
}

/// Line pixels across rows (`along_x`: crossings per column, plateaus) or columns.
fn crossings(c: &Cover, wgt: &dyn Fn(f32) -> f32, along_x: bool, max_w: usize) -> Vec<Vec<Cross>> {
    let (n_along, n_across) = if along_x { (c.w, c.h) } else { (c.h, c.w) };
    let at = |s: usize, a: usize| {
        if along_x {
            wgt(c.a[a * c.w + s])
        } else {
            wgt(c.a[s * c.w + a])
        }
    };
    let mut out: Vec<Vec<Cross>> = vec![vec![]; n_along];
    for (s, row) in out.iter_mut().enumerate() {
        let mut a = 0;
        while a < n_across {
            if at(s, a) > 0.5 {
                let a0 = a;
                while a < n_across && at(s, a) > 0.5 {
                    a += 1;
                }
                let len = a - a0;
                if len <= max_w {
                    // weighted centre over the run and one pixel on both sides
                    let (lo, hi) = (a0.saturating_sub(1), (a + 1).min(n_across));
                    let (mut sw, mut swa) = (0.0f64, 0.0f64);
                    for k in lo..hi {
                        let v = at(s, k) as f64;
                        sw += v;
                        swa += v * (k as f64 + 0.5);
                    }
                    let off = if along_x { c.y0 } else { c.x0 };
                    let pos = if along_x { c.x0 + s } else { c.y0 + s };
                    row.push(Cross {
                        s: pos,
                        c: swa / sw + off as f64,
                    });
                }
            } else {
                a += 1;
            }
        }
    }
    out
}

/// Link crossings of neighbouring positions whose centres differ by less than a pixel into
/// chains, across gaps of up to `bridge` positions (a tick mark drawn over the line); a
/// chain is split where its centre steps by more than `step` (a small riser that does not
/// show as a riser of its own).
fn chains(cross: &[Vec<Cross>], step: f64, bridge: usize) -> Vec<Chain> {
    let mut done: Vec<Chain> = Vec::new();
    let mut open: Vec<Chain> = Vec::new();
    // absolute position of the first row (crossings carry absolute positions)
    let off = cross
        .iter()
        .enumerate()
        .find_map(|(i, r)| r.first().map(|x| x.s - i))
        .unwrap_or(0);
    for (i_row, row) in cross.iter().enumerate() {
        let mut next: Vec<Chain> = Vec::new();
        let mut used = vec![false; row.len()];
        let s_now = off + i_row;
        for ch in open.drain(..) {
            let last = ch.xs[ch.xs.len() - 1];
            let hit = row
                .iter()
                .enumerate()
                .filter(|(i, x)| {
                    !used[*i]
                        && x.s > last.s
                        && x.s <= last.s + 1 + bridge
                        && (x.c - last.c).abs() < 1.0
                })
                .min_by(|a, b| (a.1.c - last.c).abs().total_cmp(&(b.1.c - last.c).abs()));
            match hit {
                Some((i, x)) => {
                    used[i] = true;
                    let mut ch = ch;
                    ch.xs.push(*x);
                    next.push(ch);
                }
                // kept open while the gap may still be bridged
                None if s_now <= last.s + bridge => next.push(ch),
                None => done.push(ch),
            }
        }
        for (i, x) in row.iter().enumerate() {
            if !used[i] {
                next.push(Chain { xs: vec![*x] });
            }
        }
        open = next;
    }
    done.extend(open);
    // split at steps: the running mean of the current piece and the next three crossings
    let mut out = Vec::new();
    for ch in done {
        let mut start = 0;
        let mut i = 1;
        while i < ch.xs.len() {
            let piece = &ch.xs[start..i];
            let m = piece.iter().map(|x| x.c).sum::<f64>() / piece.len() as f64;
            let ahead = &ch.xs[i..(i + 3).min(ch.xs.len())];
            if piece.len() >= 3 && ahead.len() == 3 && ahead.iter().all(|x| (x.c - m).abs() > step)
            {
                out.push(Chain {
                    xs: ch.xs[start..i].to_vec(),
                });
                start = i;
            }
            i += 1;
        }
        out.push(Chain {
            xs: ch.xs[start..].to_vec(),
        });
    }
    out.sort_by_key(|c| c.first());
    out
}

/// 8-connected components of pixels with coverage above `t`; returns per pixel the
/// component index (or usize::MAX) and per component its bbox [x0, y0, x1, y1].
pub(crate) fn components(c: &Cover, t: f32) -> (Vec<usize>, Vec<[usize; 4]>) {
    let mut lab = vec![usize::MAX; c.a.len()];
    let mut boxes = Vec::new();
    let mut stack = Vec::new();
    for i in 0..c.a.len() {
        if c.a[i] <= t || lab[i] != usize::MAX {
            continue;
        }
        let id = boxes.len();
        let mut bb = [usize::MAX, usize::MAX, 0, 0];
        lab[i] = id;
        stack.push(i);
        while let Some(j) = stack.pop() {
            let (x, y) = (j % c.w, j / c.w);
            bb = [bb[0].min(x), bb[1].min(y), bb[2].max(x), bb[3].max(y)];
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= c.w as i64 || ny >= c.h as i64 {
                        continue;
                    }
                    let k = ny as usize * c.w + nx as usize;
                    if c.a[k] > t && lab[k] == usize::MAX {
                        lab[k] = id;
                        stack.push(k);
                    }
                }
            }
        }
        boxes.push([bb[0] + c.x0, bb[1] + c.y0, bb[2] + c.x0, bb[3] + c.y0]);
    }
    (lab, boxes)
}

/// Stairs outlines in a frame, one per coloured ink that draws one.
pub fn stairs(g: &Gray, f: &PxFrame) -> Vec<Stairs> {
    let r = region(g, f);
    if r[2] <= r[0] + 10 || r[3] <= r[1] + 10 {
        return vec![];
    }
    let bg = background(g, r);
    let mut out = Vec::new();
    for ink in inks(g, r) {
        let mut c = cover(g, r, bg, ink);
        if let Some(s) = trace(&mut c, f, ink) {
            out.push(s);
        }
    }
    out
}

/// Whether two "#rrggbb" colours are the same ink read twice (each channel within 40).
pub(crate) fn near_hex(a: &str, b: &str) -> bool {
    let v = |h: &str, i: usize| {
        u8::from_str_radix(h.get(1 + 2 * i..3 + 2 * i).unwrap_or("00"), 16).unwrap_or(0) as i32
    };
    (0..3).all(|i| (v(a, i) - v(b, i)).abs() <= 40)
}

pub(crate) fn hex(c: [f32; 3]) -> String {
    let b = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{:02x}{:02x}{:02x}", b[0], b[1], b[2])
}

/// Share of the plateaus (off the floor) that must be one grid cell wide for the bins to be
/// read as equal-width.
const EQUAL_SHARE: f64 = 0.7;

/// 1σ of an edge read from where plateaus end (no riser seen): less sure than a riser.
const UNSURE: f64 = 0.35;

/// 1σ of a position known only to the pixel (uniform over one pixel).
const QUANT: f64 = 0.2887;

/// Smallest uncertainty of a measured line position, pixels (rendering and resampling).
const SIGMA_FLOOR: f64 = 0.08;

fn trace(c: &mut Cover, f: &PxFrame, ink: [f32; 3]) -> Option<Stairs> {
    let (fl, fr, ft, fb) = (f.left.c, f.right.c, f.top.c, f.bottom.c);
    // legend handles: small components that touch neither the floor nor a side
    {
        let (lab, boxes) = components(c, 0.3);
        let (fw, fh) = (fr - fl, fb - ft);
        let drop: Vec<bool> = boxes
            .iter()
            .map(|b| {
                let touches = (b[3] as f64) >= fb - 3.0
                    || (b[0] as f64) <= fl + 3.0
                    || (b[2] as f64) >= fr - 3.0;
                let small = ((b[2] - b[0]) as f64) < fw / 4.0 && ((b[3] - b[1]) as f64) < fh / 6.0;
                !touches && small
            })
            .collect();
        for (i, l) in lab.iter().enumerate() {
            if *l != usize::MAX && drop[*l] {
                c.a[i] = 0.0;
            }
        }
    }
    let alpha = fill_level(c);
    let a0 = alpha.unwrap_or(0.0);
    let wgt = move |v: f32| ((v - a0) / (1.0 - a0)).clamp(0.0, 1.0);
    // line width: the median of the summed coverage across short vertical runs (the
    // anti-aliased edges count by how much of them is covered)
    let mut widths: Vec<f64> = Vec::new();
    for x in 0..c.w {
        let mut y = 0;
        while y < c.h {
            if wgt(c.a[y * c.w + x]) > 0.5 {
                let y0 = y;
                while y < c.h && wgt(c.a[y * c.w + x]) > 0.5 {
                    y += 1;
                }
                // (runs on the floor are half hidden by the frame line)
                if y - y0 < 16 && c.y0 + y + 1 < f.bottom.a0 {
                    let (lo, hi) = (y0.saturating_sub(1), (y + 1).min(c.h));
                    widths.push((lo..hi).map(|k| wgt(c.a[k * c.w + x]) as f64).sum());
                }
            } else {
                y += 1;
            }
        }
    }
    if widths.len() < 10 {
        return None;
    }
    widths.sort_by(f64::total_cmp);
    let lw_f = widths[widths.len() / 2].max(1.0);
    let lw = lw_f.round() as usize;
    let max_w = lw_f.ceil() as usize + 2;
    // gaps a line may have and still be one line: tick marks drawn over it
    let bridge = (lw_f.ceil() as usize + 1).max(2);
    let flats = chains(&crossings(c, &wgt, true, max_w), 0.4, bridge);
    let risers = chains(&crossings(c, &wgt, false, max_w), 0.6, bridge);
    let trim = lw.div_ceil(2) + 1;
    // plateaus: chains at least two pixels long
    struct Flat {
        x0: f64,
        x1: f64,
        y: f64,
        sig: f64,
        n: usize,
    }
    let mut flats: Vec<Flat> = flats
        .iter()
        .filter(|ch| ch.xs.len() >= 2)
        .map(|ch| {
            let (y, s) = ch.centre(trim);
            Flat {
                x0: ch.first() as f64,
                x1: ch.last() as f64 + 1.0,
                y,
                sig: s,
                n: ch.xs.len(),
            }
        })
        .collect();
    // a plateau on the frame floor or top line is read as on it (half of it is hidden)
    let half = f.bottom.thick() as f64 / 2.0 + 0.75;
    for p in flats.iter_mut() {
        if (p.y - fb).abs() <= half {
            p.y = fb;
        }
    }
    if flats.len() < 2 {
        return None;
    }
    // edges: risers taller than the line is wide
    struct Edge {
        x: f64,
        sig: f64,
    }
    let mut edges: Vec<Edge> = risers
        .iter()
        .filter(|ch| ch.xs.len() > lw + 1)
        .map(|ch| {
            let (x, s) = ch.centre(trim);
            Edge { x, sig: s }
        })
        .filter(|e| e.x > fl + 1.0 && e.x < fr - 1.0)
        .collect();
    // where two plateaus meet without a riser between them (a step smaller than the line
    // width), the edge is between their ends
    let mut by_x: Vec<&Flat> = flats.iter().collect();
    by_x.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    // (short pieces in between are the corner of a small step, not bins)
    // (and stretches on the floor give no edges: the frame line breaks them up)
    let long: Vec<&&Flat> = by_x.iter().filter(|p| p.n > lw + 1 && p.y != fb).collect();
    for w in long.windows(2) {
        let (p, q) = (w[0], w[1]);
        let gap = q.x0 - p.x1;
        if gap > -1.0 && gap <= lw as f64 + 2.0 {
            let x = 0.5 * (p.x1 + q.x0);
            if !edges.iter().any(|e| (e.x - x).abs() <= lw as f64 + 1.0) {
                edges.push(Edge { x, sig: UNSURE });
            }
        }
    }
    // ends of plateaus with no edge found next to them (a riser shorter than the line is
    // wide, or the first and last bin): the edge is half a line width beyond the end
    let half_w = lw as f64 / 2.0;
    for p in long.iter() {
        for x in [p.x0 - half_w, p.x1 + half_w] {
            if x > fl + 1.0
                && x < fr - 1.0
                && !edges.iter().any(|e| (e.x - x).abs() <= lw as f64 + 1.0)
            {
                edges.push(Edge { x, sig: UNSURE });
            }
        }
    }
    // frame sides where a plateau reaches them
    let reach = lw as f64 + f.left.thick() as f64 + 2.0;
    if flats.iter().any(|p| p.y != fb && p.x0 <= fl + reach) {
        edges.push(Edge { x: fl, sig: 0.0 });
    }
    if flats.iter().any(|p| p.y != fb && p.x1 >= fr - reach) {
        edges.push(Edge { x: fr, sig: 0.0 });
    }
    edges.sort_by(|a, b| a.x.total_cmp(&b.x));
    // merge edges closer than the line width
    let mut merged: Vec<Edge> = Vec::new();
    for e in edges {
        match merged.last_mut() {
            Some(m) if e.x - m.x < lw_f + 1.5 => {
                if e.sig < m.sig {
                    *m = e;
                }
            }
            _ => merged.push(e),
        }
    }
    let mut edges = merged;
    if edges.len() < 2 {
        return None;
    }
    // equal-width grid: fit and snap when every edge lies on it
    let mut xs: Vec<f64> = edges.iter().map(|e| e.x).collect();
    let mut sig_x = {
        let v: Vec<f64> = edges
            .iter()
            .filter(|e| e.sig > 0.0)
            .map(|e| e.sig)
            .collect();
        let rms = if v.is_empty() {
            0.0
        } else {
            (v.iter().map(|s| s * s).sum::<f64>() / v.len() as f64).sqrt()
        };
        rms.hypot(SIGMA_FLOOR)
    };
    // the grid from the sure edges (risers, frame sides); edges read from plateau ends
    // only count where they fall on it
    let sure: Vec<f64> = edges
        .iter()
        .filter(|e| e.sig < UNSURE)
        .map(|e| e.x)
        .collect();
    let fit = if sure.len() >= 3 {
        grid_fit(&sure)
    } else {
        grid_fit(&xs)
    };
    if let Some((a, b, res)) = fit.filter(|f| f.2 <= 0.8) {
        let off = |x: f64| ((x - a) / b - ((x - a) / b).round()).abs() * b;
        let on: Vec<f64> = edges
            .iter()
            .filter(|e| {
                let tol = if e.sig < UNSURE { 0.8 } else { 0.25 * b };
                off(e.x) <= tol || e.x == fl || e.x == fr
            })
            .map(|e| e.x)
            .collect();
        // equal bins, not a variable binning on a common unit: most plateaus (not on the
        // floor) one grid cell wide, as the vector reader asks of drawn stairs
        // (each plateau off the floor spans how many cells: a merged run of equal bins
        // spans several, as does a wide bin of a variable binning)
        // (pieces no longer than the line is wide are corners of small steps, not bins)
        let wide: Vec<(&Flat, i64)> = flats
            .iter()
            .filter(|p| p.y != fb && p.n > lw + 1)
            .map(|p| (p, ((p.x1 - p.x0 + lw_f) / b).round().max(1.0) as i64))
            .collect();
        let cells: Vec<i64> = wide.iter().map(|w| w.1).collect();
        // a tall plateau over three cells or more is one wide bin: equal counts in several
        // neighbouring bins happen where counts are small, near the floor
        let tall_wide = wide
            .iter()
            .any(|(p, k)| *k >= 3 && fb - p.y > 0.2 * (fb - ft));
        let one = cells.iter().filter(|k| **k == 1).count();
        let equal =
            !cells.is_empty() && one as f64 >= EQUAL_SHARE * cells.len() as f64 && !tall_wide;
        let side = |x: f64| {
            if (x - fl).abs() <= 0.75f64.max(0.1 * b) {
                fl
            } else if (x - fr).abs() <= 0.75f64.max(0.1 * b) {
                fr
            } else {
                x
            }
        };
        if equal && on.len() >= 2 {
            // every grid point between the first and the last edge is an edge: a plateau
            // over several grid cells is bins of equal height (no step as high as the line
            // is wide between them), a stretch on the floor is empty bins
            let mut k0 = ((on[0] - a) / b).round() as i64;
            let mut k1 = ((on[on.len() - 1] - a) / b).round() as i64;
            // and on to the frame sides where they lie on the grid: the bins from there are
            // drawn on the floor, behind the frame line (empty)
            let near = 0.75f64.max(0.1 * b);
            if on[0] > fl + 1.0 && off(fl) <= near {
                k0 = ((fl - a) / b).round() as i64;
            }
            if on[on.len() - 1] < fr - 1.0 && off(fr) <= near {
                k1 = ((fr - a) / b).round() as i64;
            }
            xs = (k0..=k1).map(|k| side(a + b * k as f64)).collect();
        } else {
            for x in xs.iter_mut() {
                if off(*x) <= 0.8 {
                    *x = side(a + b * ((*x - a) / b).round());
                }
            }
        }
        sig_x = (res / 2.0).hypot(SIGMA_FLOOR);
    }
    edges = xs.iter().map(|&x| Edge { x, sig: sig_x }).collect();
    // heights: the plateau over the middle of each interval, else the floor
    let mut levels = Vec::new();
    let mut hidden = Vec::new();
    for (i, w) in edges.windows(2).enumerate() {
        let (e0, e1) = (w[0].x, w[1].x);
        let mid = 0.5 * (e0 + e1);
        // the plateau over the middle, else the one covering most of the interval (a tick
        // mark may break the line at the middle)
        let overlap = |p: &Flat| (p.x1.min(e1) - p.x0.max(e0)).max(0.0);
        let over = flats
            .iter()
            .filter(|p| p.x0 <= mid + 0.5 && p.x1 >= mid - 0.5)
            .max_by(|a, b| a.n.cmp(&b.n))
            .or_else(|| {
                flats
                    .iter()
                    .filter(|p| overlap(p) >= 0.3 * (e1 - e0))
                    .max_by(|a, b| overlap(a).total_cmp(&overlap(b)))
            });
        match over {
            Some(p) => levels.push(p.y),
            None => {
                levels.push(fb);
                hidden.push(i);
            }
        }
    }
    // a level is a bin of its own only if the interval is wider than the line
    let sig_y = {
        let v: Vec<f64> = flats.iter().filter(|p| p.y != fb).map(|p| p.sig).collect();
        let rms = if v.is_empty() {
            0.0
        } else {
            (v.iter().map(|s| s * s).sum::<f64>() / v.len() as f64).sqrt()
        };
        rms.hypot(SIGMA_FLOOR)
    };
    let mut vertices = vec![[edges[0].x, fb]];
    for (i, y) in levels.iter().enumerate() {
        vertices.push([edges[i].x, *y]);
        vertices.push([edges[i + 1].x, *y]);
    }
    vertices.push([edges[edges.len() - 1].x, fb]);
    // drop repeated vertices (a level on the floor next to the floor)
    vertices.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    hidden.retain(|i| !(edges[*i].x <= fl + 0.5 && edges[*i + 1].x <= fl + 0.5));
    Some(Stairs {
        vertices,
        colour: hex(ink),
        fill_alpha: alpha.map(|a| a as f64),
        width: lw_f,
        sigma: [sig_x, sig_y],
        hidden,
    })
}

/// Fit sorted positions to an equal-width grid `a + b·k`: returns (a, b, largest residual),
/// or None if they do not form one (fewer than three, or two on the same grid point).
pub(crate) fn grid_fit(xs: &[f64]) -> Option<(f64, f64, f64)> {
    if xs.len() < 3 {
        return None;
    }
    let gaps: Vec<f64> = xs.windows(2).map(|w| w[1] - w[0]).collect();
    let min = gaps.iter().cloned().fold(f64::INFINITY, f64::min);
    if min < 2.0 {
        return None;
    }
    let mut near: Vec<f64> = gaps.iter().cloned().filter(|g| *g < 1.5 * min).collect();
    near.sort_by(f64::total_cmp);
    let b0 = near[near.len() / 2];
    // grid indices counted gap by gap (each gap a few cells at most), refined with the fit
    let index = |b: f64| -> Vec<f64> {
        let mut k = 0.0;
        let mut ks = vec![0.0];
        for g in &gaps {
            k += (g / b).round().max(1.0);
            ks.push(k);
        }
        ks
    };
    let fit = |ks: &[f64]| -> Option<(f64, f64)> {
        let n = xs.len() as f64;
        let (sk, sx) = (ks.iter().sum::<f64>(), xs.iter().sum::<f64>());
        let skk = ks.iter().map(|k| k * k).sum::<f64>();
        let skx = ks.iter().zip(xs).map(|(k, x)| k * x).sum::<f64>();
        let det = n * skk - sk * sk;
        if det.abs() < 1e-9 {
            return None;
        }
        let b = (n * skx - sk * sx) / det;
        Some(((sx - b * sk) / n, b))
    };
    let mut ks = index(b0);
    let (mut a, mut b) = fit(&ks)?;
    for _ in 0..2 {
        ks = index(b);
        (a, b) = fit(&ks)?;
    }
    let res = ks
        .iter()
        .zip(xs)
        .map(|(k, x)| (a + b * k - x).abs())
        .fold(0.0, f64::max);
    Some((a, b, res))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hue_and_chroma() {
        let (h, c) = hue_chroma([1.0, 0.0, 0.0]);
        assert!((h - 0.0).abs() < 1e-4 && (c - 1.0).abs() < 1e-6);
        let (h, _) = hue_chroma([0.0, 0.5, 0.0]);
        assert!((h - 120.0).abs() < 1e-3);
        assert_eq!(hue_chroma([0.4, 0.4, 0.4]).1, 0.0);
        assert!(hue_dist(350.0, 10.0) - 20.0 < 1e-4);
    }

    #[test]
    fn grid_fit_equal_and_with_gaps() {
        // equal grid with one missing edge, positions off by up to 0.3 px
        let xs = [10.0, 20.2, 29.8, 50.1, 60.0, 69.9];
        let (a, b, res) = grid_fit(&xs).unwrap();
        assert!((b - 10.0).abs() < 0.05, "{b}");
        assert!((a - 10.0).abs() < 0.2, "{a}");
        assert!(res < 0.35, "{res}");
        // a long grid whose first guess of the width is a little off
        let xs: Vec<f64> = (0..60).map(|k| 100.0 + 6.62 * k as f64).collect();
        let (_, b, res) = grid_fit(&xs).unwrap();
        assert!((b - 6.62).abs() < 1e-6 && res < 1e-6);
        assert!(grid_fit(&[1.0, 2.0]).is_none());
    }

    /// A synthetic step histogram, drawn crisp: frame, then stairs in one colour.
    fn synthetic(counts: &[usize]) -> (Gray, PxFrame) {
        let (w, h) = (240usize, 140usize);
        let mut rgb = vec![[1.0f32; 3]; w * h];
        let ink = [0.85f32, 0.37, 0.01];
        let mut set = |x: usize, y: usize, c: [f32; 3]| rgb[y * w + x] = c;
        // frame lines: x 20 and 220, y 10 and 120 (two pixels wide)
        for x in 20..=221 {
            for y in [10, 11, 120, 121] {
                set(x, y, [0.0; 3]);
            }
        }
        for y in 10..=121 {
            for x in [20, 21, 220, 221] {
                set(x, y, [0.0; 3]);
            }
        }
        // bins of 20 px from x = 21 (frame centre) over the whole width, 1 count = 10 px
        let floor = 121usize; // centre of the bottom line, +0.5 convention: 121.0
        let bins: Vec<(usize, usize, usize)> = counts
            .iter()
            .enumerate()
            .map(|(i, c)| (21 + 20 * i, 21 + 20 * (i + 1), floor - 10 * c))
            .collect();
        for (i, (x0, x1, y)) in bins.iter().enumerate() {
            for x in *x0..*x1 {
                for dy in 0..3 {
                    set(x, y - 1 + dy, ink);
                }
            }
            // riser at x0 from the previous level
            let prev = if i == 0 { floor } else { bins[i - 1].2 };
            let (lo, hi) = (prev.min(*y), prev.max(*y));
            for yy in lo.saturating_sub(1)..=hi + 1 {
                for dx in 0..3 {
                    set(x0 - 1 + dx, yy.min(h - 1), ink);
                }
            }
        }
        let d = rgb
            .iter()
            .map(|p| 1.0 - (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]))
            .collect();
        let g = Gray {
            w,
            h,
            d,
            rgb,
            ppm: None,
        };
        let band = |c: f64, a0: usize, s0: usize, s1: usize| crate::Band {
            c,
            a0,
            a1: a0 + 1,
            s0,
            s1,
        };
        let f = PxFrame {
            left: band(21.0, 20, 10, 122),
            right: band(221.0, 220, 10, 122),
            top: band(11.0, 10, 20, 222),
            bottom: band(121.0, 120, 20, 222),
        };
        (g, f)
    }

    #[test]
    fn traces_equal_bins_with_equal_neighbours() {
        let counts = [3, 7, 7, 9, 5, 2, 2, 4, 6, 1];
        let (g, f) = synthetic(&counts);
        let st = stairs(&g, &f);
        assert_eq!(st.len(), 1, "one ink");
        let s = &st[0];
        assert_eq!(s.colour, "#d95e03");
        // every bin edge is a vertex (equal neighbours too: the grid fills them in)
        let mut xs: Vec<f64> = s.vertices.iter().map(|v| v[0]).collect();
        xs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        assert_eq!(xs.len(), counts.len() + 1, "{:?}", s.vertices);
        for (i, c) in counts.iter().enumerate() {
            let want_x = 21.5 + 20.0 * i as f64;
            assert!(
                i == 0 || (xs[i] - want_x).abs() < 0.6,
                "edge {i}: {} vs {want_x}",
                xs[i]
            );
            // the level over the bin's middle
            let mid = 0.5 * (xs[i] + xs[i + 1]);
            let y = s
                .vertices
                .windows(2)
                .find(|w| w[0][1] == w[1][1] && w[0][0] <= mid && w[1][0] >= mid)
                .map(|w| w[0][1])
                .unwrap();
            let want_y = 121.0 - 10.0 * *c as f64 + 0.5;
            assert!((y - want_y).abs() < 0.6, "bin {i}: {y} vs {want_y}");
        }
        assert!(s.sigma[0] > 0.0 && s.sigma[1] > 0.0);
    }

    #[test]
    fn grey_only_frame_has_no_data() {
        let (mut g, f) = synthetic(&[3, 4]);
        for p in g.rgb.iter_mut() {
            let l = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
            *p = [l; 3];
        }
        assert!(stairs(&g, &f).is_empty());
    }
}
