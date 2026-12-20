//! 2D histograms read from the pixels: the colour bar next to a frame (a strip of colours
//! changing along its length, the same across it) and the grid of coloured cells inside the
//! frame.
//!
//! The strip becomes an image of one pixel column (its colours from the top), with its
//! outline and the ticks along its sides, so the layout finds the colour bar and its axis as
//! in a vector figure. The cells' edges are the columns (rows) where the colour changes along
//! many rows (columns), to a sub-pixel position from the blend of the two colours; each cell
//! between neighbouring edges takes the colour of its middle. Cells of the background colour
//! are not drawn (empty bins).

use crate::data::hex;
use crate::{Band, Gray, PxFrame, PxTick};

/// A colour bar strip, pixels (y down): [x0, x1) x [y0, y1), the colours of its rows.
#[derive(Debug, Clone)]
pub struct Strip {
    pub x0: usize,
    pub x1: usize,
    pub y0: usize,
    pub y1: usize,
    /// "#rrggbb" per row, top first.
    pub rows: Vec<String>,
    /// The index of the frame it belongs to.
    pub frame: usize,
    /// The outline drawn around it, if any: [left, right, top, bottom] lines as
    /// (first, last) pixel.
    pub outline: [(usize, usize); 4],
}

impl Strip {
    /// The strip as a frame (its sides on the outermost pixels), to look for its ticks.
    pub fn as_frame(&self) -> PxFrame {
        let [l, r, t, b] = self.outline;
        let v = |(a0, a1): (usize, usize)| Band {
            c: (a0 + a1 + 1) as f64 / 2.0,
            a0,
            a1,
            s0: t.0,
            s1: b.1 + 1,
        };
        let h = |(a0, a1): (usize, usize)| Band {
            c: (a0 + a1 + 1) as f64 / 2.0,
            a0,
            a1,
            s0: l.0,
            s1: r.1 + 1,
        };
        PxFrame {
            left: v(l),
            right: v(r),
            top: h(t),
            bottom: h(b),
        }
    }
}

/// One cell, pixels (y down, sub-pixel edges), with its colour.
#[derive(Debug, Clone)]
pub struct Cell {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub colour: String,
}

/// The least colour change (largest channel difference) between neighbouring cells: cells of
/// a smooth distribution differ little; a flat fill has no noise.
const CHANGE: f32 = 0.025;

fn diff(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
}

