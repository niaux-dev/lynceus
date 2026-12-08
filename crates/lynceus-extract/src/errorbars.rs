//! Error bars around points: straight segments through a point's centre, with optional caps
//! at their ends. Shared by every extractor that reads points with uncertainties.

use crate::shapes::{Shape, colour, shape};
use lynceus_scene::Scene;

/// How close (points) a bar must pass to a centre, and a cap to a bar end.
pub const TOL: f64 = 0.05;

/// Largest gap (points) between a centre and the start of a bar arm.
pub const ARM_GAP: f64 = 6.0;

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
    // or two arms on the same line, starting a little away from the centre (ROOT leaves the
    // marker free): the nearest free arm on each side, its near end within ARM_GAP
    let arms = |segs: &[(usize, f64, [f64; 2])], taken: &[bool], across: f64, along: f64| {
        let side = |below: bool| {
            segs.iter()
                .enumerate()
                .filter(|(i, (_, c, r))| {
                    let near = if below { along - r[1] } else { r[0] - along };
                    !taken[*i] && (c - across).abs() < TOL && near > -TOL && near < ARM_GAP
                })
                .min_by(|a, b| {
                    let d = |r: [f64; 2]| if below { along - r[1] } else { r[0] - along };
                    d(a.1.2).total_cmp(&d(b.1.2))
                })
                .map(|(i, _)| i)
        };
        (side(true), side(false))
    };
    for (pi, c) in centres.iter().enumerate() {
        if let Some(i) = through(&vert, &taken_v, c[0], c[1]) {
            taken_v[i] = true;
            out.y[pi] = Some(vert[i].2);
        } else if let (lo, hi) = arms(&vert, &taken_v, c[0], c[1])
            && (lo.is_some() || hi.is_some())
        {
            let mut r = [c[1], c[1]];
            for i in [lo, hi].into_iter().flatten() {
                taken_v[i] = true;
                r = [r[0].min(vert[i].2[0]), r[1].max(vert[i].2[1])];
            }
            out.y[pi] = Some(r);
        }
        if let Some(i) = through(&horiz, &taken_h, c[1], c[0]) {
            taken_h[i] = true;
            out.x[pi] = Some(horiz[i].2);
        } else if let (lo, hi) = arms(&horiz, &taken_h, c[1], c[0])
            && (lo.is_some() || hi.is_some())
        {
            let mut r = [c[0], c[0]];
            for i in [lo, hi].into_iter().flatten() {
                taken_h[i] = true;
                r = [r[0].min(horiz[i].2[0]), r[1].max(horiz[i].2[1])];
            }
            out.x[pi] = Some(r);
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

/// Does a bar end on the edge of an unclipped frame (cut there by the renderer)? Frames with
/// a clip path keep the whole bar in the drawing, so nothing is lost there.
pub fn cut_at_frame(
    frame: &lynceus_layout::Frame,
    y: Option<[f64; 2]>,
    x: Option<[f64; 2]>,
) -> bool {
    if !frame.clips.is_empty() {
        return false;
    }
    let [x0, y0, x1, y1] = frame.bbox;
    let on = |v: f64, e: f64| (v - e).abs() < TOL;
    y.is_some_and(|[a, b]| on(a, y0) || on(b, y1)) || x.is_some_and(|[a, b]| on(a, x0) || on(b, x1))
}

/// Per point: is its error bar not fully drawn? Cut at the edge of an unclipped frame (see
/// [`cut_at_frame`]), or missing in a direction where other points of the same series have
/// one, or where the plot kind always has one (`expect_y`): left out by the renderer because
/// it is shorter than the marker. Both only where the renderer cut the data itself: with a
/// clip path, the whole bar is in the drawing.
pub fn partial(frame: &lynceus_layout::Frame, bars: &Bars, expect_y: bool) -> Vec<bool> {
    let unclipped = frame.clips.is_empty();
    let any_y = unclipped && (expect_y || bars.y.iter().any(Option::is_some));
    let any_x = unclipped && bars.x.iter().any(Option::is_some);
    bars.y
        .iter()
        .zip(&bars.x)
        .map(|(y, x)| {
            cut_at_frame(frame, *y, *x) || (any_y && y.is_none()) || (any_x && x.is_none())
        })
        .collect()
}
