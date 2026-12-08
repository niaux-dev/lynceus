//! Error bars around points: straight segments through a point's centre, with optional caps
//! at their ends. Shared by every extractor that reads points with uncertainties.

use crate::shapes::{Shape, colour, shape};
use lynceus_scene::Scene;

/// How close (points) a bar must pass to a centre, and a cap to a bar end.
pub const TOL: f64 = 0.05;

/// Error bars found for a list of points, in page coordinates.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bars {
    /// Per point: vertical bar [y_low, y_high].
    pub y: Vec<Option<[f64; 2]>>,
    /// Per point: horizontal bar [x_low, x_high].
    pub x: Vec<Option<[f64; 2]>>,
    /// z of the bars and caps used.
    pub used: Vec<usize>,
}

/// Find error bars among `zs` for points at `centres`, only of `colour` if given. A bar is
/// the longest vertical (horizontal) segment through the centre; caps are short segments
/// across a bar end.
pub fn error_bars(scene: &Scene, zs: &[usize], centres: &[[f64; 2]], want: Option<&str>) -> Bars {
    let mut vert: Vec<(usize, f64, [f64; 2])> = Vec::new(); // (z, x, [y0, y1])
    let mut horiz: Vec<(usize, f64, [f64; 2])> = Vec::new(); // (z, y, [x0, x1])
    for &z in zs {
        let p = &scene.primitives[z];
        if want.is_some_and(|c| colour(p) != Some(c)) {
            continue;
        }
        if let Shape::Segment(a, b) = shape(p) {
            if (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() > 1e-3 {
                vert.push((z, a[0], [a[1].min(b[1]), a[1].max(b[1])]));
            } else if (a[1] - b[1]).abs() < 1e-3 && (a[0] - b[0]).abs() > 1e-3 {
                horiz.push((z, a[1], [a[0].min(b[0]), a[0].max(b[0])]));
            }
        }
    }
    let mut out = Bars {
        y: vec![None; centres.len()],
        x: vec![None; centres.len()],
        used: vec![],
    };
    let mut taken_v = vec![false; vert.len()];
    let mut taken_h = vec![false; horiz.len()];
    // the longest free segment through the centre, along one direction
    let through = |segs: &[(usize, f64, [f64; 2])], taken: &[bool], across: f64, along: f64| {
        segs.iter()
            .enumerate()
            .filter(|(i, (_, c, r))| {
                !taken[*i] && (c - across).abs() < TOL && r[0] <= along + TOL && r[1] >= along - TOL
            })
            .max_by(|a, b| (a.1.2[1] - a.1.2[0]).total_cmp(&(b.1.2[1] - b.1.2[0])))
            .map(|(i, _)| i)
    };
    for (pi, c) in centres.iter().enumerate() {
        if let Some(i) = through(&vert, &taken_v, c[0], c[1]) {
            taken_v[i] = true;
            out.y[pi] = Some(vert[i].2);
        }
        if let Some(i) = through(&horiz, &taken_h, c[1], c[0]) {
            taken_h[i] = true;
            out.x[pi] = Some(horiz[i].2);
        }
    }
    // caps: horizontal segments centred on a vertical bar's end, and vice versa
    for (pi, c) in centres.iter().enumerate() {
        if let Some([y0, y1]) = out.y[pi] {
            for (i, (_, y, r)) in horiz.iter().enumerate() {
                let mid = 0.5 * (r[0] + r[1]);
                if !taken_h[i]
                    && (mid - c[0]).abs() < TOL
                    && ((y - y0).abs() < TOL || (y - y1).abs() < TOL)
                {
                    taken_h[i] = true;
                }
            }
        }
        if let Some([x0, x1]) = out.x[pi] {
            for (i, (_, x, r)) in vert.iter().enumerate() {
                let mid = 0.5 * (r[0] + r[1]);
                if !taken_v[i]
                    && (mid - c[1]).abs() < TOL
                    && ((x - x0).abs() < TOL || (x - x1).abs() < TOL)
                {
                    taken_v[i] = true;
                }
            }
        }
    }
    out.used = vert
        .iter()
        .zip(&taken_v)
        .chain(horiz.iter().zip(&taken_h))
        .filter(|(_, t)| **t)
        .map(|(s, _)| s.0)
        .collect();
    out.used.sort_unstable();
    out
}
