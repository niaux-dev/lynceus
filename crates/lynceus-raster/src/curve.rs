//! Lines (polylines through data points) read from the pixels of a frame: per coloured ink,
//! the ink's runs down each column are chained from column to column (across the gaps of a
//! dashed line or where another series is drawn over it), the chain that spans most of the
//! frame is the line, and the centres of its runs, one per column, are fitted with a polyline:
//! its vertices where the line bends, each one where the straight fits of its two segments
//! meet. Markers drawn at the vertices give the vertices themselves.

use crate::data::{Cover, background, cover, hex, inks, region};
use crate::points::{self, line_width};
use crate::{Gray, PxFrame};

/// One line read: its vertices (pixels, y down), left to right.
#[derive(Debug, Clone)]
pub struct Curve {
    /// Ink colour, "#rrggbb".
    pub colour: String,
    pub vertices: Vec<[f64; 2]>,
    /// Line width, pixels.
    pub width: f64,
    /// 1σ of the vertices [x, y], pixels.
    pub sigma: [f64; 2],
    /// The vertices are the centres of markers drawn there.
    pub markers: bool,
}

/// One run of ink down a column: rows [y0, y1] and its coverage-weighted centre.
#[derive(Debug, Clone, Copy)]
struct Run {
    y0: f64,
    y1: f64,
    c: f64,
    /// Ink summed down the run (a flat stretch: the line's width).
    m: f64,
}

/// Runs chained from column to column.
#[derive(Debug, Clone, Default)]
struct Chain {
    /// (column, run) per column it reaches.
    runs: Vec<(usize, Run)>,
}

impl Chain {
    fn x0(&self) -> usize {
        self.runs[0].0
    }
    fn x1(&self) -> usize {
        self.runs[self.runs.len() - 1].0
    }
}

/// Lines of every coloured ink in a frame that draws one.
pub fn curves(g: &Gray, f: &PxFrame) -> Vec<Curve> {
    let r = region(g, f);
    if r[2] <= r[0] + 10 || r[3] <= r[1] + 10 {
        return vec![];
    }
    let inner = [
        f.left.a1 + 1,
        f.top.a1 + 1,
        f.right.a0.saturating_sub(1),
        f.bottom.a0.saturating_sub(1),
    ];
    if inner[2] <= inner[0] + 10 || inner[3] <= inner[1] + 10 {
        return vec![];
    }
    let bg = background(g, r);
    let mut out = Vec::new();
    for ink in inks(g, r) {
        let c = cover(g, r, bg, ink);
        if let Some(cv) = read_ink(g, &c, bg, inner, [f.left.c, f.right.c], ink) {
            out.push(cv);
        }
    }
    out
}

