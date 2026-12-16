//! Binned data: reading stairs outlines and bin grids. Shared by the histogram-like
//! extractors (hist1d, stacked histograms, profiles, ratio panels, 2D histograms).
//!
//! Everything here works in page coordinates, so bins equal in log10 (log axis) are equal
//! on the page too.
//!
//! Bins need not be equal: [`stairs_grid`] keeps every drawn interval of a stairs outline as
//! a bin and splits wide ones only where the drawing as a whole is an equal-width grid (the
//! renderer merged steps); [`centres_grid`] finds bin edges from bin centres alone (points
//! without horizontal bars), equal on the page, equal in log10 with the points at the
//! arithmetic bin centres, or variable, chained from the frame edges.

use lynceus_layout::{Calibration, Scale};
use lynceus_scene::{Primitive, Seg};

/// Positions closer than this (points) are the same edge.
pub const EDGE_TOL: f64 = 1e-3;

/// Renderers simplify long paths: runs of steps that differ by less than about a tenth of
/// a pixel become one slightly slanted segment. Segments flatter than this (points of rise
/// over the run) are read as such merged steps.
pub const SLANT_TOL: f64 = 0.25;

/// A horizontal piece of a stairs outline, from (x0, y0) to (x1, y1) with x0 < x1; y0 != y1
/// only for merged (simplified) steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
}

impl Step {
    /// Drawn exactly (not merged by simplification).
    pub fn exact(&self) -> bool {
        (self.y0 - self.y1).abs() < 1e-6
    }
    fn at(&self, x: f64) -> f64 {
        self.y0 + (self.y1 - self.y0) * (x - self.x0) / (self.x1 - self.x0)
    }
}

/// All M/L vertices of a path, in drawing order, if every segment is straight.
pub fn straight_vertices(p: &Primitive) -> Option<Vec<[f64; 2]>> {
    let Primitive::Path { segs, .. } = p else {
        return None;
    };
    let mut out = Vec::with_capacity(segs.len());
    for s in segs {
        match s {
            Seg::M(v) | Seg::L(v) => out.push(*v),
            Seg::Z => {}
            Seg::Q(_) | Seg::C(_) => return None,
        }
    }
    Some(out)
}

/// A stairs outline: every segment vertical or horizontal (or a merged run of nearly flat
/// steps, see [`SLANT_TOL`]), with at least two steps. Returns its steps, else None.
pub fn stairs(vertices: &[[f64; 2]]) -> Option<Vec<Step>> {
    let mut steps = Vec::new();
    for w in vertices.windows(2) {
        let (a, b) = if w[0][0] <= w[1][0] {
            (w[0], w[1])
        } else {
            (w[1], w[0])
        };
        let (dx, dy) = (b[0] - a[0], (b[1] - a[1]).abs());
        if dx < EDGE_TOL {
            continue; // vertical
        }
        if dy > SLANT_TOL {
            return None;
        }
        let y1 = if dy < 1e-6 { a[1] } else { b[1] };
        steps.push(Step {
            x0: a[0],
            x1: b[0],
            y0: a[1],
            y1,
        });
    }
    let exact = steps.iter().filter(|s| s.exact()).count();
    (exact >= 2 && exact * 2 > steps.len()).then_some(steps)
}

/// Sorted positions with near-duplicates (closer than EDGE_TOL) merged.
pub fn unique_sorted(xs: Vec<f64>) -> Vec<f64> {
    unique_within(xs, EDGE_TOL)
}

/// Sorted positions, those closer than `tol` to the previous one dropped (renderers that
/// write coordinates with few digits place one edge a little differently in each cell).
pub fn unique_within(mut xs: Vec<f64>, tol: f64) -> Vec<f64> {
    xs.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::with_capacity(xs.len());
    for x in xs {
        if out.last().is_none_or(|l| x - l >= tol) {
            out.push(x);
        }
    }
    out
}

