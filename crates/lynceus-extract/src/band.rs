//! Bands: central curves with a shaded band around them (an uncertainty band, a model
//! range), optionally with data points with error bars on top.
//!
//! A band is a filled polygon running along its upper edge and back along its lower edge
//! (or the other way round), with vertices at the curve's x positions; its lower and upper
//! edge at each x are the lowest and highest vertex there. Each band is paired with the
//! stroked polyline inside it (its central curve), preferring the curve of its own colour:
//! hatched bands have a pattern, not a colour. Markers are read with their error bars.

use crate::bins::{EDGE_TOL, straight_vertices, unique_sorted};
use crate::line::vertices;
use crate::markers::{ErrorBars, read_markers};
use crate::shapes::{MARKER_MAX, Shape, hidden, shape};
use crate::{
    BandPoint, ExtractError, Extraction, Extractor, Found, Mapper, Point, Read, frame_panels,
    group_by,
};
use lynceus_layout::{Frame, Layout, Style};
use lynceus_scene::{Primitive, Scene};

/// "band/fill": filled band polygons around stroked central curves, markers optional.
pub struct Fill;

impl Extractor for Fill {
    fn name(&self) -> &'static str {
        "band/fill"
    }
    fn kind(&self) -> &'static str {
        "band"
    }
    fn description(&self) -> &'static str {
        "filled (or hatched) band polygons around stroked central curves, optional markers with error bars"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let x = frame_panels(self, scene, layout, read)?;
        if !x
            .panels
            .iter()
            .any(|p| p.series.iter().any(|s| !s.band.is_empty()))
        {
            return Err(ExtractError::NoData(
                "band/fill: no band in any frame".into(),
            ));
        }
        Ok(x)
    }
}

/// A band polygon: its primitives and its lower and upper edge per x (page coordinates).
struct Area {
    z: Vec<usize>,
    fill: String,
    edges: Vec<[f64; 3]>,
    /// 1σ position uncertainty (raster input), 0 for vector input.
    sig: f64,
}

/// A central curve: its primitives, stroke colour and dash, and vertices.
struct Curve {
    z: Vec<usize>,
    colour: String,
    dash: Vec<f64>,
    width: f64,
    pts: Vec<[f64; 2]>,
    sig: f64,
}

/// Lower and upper edge of a polygon at each of its x positions.
fn envelope(v: &[[f64; 2]]) -> Vec<[f64; 3]> {
    let xs = unique_sorted(v.iter().map(|p| p[0]).collect());
    xs.iter()
        .map(|x| {
            let ys = v
                .iter()
                .filter(|p| (p[0] - x).abs() < EDGE_TOL)
                .map(|p| p[1]);
            let (lo, hi) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                (a.min(y), b.max(y))
            });
            [*x, lo, hi]
        })
        .collect()
}

/// How well `c` fits as the central curve of `a`: None if a vertex leaves the band or lies
/// at an x the band does not have; else (other colour, mean distance from the middle in
/// band widths), smaller is better.
fn fit(a: &Area, c: &Curve) -> Option<(bool, f64)> {
    // vector input: vertices at the band's x positions; raster input: the band interpolated
    // between its vertices, within the reading uncertainty
    let sig = a.sig.max(c.sig);
    let tol = 0.05 + 3.0 * sig;
    let mut off = 0.0;
    // raster input: a fifth of the vertices may leave the band (where a legend hides both)
    let mut left = 0usize;
    let allowed = if sig > 0.0 { c.pts.len() / 5 } else { 0 };
    for p in &c.pts {
        let e = match a.edges.iter().find(|e| (e[0] - p[0]).abs() < 0.05) {
            Some(e) => *e,
            None if sig > 0.0 => {
                let i = a.edges.partition_point(|e| e[0] < p[0]);
                if i == 0 || i == a.edges.len() {
                    let e = a.edges[if i == 0 { 0 } else { a.edges.len() - 1 }];
                    if (e[0] - p[0]).abs() > tol {
                        return None;
                    }
                    e
                } else {
                    let (l, r) = (a.edges[i - 1], a.edges[i]);
                    let f = (p[0] - l[0]) / (r[0] - l[0]);
                    [p[0], l[1] + f * (r[1] - l[1]), l[2] + f * (r[2] - l[2])]
                }
            }
            None => return None,
        };
        if p[1] < e[1] - tol || p[1] > e[2] + tol {
            left += 1;
            if left > allowed {
                return None;
            }
            continue;
        }
        let w = (e[2] - e[1]).max(1e-6);
        off += (p[1] - 0.5 * (e[1] + e[2])).abs() / w;
    }
    Some((a.fill != c.colour, off / c.pts.len().max(1) as f64))
}

