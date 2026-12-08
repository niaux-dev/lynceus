//! Binned data: reading stairs outlines and completing equal-width bin grids. Shared by the
//! histogram-like extractors (hist1d, stacked histograms, profiles, ratio panels).
//!
//! Everything here works in page coordinates, so bins equal in log10 (log axis) are equal
//! on the page too.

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
pub fn unique_sorted(mut xs: Vec<f64>) -> Vec<f64> {
    xs.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::with_capacity(xs.len());
    for x in xs {
        if out.last().is_none_or(|l| x - l >= EDGE_TOL) {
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
    if edges.len() < 2 {
        return edges.to_vec();
    }
    let w = edges
        .windows(2)
        .map(|p| p[1] - p[0])
        .fold(f64::INFINITY, f64::min);
    let k = |d: f64| (d / w).round();
    let on_grid = |d: f64| (d / w - k(d)).abs() < 0.01 || (d - k(d) * w).abs() < 0.05;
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