/// Complete a grid of equal-width bin edges: fill gaps that are whole multiples of the
/// narrowest gap and, if `span` is given, extend to its ends where they fall on the grid
/// (bins that were not drawn, e.g. empty bins on a log axis). Grids that are not equal-width
/// come back unchanged.
pub fn complete_grid(edges: &[f64], span: Option<[f64; 2]>) -> Vec<f64> {
    complete_grid_tol(edges, span, GRID_TOL)
}

/// Distance (points) within which a position lies on a bin grid, for drawn (vector) input.
pub const GRID_TOL: f64 = 0.05;

/// As [`complete_grid`], with positions within `tol` points of the grid counting as on it
/// (measured positions, raster input, are known less precisely).
pub fn complete_grid_tol(edges: &[f64], span: Option<[f64; 2]>, tol: f64) -> Vec<f64> {
    if edges.len() < 2 {
        return edges.to_vec();
    }
    let w = edges
        .windows(2)
        .map(|p| p[1] - p[0])
        .fold(f64::INFINITY, f64::min);
    let k = |d: f64| (d / w).round();
    let on_grid = |d: f64| (d / w - k(d)).abs() < 0.01 || (d - k(d) * w).abs() < tol;
    if !edges.windows(2).all(|p| on_grid(p[1] - p[0])) {
        return edges.to_vec();
    }
    let (lo, hi) = (edges[0], *edges.last().unwrap());
    let (mut a, mut b) = (lo, hi);
    if let Some([s0, s1]) = span {
        if on_grid(lo - s0) && s0 < lo {
            a = s0;
        }
        if on_grid(s1 - hi) && s1 > hi {
            b = s1;
        }
    }
    // rebuild from the known edges so their exact positions are kept
    let mut out = Vec::new();
    let n_left = k(lo - a) as usize;
    for i in (1..=n_left).rev() {
        out.push(lo - i as f64 * w);
    }
    for p in edges.windows(2) {
        let n = k(p[1] - p[0]) as usize;
        let step = (p[1] - p[0]) / n as f64;
        for j in 0..n {
            out.push(p[0] + j as f64 * step);
        }
    }
    out.push(hi);
    let n_right = k(b - hi) as usize;
    for i in 1..=n_right {
        out.push(hi + i as f64 * w);
    }
    out
}

/// Share of the informative intervals (drawn by an exact step, not on the baseline) that
/// must be one grid width wide for a stairs drawing to count as an equal-width grid.
pub const EQUAL_SHARE: f64 = 0.85;

/// Bin edges, and per bin whether its edges are guessed (an undrawn gap of unknown binning,
/// kept as one bin).
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub edges: Vec<f64>,
    pub guessed: Vec<bool>,
}

/// Bin edges of stairs drawn by `parts` (each a list of steps) with vertices at `xs`.
///
/// Every vertex is an edge. An interval between two vertices is one bin unless the stairs
/// are an equal-width grid: every interval a whole multiple of the narrowest, and at least
/// [`EQUAL_SHARE`] of the informative intervals (drawn by an exact step above `baseline`,
/// the page y of zero) exactly one width wide. Then wide intervals are bins the renderer
/// merged (equal heights, path simplification, empty bins on the baseline or not drawn on a
/// log axis) and are split, and the grid runs on to the ends of `span` where they fall on it
/// (empty bins at the frame edges). Otherwise the binning is variable: drawn intervals are
/// bins as they are, and an undrawn gap (or a stretch to the `span` ends) becomes one bin
/// whose edges are guessed.
pub fn stairs_grid(
    xs: Vec<f64>,
    parts: &[Vec<Step>],
    baseline: Option<f64>,
    span: Option<[f64; 2]>,
) -> Grid {
    stairs_grid_tol(xs, parts, baseline, span, GRID_TOL)
}