fn read(scene: &Scene, frame: &Frame, map: &Mapper) -> Read {
    let prim = |z: usize| &scene.primitives[z];
    // filled polygons wider than a marker, without the ones an identical later one hides
    let filled: Vec<usize> = frame
        .data
        .iter()
        .copied()
        .filter(|z| match prim(*z) {
            Primitive::Path {
                fill: Some(_),
                bbox,
                ..
            } => bbox[2] - bbox[0] > MARKER_MAX && straight_vertices(prim(*z)).is_some(),
            _ => false,
        })
        .collect();
    let gone = hidden(scene, &filled);
    let mut areas: Vec<Area> = filled
        .iter()
        .filter(|z| !gone.contains(z))
        .map(|z| {
            let Primitive::Path {
                fill: Some(f),
                sigma,
                ..
            } = prim(*z)
            else {
                unreachable!()
            };
            Area {
                z: vec![*z],
                fill: f.color.clone(),
                edges: envelope(&straight_vertices(prim(*z)).expect("checked")),
                sig: sigma.map_or(0.0, |s| s[0].max(s[1])),
            }
        })
        .collect();
    for g in &gone {
        let v = straight_vertices(prim(*g));
        if let Some(a) = areas
            .iter_mut()
            .find(|a| straight_vertices(prim(a.z[0])) == v)
        {
            a.z.push(*g);
        }
    }
    // stroked, unfilled polylines (one curve may be drawn in several pieces)
    let lines = group_by(&frame.data, |z| match prim(z) {
        Primitive::Path {
            stroke: Some(s),
            fill: None,
            ..
        } if matches!(shape(prim(z)), Shape::Polyline(_)) => Some((
            s.paint.color.clone(),
            s.dash
                .iter()
                .map(|d| (d * 1000.0).round() as i64)
                .collect::<Vec<_>>(),
            (s.width * 1000.0).round() as i64,
        )),
        _ => None,
    });
    let curves: Vec<Curve> = lines
        .into_iter()
        .map(|((colour, _, _), zs)| {
            let Primitive::Path {
                stroke: Some(s),
                sigma,
                ..
            } = prim(zs[0])
            else {
                unreachable!()
            };
            let mut pts: Vec<[f64; 2]> = zs
                .iter()
                .flat_map(|z| vertices(prim(*z)).expect("polyline"))
                .collect();
            pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
            pts.dedup_by(|a, b| (a[0] - b[0]).abs() < EDGE_TOL && (a[1] - b[1]).abs() < EDGE_TOL);
            Curve {
                z: zs,
                colour,
                dash: s.dash.clone(),
                width: s.width,
                pts,
                sig: sigma.map_or(0.0, |s| s[0].max(s[1])),
            }
        })
        .collect();
    // pair bands with curves, best fits first
    let mut pairs: Vec<((bool, f64), usize, usize)> = Vec::new();
    for (ai, a) in areas.iter().enumerate() {
        for (ci, c) in curves.iter().enumerate() {
            if let Some(f) = fit(a, c) {
                pairs.push((f, ai, ci));
            }
        }
    }
    pairs.sort_by(|a, b| {
        a.0.0
            .cmp(&b.0.0)
            .then(a.0.1.total_cmp(&b.0.1))
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    let mut curve_of = vec![None; areas.len()];
    let mut taken = vec![false; curves.len()];
    for (_, ai, ci) in pairs {
        if curve_of[ai].is_none() && !taken[ci] {
            curve_of[ai] = Some(ci);
            taken[ci] = true;
        }
    }
    let mut found = Vec::new();
    let mut used: Vec<usize> = Vec::new();
    for (ai, a) in areas.iter_mut().enumerate() {
        let band = a
            .edges
            .iter()
            .map(|e| BandPoint {
                x: map.x_value(e[0]),
                lo: map.y_value(e[1]),
                hi: map.y_value(e[2]),
            })
            .collect();
        let mut z = std::mem::take(&mut a.z);
        let mut style = Style {
            fill: Some(a.fill.clone()),
            ..Default::default()
        };
        let mut points = vec![];
        if let Some(ci) = curve_of[ai] {
            let c = &curves[ci];
            z.extend(&c.z);
            points = c.pts.iter().map(|p| Point::new(map.data(*p))).collect();
            style.stroke = Some(c.colour.clone());
            style.stroke_width = Some(c.width);
            style.dash = c.dash.clone();
        }
        z.sort_unstable();
        used.extend(&z);
        found.push(Found {
            z,
            points,
            band,
            style: Some(style),
            ..Default::default()
        });
    }
    // curves without a band
    for (ci, c) in curves.iter().enumerate() {
        if !taken[ci] {
            used.extend(&c.z);
            found.push(Found {
                z: c.z.clone(),
                points: c.pts.iter().map(|p| Point::new(map.data(*p))).collect(),
                ..Default::default()
            });
        }
    }
    // data points on top
    let rest: Vec<usize> = frame
        .data
        .iter()
        .copied()
        .filter(|z| !used.contains(z))
        .collect();
    found.extend(read_markers(scene, frame, map, &rest, ErrorBars::Read));
    if !found.iter().any(|f| !f.band.is_empty()) {
        return (vec![], vec![]);
    }
    (found, vec![])
}
