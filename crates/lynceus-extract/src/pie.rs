//! Pie charts: filled wedges of one disc (or ring, a donut), each a share of the whole.
//!
//! A drawing shows shares, not the numbers behind them: a wedge's value is its angle over
//! the full turn. The disc is the union of the wedges; a wedge's angle is read from its
//! vertices on the rim (Bézier arc ends, or the points of a polyline arc), as the full turn
//! less the largest gap between them. Labels come from a legend (by fill colour), else from
//! the text placed outside the rim at the wedge's middle angle.

use crate::shapes::{Shape, shape};
use crate::{
    AxisInfo, ExtractError, Extraction, Extractor, Panel, Series, WedgeValue, assign_labels_shared,
    round_sig,
};
use lynceus_layout::{Layout, Scale, Side, Style};
use lynceus_scene::{Primitive, Scene, Seg};
use std::f64::consts::TAU;

/// "pie/wedges": filled wedges of a disc or ring.
pub struct Wedges;

impl Extractor for Wedges {
    fn name(&self) -> &'static str {
        "pie/wedges"
    }
    fn kind(&self) -> &'static str {
        "pie"
    }
    fn description(&self) -> &'static str {
        "filled wedges of a disc or ring; share = angle over the full turn; labels from a legend or next to the wedges"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        read(self, scene, layout)
    }
}

/// End points of a path's segments (no control points).
fn ends(segs: &[Seg]) -> Vec<[f64; 2]> {
    segs.iter()
        .filter_map(|s| match s {
            Seg::M(p) | Seg::L(p) => Some(*p),
            Seg::Q(q) => Some([q[2], q[3]]),
            Seg::C(c) => Some([c[4], c[5]]),
            Seg::Z => None,
        })
        .collect()
}

struct Candidate {
    z: usize,
    colour: String,
    points: Vec<[f64; 2]>,
    bbox: [f64; 4],
}

/// The angular span of points on the rim: (start, span), radians, counter-clockwise.
fn span(angles: &mut [f64]) -> Option<(f64, f64)> {
    if angles.len() < 2 {
        return None;
    }
    angles.sort_by(f64::total_cmp);
    // the largest gap between neighbours (wrapping) is where the wedge is not
    let n = angles.len();
    let (mut gap, mut at) = (angles[0] + TAU - angles[n - 1], 0);
    for i in 1..n {
        let g = angles[i] - angles[i - 1];
        if g > gap {
            (gap, at) = (g, i);
        }
    }
    Some((angles[at], TAU - gap))
}

fn angular_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(TAU);
    d.min(TAU - d)
}