/// As [`stairs_grid`], with grid positions known to `tol` points (see [`complete_grid_tol`]).
pub fn stairs_grid_tol(
    xs: Vec<f64>,
    parts: &[Vec<Step>],
    baseline: Option<f64>,
    span: Option<[f64; 2]>,
    tol: f64,
) -> Grid {
    let e = unique_sorted(xs);
    let mid = |p: &[f64]| 0.5 * (p[0] + p[1]);
    let steps_over = |m: f64| {
        parts
            .iter()
            .flatten()
            .filter(move |s| s.x0 <= m && s.x1 >= m)
    };
    let drawn: Vec<bool> = e
        .windows(2)
        .map(|p| steps_over(mid(p)).next().is_some())
        .collect();
    // informative: some exact step over the interval lies above the baseline (filled areas
    // also have their bottom edge on it)
    let informative: Vec<f64> = e
        .windows(2)
        .map(|p| {
            let any = steps_over(mid(p))
                .any(|s| s.exact() && baseline.is_none_or(|b| (s.y0 - b).abs() > 0.5));
            if any { 1.0 } else { 0.0 }
        })
        .collect();
    interval_grid_tol(e, &drawn, &informative, span, EQUAL_SHARE, tol)
}

/// The grid decision of [`stairs_grid`] for any drawing of bins along one axis: sorted
/// distinct edge positions `e`, per interval between them whether something is drawn over
/// it and whether that drawing is informative (exact, not on the baseline).
pub fn interval_grid(
    e: Vec<f64>,
    drawn: &[bool],
    informative: &[f64],
    span: Option<[f64; 2]>,
    share: f64,
) -> Grid {
    interval_grid_tol(e, drawn, informative, span, share, GRID_TOL)
}

/// As [`interval_grid`], with grid positions known to `tol` points.
pub fn interval_grid_tol(
    e: Vec<f64>,
    drawn: &[bool],
    informative: &[f64],
    span: Option<[f64; 2]>,
    share: f64,
    tol: f64,
) -> Grid {
    if e.len() < 2 {
        return Grid {
            guessed: vec![false; e.len().saturating_sub(1)],
            edges: e,
        };
    }
    let widths: Vec<f64> = e.windows(2).map(|p| p[1] - p[0]).collect();
    let w = widths.iter().copied().fold(f64::INFINITY, f64::min);
    let on_grid = |d: f64| {
        let k = (d / w).round();
        k >= 1.0 && ((d / w - k).abs() < 0.01 || (d - k * w).abs() < tol)
    };
    let total: f64 = informative.iter().sum();
    let one: f64 = widths
        .iter()
        .zip(informative)
        .filter(|(d, _)| (**d / w - 1.0).abs() < 0.01)
        .map(|(_, k)| *k)
        .sum();
    let equal = widths.iter().all(|d| on_grid(*d)) && (total == 0.0 || one >= share * total - 1e-9);
    if equal {
        let edges = complete_grid_tol(&e, span, tol);
        return Grid {
            guessed: vec![false; edges.len() - 1],
            edges,
        };
    }
    let mut edges = Vec::with_capacity(e.len() + 2);
    let mut guessed = Vec::with_capacity(e.len() + 1);
    if let Some([s0, _]) = span
        && s0 < e[0] - EDGE_TOL
    {
        edges.push(s0);
        guessed.push(true);
    }
    for (i, p) in e.windows(2).enumerate() {
        edges.push(p[0]);
        guessed.push(!drawn[i]);
    }
    edges.push(*e.last().unwrap());
    if let Some([_, s1]) = span
        && s1 > edges.last().unwrap() + EDGE_TOL
    {
        edges.push(s1);
        guessed.push(true);
    }
    Grid { edges, guessed }
}

/// Largest distance (points) between a chained bin grid's last edge and the frame edge for
/// the chain to count as closed.
pub const CLOSE_TOL: f64 = 0.3;