/// `sides`: x of the frame's left and right lines (a line that reaches one ran on under it).
fn read_ink(
    g: &Gray,
    c: &Cover,
    bg: [f32; 3],
    inner: [usize; 4],
    sides: [f64; 2],
    ink: [f32; 3],
) -> Option<Curve> {
    let lw = line_width(c).max(1);
    let a = |x: usize, y: usize| -> f32 {
        if x < c.x0 || y < c.y0 || x >= c.x0 + c.w || y >= c.y0 + c.h {
            0.0
        } else {
            c.a[(y - c.y0) * c.w + (x - c.x0)]
        }
    };
    // runs down each column
    let cols: Vec<Vec<Run>> = (inner[0]..=inner[2])
        .map(|x| {
            let mut runs = Vec::new();
            let mut y = inner[1];
            while y <= inner[3] {
                if a(x, y) < 0.2 {
                    y += 1;
                    continue;
                }
                let y0 = y;
                let (mut m, mut my) = (0.0f64, 0.0f64);
                while y <= inner[3] && a(x, y) >= 0.2 {
                    let v = a(x, y) as f64;
                    m += v;
                    my += v * (y as f64 + 0.5);
                    y += 1;
                }
                runs.push(Run {
                    y0: y0 as f64,
                    y1: y as f64,
                    c: my / m,
                    m,
                });
            }
            runs
        })
        .collect();
    // the line: the path through the columns, at most one run per column, that holds the
    // most runs, a jump between the runs of neighbouring steps costing its height and each
    // column skipped (a gap of a dashed line, a stretch under another series) a little less
    // than a run gains; found by dynamic programming over the runs left to right
    let width = (inner[2] - inner[0]) as f64;
    let reach = ((0.15 * width) as usize).max(8);
    let nodes: Vec<(usize, Run)> = cols
        .iter()
        .enumerate()
        .flat_map(|(i, runs)| runs.iter().map(move |r| (inner[0] + i, *r)))
        .collect();
    if nodes.is_empty() {
        return None;
    }
    let mut line = Chain {
        runs: best_path(&nodes, reach)?,
    };
    if ((line.x1() - line.x0()) as f64) < 0.25 * width {
        return None;
    }
    // a line holds most of its ink: a cloud of points (a scatter plot) holds runs in many
    // columns that a path through it can link, but most of its ink lies off the path
    let total: f64 = nodes.iter().map(|n| n.1.m).sum();
    let on: f64 = line.runs.iter().map(|r| r.1.m).sum();
    if on < 0.5 * total {
        return None;
    }
    // a filled area (a filled histogram) stands on the floor in most columns: not a line
    let floor = inner[3] as f64 - 1.0;
    if 2 * line.runs.iter().filter(|r| r.1.y1 >= floor).count() > line.runs.len() {
        return None;
    }
    // stretches beyond the line's ends, past a gap the path does not bridge (a legend box
    // drawn over the line): the best path among the runs there, unless it is a legend's own
    // sample of the line (short, flat, with text right of it)
    loop {
        let (lo, hi) = (line.x0(), line.x1());
        let right: Vec<(usize, Run)> = nodes.iter().filter(|n| n.0 > hi + 1).copied().collect();
        let left: Vec<(usize, Run)> = nodes.iter().filter(|n| n.0 + 1 < lo).copied().collect();
        let mut grown = false;
        for side in [right, left] {
            let Some(p) = best_path(&side, reach) else {
                continue;
            };
            if p.len() < 6 || legend_sample(g, &p, width, inner[2]) {
                continue;
            }
            line.runs.extend(p);
            grown = true;
        }
        if !grown {
            break;
        }
        line.runs.sort_by_key(|r| r.0);
    }
    // markers along the line: their centres are vertices
    let mut msize = 0.0f64;
    // (the dashes of a dashed line are no markers: longer than wide, without error bars)
    let marks: Vec<[f64; 2]> = points::read_ink(g, c, bg, inner, ink)
        .filter(|s| {
            let barred = s.marks.iter().filter(|m| m.ybar.is_some()).count();
            s.size[0].max(s.size[1]) < 1.8 * s.size[0].min(s.size[1])
                || 10 * barred >= 3 * s.marks.len()
        })
        .map(|s| {
            msize = s.size[0].max(s.size[1]);
            s.marks
                .iter()
                .map(|m| m.centre)
                .filter(|m| {
                    let x = m[0].floor() as usize;
                    line.runs
                        .iter()
                        .any(|(cx, r)| *cx == x && (r.c - m[1]).abs() <= r.y1 - r.y0 + 2.0)
                })
                .collect()
        })
        .unwrap_or_default();
    // the line's width: the ink down a column, over the stretch of line in it (a line of
    // slope k puts sqrt(1 + k²) of its width into a column), away from markers
    let mut widths: Vec<f64> = line
        .runs
        .windows(3)
        .filter(|w| w[2].0 == w[0].0 + 2)
        .filter(|w| {
            let x = w[1].0 as f64 + 0.5;
            !marks.iter().any(|m| (m[0] - x).abs() <= 0.5 * msize + 1.0)
        })
        .map(|w| {
            let k = 0.5 * (w[2].1.c - w[0].1.c);
            w[1].1.m / (1.0 + k * k).sqrt()
        })
        .collect();
    widths.sort_by(f64::total_cmp);
    let lwf = widths
        .get(widths.len() / 2)
        .copied()
        .unwrap_or(lw as f64)
        .max(0.5);
    let lw = (lwf.round() as usize).max(1);
    // a line bends: most of a step chart's columns hold still, a line's move a little
    let moves = |w: &&[(usize, Run)]| {
        let d = (w[1].1.c - w[0].1.c).abs();
        w[1].0 == w[0].0 + 1 && (0.1..4.0).contains(&d)
    };
    let moving = line.runs.windows(2).filter(moves).count();
    // (a straight line of small slope moves less than a tenth of a pixel in some steps: over
    // six columns it moves, by less than a pixel in each, where a step chart's riser jumps)
    let gradual_at: Vec<bool> = line
        .runs
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let Some(j) = line.runs[i..].iter().position(|q| q.0 == r.0 + 6) else {
                return false;
            };
            let seg = &line.runs[i..=i + j];
            (seg[j].1.c - r.1.c).abs() >= 0.6
                && seg.windows(2).all(|w| (w[1].1.c - w[0].1.c).abs() < 1.0)
        })
        .collect();
    // (only for lines without markers: the round edges of markers move gradually too)
    let gradual = if marks.is_empty() {
        gradual_at.iter().filter(|g| **g).count()
    } else {
        0
    };
    if (moving.max(gradual) as f64) < 0.2 * line.runs.len() as f64 {
        return None;
    }
    // and it is drawn in most columns it spans, also away from its markers (markers joined
    // by error bars are not: the round edges of the markers move too, the bars between them
    // hold still or leave gaps)
    let cover = line.runs.len() as f64 / (line.x1() - line.x0() + 1) as f64;
    let off_marks = |x: usize| {
        let x = x as f64 + 0.5;
        !marks.iter().any(|m| (m[0] - x).abs() <= 0.5 * msize + 1.0)
    };
    let free = line.runs.iter().filter(|r| off_marks(r.0)).count();
    let moving_free = line
        .runs
        .windows(2)
        .filter(moves)
        .filter(|w| off_marks(w[0].0) && off_marks(w[1].0))
        .count();
    let gradual_free = line
        .runs
        .iter()
        .zip(&gradual_at)
        .filter(|(r, g)| **g && off_marks(r.0) && marks.is_empty())
        .count();
    if cover < 0.5
        || (cover < 0.75 && (moving_free.max(gradual_free) as f64) < 0.3 * free.max(1) as f64)
    {
        return None;
    }
    // markers joined by flat bars (a profile: each bin's horizontal error bar runs to the
    // next) hold still between the markers; a line with markers on it bends there
    if marks.len() >= 3 && (moving_free as f64) < 0.08 * free.max(1) as f64 {
        return None;
    }
    let samples: Vec<[f64; 2]> = line
        .runs
        .iter()
        .map(|(x, r)| [*x as f64 + 0.5, r.c])
        .collect();
    // a line that reaches a side of the frame ends under its line (a line drawn from limit
    // to limit, or cut by the frame)
    // (also when it stops a little short of the side: a gap of a dashed line, another
    // series drawn over it there,
    // or another series' marker over it there)
    let covered =
        |xa: usize, xb: usize| xb.saturating_sub(xa) as f64 <= (3 * lw + 3) as f64 + msize;
    let mut ends = line_end(&a, &line, lw);
    if line.x0() <= inner[0] || covered(inner[0], line.x0()) {
        ends[0] = sides[0];
    }
    if line.x1() >= inner[2] || covered(line.x1() + 1, inner[2] + 1) {
        ends[1] = sides[1];
    }
    let mut vertices = polyline(&samples, lwf, ends);
    let markers = marks.len() >= 3;
    if markers {
        // a marker is a vertex, at its centre: it takes the place of the bends found near
        // it (the marker's own blob bends the centres there); the line's ends stay
        let near = 0.5 * msize + lwf + 1.0;
        let n = vertices.len();
        let ends = [vertices[0], vertices[n - 1]];
        vertices = vertices[1..n - 1]
            .iter()
            .filter(|v| !marks.iter().any(|m| (m[0] - v[0]).abs() <= near))
            .copied()
            .collect();
        vertices.extend(marks.iter().copied());
        for e in ends {
            if !marks.iter().any(|m| (m[0] - e[0]).abs() <= near) {
                vertices.push(e);
            }
        }
        vertices.sort_by(|a, b| a[0].total_cmp(&b[0]));
        // a marker's blob, with the line's ink running into it, gives its centre only
        // roughly: the vertex is where the line's stretches on either side meet
        let half = |v: &[f64; 2]| {
            if marks.iter().any(|m| m == v) {
                0.5 * msize + 1.0
            } else {
                lwf + 1.0
            }
        };
        let n = vertices.len();
        let mut out = vertices.clone();
        let stretch = |i: usize| -> Option<(f64, f64)> {
            let (a, b) = (vertices[i], vertices[i + 1]);
            let (x0, x1) = (a[0] + half(&a), b[0] - half(&b));
            let pts: Vec<[f64; 2]> = samples
                .iter()
                .filter(|p| p[0] > x0 && p[0] < x1)
                .copied()
                .collect();
            fit(&pts)
        };
        let fits: Vec<Option<(f64, f64)>> = (0..n - 1).map(stretch).collect();
        for i in 1..n - 1 {
            let v = vertices[i];
            if !marks.contains(&v) {
                continue;
            }
            let w = half(&v);
            out[i] = match (fits[i - 1], fits[i]) {
                (Some(l), Some(r)) if (l.1 - r.1).abs() > 0.05 => {
                    let x = (r.0 - l.0) / (l.1 - r.1);
                    if (x - v[0]).abs() <= w {
                        [x, l.0 + l.1 * x]
                    } else {
                        v
                    }
                }
                (Some(l), Some(r)) => [v[0], 0.5 * (l.0 + l.1 * v[0] + r.0 + r.1 * v[0])],
                _ => v,
            };
        }
        vertices = out;
    }
    if vertices.len() < 2 {
        return None;
    }
    Some(Curve {
        colour: hex(ink),
        vertices,
        width: lwf,
        sigma: [0.3, 0.3],
        markers,
    })
}

