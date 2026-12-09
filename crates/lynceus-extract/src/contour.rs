//! Contour plots: the lines where a function of x and y takes given levels (confidence
//! regions of a likelihood), drawn as lines or as filled regions between the levels, with a
//! best-fit marker.
//!
//! A drawing shows the levels' lines, not the function behind them: each level is a series
//! of separate lines (`pieces`, closed loops or open where the frame or an inline label
//! cuts them). Levels are told apart by their line style (dash pattern; drawn lines) or by
//! the fill of the region they bound (filled regions), and ordered from the innermost level
//! outwards (nested regions: a higher level encloses a lower one). Labels come from the
//! legend, by style, else in legend order.
//!
//! Filled regions come in two forms: an outline stroked over each filled region (the line
//! is the stroke), or regions between two levels filled without outline, whose boundary is
//! the line of the outer level plus, as a hole, the line of the inner one. There each
//! level's line is the part of its region's boundary the next inner region does not share,
//! and not on the frame edge.

use crate::shapes::{MARKER_MAX, marker};
use crate::{
    ExtractError, Extraction, Extractor, Found, Mapper, Point, Read, frame_panels, series_style,
};
use lynceus_layout::{Frame, Layout, Style};
use lynceus_scene::{Primitive, Scene, Seg};
use std::collections::HashSet;

/// "contour/lines": the lines of each level, drawn or as edges of filled regions.
pub struct Lines;

impl Extractor for Lines {
    fn name(&self) -> &'static str {
        "contour/lines"
    }
    fn kind(&self) -> &'static str {
        "contour"
    }
    fn description(&self) -> &'static str {
        "lines of each contour level (stroked, or edges of filled regions), innermost level first, one series per level; markers (best fit) as points"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let x = frame_panels(self, scene, layout, |s, f, m| read(s, layout, f, m))?;
        if !x
            .panels
            .iter()
            .any(|p| p.series.iter().any(|s| !s.pieces.is_empty()))
        {
            return Err(ExtractError::NoData(
                "contour/lines: no contour lines".into(),
            ));
        }
        Ok(x)
    }
}

/// Subpaths of a path, as end points (no control points).
fn subpaths(segs: &[Seg]) -> Vec<Vec<[f64; 2]>> {
    let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
    for s in segs {
        match s {
            Seg::M(p) => out.push(vec![*p]),
            Seg::L(p) => {
                if let Some(l) = out.last_mut() {
                    l.push(*p)
                }
            }
            Seg::Q(q) => {
                if let Some(l) = out.last_mut() {
                    l.push([q[2], q[3]])
                }
            }
            Seg::C(c) => {
                if let Some(l) = out.last_mut() {
                    l.push([c[4], c[5]])
                }
            }
            Seg::Z => {
                if let Some(l) = out.last_mut()
                    && l.len() > 1
                    && l[0] != l[l.len() - 1]
                {
                    l.push(l[0])
                }
            }
        }
    }
    // a line of no length (a renderer's contour through a single point) shows nothing
    out.retain(|s| {
        s.len() >= 2
            && s.iter()
                .any(|p| (p[0] - s[0][0]).abs() > 1e-3 || (p[1] - s[0][1]).abs() > 1e-3)
    });
    out
}

fn npoints(segs: &[Seg]) -> usize {
    segs.iter().filter(|s| !matches!(s, Seg::Z)).count()
}

fn area(b: [f64; 4]) -> f64 {
    (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0)
}

fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn inside(b: [f64; 4], outer: [f64; 4]) -> bool {
    b[0] >= outer[0] - 0.5
        && b[1] >= outer[1] - 0.5
        && b[2] <= outer[2] + 0.5
        && b[3] <= outer[3] + 0.5
}

/// Key of a page point, to a hundredth of a point.
fn key(p: [f64; 2]) -> (i64, i64) {
    ((p[0] * 100.0).round() as i64, (p[1] * 100.0).round() as i64)
}

