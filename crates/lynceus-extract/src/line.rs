//! Line plots: one polyline per series through the data points, optionally with markers
//! at the vertices; series drawn with markers only are read from the marker centres.

use crate::shapes::{Shape, centre, shape};
use crate::{
    ExtractError, Extraction, Extractor, Mapper, Panel, Point, Series, assign_labels, group_by,
    series_style,
};
use lynceus_layout::Layout;
use lynceus_scene::{Primitive, Scene};

/// Markers are small: both sides below this many points.
pub const MARKER_MAX: f64 = 20.0;

/// "line/polyline": stroked polylines (any dash), markers at vertices.
pub struct Polyline;

impl Extractor for Polyline {
    fn name(&self) -> &'static str {
        "line/polyline"
    }
    fn kind(&self) -> &'static str {
        "line"
    }
    fn description(&self) -> &'static str {
        "one stroked polyline per series, markers at the vertices optional"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let mut out = Extraction::new(self.kind(), self.name(), scene);
        for frame in &layout.frames {
            let Some(map) = Mapper::for_frame(frame) else {
                continue;
            };
            let (series, ignored) = read_frame(scene, layout, frame.id, &frame.data, &map);
            if ignored > 0 {
                out.notes
                    .push(format!("frame {}: ignored {ignored} primitives", frame.id));
            }
            if !series.is_empty() {
                out.panels.push(Panel {
                    frame: frame.id,
                    x: map.x_axis.clone(),
                    y: map.y_axis.clone(),
                    series,
                });
            }
        }
        if out.panels.is_empty() {
            return Err(
                if layout.frames.iter().any(|f| Mapper::for_frame(f).is_some()) {
                    ExtractError::NoData("no polylines or markers in any frame".into())
                } else {
                    ExtractError::NoFrame
                },
            );
        }
        Ok(out)
    }
}

/// Line style key: stroke colour, width, dash.
type LineKey = (String, i64, Vec<i64>);
/// Marker key: colour and shape signature.
type MarkerKey = (String, String);

fn q(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}

/// Vertices of a line-ish primitive.
fn vertices(p: &Primitive) -> Option<Vec<[f64; 2]>> {
    match shape(p) {
        Shape::Polyline(subs) => Some(subs.concat()),
        Shape::Segment(a, b) => Some(vec![a, b]),
        _ => None,
    }
}

fn read_frame(
    scene: &Scene,
    layout: &Layout,
    frame: usize,
    data: &[usize],
    map: &Mapper,
) -> (Vec<Series>, usize) {
    let prim = |z: usize| &scene.primitives[z];
    let line_key = |z: usize| -> Option<LineKey> {
        let Primitive::Path {
            stroke: Some(s),
            fill: None,
            ..
        } = prim(z)
        else {
            return None;
        };
        vertices(prim(z))?;
        Some((
            s.paint.color.clone(),
            q(s.width),
            s.dash.iter().map(|d| q(*d)).collect(),
        ))
    };
    let marker_key = |z: usize| -> Option<MarkerKey> {
        let Shape::Closed { bbox, sig, .. } = shape(prim(z)) else {
            return None;
        };
        if bbox[2] - bbox[0] > MARKER_MAX || bbox[3] - bbox[1] > MARKER_MAX {
            return None;
        }
        let Primitive::Path { fill, stroke, .. } = prim(z) else {
            return None;
        };
        let c = fill
            .as_ref()
            .map(|f| f.color.clone())
            .or_else(|| stroke.as_ref().map(|s| s.paint.color.clone()))?;
        Some((c, sig))
    };
    let lines = group_by(data, line_key);
    let markers = group_by(data, marker_key);
    let used: usize = lines.iter().map(|g| g.1.len()).sum::<usize>()
        + markers.iter().map(|g| g.1.len()).sum::<usize>();

    let centres = |zs: &[usize]| -> Vec<[f64; 2]> {
        zs.iter()
            .map(|z| match shape(prim(*z)) {
                Shape::Closed { bbox, .. } => centre(bbox),
                _ => unreachable!("marker groups hold closed shapes"),
            })
            .collect()
    };

    // (first z, z list, page points)
    let mut found: Vec<(usize, Vec<usize>, Vec<[f64; 2]>)> = Vec::new();
    let mut marker_used = vec![false; markers.len()];
    for ((colour, _, _), zs) in &lines {
        let pts: Vec<[f64; 2]> = zs
            .iter()
            .flat_map(|z| vertices(prim(*z)).unwrap())
            .collect();
        let mut all = zs.clone();
        for (mi, ((mc, _), mzs)) in markers.iter().enumerate() {
            if marker_used[mi] || mc != colour {
                continue;
            }
            let on_line = centres(mzs).iter().all(|c| {
                pts.iter()
                    .any(|p| (p[0] - c[0]).abs() < 0.05 && (p[1] - c[1]).abs() < 0.05)
            });
            if on_line {
                marker_used[mi] = true;
                all.extend(mzs);
            }
        }
        all.sort_unstable();
        found.push((zs[0], all, pts));
    }
    for (mi, (_, mzs)) in markers.iter().enumerate() {
        if !marker_used[mi] {
            found.push((mzs[0], mzs.clone(), centres(mzs)));
        }
    }
    found.sort_by_key(|f| f.0);

    let styles: Vec<_> = found.iter().map(|f| series_style(scene, &f.1)).collect();
    let labels = assign_labels(layout, frame, &styles);
    let series = found
        .into_iter()
        .zip(styles)
        .zip(labels)
        .map(|(((_, z, pts), style), label)| Series {
            label,
            style,
            z,
            points: pts.into_iter().map(|p| Point::new(map.data(p))).collect(),
        })
        .collect();
    (series, data.len() - used)
}
