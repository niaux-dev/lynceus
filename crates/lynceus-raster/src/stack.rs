//! Stacked filled areas (stacked histograms) inside a frame.
//!
//! A stack is drawn with opaque flat fills, one colour per component, on top of each other
//! from the floor up, with or without outlines between them. Colours are read as exact
//! flat colours (not by hue: stacks use palettes with grey, brown and two greens, which hue
//! alone mixes up). Walking up each column from the floor gives the colours in stacking
//! order and the boundary above each; the columns are grouped into bins where that profile
//! changes. Every component comes out as the area from the floor to its cumulative top, so
//! the extractor reads both ways renderers draw a stack (bands, or cumulative areas drawn
//! largest first) the same way. A colour seen only in the legend (a component too small to
//! show in any bin) is put in the stack order the legend gives, with zero height.

use crate::data::{Stairs, background, grid_fit, hex, region};

use crate::{Gray, PxFrame};

/// Pixel labels.
const BG: u16 = u16::MAX;
const DARK: u16 = u16::MAX - 1;
const OTHER: u16 = u16::MAX - 2;

/// Largest distance of an edge from an equal grid through it, pixels (edges read between
/// runs of columns are good to about a pixel).
const GRID_PX: f64 = 1.5;

/// Distance from an equal grid of cell `b` that still counts as on it: `px` (GRID_PX, or
/// more at high resolution, where renderers that snap bins to their own coarser pixels
/// leave edges off by more), less in narrow cells (any point lies within a fraction of a
/// narrow grid).
fn tol(b: f64, px: f64) -> f64 {
    px.min(0.25 * b)
}

/// Most rows of blends unmixed between two colour runs.
const MAX_BLEND: usize = 5;

/// 1σ of a boundary read between two flat fills (or a fill and an outline), pixels.
const SIGMA: f64 = 0.3;

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn chroma(p: [f32; 3]) -> f32 {
    p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])
}

