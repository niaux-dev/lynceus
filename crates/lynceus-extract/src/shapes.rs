//! What a scene primitive is, geometrically. Shared by every extractor.

use lynceus_layout::marker_sig;
use lynceus_scene::{Primitive, Seg};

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
