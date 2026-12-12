//! What a scene primitive is, geometrically. Shared by every extractor.

use lynceus_layout::marker_sig;
use lynceus_scene::{Primitive, Scene, Seg};

/// Markers are small: both sides of the bounding box below this many points.
pub const MARKER_MAX: f64 = 20.0;

/// A marker: a small closed shape, with its colour (fill, else stroke for open markers),
/// shape signature and centre.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub colour: String,
    pub sig: String,
    pub centre: [f64; 2],
    /// Drawn without fill (open marker).
    pub open: bool,
}

/// The primitive as a marker, if it is one: a small closed shape, or a small cross of two
/// strokes through a common centre ("x", "+"; always open).
pub fn marker(p: &Primitive) -> Option<Marker> {
    if let Some(m) = cross(p) {
        return Some(m);
    }
    let Shape::Closed { bbox, sig, .. } = shape(p) else {
        return None;
    };
    if bbox[2] - bbox[0] > MARKER_MAX || bbox[3] - bbox[1] > MARKER_MAX {
        return None;
    }
    let Primitive::Path { fill, stroke, .. } = p else {
        return None;
    };
    let (colour, open) = match (fill, stroke) {
        (Some(f), _) => (f.color.clone(), false),
        (None, Some(s)) => (s.paint.color.clone(), true),
        (None, None) => return None,
    };
    Some(Marker {
        colour,
        sig,
        centre: polygon_centre(p).unwrap_or_else(|| centre(bbox)),
        open,
    })
}

/// The centre of a pentagon or five-pointed star (5 or 10 corners), which is not the middle
/// of its bounding box (the top point reaches further out than the bottom corners): the
/// mean of its corners. Other markers are symmetric about their box (or, triangles, drawn
/// so).
fn polygon_centre(p: &Primitive) -> Option<[f64; 2]> {
    let Primitive::Path { segs, .. } = p else {
        return None;
    };
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for s in segs {
        match s {
            Seg::M(q) | Seg::L(q) => {
                if !pts
                    .iter()
                    .any(|r| (r[0] - q[0]).abs() < 1e-6 && (r[1] - q[1]).abs() < 1e-6)
                {
                    pts.push(*q)
                }
            }
            Seg::Z => {}
            _ => return None,
        }
    }
    if pts.len() != 5 && pts.len() != 10 {
        return None;
    }
    let n = pts.len() as f64;
    let c = [
        pts.iter().map(|q| q[0]).sum::<f64>() / n,
        pts.iter().map(|q| q[1]).sum::<f64>() / n,
    ];
    // regular: every corner on one of two circles about the mean (a star's points and its
    // inner corners); a renderer's own coarse star is drawn about its box instead
    let r: Vec<f64> = pts
        .iter()
        .map(|q| (q[0] - c[0]).hypot(q[1] - c[1]))
        .collect();
    let (lo, hi) = r
        .iter()
        .fold((f64::INFINITY, 0.0_f64), |(a, b), v| (a.min(*v), b.max(*v)));
    r.iter()
        .all(|v| (v - lo).abs() < 0.02 * hi || (v - hi).abs() < 0.02 * hi)
        .then_some(c)
}

/// A cross marker: exactly two straight strokes (M L M L) crossing at their middles.
fn cross(p: &Primitive) -> Option<Marker> {
    let Primitive::Path {
        segs,
        bbox,
        stroke: Some(s),
        ..
    } = p
    else {
        return None;
    };
    let [Seg::M(a), Seg::L(b), Seg::M(c), Seg::L(d)] = segs.as_slice() else {
        return None;
    };
    if bbox[2] - bbox[0] > MARKER_MAX || bbox[3] - bbox[1] > MARKER_MAX {
        return None;
    }
    let m1 = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
    let m2 = [0.5 * (c[0] + d[0]), 0.5 * (c[1] + d[1])];
    let len = |u: &[f64; 2], v: &[f64; 2]| (u[0] - v[0]).hypot(u[1] - v[1]);
    let tol = 1e-3 * (1.0 + len(a, b).max(len(c, d)));
    // the two strokes must not be parallel
    let cr = (b[0] - a[0]) * (d[1] - c[1]) - (b[1] - a[1]) * (d[0] - c[0]);
    if len(&m1, &m2) > tol || cr.abs() < 1e-6 {
        return None;
    }
    Some(Marker {
        colour: s.paint.color.clone(),
        sig: marker_sig(segs, *bbox),
        centre: [0.5 * (m1[0] + m2[0]), 0.5 * (m1[1] + m2[1])],
        open: true,
    })
}

/// The filled primitives among `zs` that a later one of the same outline paints over
/// entirely (renderers may clear an area in white before filling it).
pub fn hidden(scene: &Scene, zs: &[usize]) -> std::collections::BTreeSet<usize> {
    let segs = |z: usize| match &scene.primitives[z] {
        Primitive::Path {
            segs,
            fill: Some(f),
            ..
        } if f.alpha >= 1.0 => Some(segs),
        _ => None,
    };
    zs.iter()
        .copied()
        .filter(|a| {
            let Primitive::Path { segs: sa, .. } = &scene.primitives[*a] else {
                return false;
            };
            zs.iter().any(|b| b > a && segs(*b) == Some(sa))
        })
        .collect()
}