fn luma(p: [f32; 3]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

/// Flat fill colours inside [x0, y0, x1, y1]: quantised colours with enough interior
/// pixels (the same colour two pixels each way), not the background and not black or dark grey.
fn flat_colours(g: &Gray, r: [usize; 4], bg: [f32; 3]) -> Vec<[f32; 3]> {
    let (w, h) = (r[2] - r[0] + 1, r[3] - r[1] + 1);
    let key = |x: usize, y: usize| {
        let p = g.rgb[y * g.w + x];
        let q = p.map(|v| (v * 31.0).round() as u32);
        (q[0] << 10) | (q[1] << 5) | q[2]
    };
    let mut counts = std::collections::BTreeMap::<u32, (usize, [f64; 3])>::new();
    for y in r[1] + 2..r[3].saturating_sub(1) {
        for x in r[0] + 2..r[2].saturating_sub(1) {
            let k = key(x, y);
            // two pixels each way: a fill, not a line (grid lines at high resolution)
            if key(x - 2, y) != k
                || key(x + 2, y) != k
                || key(x, y - 2) != k
                || key(x, y + 2) != k
                || key(x - 1, y) != k
                || key(x + 1, y) != k
                || key(x, y - 1) != k
                || key(x, y + 1) != k
            {
                continue;
            }
            let p = g.rgb[y * g.w + x];
            let e = counts.entry(k).or_insert((0, [0.0; 3]));
            e.0 += 1;
            for (a, v) in e.1.iter_mut().zip(p) {
                *a += v as f64;
            }
        }
    }
    let min = 20.max(w * h / 4000);
    let mut cands: Vec<(usize, [f32; 3])> = counts
        .values()
        .filter(|(n, _)| *n >= min)
        .map(|(n, s)| (*n, s.map(|v| (v / *n as f64) as f32)))
        .filter(|(_, c)| dist(*c, bg) > 0.1 && (luma(*c) > 0.12 || chroma(*c) > 0.3))
        .collect();
    cands.sort_by_key(|b| std::cmp::Reverse(b.0));
    let mut out: Vec<[f32; 3]> = Vec::new();
    for (_, c) in cands {
        if out.iter().all(|o| dist(*o, c) > 0.06) {
            out.push(c);
        }
    }
    // a translucent box over a fill (a legend's background) is a blend of the background
    // and a fill colour, not a component
    let blend = |c: [f32; 3], p: [f32; 3]| {
        let d = [p[0] - bg[0], p[1] - bg[1], p[2] - bg[2]];
        let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        if dd < 1e-6 {
            return false;
        }
        let q = [c[0] - bg[0], c[1] - bg[1], c[2] - bg[2]];
        let t = (q[0] * d[0] + q[1] * d[1] + q[2] * d[2]) / dd;
        let r = [q[0] - t * d[0], q[1] - t * d[1], q[2] - t * d[2]];
        (0.05..0.7).contains(&t) && (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt() < 0.03
    };
    let all = out.clone();
    out.retain(|c| !all.iter().any(|p| p != c && blend(*c, *p)));
    out
}

/// One run of a colour in a column, rows [top, bottom] (y down).
#[derive(Debug, Clone, Copy)]
struct Seg {
    k: u16,
    top: usize,
    bottom: usize,
}

/// What one column shows, from the floor up: the lowest run of each colour, the top row of
/// the stack (floor + 1 if the column is empty), and whether it lies on a vertical outline.
#[derive(Debug, Clone)]
struct Column {
    segs: Vec<Seg>,
    end: usize,
    outline: bool,
    /// longest run of dark rows (a tick on the floor left out), and the run at the top
    dmax: usize,
    dtop: usize,
}

/// Walk up column `x` from the floor to the first stretch of background.
fn column(lab: &dyn Fn(usize, usize) -> u16, x: usize, floor: usize, ceil: usize) -> Column {
    let mut segs: Vec<Seg> = Vec::new();
    let (mut y, mut gap, mut dark) = (floor, 0usize, 0usize);
    let mut end = floor + 1;
    // dark rows on the floor under a fill: a tick mark pointing in, not an outline
    let mut tick = 0usize;
    let mut on_floor = true;
    let (mut drun, mut dmax) = (0usize, 0usize);
    while y > ceil {
        let l = lab(x, y);
        if on_floor && l != DARK {
            on_floor = false;
            if l == BG {
                tick = 0;
            } else {
                drun = 0;
            }
        }
        if l == DARK {
            drun += 1;
            if !on_floor {
                dmax = dmax.max(drun);
            }
        } else if l != BG {
            drun = 0;
        }
        match l {
            BG => {
                gap += 1;
                if gap >= 3 {
                    break;
                }
            }
            DARK => {
                dark += 1;
                if on_floor {
                    tick += 1;
                }
                gap = 0;
                end = y;
            }
            OTHER => {
                gap = 0;
                end = y;
            }
            k => {
                gap = 0;
                end = y;
                match segs.last_mut() {
                    Some(s) if s.k == k && s.top <= y + 3 => s.top = y,
                    _ => segs.push(Seg {
                        k,
                        top: y,
                        bottom: y,
                    }),
                }
            }
        }
        y -= 1;
    }
    let run = floor + 1 - end - tick;
    let dark = dark - tick;
    // one run per colour: the lowest (the same colour above again is the legend's)
    let mut seen = Vec::new();
    segs.retain(|s| {
        if seen.contains(&s.k) {
            false
        } else {
            seen.push(s.k);
            true
        }
    });
    Column {
        segs,
        end,
        outline: run >= 4 && dark * 10 >= run * 6,
        dmax,
        dtop: if lab(x, end) == DARK { drun } else { 0 },
    }
}

/// Boundaries between colours stacked over rows [r0, r1] (y down), colours bottom first:
/// the rows' pixels as blends of the colours, each filling the rows between its two
/// boundaries; returns the boundaries bottom first (decreasing y), each within the rows.
fn unmix(g: &Gray, x: usize, r0: usize, r1: usize, cols: &[[f32; 3]]) -> (Vec<f64>, f64) {
    let m = cols.len() - 1;
    let (lo, hi) = (r0 as f64, r1 as f64 + 1.0);
    if m == 0 {
        return (vec![], 0.0);
    }
    if r1 + 1 - r0 > MAX_BLEND || m > 4 {
        // too many rows (or colours) for blends: no thin bands here, all at the top
        return (vec![lo; m], f64::INFINITY);
    }
    let obs: Vec<[f32; 3]> = (r0..=r1).map(|r| g.rgb[r * g.w + x]).collect();
    let cost = |b: &[f64]| -> f64 {
        let mut e = 0.0;
        for (i, o) in obs.iter().enumerate() {
            let (top, bot) = (lo + i as f64, lo + i as f64 + 1.0);
            let mut p = [0.0f64; 3];
            for (k, c) in cols.iter().enumerate() {
                // colour k fills [b[k], b[k-1]] (b[-1] = +inf, b[m] = -inf)
                let below = if k == 0 { f64::INFINITY } else { b[k - 1] };
                let above = if k == m { f64::NEG_INFINITY } else { b[k] };
                let w = (bot.min(below) - top.max(above)).max(0.0);
                for j in 0..3 {
                    p[j] += w * c[j] as f64;
                }
            }
            e += (0..3).map(|j| (p[j] - o[j] as f64).powi(2)).sum::<f64>();
        }
        e
    };
    let mut b: Vec<f64> = (1..=m)
        .map(|i| hi - (hi - lo) * i as f64 / (m + 1) as f64)
        .collect();
    for _ in 0..4 {
        for i in 0..m {
            let up = if i == 0 { hi } else { b[i - 1] };
            let dn = if i + 1 == m { lo } else { b[i + 1] };
            let (mut best, mut bc) = (b[i], f64::INFINITY);
            let n = ((up - dn) / 0.02).ceil().max(1.0) as usize;
            for j in 0..=n {
                let t = dn + (up - dn) * j as f64 / n as f64;
                b[i] = t;
                let c = cost(&b);
                if c < bc - 1e-12 {
                    (best, bc) = (t, c);
                }
            }
            b[i] = best;
        }
    }
    let c = cost(&b);
    (b, c)
}

/// Centre of the dark rows among `rows` (y down), if they hold a line.
fn dark_centre(
    g: &Gray,
    lab: &dyn Fn(usize, usize) -> u16,
    x: usize,
    rows: std::ops::Range<usize>,
) -> Option<f64> {
    let (mut s, mut w) = (0.0, 0.0);
    for r in rows {
        if lab(x, r) == DARK {
            let d = g.at(x, r) as f64;
            s += (r as f64 + 0.5) * d;
            w += d;
        }
    }
    (w > 0.3).then(|| s / w)
}

/// Cumulative top (y down) of every component in stacking order `order`, in column `x`;
/// None on a vertical outline. Components not seen in the column are unmixed from the
/// blend rows where the order puts them (a band thinner than a pixel), or get no height.
/// The flag marks a column whose only ink is dark (an outline, or a tick on the floor).
#[allow(clippy::too_many_arguments)]
fn profile(
    g: &Gray,
    lab: &dyn Fn(usize, usize) -> u16,
    pal: &[[f32; 3]],
    bg: [f32; 3],
    x: usize,
    c: &Column,
    order: &[usize],
    floor: usize,
    floor_c: f64,
) -> Option<(Vec<f64>, bool)> {
    if c.outline {
        return None;
    }
    let n = order.len();
    let pos = |k: u16| order.iter().position(|o| *o == k as usize);
    // visible runs in stacking order (a run out of order is dropped)
    let mut segs: Vec<(usize, Seg)> = Vec::new();
    for s in &c.segs {
        if let Some(p) = pos(s.k)
            && segs.last().is_none_or(|(q, _)| p > *q)
        {
            segs.push((p, *s));
        }
    }
    let mut v = vec![f64::NAN; n];
    if segs.is_empty() {
        if c.end > floor {
            return Some((vec![floor_c; n], false));
        }
        if let Some(t) = dark_centre(g, lab, x, c.end..(c.end + 4).min(floor + 1)) {
            // an outline on top of bands too thin to show colour: all to the bottom one
            return Some((vec![t; n], true));
        }
        // blend rows only: the single colour that explains them best
        let mut best = (f64::INFINITY, 0usize, floor_c);
        for (p, k) in order.iter().enumerate() {
            let (b, e) = unmix(g, x, c.end, floor, &[pal[*k], bg]);
            if e < best.0 {
                best = (e, p, b[0]);
            }
        }
        for (p, t) in v.iter_mut().enumerate() {
            *t = if p < best.1 { floor_c } else { best.2 };
        }
        return Some((v, false));
    }
    // below the first run: components under it, thinner than the rows left to the floor
    let (p0, s0) = segs[0];
    if p0 > 0 {
        let cols: Vec<[f32; 3]> = order[..=p0].iter().map(|k| pal[*k]).collect();
        if s0.bottom < floor {
            let (b, _) = unmix(g, x, s0.bottom + 1, floor, &cols);
            for (i, t) in b.iter().enumerate() {
                v[i] = *t;
            }
        } else {
            for t in v.iter_mut().take(p0) {
                *t = floor_c;
            }
        }
    }
    // between runs, and above the last one (to the background)
    for j in 0..segs.len() {
        let (p, s) = segs[j];
        let (q, r0, upper) = match segs.get(j + 1) {
            Some((q, u)) => (*q, u.bottom + 1, pal[order[*q]]),
            None => (n, c.end, bg),
        };
        let r1 = s.top; // rows r0 .. r1 - 1 lie between
        let mut cols: Vec<[f32; 3]> = vec![pal[order[p]]];
        cols.extend(order[p + 1..q].iter().map(|k| pal[*k]));
        cols.push(upper);
        if r0 >= r1 {
            for t in v.iter_mut().take(q).skip(p) {
                *t = r1 as f64;
            }
        } else if let Some(t) = dark_centre(g, lab, x, r0..r1) {
            for u in v.iter_mut().take(q).skip(p) {
                *u = t;
            }
        } else {
            let (b, _) = unmix(g, x, r0, r1 - 1, &cols);
            for (i, t) in b.iter().enumerate() {
                v[p + i] = *t;
            }
        }
    }
    // cumulative: never below the one under it
    let mut last = floor_c;
    for t in v.iter_mut() {
        if !t.is_finite() {
            *t = last;
        }
        *t = t.min(last);
        last = *t;
    }
    Some((v, false))
}

/// An equal grid through most of `xs` (sorted): every gap of 3 px or more, and its halves
/// and thirds, tried as the cell width from every point; the one through the most points
/// wins and is refitted to them. Returns the points on it and the fit
/// (offset, width, largest residual), if it holds 70 % of the points and three or more
/// (within GRID_PX).
fn robust_grid(xs: &[f64], px: f64) -> (Vec<f64>, Option<(f64, f64, f64)>) {
    // a grid point with no edge near it counts against the grid twice (adjacent bins of
    // equal height leave no edge, but a sub-multiple grid leaves many)
    let score = |r: f64, b: f64| -> (f64, usize) {
        let ks: Vec<i64> = xs
            .iter()
            .filter_map(|x| {
                let k = ((x - r) / b).round();
                ((r + k * b - x).abs() <= tol(b, px)).then_some(k as i64)
            })
            .collect();
        let n = ks.len();
        let (lo, hi) = (ks.iter().min().copied(), ks.iter().max().copied());
        let mut uniq = ks.clone();
        uniq.sort_unstable();
        uniq.dedup();
        let empty = match (lo, hi) {
            (Some(l), Some(h)) => (h - l + 1) as usize - uniq.len(),
            _ => 0,
        };
        (n as f64 - 2.0 * empty as f64, n)
    };
    let fit = grid_fit(xs).filter(|f| f.2 <= tol(f.1, px));
    let mut best: (f64, usize, f64, f64) = (f64::MIN, 0, 0.0, 0.0);
    for w in xs.windows(2) {
        let g = w[1] - w[0];
        for div in [1.0, 2.0, 3.0] {
            let b = g / div;
            if b < 3.0 {
                continue;
            }
            for r in xs {
                let (sc, n) = score(*r, b);
                if sc > best.0 || (sc == best.0 && b > best.2) {
                    best = (sc, n, b, *r);
                }
            }
        }
    }
    // every point on it: the gap-by-gap fit, unless a coarser grid scores better
    if let Some(f) = fit
        && score(f.0, f.1).0 >= best.0 - 0.5
    {
        return (xs.to_vec(), Some(f));
    }
    let (_, n, b, r) = best;
    let best = (n, b, r);
    let (n, b, r) = best;
    if n < 3 {
        return (xs.to_vec(), None);
    }
    // refine: least squares on the points near the grid, then again with the refined grid
    let (mut a, mut b) = (r, b);
    let mut on: Vec<f64> = Vec::new();
    let mut ks: Vec<f64> = Vec::new();
    for _ in 0..4 {
        on = xs
            .iter()
            .copied()
            .filter(|x| (a + ((x - a) / b).round() * b - x).abs() <= tol(b, px))
            .collect();
        if on.len() < 3 {
            return (xs.to_vec(), None);
        }
        ks = on.iter().map(|x| ((x - a) / b).round()).collect();
        let m = on.len() as f64;
        let (sk, sx) = (ks.iter().sum::<f64>(), on.iter().sum::<f64>());
        let skk = ks.iter().map(|k| k * k).sum::<f64>();
        let skx = ks.iter().zip(&on).map(|(k, x)| k * x).sum::<f64>();
        let det = m * skk - sk * sk;
        if det.abs() < 1e-9 {
            return (xs.to_vec(), None);
        }
        b = (m * skx - sk * sx) / det;
        a = (sx - b * sk) / m;
    }
    if (on.len() as f64) < 0.7 * xs.len() as f64 {
        return (xs.to_vec(), None);
    }
    let (aa, bb) = (a, b);
    let res = ks
        .iter()
        .zip(&on)
        .map(|(k, x)| (aa + bb * k - x).abs())
        .fold(0.0, f64::max);
    (on, Some((aa, bb, res)))
}

/// Where the bins of two runs of columns meet (column index units, centres at +0.5), between
/// the last column `a` of one and the first `b` of the next, if three or more columns lie
/// between (else their middle is the edge): a full-height outline between
/// them is the edge; else where each boundary that steps by more than two pixels crosses
/// half its step (an outline's riser, or an anti-aliased column, lies between), the median.
fn edge_between(prof: &[Option<Vec<f64>>], a: usize, b: usize) -> Option<f64> {
    let (l, r) = (prof[a].as_ref()?, prof[b].as_ref()?);
    if b - a <= 3 {
        // a narrow blend: its middle
        return None;
    }
    let outl: Vec<usize> = (a + 1..b).filter(|i| prof[*i].is_none()).collect();
    if !outl.is_empty() {
        return Some(outl.iter().map(|i| *i as f64 + 0.5).sum::<f64>() / outl.len() as f64);
    }
    let mut xs: Vec<f64> = Vec::new();
    for k in 0..l.len() {
        let (lk, rk) = (l[k], r[k]);
        if (lk - rk).abs() <= 2.0 {
            continue;
        }
        let mid = 0.5 * (lk + rk);
        let v = |i: usize| prof[i].as_ref().map(|p| p[k]);
        for i in a..b {
            let (Some(p), Some(q)) = (v(i), v(i + 1)) else {
                continue;
            };
            if (p - mid) * (q - mid) <= 0.0 && p != q {
                xs.push(i as f64 + 0.5 + (mid - p) / (q - p));
                break;
            }
        }
    }
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    Some(xs[xs.len() / 2])
}

/// The lightest colour that covers a fifth or more of the pixels of region `r`, else the
/// most common one.
fn light_background(g: &Gray, r: [usize; 4]) -> [f32; 3] {
    let mut counts = std::collections::BTreeMap::<[u8; 3], (usize, [f32; 3])>::new();
    let mut n = 0usize;
    for y in r[1]..=r[3] {
        for x in r[0]..=r[2] {
            let p = g.rgb[y * g.w + x];
            let e = counts
                .entry(p.map(|v| (v * 31.0).round() as u8))
                .or_insert((0, [0.0; 3]));
            e.0 += 1;
            for (a, v) in e.1.iter_mut().zip(p) {
                *a += v;
            }
            n += 1;
        }
    }
    let mean = |v: &(usize, [f32; 3])| v.1.map(|c| c / v.0 as f32);
    let luma = |c: [f32; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    counts
        .values()
        .filter(|v| v.0 * 5 >= n)
        .map(mean)
        .max_by(|a, b| luma(*a).total_cmp(&luma(*b)))
        .unwrap_or_else(|| background(g, r))
}

/// Stacked filled areas in a frame, bottom component first, each as the area from the floor
/// to its cumulative top; None if the frame holds no stack of two or more flat colours (or
/// one flat fill). Columns crossing a `hide` box ([x0, y0, x1, y1] pixels: markers drawn over
/// the fills) are not read; the fills' tops go on under them.
pub fn stack(g: &Gray, f: &PxFrame, hide: &[[f64; 4]]) -> Option<Vec<Stairs>> {
    let r = region(g, f);
    if r[2] <= r[0] + 10 || r[3] <= r[1] + 10 {
        return None;
    }
    let inner = [
        f.left.a1 + 1,
        f.top.a1 + 1,
        f.right.a0.saturating_sub(1),
        f.bottom.a0.saturating_sub(1),
    ];
    if inner[2] <= inner[0] + 4 || inner[3] <= inner[1] + 4 {
        return None;
    }
    // the background: what the rows under the top of the frame show (a stack can fill most
    // of the frame, so the most common colour overall may be its bottom component), a pixel
    // or two down (an anti-aliased frame line), the lightest colour common there
    let y0 = (inner[1] + 2).min(inner[3]);
    let bg = light_background(g, [inner[0], y0, inner[2], (y0 + 3).min(inner[3])]);
    let pal = flat_colours(g, inner, bg);
    // one flat fill alone only under black data points (a ratio plot's prediction); else
    // the single-series readers take it
    if pal.is_empty() || (pal.len() < 2 && hide.is_empty()) {
        return None;
    }
    let lab = |x: usize, y: usize| -> u16 {
        let p = g.rgb[y * g.w + x];
        let (mut best, mut bd) = (0usize, f32::INFINITY);
        for (i, c) in pal.iter().enumerate() {
            let d = dist(p, *c);
            if d < bd {
                (best, bd) = (i, d);
            }
        }
        if bd < 0.08 {
            best as u16
        } else if dist(p, bg) < 0.1 {
            BG
        } else if g.chroma(x, y) < 0.15 && luma(p) < luma(bg) - 0.25 {
            DARK
        } else {
            OTHER
        }
    };
    let floor = inner[3];
    let ceil = inner[1];
    let floor_c = f.bottom.c;
    let mut cols: Vec<Column> = (inner[0]..=inner[2])
        .map(|x| column(&lab, x, floor, ceil))
        .collect();
    // outlines: a column with a dark run much longer than the outline is thick lies on a
    // riser (its middle is the bin edge)
    let mut tops: Vec<usize> = cols.iter().map(|c| c.dtop).filter(|t| *t > 0).collect();
    if tops.len() * 4 >= cols.len() {
        tops.sort_unstable();
        let t = tops[tops.len() / 2];
        for c in cols.iter_mut() {
            if c.dmax >= 4.max(t + 3) {
                c.outline = true;
            }
        }
    }
    // a stack: two colours on top of each other in enough columns
    let stacked = cols.iter().filter(|c| c.segs.len() >= 2).count();
    if pal.len() >= 2 && stacked < 4 {
        return None;
    }
    // stacking order: who is below whom, most often
    let n = pal.len();
    let mut below = vec![vec![0usize; n]; n];
    let mut seen = vec![false; n];
    for c in &cols {
        for (i, a) in c.segs.iter().enumerate() {
            seen[a.k as usize] = true;
            for b in &c.segs[i + 1..] {
                below[a.k as usize][b.k as usize] += 1;
            }
        }
    }
    let score = |a: usize| (0..n).filter(|&b| below[a][b] > below[b][a]).count();
    let mut order: Vec<usize> = (0..n).filter(|&k| seen[k]).collect();
    order.sort_by(|a, b| score(*b).cmp(&score(*a)).then(a.cmp(b)));
    // colours only in the legend: placed by the legend's order (its swatches' rows)
    let legend_row = |k: usize| -> Option<f64> {
        let (mut s, mut m) = (0.0, 0usize);
        for y in inner[1]..=inner[3] {
            for x in inner[0]..=inner[2] {
                if lab(x, y) == k as u16 {
                    // above this column's stack
                    if y < cols[x - inner[0]].end {
                        s += y as f64;
                        m += 1;
                    }
                }
            }
        }
        (m > 0).then(|| s / m as f64)
    };
    let missing: Vec<usize> = (0..n).filter(|&k| !seen[k]).collect();
    if !missing.is_empty() {
        let rows: Vec<Option<f64>> = (0..n).map(legend_row).collect();
        let known: Vec<(usize, f64)> = order
            .iter()
            .enumerate()
            .filter_map(|(i, k)| rows[*k].map(|r| (i, r)))
            .collect();
        // legend top to bottom = stack bottom to top, or the reverse
        let up = known.windows(2).filter(|w| w[1].1 < w[0].1).count();
        let down = known.windows(2).filter(|w| w[1].1 > w[0].1).count();
        if known.len() >= 2 && up != down {
            let sign = if down > up { 1.0 } else { -1.0 };
            let mut all: Vec<(f64, usize)> = order
                .iter()
                .chain(missing.iter())
                .filter_map(|k| rows[*k].map(|r| (sign * r, *k)))
                .collect();
            if all.len() == order.len() + missing.len() {
                all.sort_by(|a, b| a.0.total_cmp(&b.0));
                order = all.into_iter().map(|(_, k)| k).collect();
            }
        }
    }
    // cumulative tops per column, in stacking order (y down: a smaller row is higher)
    let mut prof: Vec<Option<Vec<f64>>> = Vec::with_capacity(cols.len());
    let mut dark_only = Vec::with_capacity(cols.len());
    // a column whose top lies in a marker box (the marker or its bar hides the fill's top)
    let hidden_at = |x: usize, v: &[f64]| {
        let xf = x as f64 + 0.5;
        hide.iter().any(|b| {
            xf >= b[0] - 1.5
                && xf <= b[2] + 1.5
                && v.iter().any(|t| *t >= b[1] - 1.5 && *t <= b[3] + 1.5)
        })
    };
    let mut hid = vec![false; cols.len()];
    for (i, c) in cols.iter().enumerate() {
        match profile(g, &lab, &pal, bg, inner[0] + i, c, &order, floor, floor_c) {
            Some((v, _)) if hidden_at(inner[0] + i, &v) => {
                hid[i] = true;
                prof.push(None);
                dark_only.push(false);
            }
            None if hide.iter().any(|b| {
                let xf = (inner[0] + i) as f64 + 0.5;
                xf >= b[0] - 1.5 && xf <= b[2] + 1.5
            }) =>
            {
                hid[i] = true;
                prof.push(None);
                dark_only.push(false);
            }
            Some((v, d)) => {
                prof.push(Some(v));
                dark_only.push(d);
            }
            None => {
                prof.push(None);
                dark_only.push(false);
            }
        }
    }
    // dark-only columns hold an outline over a thin stack only in a run of several (a tick
    // on the floor is a column or two)
    let mut i = 0;
    while i < prof.len() {
        if !dark_only[i] {
            i += 1;
            continue;
        }
        let mut j = i;
        while j + 1 < prof.len() && dark_only[j + 1] {
            j += 1;
        }
        if j - i < 3 {
            for v in prof.iter_mut().take(j + 1).skip(i).flatten() {
                v.iter_mut().for_each(|t| *t = floor_c);
            }
        }
        i = j + 1;
    }
    // runs of columns with the same profile (within a pixel)
    let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(p, q)| (p - q).abs() <= 1.0);
    let mut runs: Vec<(usize, usize)> = Vec::new(); // [first, last] column index
    let mut i = 0;
    while i < prof.len() {
        let Some(p0) = &prof[i] else {
            i += 1;
            continue;
        };
        let mut j = i;
        while j + 1 < prof.len() && prof[j + 1].as_ref().is_some_and(|p| same(p0, p)) {
            j += 1;
        }
        runs.push((i, j));
        i = j + 1;
    }
    // narrow runs between longer ones are blends at an edge, or a tick mark or outline
    // riser about as wide as the frame line
    let narrow = 2.max((f.left.thick() + f.bottom.thick()) / 2);
    runs.retain(|(a, b)| b - a >= narrow);
    if runs.is_empty() {
        return None;
    }
    let x_of = |i: usize| (inner[0] + i) as f64;
    // merge neighbouring runs with the same profile (split by a blend or outline column)
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for r in runs {
        if let Some(l) = merged.last_mut()
            && same(prof[l.0].as_ref().unwrap(), prof[r.0].as_ref().unwrap())
            && (r.0 <= l.1 + 2 + narrow.max(3) || (l.1 + 1..r.0).all(|i| hid[i]))
        {
            l.1 = r.1;
            continue;
        }
        merged.push(r);
    }
    // edges between runs; the stack's own ends
    let mut edges: Vec<f64> = Vec::new();
    let empty = |r: &(usize, usize)| {
        prof[r.0]
            .as_ref()
            .unwrap()
            .iter()
            .all(|t| (t - floor_c).abs() <= 1.5)
    };
    let first = merged.iter().position(|r| !empty(r))?;
    let last = merged.iter().rposition(|r| !empty(r))?;
    let lo_end = if merged[first].0 <= 3 {
        f.left.c
    } else {
        x_of(merged[first].0)
    };
    let hi_end = if merged[last].1 + 4 >= prof.len() {
        f.right.c
    } else {
        x_of(merged[last].1) + 1.0
    };
    edges.push(lo_end);
    for w in merged[first..=last].windows(2) {
        edges.push(
            edge_between(&prof, w[0].1, w[1].0)
                .map_or(0.5 * (x_of(w[0].1) + 1.0 + x_of(w[1].0)), |e| {
                    inner[0] as f64 + e
                }),
        );
    }
    edges.push(hi_end);
    // edges are good to a pixel, or to about half a line width at high resolution; two
    // closer than twice that are one (each side of a riser read as a change of profile)
    let px = GRID_PX.max(0.8 * f.left.thick().max(f.bottom.thick()) as f64);
    let mut i = 1;
    while i + 1 < edges.len() {
        if edges[i + 1] - edges[i] < 2.0 * px {
            let m = if i + 2 == edges.len() {
                edges[i + 1]
            } else {
                0.5 * (edges[i] + edges[i + 1])
            };
            edges[i] = m;
            edges.remove(i + 1);
        } else {
            i += 1;
        }
    }
    // equal bins: fill the grid points no profile change shows, out to frame sides on it
    let mut grid_edges: Option<Vec<f64>> = None;
    // stack height over the inner columns between two x positions (median)
    let height = |e0: f64, e1: f64| -> f64 {
        let (c0, c1) = ((e0 + 1.0).ceil() as usize, (e1 - 1.0).floor() as usize);
        let mut h: Vec<f64> = (c0.max(inner[0])..=c1.min(inner[2]))
            .filter_map(|x| prof[x - inner[0]].as_ref())
            .map(|p| floor_c - p[p.len() - 1])
            .collect();
        h.sort_by(f64::total_cmp);
        h.get(h.len() / 2).copied().unwrap_or(0.0)
    };
    // a grid through most edges (a stray change of profile is no edge; see `robust_grid`)
    let (kept, mut fit) = robust_grid(&edges, px);
    // a grid from frame side to frame side: the sides are read better than bin edges (which
    // some renderers snap to their own coarser pixels), so they fix it if every edge fits
    if let (Some((_, b, _)), Some(e0), Some(e1)) = (fit, kept.first(), kept.last())
        && *e0 == f.left.c
        && *e1 == f.right.c
    {
        let n = ((e1 - e0) / b).round().max(1.0);
        let b1 = (e1 - e0) / n;
        let res1 = kept
            .iter()
            .map(|x| (e0 + ((x - e0) / b1).round() * b1 - x).abs())
            .fold(0.0, f64::max);
        if res1 <= tol(b1, px) {
            fit = Some((*e0, b1, res1));
        }
    }
    if let Some((a, b, res)) = fit {
        // equal bins show (nearly) every edge: a run over several cells with a stack of
        // some height is one wide bin of a variable binning
        // (as for stairs outlines: most runs one cell wide, and none tall over three cells
        // or more; equal neighbours happen where counts are small, near the floor)
        let cells: Vec<(f64, f64)> = kept
            .windows(2)
            .map(|w| (((w[1] - w[0]) / b).round(), height(w[0], w[1])))
            .filter(|(_, h)| *h > 1.5)
            .collect();
        let one = cells.iter().filter(|(k, _)| *k <= 1.0).count();
        let tall_wide = cells
            .iter()
            .any(|(k, h)| *k >= 3.0 && *h > 0.2 * (floor_c - f.top.c));
        let equal = !cells.is_empty() && one as f64 >= 0.7 * cells.len() as f64 && !tall_wide;
        if res <= tol(b, px) && b >= 3.0 && equal {
            let edges = &kept;
            let k0 = ((f.left.c - 1.5 - a) / b).ceil() as i64;
            let k1 = ((f.right.c + 1.5 - a) / b).floor() as i64;
            let mut grid: Vec<f64> = (k0..=k1).map(|k| a + b * k as f64).collect();
            let near = |x: f64, y: f64| (x - y).abs() <= px;
            if let Some(f0) = grid.first_mut()
                && near(*f0, f.left.c)
            {
                *f0 = f.left.c;
            }
            if let Some(f1) = grid.last_mut()
                && near(*f1, f.right.c)
            {
                *f1 = f.right.c;
            }
            // within the stack, plus empty bins out to frame sides on the grid
            let (lo, hi) = (edges[0] - 1.5, edges[edges.len() - 1] + 1.5);
            let ext_lo = near(grid[0], f.left.c);
            let ext_hi = near(grid[grid.len() - 1], f.right.c);
            grid.retain(|x| (ext_lo || *x >= lo) && (ext_hi || *x <= hi));
            if grid.len() >= 2 {
                grid_edges = Some(grid);
            }
        }
    }
    if let Some(g) = grid_edges {
        edges = g;
    }
    // per bin, per component: the median top over the bin's inner columns
    let mut tops: Vec<Vec<f64>> = vec![Vec::new(); order.len()];
    for e in edges.windows(2) {
        let (c0, c1) = ((e[0] + 1.0).ceil() as usize, (e[1] - 1.0).floor() as usize);
        let mut per: Vec<Vec<f64>> = vec![Vec::new(); order.len()];
        for x in c0.max(inner[0])..=c1.min(inner[2]) {
            if let Some(p) = &prof[x - inner[0]] {
                for (k, t) in p.iter().enumerate() {
                    per[k].push(*t);
                }
            }
        }
        for (k, mut v) in per.into_iter().enumerate() {
            v.sort_by(f64::total_cmp);
            let t = if v.is_empty() {
                floor_c
            } else {
                v[v.len() / 2]
            };
            tops[k].push(t);
        }
    }
    // a stack shows two or more components of some height (else it is one fill with an edge
    // in another colour, say, for the single-series readers)
    let shown = (0..tops.len())
        .filter(|&k| {
            (0..tops[k].len()).any(|i| {
                let below = if k == 0 { floor_c } else { tops[k - 1][i] };
                below - tops[k][i] > 1.5
            })
        })
        .count();
    // (one flat fill alone, a ratio plot's prediction, is read here too)
    if shown < 2.min(pal.len()) {
        return None;
    }
    let out = order
        .iter()
        .zip(tops)
        .map(|(k, t)| {
            let mut v = vec![[edges[0], floor_c]];
            for (i, top) in t.iter().enumerate() {
                v.push([edges[i], *top]);
                v.push([edges[i + 1], *top]);
            }
            v.push([edges[edges.len() - 1], floor_c]);
            Stairs {
                vertices: v,
                colour: hex(pal[*k]),
                fill_alpha: Some(1.0),
                width: 0.0,
                sigma: [SIGMA, SIGMA],
                hidden: vec![],
            }
        })
        .collect();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Band, Gray};

    fn band(c: f64, a0: usize, a1: usize, s0: usize, s1: usize) -> Band {
        Band { c, a0, a1, s0, s1 }
    }

    /// Two components stacked over four equal bins, with a black frame.
    #[test]
    fn reads_two_stacked_colours() {
        let (w, h) = (120usize, 80usize);
        let mut rgb = vec![[1.0f32; 3]; w * h];
        let red = [0.9, 0.1, 0.1];
        let blue = [0.1, 0.3, 0.8];
        // bins of 25 px from x = 10; floor at y = 70; heights (red, red+blue)
        let hs = [(10, 30), (20, 25), (5, 40), (0, 15)];
        for (i, (a, b)) in hs.iter().enumerate() {
            for x in 10 + 25 * i..10 + 25 * (i + 1) {
                for y in (70 - b)..70 {
                    rgb[y * w + x] = if y >= 70 - a { red } else { blue };
                }
            }
        }
        for x in 9..=110 {
            rgb[70 * w + x] = [0.0; 3];
            rgb[5 * w + x] = [0.0; 3];
        }
        for y in 5..=70 {
            rgb[y * w + 9] = [0.0; 3];
            rgb[y * w + 110] = [0.0; 3];
        }
        let d = rgb.iter().map(|p| 1.0 - luma(*p)).collect();
        let g = Gray {
            w,
            h,
            d,
            rgb,
            ppm: None,
        };
        let f = PxFrame {
            left: band(9.5, 9, 9, 5, 71),
            right: band(110.5, 110, 110, 5, 71),
            top: band(5.5, 5, 5, 9, 111),
            bottom: band(70.5, 70, 70, 9, 111),
        };
        let s = stack(&g, &f, &[]).expect("a stack");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].colour, "#e61a1a");
        let tops: Vec<f64> = s[1].vertices[1..s[1].vertices.len() - 1]
            .iter()
            .step_by(2)
            .map(|v| 70.0 - v[1])
            .collect();
        assert_eq!(tops.len(), 4, "{:?}", s[1].vertices);
        for (t, (_, b)) in tops.iter().zip(hs) {
            assert!((t - b as f64).abs() <= 0.6, "{tops:?}");
        }
    }
}
