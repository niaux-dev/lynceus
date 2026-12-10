//! Line plots: one polyline per series through the data points, optionally with markers
//! at the vertices; series drawn with markers only are read from the marker centres.

use crate::shapes::{Shape, marker, shape};
use crate::{
    ExtractError, Extraction, Extractor, Mapper, Panel, Point, Series, assign_labels, group_by,
    series_style,
};
use lynceus_layout::{Layout, Style};
use lynceus_scene::{Primitive, Scene};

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
            let Some(map) = Mapper::for_frame_in(layout, frame) else {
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
                    bbox: Some(frame.bbox),
                    x: map.x_axis.clone(),
                    y: map.y_axis.clone(),
                    y2: None,
                    z: None,
                    series,
                });
            }
        }
        if out.panels.is_empty() {
            return Err(
                if layout
                    .frames
                    .iter()
                    .any(|f| Mapper::for_frame_in(layout, f).is_some())
                {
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
pub fn vertices(p: &Primitive) -> Option<Vec<[f64; 2]>> {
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
    let (found, ignored) = find_lines(scene, layout, frame, data);
    let series = found
        .into_iter()
        .map(|l| Series {
            label: l.label,
            style: l.style,
            z: l.z,
            points: l
                .page
                .into_iter()
                .map(|p| Point::new(map.data(p)))
                .collect(),
            bins: vec![],
            band: vec![],
            bars: vec![],
            cells: vec![],
            wedges: vec![],
            pieces: vec![],
            gaps: vec![],
            y2: false,
        })
        .collect();
    (series, ignored)
}

/// One line series as drawn, before its points are mapped to data.
pub struct PageLine {
    pub z: Vec<usize>,
    /// Vertices (or marker centres) in page coordinates.
    pub page: Vec<[f64; 2]>,
    pub style: Style,
    pub label: Option<String>,
}

/// The line series among `data` (polylines with the markers on them, or markers alone), in
/// drawing order, labelled from the legend; and how many primitives were left over.
pub fn find_lines(
    scene: &Scene,
    layout: &Layout,
    frame: usize,
    data: &[usize],
) -> (Vec<PageLine>, usize) {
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
    let marker_key = |z: usize| -> Option<MarkerKey> { marker(prim(z)).map(|m| (m.colour, m.sig)) };
    let lines = group_by(data, line_key);
    let markers = group_by(data, marker_key);
    let used: usize = lines.iter().map(|g| g.1.len()).sum::<usize>()
        + markers.iter().map(|g| g.1.len()).sum::<usize>();

    let centres = |zs: &[usize]| -> Vec<[f64; 2]> {
        zs.iter()
            .map(|z| marker(prim(*z)).expect("marker group").centre)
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
    let lines = found
        .into_iter()
        .zip(styles)
        .zip(labels)
        .map(|(((_, z, page), style), label)| PageLine {
            z,
            page,
            style,
            label,
        })
        .collect();
    (lines, data.len() - used)
}