fn read(e: &Wedges, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
    let inside_frame = |b: &[f64; 4]| {
        let c = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
        layout
            .frames
            .iter()
            .any(|f| c[0] > f.bbox[0] && c[0] < f.bbox[2] && c[1] > f.bbox[1] && c[1] < f.bbox[3])
    };
    // filled, coloured outlines outside any axes frame
    let cands: Vec<Candidate> = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Path {
                z,
                segs,
                bbox,
                fill: Some(f),
                ..
            } if f.color != "#ffffff" && !inside_frame(bbox) => {
                // any closed outline but a rectangle (legend boxes, backgrounds): a thin
                // wedge drawn as a polygon has only a few points
                let points = ends(segs);
                // (also unclosed: every side vertical or horizontal)
                let axis_aligned = points
                    .windows(2)
                    .all(|w| (w[0][0] - w[1][0]).abs() < 0.01 || (w[0][1] - w[1][1]).abs() < 0.01);
                let rect = matches!(shape(p), Shape::Closed { rect: true, .. })
                    || (points.len() <= 5 && axis_aligned);
                (!rect && points.len() >= 3).then(|| Candidate {
                    z: *z,
                    colour: f.color.clone(),
                    points,
                    bbox: *bbox,
                })
            }
            _ => None,
        })
        .collect();
    if cands.len() < 2 {
        return Err(ExtractError::NoData("pie/wedges: no wedges".into()));
    }
    // the centre: the vertex the wedges share (their radial edges meet there), else, for a
    // ring without it, the middle of the wedges' union
    let mut centre: Option<([f64; 2], usize)> = None;
    for a in &cands {
        for p in &a.points {
            let n = cands
                .iter()
                .filter(|b| {
                    b.points
                        .iter()
                        .any(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < 0.5)
                })
                .count();
            if n >= 2 && centre.is_none_or(|(_, m)| n > m) {
                centre = Some((*p, n));
            }
        }
    }
    let u = cands.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |m, c| {
            [
                m[0].min(c.bbox[0]),
                m[1].min(c.bbox[1]),
                m[2].max(c.bbox[2]),
                m[3].max(c.bbox[3]),
            ]
        },
    );
    let c = match centre {
        // the centre is on every wedge (two neighbours share only their common edge)
        Some((p, n)) if n == cands.len() && n >= 3 => p,
        _ => {
            let (w, h) = (u[2] - u[0], u[3] - u[1]);
            if (w - h).abs() > 0.02 * w.max(h) {
                return Err(ExtractError::NoData(
                    "pie/wedges: wedges do not form a disc".into(),
                ));
            }
            [(u[0] + u[2]) / 2.0, (u[1] + u[3]) / 2.0]
        }
    };
    // the rim: the wedges' extent across and up from the centre (a pie cut by the page edge
    // keeps the rest of its rim); ROOT draws a pie as an ellipse on a wide pad, at the data angles
    // stretched by the two radii
    let rx = (u[2] - c[0]).max(c[0] - u[0]);
    let ry = (u[3] - c[1]).max(c[1] - u[1]);
    if rx <= 0.0 || ry <= 0.0 {
        return Err(ExtractError::NoData("pie/wedges: no disc".into()));
    }
    let unit = |p: &[f64; 2]| [(p[0] - c[0]) / rx, (p[1] - c[1]) / ry];
    let mut wedges = Vec::new(); // (z, colour, start, span)
    let has_centre = matches!(centre, Some((p, _)) if p == c);
    for cand in &cands {
        let q: Vec<[f64; 2]> = cand.points.iter().map(unit).collect();
        if q.iter().any(|q| q[0].hypot(q[1]) > 1.01) {
            continue;
        }
        let angle = |q: &[f64; 2]| q[1].atan2(q[0]).rem_euclid(TAU);
        // a wedge from the centre: its radial edges leave the centre vertex towards its two
        // neighbours in the outline (their direction holds even where the page edge cuts
        // the rim off); the wedge is on the side of its other vertices
        let at_centre = |q: &[f64; 2]| q[0].hypot(q[1]) < 1e-3;
        let radial = has_centre
            .then(|| q.iter().any(at_centre))
            .filter(|on| *on)
            .and_then(|_| {
                // the outline closes on itself: neighbours wrap around (a repeated first
                // point counts once)
                let mut ring: Vec<[f64; 2]> = q.clone();
                if ring.len() > 2 && ring[0] == ring[ring.len() - 1] {
                    ring.pop();
                }
                let n = ring.len();
                let k = ring.iter().position(at_centre)?;
                let (a, b) = (ring[(k + n - 1) % n], ring[(k + 1) % n]);
                let (a1, a2) = (angle(&a), angle(&b));
                let mid = ring
                    .iter()
                    .filter(|p| !at_centre(p) && **p != a && **p != b)
                    .map(angle)
                    .next();
                let ccw = (a2 - a1).rem_euclid(TAU);
                // no other vertex (a thin wedge, or one cut down to a triangle by the page
                // edge): the narrower side
                let on_ccw = mid.map_or(ccw <= TAU / 2.0, |m| (m - a1).rem_euclid(TAU) <= ccw);
                Some(if on_ccw { (a1, ccw) } else { (a2, TAU - ccw) })
            });
        let sp = radial.or_else(|| {
            let mut rim: Vec<f64> = q
                .iter()
                .filter(|q| (q[0].hypot(q[1]) - 1.0).abs() < 0.01)
                .map(angle)
                .collect();
            span(&mut rim)
        });
        if let Some((start, sp)) = sp {
            wedges.push((cand.z, cand.colour.clone(), start, sp));
        }
    }
    let total: f64 = wedges.iter().map(|w| w.3).sum();
    if wedges.len() < 2 || (total - TAU).abs() > 0.01 * TAU {
        return Err(ExtractError::NoData(format!(
            "pie/wedges: wedges cover {:.1} of 360 degrees",
            total.to_degrees()
        )));
    }
    let styles: Vec<Style> = wedges
        .iter()
        .map(|w| Style {
            fill: Some(w.1.clone()),
            ..Style::default()
        })
        .collect();
    let mut labels = assign_labels_shared(layout, &styles);
    if labels.iter().any(Option::is_none) {
        // names outside the rim (percentages are not names), for the wedges the legend did
        // not name
        let named: Vec<String> = labels.iter().flatten().cloned().collect();
        let mut texts: Vec<(f64, usize)> = layout
            .other_texts
            .iter()
            .filter_map(|i| {
                let t = &layout.texts[*i];
                if t.value.is_some() || t.text.contains('%') || named.contains(&t.text) {
                    return None;
                }
                // the point of the name's box nearest the pie: names are aligned towards
                // it (left-aligned on the right of the pie, right-aligned on its left)
                let b = t.bbox;
                let near = [c[0].clamp(b[0], b[2]), c[1].clamp(b[1], b[3])];
                let q = unit(&near);
                (q[0].hypot(q[1]) >= 0.8).then(|| (q[1].atan2(q[0]).rem_euclid(TAU), *i))
            })
            .collect();
        let mut open: Vec<(f64, usize)> = (0..wedges.len())
            .filter(|w| labels[*w].is_none())
            .map(|w| ((wedges[w].2 + wedges[w].3 / 2.0).rem_euclid(TAU), w))
            .collect();
        texts.sort_by(|a, b| a.0.total_cmp(&b.0));
        open.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = open.len();
        if n > 0 && texts.len() == n {
            // one name per wedge: names go round the pie in the wedges' order; take the
            // rotation that puts each name nearest its wedge
            let cost = |k: usize| -> f64 {
                (0..n)
                    .map(|i| angular_distance(texts[(i + k) % n].0, open[i].0))
                    .sum()
            };
            let k = (0..n)
                .min_by(|a, b| cost(*a).total_cmp(&cost(*b)))
                .unwrap_or(0);
            for i in 0..n {
                labels[open[i].1] = Some(layout.texts[texts[(i + k) % n].1].text.clone());
            }
        } else {
            // nearest in angle, one by one
            let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
            for (ta, ti) in &texts {
                for (wa, wi) in &open {
                    pairs.push((angular_distance(*ta, *wa), *wi, *ti));
                }
            }
            pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            let mut taken = std::collections::BTreeSet::new();
            for (_, wi, ti) in pairs {
                if labels[wi].is_none() && !taken.contains(&ti) {
                    labels[wi] = Some(layout.texts[ti].text.clone());
                    taken.insert(ti);
                }
            }
        }
    }
    let values: Vec<WedgeValue> = wedges
        .iter()
        .zip(&labels)
        .enumerate()
        .map(|(i, (w, l))| WedgeValue {
            label: l.clone().unwrap_or_else(|| format!("wedge {i}")),
            value: round_sig(w.3 / total),
            colour: w.1.clone(),
        })
        .collect();
    let mut out = Extraction::new(e.kind(), e.name(), scene);
    let none = AxisInfo {
        side: Side::Bottom,
        scale: Scale::Linear,
        lim: [0.0, 1.0],
        title: None,
        name: None,
        unit: None,
        categories: vec![],
    };
    if (total - TAU).abs() > 1e-6 {
        out.notes.push(format!(
            "wedges cover {:.4} of 360 degrees; shares normalised to their sum",
            total.to_degrees()
        ));
    }
    out.panels.push(Panel {
        frame: usize::MAX,
        bbox: None,
        x: none.clone(),
        y: AxisInfo {
            side: Side::Left,
            ..none
        },
        y2: None,
        z: None,
        series: vec![Series {
            label: None,
            style: Style::default(),
            z: wedges.iter().map(|w| w.0).collect(),
            points: vec![],
            bins: vec![],
            band: vec![],
            bars: vec![],
            cells: vec![],
            wedges: values,
            pieces: vec![],
            gaps: vec![],
            y2: false,
        }],
    });
    Ok(out)
}
