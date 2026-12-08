//! One-dimensional histograms, two ways of drawing them:
//!
//! - [`Stairs`]: a stairs outline (step) or a filled stairs area, or both;
//! - [`Points`]: a marker per bin with vertical error bars (√N), optionally horizontal bars
//!   of the bin width.
//!
//! Bins that are not drawn (empty bins on a log axis, empty bins in points mode) are
//! recovered from the equal bin width, up to the frame edges where they fall on the grid.

use crate::bins::{
    EDGE_TOL, Step, complete_grid, heights, stairs, straight_vertices, unique_sorted,
};
use crate::errorbars::{error_bars, partial};
use crate::shapes::{colour, marker};
use crate::{
    Bin, ExtractError, Extraction, Extractor, Mapper, Panel, Point, Series, assign_labels,
    group_by, series_style,
};
use lynceus_layout::{Frame, Layout, Scale};
use lynceus_scene::Scene;

/// "hist1d/stairs": step outline and/or filled stairs area per histogram.
pub struct Stairs;

/// "hist1d/points": markers at bin centres with error bars.
pub struct Points;

impl Extractor for Stairs {
    fn name(&self) -> &'static str {
        "hist1d/stairs"
    }
    fn kind(&self) -> &'static str {
        "hist1d"
    }
    fn description(&self) -> &'static str {
        "stairs outline or filled stairs area per histogram"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        run(self, scene, layout, read_stairs)
    }
}

impl Extractor for Points {
    fn name(&self) -> &'static str {
        "hist1d/points"
    }
    fn kind(&self) -> &'static str {
        "hist1d"
    }
    fn description(&self) -> &'static str {
        "a marker per bin with vertical error bars, empty bins not drawn"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        run(self, scene, layout, read_points)
    }
}

/// (series z, points, bins) found in one frame.
type Found = Vec<(Vec<usize>, Vec<Point>, Vec<Bin>)>;

/// What a reader found in one frame, and notes about it.
type Read = (Found, Vec<String>);

fn run(
    e: &dyn Extractor,
    scene: &Scene,
    layout: &Layout,
    read: fn(&Scene, &Frame, &Mapper) -> Read,
) -> Result<Extraction, ExtractError> {
    let mut out = Extraction::new(e.kind(), e.name(), scene);
    for frame in &layout.frames {
        let Some(map) = Mapper::for_frame(frame) else {
            continue;
        };
        let (found, notes) = read(scene, frame, &map);
        out.notes.extend(notes);
        if found.is_empty() {
            continue;
        }
        let used: usize = found.iter().map(|f| f.0.len()).sum();
        if frame.data.len() > used {
            out.notes.push(format!(
                "frame {}: ignored {} primitives",
                frame.id,
                frame.data.len() - used
            ));
        }
        let styles: Vec<_> = found.iter().map(|f| series_style(scene, &f.0)).collect();
        let labels = assign_labels(layout, frame.id, &styles);
        let series = found
            .into_iter()
            .zip(styles)
            .zip(labels)
            .map(|(((z, points, bins), style), label)| Series {
                label,
                style,
                z,
                points,
                bins,
            })
            .collect();
        out.panels.push(Panel {
            frame: frame.id,
            x: map.x_axis.clone(),
            y: map.y_axis.clone(),
            series,
        });
    }
    if out.panels.is_empty() {
        return Err(
            if layout.frames.iter().any(|f| Mapper::for_frame(f).is_some()) {
                ExtractError::NoData(format!("{}: nothing of this drawing found", e.name()))
            } else {
                ExtractError::NoFrame
            },
        );
    }
    Ok(out)
}

/// Frame x range, for completing bin grids up to the frame edges.
fn x_span(map: &Mapper) -> [f64; 2] {
    [map.bbox[0], map.bbox[2]]
}