/// The colour bar strip to the right of a frame: the widest run of columns, each holding a
/// run of rows (half the frame high or more) whose colours change along it (8 distinct
/// colours or more) and match the neighbouring column's row by row.
pub fn strip(g: &Gray, f: &PxFrame, frame: usize) -> Option<Strip> {
    let [_, fy0, fx1, fy1] = f.bbox();
    let (fy0, fy1) = (fy0.max(0.0) as usize, (fy1 as usize).min(g.h - 1));
    let fh = fy1.saturating_sub(fy0);
    let xs = (fx1 as usize + 1)..g.w;
    let y_lo = fy0.saturating_sub(fh / 20);
    let y_hi = (fy1 + fh / 20).min(g.h - 1);
    // per column: the longest run of rows away from the background (white)
    let run = |x: usize| -> Option<(usize, usize)> {
        let (mut best, mut cur) = (None::<(usize, usize)>, None::<usize>);
        for y in y_lo..=y_hi {
            let c = g.rgb[y * g.w + x];
            let on = c.iter().any(|v| *v < 0.97);
            match (on, cur) {
                (true, None) => cur = Some(y),
                (false, Some(s)) => {
                    if best.is_none_or(|b| y - s > b.1 - b.0) {
                        best = Some((s, y));
                    }
                    cur = None;
                }
                _ => {}
            }
        }
        if let Some(s) = cur
            && best.is_none_or(|b| y_hi + 1 - s > b.1 - b.0)
        {
            best = Some((s, y_hi + 1));
        }
        best.filter(|b| b.1 - b.0 >= fh / 2)
    };
    let varied = |x: usize, r: (usize, usize)| {
        let mut seen: Vec<[f32; 3]> = Vec::new();
        for y in r.0..r.1 {
            let c = g.rgb[y * g.w + x];
            if !seen.iter().any(|s| diff(*s, c) < 0.03) {
                seen.push(c);
                if seen.len() >= 8 {
                    return true;
                }
            }
        }
        false
    };
    let mut groups: Vec<(usize, usize, (usize, usize))> = Vec::new();
    let mut open: Option<(usize, usize, (usize, usize))> = None;
    for x in xs {
        let r = run(x).filter(|r| varied(x, *r));
        let same = |o: &(usize, usize, (usize, usize)), r: (usize, usize)| {
            let prev = o.1 - 1;
            (r.0 as i64 - o.2.0 as i64).abs() <= 2
                && (r.1 as i64 - o.2.1 as i64).abs() <= 2
                && (r.0.max(o.2.0)..r.1.min(o.2.1))
                    .all(|y| diff(g.rgb[y * g.w + x], g.rgb[y * g.w + prev]) < 0.06)
        };
        match (r, open.take()) {
            (Some(r), Some(o)) if same(&o, r) => open = Some((o.0, x + 1, o.2)),
            (Some(r), o) => {
                if let Some(o) = o {
                    groups.push(o);
                }
                open = Some((x, x + 1, r));
            }
            (None, o) => {
                if let Some(o) = o {
                    groups.push(o);
                }
            }
        }
    }
    if let Some(o) = open {
        groups.push(o);
    }
    let fw = fx1 - f.bbox()[0];
    let (x0, x1, (y0, y1)) = groups
        .into_iter()
        .filter(|g| g.1 - g.0 >= 4 && ((g.1 - g.0) as f64) < 0.25 * fw)
        .max_by_key(|g| g.1 - g.0)?;
    // an outline around it: grey lines along its sides (antialiased: up to 3 px)
    let grey = |c: [f32; 3]| {
        let (lo, hi) = (
            c.iter().cloned().fold(1.0, f32::min),
            c.iter().cloned().fold(0.0, f32::max),
        );
        hi - lo < 0.08 && hi < 0.75
    };
    let col_line = |x: usize, y0: usize, y1: usize| {
        (y0..y1).filter(|y| grey(g.rgb[y * g.w + x])).count() * 10 >= (y1 - y0) * 9
    };
    let row_line =
        |y: usize| (x0..x1).filter(|x| grey(g.rgb[y * g.w + x])).count() * 10 >= (x1 - x0) * 9;
    // its rows run over the outline's top and bottom lines
    let (mut y0, mut y1) = (y0, y1);
    let (mut t, mut b) = ((y0, y0), (y1 - 1, y1 - 1));
    if row_line(y0) {
        let s = y0;
        while y0 + 1 < y1 && row_line(y0) && y0 - s < 3 {
            y0 += 1;
        }
        t = (s, y0 - 1);
    }
    if row_line(y1 - 1) {
        let e = y1 - 1;
        while y1 > y0 + 1 && row_line(y1 - 1) && e + 1 - y1 < 3 {
            y1 -= 1;
        }
        b = (y1, e);
    }
    let side = |x: i64, step: i64| -> Option<(usize, usize)> {
        let mut xs = Vec::new();
        // (one column blending the strip's colours with the line first)
        let inside = |x: i64| x >= 0 && (x as usize) < g.w;
        let mut x = if inside(x) && !col_line(x as usize, y0, y1) {
            x + step
        } else {
            x
        };
        while x >= 0 && (x as usize) < g.w && xs.len() < 3 && col_line(x as usize, y0, y1) {
            xs.push(x as usize);
            x += step;
        }
        let (a, b) = (*xs.iter().min()?, *xs.iter().max()?);
        // the blend column belongs to the line
        Some(if step < 0 {
            (a, b.max(x0 - 1))
        } else {
            (a.min(x1), b)
        })
    };
    let l = side(x0 as i64 - 1, -1).unwrap_or((x0, x0));
    let r = side(x1 as i64, 1).unwrap_or((x1 - 1, x1 - 1));
    // the colours of its rows: the middle column
    let xm = (x0 + x1) / 2;
    let rows = (y0..y1).map(|y| hex(g.rgb[y * g.w + xm])).collect();
    Some(Strip {
        x0,
        x1,
        y0,
        y1,
        rows,
        frame,
        outline: [l, r, t, b],
    })
}