/// Stroke (else fill) colour of a primitive.
pub fn colour(p: &Primitive) -> Option<&str> {
    match p {
        Primitive::Path {
            stroke: Some(s), ..
        } => Some(&s.paint.color),
        Primitive::Path { fill: Some(f), .. } => Some(&f.color),
        _ => None,
    }
}

/// Geometric reading of one path primitive.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Open path of straight segments with at least three vertices (one list per subpath).
    Polyline(Vec<Vec<[f64; 2]>>),
    /// A single straight segment (error bars, caps, ticks, steps).
    Segment([f64; 2], [f64; 2]),
    /// A closed path: a marker, a bar, a filled area.
    Closed {
        bbox: [f64; 4],
        /// Marker signature (ops and size), comparable with legend handle styles.
        sig: String,
        /// Axis-aligned rectangle.
        rect: bool,
    },
    /// Anything else (glyphs, images, open curves).
    Other,
}

/// Shape of a primitive.
pub fn shape(p: &Primitive) -> Shape {
    let Primitive::Path { segs, bbox, .. } = p else {
        return Shape::Other;
    };
    if let [Seg::M(a), Seg::L(b)] = segs.as_slice() {
        return Shape::Segment(*a, *b);
    }
    if segs.iter().any(|s| matches!(s, Seg::Z)) {
        return Shape::Closed {
            bbox: *bbox,
            sig: marker_sig(segs, *bbox),
            rect: is_rect(segs),
        };
    }
    if segs.iter().all(|s| matches!(s, Seg::M(_) | Seg::L(_))) {
        let mut subs: Vec<Vec<[f64; 2]>> = Vec::new();
        for s in segs {
            match s {
                Seg::M(p) => subs.push(vec![*p]),
                Seg::L(p) => subs.last_mut().expect("path starts with M").push(*p),
                _ => unreachable!(),
            }
        }
        if subs.iter().map(Vec::len).sum::<usize>() >= 3 {
            return Shape::Polyline(subs);
        }
    }
    Shape::Other
}

/// Centre of a bounding box (marker position for symmetric marker paths).
pub fn centre(b: [f64; 4]) -> [f64; 2] {
    [0.5 * (b[0] + b[2]), 0.5 * (b[1] + b[3])]
}

/// M L L L (L) Z with axis-aligned edges.
fn is_rect(segs: &[Seg]) -> bool {
    let pts: Vec<[f64; 2]> = segs
        .iter()
        .filter_map(|s| match s {
            Seg::M(p) | Seg::L(p) => Some(*p),
            _ => None,
        })
        .collect();
    let ops_ok = segs
        .iter()
        .all(|s| matches!(s, Seg::M(_) | Seg::L(_) | Seg::Z))
        && matches!(segs.first(), Some(Seg::M(_)))
        && segs.iter().filter(|s| matches!(s, Seg::M(_))).count() == 1;
    let mut pts = pts;
    if pts.len() == 5 && pts[0] == pts[4] {
        pts.pop();
    }
    ops_ok
        && pts.len() == 4
        && (0..4).all(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % 4]);
            (a[0] - b[0]).abs() < 1e-6 || (a[1] - b[1]).abs() < 1e-6
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(segs: Vec<Seg>) -> Primitive {
        Primitive::Path {
            z: 0,
            clip: None,
            segs,
            bbox: [0.0, 0.0, 2.0, 2.0],
            fill: None,
            stroke: None,
            sigma: None,
        }
    }

    #[test]
    fn classifies() {
        let r = path(vec![
            Seg::M([0.0, 0.0]),
            Seg::L([2.0, 0.0]),
            Seg::L([2.0, 2.0]),
            Seg::L([0.0, 2.0]),
            Seg::Z,
        ]);
        assert!(matches!(shape(&r), Shape::Closed { rect: true, .. }));
        let d = path(vec![
            Seg::M([1.0, 0.0]),
            Seg::L([2.0, 1.0]),
            Seg::L([1.0, 2.0]),
            Seg::L([0.0, 1.0]),
            Seg::Z,
        ]);
        assert!(matches!(shape(&d), Shape::Closed { rect: false, .. }));
        let s = path(vec![Seg::M([0.0, 0.0]), Seg::L([1.0, 1.0])]);
        assert_eq!(shape(&s), Shape::Segment([0.0, 0.0], [1.0, 1.0]));
        let l = path(vec![
            Seg::M([0.0, 0.0]),
            Seg::L([1.0, 1.0]),
            Seg::L([2.0, 0.0]),
        ]);
        assert!(matches!(shape(&l), Shape::Polyline(v) if v[0].len() == 3));
    }
}