/// Bin edges (page) from the page positions of bin centres `cx` (sorted), for points drawn
/// without horizontal bars, with the frame's x range `span` and the axis calibration `x`.
/// Tried in turn:
///
/// 1. contiguous bins from frame edge to frame edge: every edge follows from the one before
///    as e[i+1] = 2 x[i] - e[i] (x the data value of a centre, the arithmetic bin centre as
///    histogramming libraries draw it). Done from both frame edges; accepted if both chains
///    are consistent (each centre inside its bin) and end within [`CLOSE_TOL`] of the other
///    frame edge, and the two are averaged so rounding errors do not pile up at one end.
///    Equal and variable bins alike, without gaps;
/// 2. an equal grid on the page (centre spacings whole multiples of the narrowest): bins of
///    that width around the centres, or on a log axis the bins equal in log10 whose
///    arithmetic centres the points are, whichever lands on the frame edges (arithmetic
///    first); undrawn bins in between and up to the frame edges are filled in;
/// 3. else edges halfway between neighbouring centres, all guessed.
pub fn centres_grid(cx: &[f64], span: [f64; 2], x: &Calibration) -> Grid {
    let n = cx.len();
    let all = |edges: Vec<f64>, guessed: bool| Grid {
        guessed: vec![guessed; edges.len().saturating_sub(1)],
        edges,
    };
    if n == 0 {
        return all(vec![], false);
    }
    let equal = equal_from_centres(cx, span, x);
    if let Some((edges, true)) = &equal {
        return all(complete_grid(edges, Some(span)), false);
    }
    if let Some(edges) = chained(cx, span, x) {
        return all(edges, false);
    }
    if let Some((edges, false)) = equal {
        return all(complete_grid(&edges, Some(span)), false);
    }
    if n == 1 {
        return all(vec![span[0], span[1]], true);
    }
    let half = |i: usize| 0.5 * (cx[i] + cx[i + 1]);
    let mut edges = Vec::with_capacity(n + 1);
    edges.push(cx[0] - (half(0) - cx[0]));
    edges.extend((0..n - 1).map(half));
    edges.push(cx[n - 1] + (cx[n - 1] - half(n - 2)));
    all(edges, true)
}

/// Equal bins on the page around centres whose spacings are whole multiples of the
/// narrowest (see [`centres_grid`]): the drawn bins' edges, and whether the grid lands on
/// both frame edges.
fn equal_from_centres(cx: &[f64], span: [f64; 2], x: &Calibration) -> Option<(Vec<f64>, bool)> {
    if cx.len() < 2 {
        return None;
    }
    let w = cx
        .windows(2)
        .map(|p| p[1] - p[0])
        .fold(f64::INFINITY, f64::min);
    let k = |d: f64| (d / w).round();
    let on = |d: f64| k(d) >= 1.0 && ((d / w - k(d)).abs() < 0.01 || (d - k(d) * w).abs() < 0.05);
    if w <= EDGE_TOL || !cx.windows(2).all(|p| on(p[1] - p[0])) {
        return None;
    }
    let fits = |d: f64| d > -CLOSE_TOL && (d - k(d) * w).abs() < CLOSE_TOL;
    let lands = |e: &[f64]| fits(e[0] - span[0]) && fits(span[1] - e[e.len() - 1]);
    let mut tries: Vec<Vec<f64>> = Vec::new();
    if x.scale == Scale::Log {
        // bins of ratio r = 10^(w / slope) in data; the arithmetic centre is lo (1 + r) / 2
        let r = 10f64.powf(w / x.slope.abs());
        let shift = x.slope.abs() * ((1.0 + r) / 2.0).log10();
        tries.push(unique_sorted(
            cx.iter().flat_map(|c| [c - shift, c - shift + w]).collect(),
        ));
    }
    tries.push(unique_sorted(
        cx.iter().flat_map(|c| [c - 0.5 * w, c + 0.5 * w]).collect(),
    ));
    let landed = tries.iter().position(|t| lands(t));
    let pick = landed.unwrap_or(tries.len() - 1);
    Some((tries.swap_remove(pick), landed.is_some()))
}

/// Contiguous bins chained from both frame edges through the centres (see [`centres_grid`]),
/// in page coordinates, or None.
fn chained(cx: &[f64], span: [f64; 2], x: &Calibration) -> Option<Vec<f64>> {
    let v: Vec<f64> = cx.iter().map(|p| x.value(*p)).collect();
    let (a, b) = (x.value(span[0]), x.value(span[1]));
    let n = v.len();
    let mut left = vec![a; n + 1];
    for i in 0..n {
        left[i + 1] = 2.0 * v[i] - left[i];
    }
    let mut right = vec![b; n + 1];
    for i in (0..n).rev() {
        right[i] = 2.0 * v[i] - right[i + 1];
    }
    let ok = |e: &[f64]| {
        (0..n).all(|i| e[i] < v[i] && v[i] < e[i + 1])
            && e.iter().all(|t| x.scale == Scale::Linear || *t > 0.0)
    };
    if !ok(&left) || !ok(&right) {
        return None;
    }
    if (x.pos(left[n]) - span[1]).abs() > CLOSE_TOL || (x.pos(right[0]) - span[0]).abs() > CLOSE_TOL
    {
        return None;
    }
    // the left chain is exact at the left frame edge, the right one at the right edge
    Some(
        (0..=n)
            .map(|i| {
                let t = i as f64 / n as f64;
                x.pos((1.0 - t) * left[i] + t * right[i])
            })
            .collect(),
    )
}