/// The x of the line's two ends, to a fraction of a pixel: the edge of the first and last
/// columns by how much of a full column's ink they hold.
fn line_end(a: &dyn Fn(usize, usize) -> f32, line: &Chain, lw: usize) -> [f64; 2] {
    let mass = |x: usize, r: &Run| -> f64 {
        let (y0, y1) = (r.y0 as usize, r.y1 as usize);
        (y0..y1).map(|y| a(x, y) as f64).sum()
    };
    let n = line.runs.len();
    let full = |i: usize| mass(line.runs[i].0, &line.runs[i].1).max(0.1);
    let (x0, r0) = line.runs[0];
    let (x1, r1) = line.runs[n - 1];
    let k = (lw + 1).min(n - 1);
    let f0 = (mass(x0, &r0) / full(k)).min(1.0);
    let f1 = (mass(x1, &r1) / full(n - 1 - k)).min(1.0);
    [x0 as f64 + 1.0 - f0, x1 as f64 + f1]
}

/// A polyline through the column centres: Douglas-Peucker to find where the line bends,
/// then each vertex where the straight fits of its two neighbouring stretches meet (the
/// centres near a bend lie off both stretches). The ends at `ends` (x), on their stretch.
fn polyline(s: &[[f64; 2]], lw: f64, ends: [f64; 2]) -> Vec<[f64; 2]> {
    if s.len() < 2 {
        return vec![];
    }
    let tol = 0.6f64.max(0.25 * lw);
    let mut keep = vec![false; s.len()];
    keep[0] = true;
    keep[s.len() - 1] = true;
    let mut stack = vec![(0usize, s.len() - 1)];
    while let Some((i, j)) = stack.pop() {
        if j <= i + 1 {
            continue;
        }
        let (p, q) = (s[i], s[j]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let len = dx.hypot(dy).max(1e-9);
        let (mut far, mut dmax) = (i, 0.0);
        for (k, r) in s.iter().enumerate().take(j).skip(i + 1) {
            let d = ((r[0] - p[0]) * dy - (r[1] - p[1]) * dx).abs() / len;
            if d > dmax {
                dmax = d;
                far = k;
            }
        }
        if dmax > tol {
            keep[far] = true;
            stack.push((i, far));
            stack.push((far, j));
        }
    }
    let idx: Vec<usize> = (0..s.len()).filter(|i| keep[*i]).collect();
    // a straight fit per stretch, of its centres away from the bends at its ends
    let margin = lw + 1.0;
    let fits: Vec<Option<(f64, f64)>> = idx
        .windows(2)
        .map(|w| {
            let (x0, x1) = (s[w[0]][0], s[w[1]][0]);
            let pts: Vec<[f64; 2]> = s[w[0]..=w[1]]
                .iter()
                .filter(|p| p[0] > x0 + margin && p[0] < x1 - margin)
                .copied()
                .collect();
            fit(&pts)
        })
        .collect();
    let at = |f: (f64, f64), x: f64| f.0 + f.1 * x;
    let n = idx.len();
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(n);
    // the ends, on the nearest stretch that can be fitted (the first ones may be the blob
    // of a marker cut by the frame)
    let mut first = s[idx[0]];
    first[0] = ends[0];
    if let Some(f) = fits.iter().take(3).flatten().next() {
        first[1] = at(*f, first[0]);
    }
    out.push(first);
    // interior bends: a run of bends joined by stretches too short to fit (the line's ink
    // thickened there, by a marker or another series drawn over it) is one bend, where the
    // fitted stretches on either side meet
    let mut k = 1;
    while k + 1 < n {
        let mut e = k;
        let short = |i: usize| {
            let (p, q) = (s[idx[i]], s[idx[i + 1]]);
            (q[0] - p[0]).hypot(q[1] - p[1]) < 2.0 * margin + 2.0
        };
        while e + 1 < n - 1 && fits[e].is_none() && short(e) {
            e += 1;
        }
        let (l, r) = (fits[k - 1], fits[e]);
        let (lo, hi) = (s[idx[k - 1]][0], s[idx[e + 1]][0]);
        let (ca, cb) = (s[idx[k]][0], s[idx[e]][0]);
        let mut met = None;
        if let (Some(l), Some(r)) = (l, r)
            && (l.1 - r.1).abs() > 1e-6
        {
            let x = (r.0 - l.0) / (l.1 - r.1);
            if x > lo && x < hi && x >= ca - 2.0 * margin && x <= cb + 2.0 * margin {
                met = Some([x, at(l, x)]);
            }
        }
        match met {
            Some(v) => out.push(v),
            None => out.extend((k..=e).map(|i| s[idx[i]])),
        }
        k = e + 1;
    }
    let mut last = s[idx[n - 1]];
    last[0] = ends[1];
    if let Some(f) = fits.iter().rev().take(3).flatten().next() {
        last[1] = at(*f, last[0]);
    }
    out.push(last);
    out
}

/// Least-squares line y = a + b x, if there are points enough.
fn fit(p: &[[f64; 2]]) -> Option<(f64, f64)> {
    if p.len() < 3 {
        return None;
    }
    let n = p.len() as f64;
    let mx = p.iter().map(|q| q[0]).sum::<f64>() / n;
    let my = p.iter().map(|q| q[1]).sum::<f64>() / n;
    let sxx: f64 = p.iter().map(|q| (q[0] - mx).powi(2)).sum();
    if sxx <= 1e-9 {
        return None;
    }
    let sxy: f64 = p.iter().map(|q| (q[0] - mx) * (q[1] - my)).sum();
    let b = sxy / sxx;
    Some((my - b * mx, b))
}

/// The path through `nodes` (runs by column, left to right) that holds the most runs: a jump
/// between the runs of neighbouring steps costs its height, each column skipped a little less
/// than a run gains, over gaps of `reach` columns at most (dynamic programming).
fn best_path(nodes: &[(usize, Run)], reach: usize) -> Option<Vec<(usize, Run)>> {
    if nodes.is_empty() {
        return None;
    }
    let mut best = vec![-1.0f64; nodes.len()];
    let mut prev = vec![usize::MAX; nodes.len()];
    let mut start = 0usize;
    for j in 0..nodes.len() {
        let (xj, rj) = nodes[j];
        while nodes[start].0 + reach < xj {
            start += 1;
        }
        for i in start..j {
            let (xi, ri) = nodes[i];
            if xi >= xj {
                break;
            }
            let dx = (xj - xi) as f64;
            let gap = (rj.y0 - ri.y1).max(ri.y0 - rj.y1).max(0.0);
            let v = best[i] + gap + 0.7 * (dx - 1.0) - 1.0;
            if v < best[j] {
                best[j] = v;
                prev[j] = i;
            }
        }
    }
    let mut j = (0..nodes.len()).min_by(|a, b| best[*a].total_cmp(&best[*b]))?;
    let mut out = Vec::new();
    loop {
        out.push(nodes[j]);
        if prev[j] == usize::MAX {
            break;
        }
        j = prev[j];
    }
    out.reverse();
    Some(out)
}

/// A legend's sample of a line: short, flat, with dark text a little right of it (inside the
/// frame, whose right side ends at `right_edge`).
fn legend_sample(g: &Gray, p: &[(usize, Run)], width: f64, right_edge: usize) -> bool {
    let (x0, x1) = (p[0].0, p[p.len() - 1].0);
    let c = p.iter().map(|r| r.1.c).sum::<f64>() / p.len() as f64;
    let flat = p.iter().all(|r| (r.1.c - c).abs() < 1.5);
    if !flat || (x1 - x0) as f64 > 0.2 * width {
        return false;
    }
    let len = x1 - x0 + 1;
    let (ya, yb) = (
        (c - 6.0).max(0.0) as usize,
        ((c + 6.0) as usize).min(g.h - 1),
    );
    let mut dark = 0;
    for y in ya..=yb {
        for x in (x1 + 2)..(x1 + 2 + 2 * len).min(right_edge.saturating_sub(2)) {
            if g.at(x, y) > 0.5 && g.chroma(x, y) < 0.15 {
                dark += 1;
            }
        }
    }
    dark >= 6
}

/// Put the lines in drawing order, the one drawn first first: where two lines cross, the
/// pixels at the crossing show the colour of the one drawn on top (two y axes: the series of
/// the second axis is drawn over the first's). Lines that never meet keep their order.
pub fn drawing_order(g: &Gray, f: &PxFrame, cvs: &mut [Curve]) {
    let n = cvs.len();
    if n < 2 {
        return;
    }
    let dark = |c: &str| -> [f32; 3] {
        let v = |i: usize| {
            u8::from_str_radix(c.get(1 + 2 * i..3 + 2 * i).unwrap_or("00"), 16).unwrap_or(0) as f32
                / 255.0
        };
        [1.0 - v(0), 1.0 - v(1), 1.0 - v(2)]
    };
    // a pixel (darkness q) as colour c over white at some coverage: the residual
    let resid = |q: [f32; 3], c: [f32; 3]| -> f32 {
        let n2: f32 = c.iter().map(|v| v * v).sum::<f32>().max(1e-6);
        let a = ((q[0] * c[0] + q[1] * c[1] + q[2] * c[2]) / n2).clamp(0.0, 1.0);
        (0..3)
            .map(|i| (q[i] - a * c[i]).powi(2))
            .sum::<f32>()
            .sqrt()
    };
    // above[i][j]: crossing pixels where line i shows over line j
    let mut above = vec![vec![0usize; n]; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let (a, b) = (&cvs[i], &cvs[j]);
            let (ca, cb) = (dark(&a.colour), dark(&b.colour));
            let r = (a.width.min(b.width) / 2.0).max(0.5);
            // a line is there on both sides of the crossing (not a gap of its dashes, where
            // the other line would show though drawn below)
            let present = |p: [f64; 2], d: [f64; 2], c: [f32; 3], off: f64| {
                [-1.0, 1.0].iter().all(|sg| {
                    let (x, y) = (p[0] + sg * off * d[0], p[1] + sg * off * d[1]);
                    let (x, y) = (x.round(), y.round());
                    if x < 0.0 || y < 0.0 || x >= g.w as f64 || y >= g.h as f64 {
                        return false;
                    }
                    let (x, y) = (x as usize, y as usize);
                    let px = g.rgb[y * g.w + x];
                    g.at(x, y) >= 0.3 && resid([1.0 - px[0], 1.0 - px[1], 1.0 - px[2]], c) < 0.12
                })
            };
            for (p, da, db) in crossings(&a.vertices, &b.vertices) {
                if !present(p, da, ca, b.width / 2.0 + 1.5)
                    || !present(p, db, cb, a.width / 2.0 + 1.5)
                {
                    continue;
                }
                let (x0, x1) = (
                    (p[0] - r).floor().max(0.0) as usize,
                    (p[0] + r).ceil() as usize,
                );
                let (y0, y1) = (
                    (p[1] - r).floor().max(0.0) as usize,
                    (p[1] + r).ceil() as usize,
                );
                for y in y0..=y1.min(g.h - 1) {
                    for x in x0..=x1.min(g.w - 1) {
                        let (dx, dy) = (x as f64 - p[0], y as f64 - p[1]);
                        if dx * dx + dy * dy > r * r || g.at(x, y) < 0.3 {
                            continue;
                        }
                        let c = g.rgb[y * g.w + x];
                        let q = [1.0 - c[0], 1.0 - c[1], 1.0 - c[2]];
                        let (ra, rb) = (resid(q, ca), resid(q, cb));
                        if ra.min(rb) > 0.12 {
                            continue;
                        }
                        if ra + 0.05 < rb {
                            above[i][j] += 1;
                        } else if rb + 0.05 < ra {
                            above[j][i] += 1;
                        }
                    }
                }
            }
        }
    }
    // no crossing tells: the legend's order (its first entry drawn first), where every line
    // has a handle in one column of the legend
    if (0..n).all(|i| (0..n).all(|j| above[i][j] <= 2 * above[j][i] + 1)) {
        let hs: Vec<Option<[f64; 3]>> = cvs.iter().map(|c| handle(g, f, c, &resid)).collect();
        if hs.iter().all(|h| h.is_some()) {
            let hs: Vec<[f64; 3]> = hs.into_iter().flatten().collect();
            let column = hs.iter().all(|h| (h[0] - hs[0][0]).abs() <= 4.0);
            let apart = (0..n).all(|i| (0..i).all(|j| (hs[i][2] - hs[j][2]).abs() >= 4.0));
            if column && apart {
                let mut idx: Vec<usize> = (0..n).collect();
                idx.sort_by(|&i, &j| hs[i][2].total_cmp(&hs[j][2]));
                let sorted: Vec<Curve> = idx.iter().map(|&i| cvs[i].clone()).collect();
                cvs.clone_from_slice(&sorted);
                return;
            }
        }
    }
    // wins over the others: drawn later
    let wins: Vec<usize> = (0..n)
        .map(|i| {
            (0..n)
                .filter(|&j| above[i][j] > 2 * above[j][i] + 1)
                .count()
        })
        .collect();
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by_key(|&i| wins[i]);
    let sorted: Vec<Curve> = idx.iter().map(|&i| cvs[i].clone()).collect();
    cvs.clone_from_slice(&sorted);
}