/// Sub-pixel edges along one direction: positions (pixel boundaries, fractional) where the
/// colour changes between neighbouring columns (`vertical`: rows) on many lines across.
fn edges(
    g: &Gray,
    (x0, x1, y0, y1): (usize, usize, usize, usize),
    vertical: bool,
    masked: &dyn Fn(usize, usize) -> bool,
) -> Vec<f64> {
    let hidden = |a: usize, b: usize| if vertical { masked(b, a) } else { masked(a, b) };
    let px = |a: usize, b: usize| {
        if vertical {
            g.rgb[a * g.w + b]
        } else {
            g.rgb[b * g.w + a]
        }
    };
    // along: columns x0..x1 (vertical false), across: rows y0..y1
    let (a0, a1, b0, b1) = if vertical {
        (y0, y1, x0, x1)
    } else {
        (x0, x1, y0, y1)
    };
    let n = a1 - a0;
    if n < 3 {
        return vec![];
    }
    // per boundary between a-1 and a: lines across where the colour changes, and the
    // sub-pixel offsets read from a blend pixel
    let mut count = vec![0usize; n + 1];
    let mut offs: Vec<Vec<f64>> = vec![vec![]; n + 1];
    for b in b0..b1 {
        let mut a = a0 + 1;
        while a < a1 {
            let (p, q) = (px(a - 1, b), px(a, b));
            if diff(p, q) < CHANGE || hidden(a - 1, b) || hidden(a, b) || hidden(a + 1, b) {
                a += 1;
                continue;
            }
            // a blend pixel at a: p on one side, r after it
            if a + 1 < a1 {
                let r = px(a + 1, b);
                let d = diff(p, r);
                if d >= CHANGE && diff(q, r) > 0.4 * CHANGE && diff(p, q) > 0.4 * CHANGE {
                    // q = t·p + (1-t)·r, t the share of a covered by p's colour
                    let num: f32 = (0..3).map(|k| (q[k] - r[k]) * (p[k] - r[k])).sum();
                    let den: f32 = (0..3).map(|k| (p[k] - r[k]).powi(2)).sum();
                    let t = (num / den.max(1e-6)).clamp(0.0, 1.0) as f64;
                    let blend = (0..3)
                        .map(|k| (q[k] - (t as f32 * p[k] + (1.0 - t as f32) * r[k])).abs())
                        .fold(0.0, f32::max)
                        < 0.5 * CHANGE.max(0.04);
                    if blend {
                        count[a - a0 + 1] += 1;
                        offs[a - a0 + 1].push(t - 1.0);
                        a += 2;
                        continue;
                    }
                }
            }
            count[a - a0] += 1;
            offs[a - a0].push(0.0);
            a += 1;
        }
    }
    let need = ((b1 - b0) / 20).max(3);
    let mut out: Vec<(f64, usize)> = Vec::new();
    let mut i = 1;
    while i < n {
        // a boundary and its neighbour (a blend read either side) count as one
        let (c, k) = if count[i + 1] > count[i] {
            (count[i] + count[i + 1], i + 1)
        } else {
            (count[i] + count[i + 1], i)
        };
        if c >= need && count[k] * 2 >= c {
            let mut all: Vec<f64> = offs[i]
                .iter()
                .map(|o| (a0 + i) as f64 + o)
                .chain(offs[i + 1].iter().map(|o| (a0 + i + 1) as f64 + o))
                .collect();
            all.sort_by(f64::total_cmp);
            out.push((all[all.len() / 2], c));
            i += 2;
        } else {
            i += 1;
        }
    }
    // one boundary read twice (a blend counted on both its sides): the better supported
    let mut merged: Vec<(f64, usize)> = Vec::new();
    for e in out {
        match merged.last_mut() {
            Some(m) if e.0 - m.0 < 1.6 => {
                if e.1 > m.1 {
                    *m = e;
                }
            }
            _ => merged.push(e),
        }
    }
    merged.into_iter().map(|e| e.0).collect()
}

