//! One-dimensional histograms, two ways of drawing them:
//!
//! - [`Stairs`]: a stairs outline (step) or a filled stairs area, or both;
//! - [`Points`]: a marker per bin with vertical error bars (√N), optionally horizontal bars
//!   of the bin width.
//!
//! Bins may be equal or not ([`crate::bins`]). Bins that are not drawn (empty bins on a log
//! axis, empty bins in points mode) are recovered from an equal bin width, up to the frame
//! edges where they fall on the grid; in a variable binning they cannot be, and an undrawn
//! stretch is one bin flagged approximate.

use crate::bins::{
    GRID_TOL, Grid, Step, bin_heights, centres_grid, complete_grid, stairs, stairs_grid_tol,
    straight_vertices, unique_sorted,
};
use crate::errorbars::{error_bars, partial};
use crate::shapes::{colour, marker};
use crate::{
    Bin, BinReadErr, ExtractError, Extraction, Extractor, Found, Mapper, Point, Read, frame_panels,
    group_by,
};
use lynceus_layout::{Frame, Layout, Scale};
use lynceus_scene::{Primitive, Scene};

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
        frame_panels(self, scene, layout, read_stairs)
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
        frame_panels(self, scene, layout, read_points)
    }
}

/// Frame x range, for completing bin grids up to the frame edges.
pub fn x_span(map: &Mapper) -> [f64; 2] {
    [map.bbox[0], map.bbox[2]]
}

/// Page y of zero on a linear y axis (where empty bins are drawn), None on a log axis.
pub fn baseline(map: &Mapper) -> Option<f64> {
    (map.y.scale == Scale::Linear).then(|| map.y.pos(0.0))
}

/// Stairs outlines and filled stairs areas of a frame, one histogram per colour.
pub fn read_stairs(scene: &Scene, frame: &Frame, map: &Mapper) -> Read {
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
            // measured geometry (raster input): the largest vertex uncertainty of the parts
            let sigma = zs
                .iter()
                .filter_map(|z| match &scene.primitives[*z] {
                    Primitive::Path { sigma, .. } => *sigma,
                    _ => None,
                })
                .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])]);
            let steps: Vec<Vec<Step>> = parts.into_iter().map(|p| p.2).collect();
            // undrawn empty bins only exist where zero cannot be drawn (log y), or, in a
            // picture (raster input), behind the frame line on its floor
            let grid = stairs_grid_tol(
                xs,
                &steps,
                baseline(map),
                (log_y || sigma.is_some()).then(|| x_span(map)),
                sigma.map_or(GRID_TOL, |s| (3.0 * s[0]).max(GRID_TOL)),
            );
            let edges = grid.edges;
            let hs = bin_heights(&edges, &steps);
            let merged: Vec<usize> = hs
                .iter()
                .enumerate()
                .filter(|(_, h)| h.is_some_and(|h| !h.1))
                .map(|(i, _)| i)
                .collect();
            let guessed: Vec<usize> = (0..grid.guessed.len()).filter(|i| grid.guessed[*i]).collect();
            if !guessed.is_empty() {
                notes.push(format!(
                    "frame {}: bins {} approximate (undrawn stretch of a variable binning)",
                    frame.id,
                    ranges(&guessed)
                ));
            }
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
                .zip(&grid.guessed)
                .map(|((e, h), g)| Bin {
                    lo: map.x_value(e[0]),
                    hi: map.x_value(e[1]),
                    value: h.map_or(0.0, |(y, _)| map.y_value(y)),
                    err: None,
                    approx: *g || h.is_some_and(|(_, exact)| !exact),
                    read_err: sigma.map(|[sx, sy]| BinReadErr {
                        lo: map.x_sigma(e[0], sx),
                        hi: map.x_sigma(e[1], sx),
                        value: h.map_or(0.0, |(y, _)| map.y_sigma(y, sy)),
                    }),
                })
                .collect();
            Found {
                z: zs,
                bins,
                ..Default::default()
            }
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
        let part = partial(frame, &bars, false);
        // bin edges from horizontal bars where drawn, else from the centres
        let grid = if bars.x.iter().all(Option::is_some) {
            let raw = bars.x.iter().flatten().flat_map(|b| [b[0], b[1]]).collect();
            let edges = complete_grid(&unique_sorted(raw), Some(x_span(map)));
            Grid {
                guessed: vec![false; edges.len().saturating_sub(1)],
                edges,
            }
        } else {
            let cx = unique_sorted(centres.iter().map(|c| c[0]).collect());
            centres_grid(&cx, x_span(map), &map.x)
        };
        let edges = grid.edges;
        let mut bins: Vec<Bin> = edges
            .windows(2)
            .zip(&grid.guessed)
            .map(|(e, g)| Bin {
                lo: map.x_value(e[0]),
                hi: map.x_value(e[1]),
                value: 0.0,
                err: None,
                approx: *g,
                read_err: None,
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
        out.push(Found {
            z: all,
            points,
            bins,
            ..Default::default()
        });
    }
    (out, vec![])
}

/// "0-3,7,9-10" from sorted indices.
pub fn ranges(ix: &[usize]) -> String {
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