/// Where two polylines cross (pixels), with the unit directions of the two there.
fn crossings(a: &[[f64; 2]], b: &[[f64; 2]]) -> Vec<([f64; 2], [f64; 2], [f64; 2])> {
    let unit = |v: [f64; 2]| {
        let n = v[0].hypot(v[1]).max(1e-9);
        [v[0] / n, v[1] / n]
    };
    let mut out = Vec::new();
    for s in a.windows(2) {
        for t in b.windows(2) {
            let (p, r) = (s[0], [s[1][0] - s[0][0], s[1][1] - s[0][1]]);
            let (q, u) = (t[0], [t[1][0] - t[0][0], t[1][1] - t[0][1]]);
            let den = r[0] * u[1] - r[1] * u[0];
            if den.abs() < 1e-9 {
                continue;
            }
            let w = [q[0] - p[0], q[1] - p[1]];
            let ta = (w[0] * u[1] - w[1] * u[0]) / den;
            let tb = (w[0] * r[1] - w[1] * r[0]) / den;
            if (0.0..=1.0).contains(&ta) && (0.0..=1.0).contains(&tb) {
                out.push(([p[0] + ta * r[0], p[1] + ta * r[1]], unit(r), unit(u)));
            }
        }
    }
    out
}

/// A line's legend handle inside the frame: the row holding most pixels of its colour away
/// from the line itself (12 or more, spread over at least 12 px); [x0, x1, row].
fn handle(
    g: &Gray,
    f: &PxFrame,
    c: &Curve,
    resid: &dyn Fn([f32; 3], [f32; 3]) -> f32,
) -> Option<[f64; 3]> {
    let v = |i: usize| {
        u8::from_str_radix(c.colour.get(1 + 2 * i..3 + 2 * i).unwrap_or("00"), 16).unwrap_or(0)
            as f32
            / 255.0
    };
    let col = [1.0 - v(0), 1.0 - v(1), 1.0 - v(2)];
    let [x0, y0, x1, y1] = f.bbox();
    let (x0, x1) = (
        x0.ceil() as usize + 2,
        (x1.floor() as usize).saturating_sub(2),
    );
    let (y0, y1) = (
        y0.ceil() as usize + 2,
        (y1.floor() as usize).saturating_sub(2),
    );
    let y_at = |x: f64| -> Option<f64> {
        let k = c
            .vertices
            .windows(2)
            .position(|w| w[0][0] <= x && x <= w[1][0])?;
        let (a, b) = (c.vertices[k], c.vertices[k + 1]);
        let t = if b[0] > a[0] {
            (x - a[0]) / (b[0] - a[0])
        } else {
            0.0
        };
        Some(a[1] + t * (b[1] - a[1]))
    };
    let mut best: Option<(usize, [f64; 3])> = None;
    for y in y0..y1.min(g.h) {
        let (mut n, mut lo, mut hi) = (0usize, usize::MAX, 0usize);
        for x in x0..x1.min(g.w) {
            if g.at(x, y) < 0.3 {
                continue;
            }
            let p = g.rgb[y * g.w + x];
            if resid([1.0 - p[0], 1.0 - p[1], 1.0 - p[2]], col) >= 0.12 {
                continue;
            }
            // away from the line (its width and a marker's half)
            if y_at(x as f64).is_some_and(|ly| (ly - y as f64).abs() < c.width + 8.0) {
                continue;
            }
            n += 1;
            lo = lo.min(x);
            hi = hi.max(x);
        }
        if n >= 12 && hi - lo >= 12 && best.is_none_or(|(b, _)| n > b) {
            best = Some((n, [lo as f64, hi as f64, y as f64]));
        }
    }
    best.map(|b| b.1)
}