/// The cells inside a frame: the grid of edges where the colour changes, each cell's middle
/// colour; cells of the background colour (white) are not drawn.
pub fn cells(g: &Gray, f: &PxFrame, ticks: &[PxTick]) -> Vec<Cell> {
    let (x0, x1) = (f.left.a1 + 1, f.right.a0);
    let (y0, y1) = (f.top.a1 + 1, f.bottom.a0);
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return vec![];
    }
    // edges are looked for away from the sides, where ticks drawn inward cross the cells
    let (mx, my) = ((x1 - x0) / 20, (y1 - y0) / 20);
    // and not at ticks drawn inward over them
    let masked = |x: usize, y: usize| {
        ticks
            .iter()
            .any(|t| x + 1 >= t.px[0] && x <= t.px[2] + 1 && y + 1 >= t.px[1] && y <= t.px[3] + 1)
    };
    let mut xe = edges(g, (x0, x1, y0 + my, y1 - my), false, &masked);
    let mut ye = edges(g, (x0 + mx, x1 - mx, y0, y1), true, &masked);
    // the frame's lines close the grid (cells run under them; a change next to a line is
    // its antialiased edge)
    for (e, lo, hi) in [
        (&mut xe, f.left.c, f.right.c),
        (&mut ye, f.top.c, f.bottom.c),
    ] {
        e.retain(|v| *v > lo + 2.0 && *v < hi - 2.0);
        e.insert(0, lo);
        e.push(hi);
        complete(e);
    }
    let mut out = Vec::new();
    for xw in xe.windows(2) {
        for yw in ye.windows(2) {
            let (cx0, cx1) = (xw[0].ceil() as usize, xw[1].floor() as usize);
            let (cy0, cy1) = (yw[0].ceil() as usize, yw[1].floor() as usize);
            if cx1 <= cx0 || cy1 <= cy0 {
                continue;
            }
            // the middle of the cell (a pixel in from its edges where it is wide enough)
            let shrink = |a: usize, b: usize| if b - a > 2 { (a + 1, b - 1) } else { (a, b) };
            let (sx0, sx1) = shrink(cx0, cx1);
            let (sy0, sy1) = shrink(cy0, cy1);
            let mut px: Vec<[f32; 3]> = Vec::new();
            for y in sy0..sy1 {
                for x in sx0..sx1 {
                    px.push(g.rgb[y * g.w + x]);
                }
            }
            if px.is_empty() {
                continue;
            }
            let mut c = [0.0f32; 3];
            for k in 0..3 {
                let mut v: Vec<f32> = px.iter().map(|p| p[k]).collect();
                v.sort_by(f32::total_cmp);
                c[k] = v[v.len() / 2];
            }
            // not one colour (text, a legend) or the background: no cell
            let spread = px.iter().filter(|p| diff(**p, c) > 0.06).count();
            if spread * 4 > px.len() || c.iter().all(|v| *v > 0.97) {
                continue;
            }
            out.push(Cell {
                x0: xw[0],
                y0: yw[0],
                x1: xw[1],
                y1: yw[1],
                colour: hex(c),
            });
        }
    }
    out
}

/// Edges missing between neighbouring cells of one colour (a run of empty or saturated bins):
/// where the edges read keep one spacing, a gap of k spacings gets the k - 1 edges between.
fn complete(e: &mut Vec<f64>) {
    let d: Vec<f64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    let mut small: Vec<f64> = d.iter().copied().filter(|x| *x >= 3.0).collect();
    if small.len() < 3 {
        return;
    }
    small.sort_by(f64::total_cmp);
    // the spacing: the middle of the smaller half of the gaps, then the mean over the gaps
    // that are whole multiples of it (edges read to the pixel jitter by one)
    let mut u = small[small.len() / 4];
    let ok = |g: f64, u: f64| {
        let k = (g / u).round();
        (k >= 1.0 && (g - k * u).abs() <= (0.25 * u).max(1.2)).then_some(k)
    };
    for _ in 0..3 {
        let (sg, sk) = d
            .iter()
            .filter_map(|g| ok(*g, u).map(|k| (*g, k)))
            .fold((0.0, 0.0), |a, (g, k)| (a.0 + g, a.1 + k));
        if sk > 0.0 {
            u = sg / sk;
        }
    }
    if d.iter().filter(|g| ok(**g, u).is_some()).count() * 5 < d.len() * 4 {
        return;
    }
    let mut out = vec![e[0]];
    for w in e.windows(2) {
        let g = w[1] - w[0];
        if let Some(k) = ok(g, u).filter(|k| *k >= 2.0) {
            for i in 1..k as usize {
                out.push(w[0] + g * i as f64 / k);
            }
        }
        out.push(w[1]);
    }
    *e = out;
}