/// Runs of consecutive points of `sub` that `keep`, each with the point on either side of
/// it that is `edge` (a line that runs into the frame edge ends there); a closed subpath's
/// run through its start is one run.
fn runs(
    sub: &[[f64; 2]],
    keep: impl Fn([f64; 2]) -> bool,
    edge: impl Fn([f64; 2]) -> bool,
) -> Vec<Vec<[f64; 2]>> {
    let closed = sub.len() > 2 && sub[0] == sub[sub.len() - 1];
    let pts = if closed { &sub[..sub.len() - 1] } else { sub };
    let n = pts.len();
    let kept: Vec<bool> = pts.iter().map(|p| keep(*p)).collect();
    let neighbour = |i: usize, j: Option<usize>| j.is_some_and(|j| kept[j]) && edge(pts[i]);
    let flags: Vec<bool> = (0..n)
        .map(|i| {
            let prev = if i > 0 {
                Some(i - 1)
            } else {
                closed.then_some(n - 1)
            };
            let next = if i + 1 < n {
                Some(i + 1)
            } else {
                closed.then_some(0)
            };
            kept[i] || neighbour(i, prev) || neighbour(i, next)
        })
        .collect();
    if closed && flags.iter().all(|f| *f) {
        return vec![sub.to_vec()];
    }
    let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut cur: Vec<[f64; 2]> = Vec::new();
    for (p, f) in pts.iter().zip(&flags) {
        if *f {
            cur.push(*p);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        // a closed outline: the run at its end goes on into the run at its start
        if closed && flags[0] && !out.is_empty() {
            let mut first = out.remove(0);
            cur.append(&mut first);
            out.insert(0, cur);
        } else {
            out.push(cur);
        }
    }
    out.retain(|r| r.len() >= 2);
    out
}

/// One level as drawn: z of its primitives, its lines in page coordinates, extent.
struct Level {
    z: Vec<usize>,
    pieces: Vec<Vec<[f64; 2]>>,
    bbox: [f64; 4],
    style: Option<Style>,
}

/// Labels written on the lines (inline contour labels): a text inside the frame where a
/// level's line stops on both sides of it. Gives (level, text, page box of the gap: the text
/// and the two line ends).
fn inline_labels(
    layout: &Layout,
    frame: &Frame,
    levels: &[Level],
) -> Vec<(usize, String, [f64; 4])> {
    let fb = frame.bbox;
    let mut out = Vec::new();
    for &t in &layout.other_texts {
        let run = &layout.texts[t];
        let c = [
            0.5 * (run.bbox[0] + run.bbox[2]),
            0.5 * (run.bbox[1] + run.bbox[3]),
        ];
        if c[0] <= fb[0] || c[0] >= fb[2] || c[1] <= fb[1] || c[1] >= fb[3] {
            continue;
        }
        // the gap is a little longer than the text, more so where the line curves (the
        // renderer measures it along the line, e.g. on a log axis)
        let reach =
            0.5 * (run.bbox[2] - run.bbox[0]).hypot(run.bbox[3] - run.bbox[1]) + 2.0 * run.size;
        // the level with two open line ends either side of the text: the pair whose middle
        // is nearest the text's middle, among pairs whose joining segment passes the text
        // (a label cut out of a steep stretch of a log axis can leave a gap several times
        // the text's length)
        let seg_dist = |a: &[f64; 2], b: &[f64; 2]| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 {
                (((c[0] - a[0]) * dx + (c[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (a[0] + t * dx - c[0]).hypot(a[1] + t * dy - c[1])
        };
        let mut best: Option<(f64, usize, [f64; 2], [f64; 2])> = None;
        for (i, l) in levels.iter().enumerate() {
            let ends: Vec<[f64; 2]> = l
                .pieces
                .iter()
                .filter(|p| p.len() >= 2 && p[0] != p[p.len() - 1])
                .flat_map(|p| [p[0], p[p.len() - 1]])
                .filter(|e| (e[0] - c[0]).hypot(e[1] - c[1]) < 5.0 * reach)
                .collect();
            for (j, a) in ends.iter().enumerate() {
                for b in &ends[j + 1..] {
                    let near = (a[0] - c[0]).hypot(a[1] - c[1]) < reach
                        && (b[0] - c[0]).hypot(b[1] - c[1]) < reach;
                    if !near && seg_dist(a, b) >= 0.5 * reach {
                        continue;
                    }
                    let d = (0.5 * (a[0] + b[0]) - c[0]).hypot(0.5 * (a[1] + b[1]) - c[1]);
                    if best.is_none_or(|q| d < q.0) {
                        best = Some((d, i, *a, *b));
                    }
                }
            }
        }
        if let Some((_, i, a, b)) = best {
            let r = run.bbox;
            out.push((
                i,
                run.text.clone(),
                [
                    r[0].min(a[0]).min(b[0]),
                    r[1].min(a[1]).min(b[1]),
                    r[2].max(a[0]).max(b[0]),
                    r[3].max(a[1]).max(b[1]),
                ],
            ));
        }
    }
    out
}

fn read(scene: &Scene, layout: &Layout, frame: &Frame, map: &Mapper) -> Read {
    let prim = |z: usize| &scene.primitives[z];
    // legend handles drawn inside the frame (a legend box's sides may be separate strokes)
    let handles: Vec<[f64; 4]> = layout
        .legends
        .iter()
        .filter(|l| l.frame.is_none_or(|f| f == frame.id))
        .flat_map(|l| &l.entries)
        .filter_map(|e| {
            e.handle
                .iter()
                .filter_map(|z| match prim(*z) {
                    Primitive::Path { bbox, .. } => Some(*bbox),
                    _ => None,
                })
                .reduce(union)
        })
        .collect();
    let data: Vec<usize> = frame
        .data
        .iter()
        .copied()
        .filter(|z| match prim(*z) {
            Primitive::Path { bbox, .. } => !handles.iter().any(|h| inside(*bbox, *h)),
            _ => false,
        })
        .collect();
    // the contour colour: that of the largest outline (stroke, else fill)
    let colour_of = |z: usize| match prim(z) {
        Primitive::Path {
            stroke: Some(s), ..
        } => Some(s.paint.color.clone()),
        Primitive::Path { fill: Some(f), .. } => Some(f.color.clone()),
        _ => None,
    };
    let bbox_of = |z: usize| match prim(z) {
        Primitive::Path { bbox, .. } => *bbox,
        _ => [0.0; 4],
    };
    let Some(colour) = data
        .iter()
        .copied()
        .max_by(|a, b| area(bbox_of(*a)).total_cmp(&area(bbox_of(*b))))
        .and_then(colour_of)
    else {
        return (vec![], vec![]);
    };
    // markers: small shapes in another colour, or with few points (a small contour loop has many)
    let is_marker = |z: usize| {
        let Primitive::Path { segs, bbox, .. } = prim(z) else {
            return false;
        };
        // (not a point: a renderer's contour through a single point is drawn as one)
        (bbox[2] - bbox[0]).max(bbox[3] - bbox[1]) > 0.5
            && marker(prim(z)).is_some_and(|m| m.colour != colour || npoints(segs) <= 14)
    };
    let mut strokes: Vec<usize> = vec![];
    let mut fills: Vec<usize> = vec![];
    let mut markers: Vec<usize> = vec![];
    for &z in &data {
        if is_marker(z) {
            markers.push(z);
            continue;
        }
        if colour_of(z).as_deref() != Some(colour.as_str()) {
            continue;
        }
        match prim(z) {
            Primitive::Path {
                stroke: Some(_), ..
            } => strokes.push(z),
            Primitive::Path {
                fill: Some(_),
                stroke: None,
                bbox,
                segs,
                ..
            } if npoints(segs) > 4
                || bbox[2] - bbox[0] > MARKER_MAX
                || bbox[3] - bbox[1] > MARKER_MAX =>
            {
                fills.push(z)
            }
            _ => {}
        }
    }
    let alpha = |z: usize| match prim(z) {
        Primitive::Path { fill: Some(f), .. } => (f.alpha * 1000.0).round() as i64,
        _ => -1,
    };
    let mut levels: Vec<Level> = Vec::new();
    let mut add = |key: &mut Vec<(Vec<i64>, usize)>,
                   k: Vec<i64>,
                   z: Vec<usize>,
                   pieces: Vec<Vec<[f64; 2]>>| {
        let bbox = z
            .iter()
            .map(|z| bbox_of(*z))
            .reduce(union)
            .unwrap_or([0.0; 4]);
        match key.iter().find(|(kk, _)| *kk == k) {
            Some((_, i)) => {
                let l: &mut Level = &mut levels[*i];
                l.z.extend(z);
                l.pieces.extend(pieces);
                l.bbox = union(l.bbox, bbox);
            }
            None => {
                key.push((k, levels.len()));
                levels.push(Level {
                    z,
                    pieces,
                    bbox,
                    style: None,
                });
            }
        }
    };
    let mut keys: Vec<(Vec<i64>, usize)> = Vec::new();
    let mut used_fills: HashSet<usize> = HashSet::new();
    if !strokes.is_empty() {
        // drawn lines (an outline over a filled region belongs with the fill drawn just
        // before it, of the same extent: the fill's opacity tells the levels apart)
        for &z in &strokes {
            let Primitive::Path {
                segs,
                stroke: Some(s),
                bbox,
                ..
            } = prim(z)
            else {
                continue;
            };
            let under = fills
                .iter()
                .copied()
                .filter(|f| *f < z && !used_fills.contains(f))
                .filter(|f| {
                    let b = bbox_of(*f);
                    (0..4).all(|i| (b[i] - bbox[i]).abs() < 0.5)
                })
                .max();
            let mut k: Vec<i64> = s.dash.iter().map(|d| (d * 100.0).round() as i64).collect();
            k.push(-((s.width * 100.0).round() as i64));
            let mut zs = vec![z];
            if alpha(z) >= 0 {
                // filled and outlined in one
                k.push(alpha(z));
            } else if let Some(f) = under {
                used_fills.insert(f);
                k.push(alpha(f));
                zs.push(f);
            }
            add(&mut keys, k, zs, subpaths(segs));
        }
    } else {
        // regions between levels, filled without outline: one region per opacity
        let mut regions: Vec<(i64, Vec<usize>)> = Vec::new();
        for &z in &fills {
            let a = alpha(z);
            match regions.iter_mut().find(|r| r.0 == a) {
                Some(r) => r.1.push(z),
                None => regions.push((a, vec![z])),
            }
        }
        let extent = |zs: &[usize]| {
            zs.iter()
                .map(|z| bbox_of(*z))
                .reduce(union)
                .unwrap_or([0.0; 4])
        };
        regions.sort_by(|a, b| area(extent(&a.1)).total_cmp(&area(extent(&b.1))));
        let fb = frame.bbox;
        let on_edge = |p: [f64; 2]| {
            (p[0] - fb[0]).abs() < 0.1
                || (p[0] - fb[2]).abs() < 0.1
                || (p[1] - fb[1]).abs() < 0.1
                || (p[1] - fb[3]).abs() < 0.1
        };
        let mut inner: HashSet<(i64, i64)> = HashSet::new();
        for (i, (_, zs)) in regions.iter().enumerate() {
            let subs: Vec<Vec<[f64; 2]>> = zs
                .iter()
                .flat_map(|z| match prim(*z) {
                    Primitive::Path { segs, .. } => subpaths(segs),
                    _ => vec![],
                })
                .collect();
            let pieces: Vec<Vec<[f64; 2]>> = subs
                .iter()
                .flat_map(|s| runs(s, |p| !on_edge(p) && !inner.contains(&key(p)), on_edge))
                .collect();
            inner = subs.iter().flatten().map(|p| key(*p)).collect();
            add(&mut keys, vec![i as i64], zs.clone(), pieces);
        }
    }
    levels.retain(|l| !l.pieces.is_empty());
    // innermost level first
    levels.sort_by(|a, b| area(a.bbox).total_cmp(&area(b.bbox)));
    for l in &mut levels {
        let st = series_style(scene, &l.z);
        l.style = Some(st);
    }
    let inline = inline_labels(layout, frame, &levels);
    let mut found: Vec<Found> = levels
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            let mine: Vec<&(usize, String, [f64; 4])> =
                inline.iter().filter(|t| t.0 == i).collect();
            Found {
                z: l.z,
                pieces: l
                    .pieces
                    .iter()
                    .map(|p| p.iter().map(|q| map.data(*q)).collect())
                    .collect(),
                gaps: mine
                    .iter()
                    .map(|t| {
                        let (a, b) = (map.data([t.2[0], t.2[1]]), map.data([t.2[2], t.2[3]]));
                        [
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[0].max(b[0]),
                            a[1].max(b[1]),
                        ]
                    })
                    .collect(),
                label: mine.first().map(|t| t.1.clone()),
                style: l.style,
                ..Found::default()
            }
        })
        .collect();
    let mut notes = vec![];
    if found.is_empty() {
        notes.push(format!("frame {}: no contour lines", frame.id));
        return (vec![], notes);
    }
    // markers (the best fit): one series per colour and shape
    let mut groups: Vec<((String, String), Vec<usize>)> = Vec::new();
    for &z in &markers {
        let m = marker(prim(z)).expect("marker");
        let k = (m.colour, m.sig);
        match groups.iter_mut().find(|g| g.0 == k) {
            Some(g) => g.1.push(z),
            None => groups.push((k, vec![z])),
        }
    }
    for (_, zs) in groups {
        found.push(Found {
            points: zs
                .iter()
                .map(|z| Point::new(map.data(marker(prim(*z)).expect("marker").centre)))
                .collect(),
            z: zs,
            ..Found::default()
        });
    }
    (found, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_keep_edge_ends_and_join_through_the_start() {
        // a closed outline: points 0..5, back to 0; 2 is not kept, 3 is on the edge
        let sub = [
            [0.0, 0.0],
            [1.0, 0.0],
            [2.0, 0.0],
            [3.0, 0.0],
            [4.0, 0.0],
            [5.0, 0.0],
            [0.0, 0.0],
        ];
        let r = runs(&sub, |p| p[0] != 2.0 && p[0] != 3.0, |p| p[0] == 3.0);
        // 3 joins the run after it as its edge end; the run through the start is one
        assert_eq!(
            r,
            vec![vec![
                [3.0, 0.0],
                [4.0, 0.0],
                [5.0, 0.0],
                [0.0, 0.0],
                [1.0, 0.0]
            ]]
        );
        // all kept: the closed outline as it is
        assert_eq!(runs(&sub, |_| true, |_| false), vec![sub.to_vec()]);
    }

    #[test]
    fn subpaths_drop_lines_of_no_length() {
        let segs = [
            Seg::M([1.0, 1.0]),
            Seg::L([1.0, 1.0]),
            Seg::Z,
            Seg::M([0.0, 0.0]),
            Seg::L([2.0, 0.0]),
        ];
        assert_eq!(subpaths(&segs), vec![vec![[0.0, 0.0], [2.0, 0.0]]]);
    }
}