fn read_stairs(scene: &Scene, frame: &Frame, map: &Mapper) -> Read {
    // stairs-shaped paths (not markers), grouped by colour
    let groups = group_by(&frame.data, |z| {
        let p = &scene.primitives[z];
        if marker(p).is_some() {
            return None;
        }
        stairs(&straight_vertices(p)?)?;
        colour(p).map(String::from)
    });
    let log_y = map.y.scale == Scale::Log;
    let mut notes = Vec::new();
    let found = groups
        .into_iter()
        .map(|(_, zs)| {
            // one stairs per primitive (outline, filled area); a primitive the renderer
            // simplified (merged nearly flat steps) is only used where no other covers a bin
            let mut parts: Vec<(bool, usize, Vec<Step>)> = Vec::new();
            let mut xs = Vec::new();
            for z in &zs {
                let v = straight_vertices(&scene.primitives[*z]).expect("checked");
                let st = stairs(&v).expect("checked");
                let simplified = st.iter().any(|s| !s.exact());
                xs.extend(v.iter().map(|p| p[0]));
                parts.push((simplified, v.len(), st));
            }
            parts.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
            // undrawn empty bins only exist where zero cannot be drawn (log y)
            let edges = complete_grid(&unique_sorted(xs), log_y.then(|| x_span(map)));
            let per_part: Vec<_> = parts.iter().map(|p| heights(&edges, &p.2)).collect();
            // A bin is exact if a flat step at its height covers that bin alone. Drawn
            // stairs have a vertex at every bin edge, so a step over several bins (or a
            // slanted one) means the renderer merged steps and may hide a change there.
            let hs: Vec<Option<(f64, bool)>> = edges
                .windows(2)
                .enumerate()
                .map(|(i, e)| {
                    parts.iter().zip(&per_part).find_map(|(p, h)| {
                        h[i].map(|(y, _)| {
                            let mid = 0.5 * (e[0] + e[1]);
                            let one_bin = p.2.iter().any(|st| {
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
                .collect();
            let merged: Vec<usize> = hs
                .iter()
                .enumerate()
                .filter(|(_, h)| h.is_some_and(|h| !h.1))
                .map(|(i, _)| i)
                .collect();
            if !merged.is_empty() {
                notes.push(format!(
                    "frame {}: bins {} approximate (steps merged over several bins by the renderer)",
                    frame.id,
                    ranges(&merged)
                ));
            }
            let bins = edges
                .windows(2)
                .zip(hs)
                .map(|(e, h)| Bin {
                    lo: map.x_value(e[0]),
                    hi: map.x_value(e[1]),
                    value: h.map_or(0.0, |(y, _)| map.y_value(y)),
                    err: None,
                    approx: h.is_some_and(|(_, exact)| !exact),
                })
                .collect();
            (zs, vec![], bins)
        })
        .collect();
    (found, notes)
}

fn read_points(scene: &Scene, frame: &Frame, map: &Mapper) -> Read {
    let groups = group_by(&frame.data, |z| {
        marker(&scene.primitives[z]).map(|m| (m.colour, m.sig))
    });
    let mut out = Vec::new();
    for ((col, _), zs) in groups {
        let centres: Vec<[f64; 2]> = zs
            .iter()
            .map(|z| marker(&scene.primitives[*z]).expect("marker").centre)
            .collect();
        let bars = error_bars(scene, &frame.data, &centres, Some(&col));
        let part = partial(frame, &bars);
        // bin edges from horizontal bars where drawn, else around the centres
        let raw: Vec<f64> = if bars.x.iter().all(Option::is_some) {
            bars.x.iter().flatten().flat_map(|b| [b[0], b[1]]).collect()
        } else {
            let cx = unique_sorted(centres.iter().map(|c| c[0]).collect());
            let Some(w) = cx.windows(2).map(|p| p[1] - p[0]).reduce(f64::min) else {
                continue;
            };
            cx.iter().flat_map(|c| [c - 0.5 * w, c + 0.5 * w]).collect()
        };
        let edges = complete_grid(&unique_sorted(raw), Some(x_span(map)));
        let mut bins: Vec<Bin> = edges
            .windows(2)
            .map(|e| Bin {
                lo: map.x_value(e[0]),
                hi: map.x_value(e[1]),
                value: 0.0,
                err: None,
                approx: false,
            })
            .collect();
        let mut points = Vec::new();
        for (i, c) in centres.iter().enumerate() {
            let mut p = Point::new(map.data(*c));
            p.yerr = bars.y[i].map(|[a, b]| map.y_err(*c, a, b));
            p.xerr = bars.x[i].map(|[a, b]| map.x_err(*c, a, b));
            p.err_partial = part[i];
            if let Some(k) = edges.windows(2).position(|e| e[0] < c[0] && c[0] < e[1]) {
                bins[k].value = p.y;
                bins[k].err = p.yerr;
            }
            points.push(p);
        }
        let mut all = zs.clone();
        all.extend(&bars.used);
        all.sort_unstable();
        out.push((all, points, bins));
    }
    (out, vec![])
}

/// "0-3,7,9-10" from sorted indices.
fn ranges(ix: &[usize]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < ix.len() {
        let mut j = i;
        while j + 1 < ix.len() && ix[j + 1] == ix[j] + 1 {
            j += 1;
        }
        parts.push(if j > i {
            format!("{}-{}", ix[i], ix[j])
        } else {
            ix[i].to_string()
        });
        i = j + 1;
    }
    parts.join(",")
}