/// Height of each bin [edges[i], edges[i+1]] at its middle and the step it was read from:
/// the highest exactly drawn step covering it, else the highest merged one (None where none
/// does).
pub fn heights(edges: &[f64], steps: &[Step]) -> Vec<Option<(f64, Step)>> {
    edges
        .windows(2)
        .map(|e| {
            let mid = 0.5 * (e[0] + e[1]);
            steps
                .iter()
                .filter(|s| s.x0 <= mid && s.x1 >= mid)
                .map(|s| (s.at(mid), *s))
                .reduce(|a, b| {
                    if (b.1.exact(), b.0) > (a.1.exact(), a.0) {
                        b
                    } else {
                        a
                    }
                })
        })
        .collect()
}

/// Per bin, the height and whether it is exact, from stairs drawn by several primitives (an
/// outline, a filled area), best first: the first part with a step over the bin gives it.
/// A bin is exact if a flat step at its height covers that bin alone. Drawn stairs have a
/// vertex at every bin edge, so a step over several bins (or a slanted one) means the
/// renderer merged steps and may hide a change there.
pub fn bin_heights(edges: &[f64], parts: &[Vec<Step>]) -> Vec<Option<(f64, bool)>> {
    let per_part: Vec<_> = parts.iter().map(|p| heights(edges, p)).collect();
    edges
        .windows(2)
        .enumerate()
        .map(|(i, e)| {
            parts.iter().zip(&per_part).find_map(|(p, h)| {
                h[i].map(|(y, _)| {
                    let mid = 0.5 * (e[0] + e[1]);
                    let one_bin = p.iter().any(|st| {
                        st.exact()
                            && (st.y0 - y).abs() < 1e-6
                            && st.x0 <= mid
                            && st.x1 >= mid
                            && st.x1 - st.x0 <= e[1] - e[0] + 2.0 * EDGE_TOL
                    });
                    (y, one_bin)
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_fills_gaps_and_extends() {
        let g = complete_grid(&[2.0, 3.0, 5.0], Some([0.0, 7.0]));
        assert_eq!(g, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
        // span not on the grid: no extension
        assert_eq!(complete_grid(&[2.0, 3.0], Some([0.5, 3.0])), vec![2.0, 3.0]);
        // not equal-width: unchanged
        assert_eq!(complete_grid(&[0.0, 1.0, 2.5], None), vec![0.0, 1.0, 2.5]);
    }

    fn flat(x0: f64, x1: f64, y: f64) -> Step {
        Step {
            x0,
            x1,
            y0: y,
            y1: y,
        }
    }

    #[test]
    fn stairs_grid_equal_and_variable() {
        // equal bins, one merged pair (equal heights) and an undrawn gap: split and filled
        let steps = vec![vec![
            flat(0.0, 1.0, 5.0),
            flat(1.0, 2.0, 6.0),
            flat(2.0, 3.0, 4.0),
            flat(3.0, 4.0, 7.0),
            flat(4.0, 5.0, 3.0),
            flat(5.0, 6.0, 5.0),
            flat(6.0, 8.0, 2.0),
            flat(9.0, 10.0, 1.0),
        ]];
        let xs = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 9.0, 10.0];
        let g = stairs_grid(xs, &steps, Some(0.0), Some([0.0, 11.0]));
        assert_eq!(g.edges, (0..=11).map(f64::from).collect::<Vec<_>>());
        assert!(g.guessed.iter().all(|b| !b));
        // variable bins (wide bins are multiples of the narrowest): kept as drawn
        let steps = vec![vec![
            flat(0.0, 4.0, 2.0),
            flat(4.0, 5.0, 6.0),
            flat(5.0, 6.0, 9.0),
            flat(6.0, 7.0, 7.0),
            flat(7.0, 9.0, 3.0),
            flat(10.0, 14.0, 1.0),
        ]];
        let xs = vec![0.0, 4.0, 5.0, 6.0, 7.0, 9.0, 10.0, 14.0];
        let g = stairs_grid(xs, &steps, Some(0.0), Some([0.0, 16.0]));
        assert_eq!(
            g.edges,
            vec![0.0, 4.0, 5.0, 6.0, 7.0, 9.0, 10.0, 14.0, 16.0]
        );
        assert_eq!(
            g.guessed,
            vec![false, false, false, false, false, true, false, true]
        );
    }

    #[test]
    fn centres_grid_variable_equal_log() {
        let lin = Calibration {
            scale: Scale::Linear,
            offset: 0.0,
            slope: 1.0,
            residual_pt: 0.0,
            n: 2,
        };
        // variable bins 0-4-5-6-7-9-10-14, all drawn: chained from the frame edges
        let edges = [0.0, 4.0, 5.0, 6.0, 7.0, 9.0, 10.0, 14.0];
        let cx: Vec<f64> = edges.windows(2).map(|e| 0.5 * (e[0] + e[1])).collect();
        let g = centres_grid(&cx, [0.0, 14.0], &lin);
        assert!(g.edges.iter().zip(edges).all(|(a, b)| (a - b).abs() < 1e-9));
        assert!(g.guessed.iter().all(|b| !b));
        // equal bins with an empty one: the grid fills it in
        let g = centres_grid(&[0.5, 1.5, 3.5], [0.0, 5.0], &lin);
        assert_eq!(g.edges, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        // log axis, bins equal in log10 (1-2-4-8-16), points at the arithmetic centres
        let log = Calibration {
            scale: Scale::Log,
            offset: 10.0,
            slope: 100.0,
            residual_pt: 0.0,
            n: 2,
        };
        let edges = [1.0, 2.0, 4.0, 8.0, 16.0];
        let cx: Vec<f64> = [1.5, 3.0, 12.0].iter().map(|v| log.pos(*v)).collect(); // bin 3 empty
        let g = centres_grid(&cx, [log.pos(1.0), log.pos(16.0)], &log);
        let got: Vec<f64> = g.edges.iter().map(|p| log.value(*p)).collect();
        assert_eq!(got.len(), edges.len());
        assert!(got.iter().zip(edges).all(|(a, b)| (a - b).abs() < 1e-9 * b));
    }

    #[test]
    fn stairs_and_heights() {
        let v = [
            [0.0, 0.0],
            [0.0, 2.0],
            [1.0, 2.0],
            [1.0, 3.0],
            [2.0, 3.0],
            [2.0, 0.0],
        ];
        let s = stairs(&v).unwrap();
        let e = unique_sorted(v.iter().map(|p| p[0]).collect());
        assert_eq!(e, vec![0.0, 1.0, 2.0]);
        let h: Vec<f64> = heights(&e, &s).iter().map(|h| h.unwrap().0).collect();
        assert_eq!(h, vec![2.0, 3.0]);
        assert!(stairs(&[[0.0, 0.0], [1.0, 1.0], [2.0, 1.0]]).is_none());
        // a merged, slightly slanted run is interpolated and flagged
        let v = [
            [0.0, 0.0],
            [2.0, 0.1],
            [2.0, 5.0],
            [3.0, 5.0],
            [3.0, 4.0],
            [4.0, 4.0],
        ];
        let s = stairs(&v).unwrap();
        let h = heights(&[0.0, 1.0, 2.0, 3.0, 4.0], &s);
        assert!((h[0].unwrap().0 - 0.025).abs() < 1e-12 && !h[0].unwrap().1.exact());
        assert!(h[2].unwrap().0 == 5.0 && h[2].unwrap().1.exact());
    }
}
