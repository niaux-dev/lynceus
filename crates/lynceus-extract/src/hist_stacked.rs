//! Stacked histograms: components drawn as filled stairs on top of each other, bottom
//! component first in the stack.
//!
//! Renderers draw a stack in two ways, both read here: each component as the band between
//! its base and its top (matplotlib `stairs(baseline=...)`), or each cumulative sum as an
//! area from zero, the largest first so the smaller ones lie on top (ROOT `THStack`). Either
//! way the upper outline of each colour is a cumulative sum; sorted from low to high, the
//! differences of consecutive outlines are the components' own counts.

use crate::bins::{GRID_TOL, Step, bin_heights, stairs, stairs_grid_tol, straight_vertices};
use crate::hist1d::{baseline, ranges, x_span};
use crate::shapes::hidden;
use crate::{
    Bin, BinReadErr, ExtractError, Extraction, Extractor, Found, Mapper, Read, frame_panels,
    group_by, round_sig,
};
use lynceus_layout::{Frame, Layout, Scale, Style};
use lynceus_scene::{Primitive, Scene};

/// "hist_stacked/stairs": filled stairs areas, one colour per component.
pub struct Stairs;

impl Extractor for Stairs {
    fn name(&self) -> &'static str {
        "hist_stacked/stairs"
    }
    fn kind(&self) -> &'static str {
        "hist_stacked"
    }
    fn description(&self) -> &'static str {
        "filled stairs areas stacked on each other, one colour per component (bands or cumulative areas)"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let x = frame_panels(self, scene, layout, read)?;
        if x.panels.iter().all(|p| p.series.len() < 2) {
            return Err(ExtractError::NoData(
                "hist_stacked/stairs: fewer than two stacked components".into(),
            ));
        }
        Ok(x)
    }
}

/// One colour: its fill colour, primitives, and top per bin (page y, exact).
type Outline = (String, Vec<usize>, Vec<Option<(f64, bool)>>);

fn read(scene: &Scene, frame: &Frame, map: &Mapper) -> Read {
    let prim = |z: usize| &scene.primitives[z];
    let is_stairs = |z: usize| {
        straight_vertices(prim(z))
            .and_then(|v| stairs(&v))
            .is_some()
    };
    let filled = |z: usize| matches!(prim(z), Primitive::Path { fill: Some(_), .. });
    // filled stairs areas, without the ones an identical later area hides (renderers may
    // clear an area before painting it)
    let areas: Vec<usize> = frame
        .data
        .iter()
        .copied()
        .filter(|z| filled(*z) && is_stairs(*z))
        .collect();
    // read from a raster: the areas carry their reading uncertainty (page points)
    let sigma = areas
        .iter()
        .filter_map(|z| match prim(*z) {
            Primitive::Path { sigma, .. } => *sigma,
            _ => None,
        })
        .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])]);
    // a component too small to see has the same outline as the one below it: keep both
    let gone = if sigma.is_some() {
        Default::default()
    } else {
        hidden(scene, &areas)
    };
    let groups = group_by(&areas, |z| {
        if gone.contains(&z) {
            return None;
        }
        match prim(z) {
            Primitive::Path { fill: Some(f), .. } => Some(f.color.clone()),
            _ => None,
        }
    });
    if groups.len() < 2 {
        return (vec![], vec![]);
    }
    let log_y = map.y.scale == Scale::Log;
    let xs: Vec<f64> = groups
        .iter()
        .flat_map(|(_, zs)| zs.iter())
        .flat_map(|z| straight_vertices(prim(*z)).expect("checked"))
        .map(|p| p[0])
        .collect();
    let parts_of = |zs: &[usize]| -> Vec<Vec<Step>> {
        zs.iter()
            .map(|z| stairs(&straight_vertices(prim(*z)).expect("checked")).expect("checked"))
            .collect()
    };
    let all_parts: Vec<Vec<Step>> = groups.iter().flat_map(|(_, zs)| parts_of(zs)).collect();
    // equal or variable bins, from all components' outlines together
    let grid = stairs_grid_tol(
        xs,
        &all_parts,
        baseline(map),
        (log_y || sigma.is_some()).then(|| x_span(map)),
        sigma.map_or(GRID_TOL, |s| (3.0 * s[0]).max(GRID_TOL)),
    );
    let edges = grid.edges;
    // per colour: the top of its areas in each bin (page y), and whether it is exact
    let mut tops: Vec<Outline> = groups
        .into_iter()
        .map(|(colour, zs)| {
            let h = bin_heights(&edges, &parts_of(&zs));
            (colour, zs, h)
        })
        .collect();
    // cumulative outlines from low to high
    let total = |h: &[Option<(f64, bool)>]| h.iter().flatten().map(|t| t.0).sum::<f64>();
    tops.sort_by(|a, b| total(&a.2).total_cmp(&total(&b.2)));
    // outlines of the same colour (strokes) belong to the component they trace
    let stroked: Vec<usize> = frame
        .data
        .iter()
        .copied()
        .filter(|z| !areas.contains(z) && is_stairs(*z))
        .collect();
    let mut notes = Vec::new();
    let mut below = vec![0.0; edges.len().saturating_sub(1)];
    let mut found = Vec::new();
    for (colour, own, h) in tops {
        let mut zs = own.clone();
        let mut approx = Vec::new();
        let bins: Vec<Bin> = edges
            .windows(2)
            .enumerate()
            .map(|(i, e)| {
                let top = h[i].map_or(below[i], |(y, _)| map.y_value(y));
                let exact = h[i].is_none_or(|(_, ex)| ex) && !grid.guessed[i];
                if !exact {
                    approx.push(i);
                }
                let value = round_sig(top - below[i]);
                // a value between two boundaries, each read to σ
                let read_err = sigma.map(|[sx, sy]| BinReadErr {
                    lo: map.x_sigma(e[0], sx),
                    hi: map.x_sigma(e[1], sx),
                    value: h[i].map_or(0.0, |(y, _)| map.y_sigma(y, sy * std::f64::consts::SQRT_2)),
                });
                below[i] = top;
                Bin {
                    lo: map.x_value(e[0]),
                    hi: map.x_value(e[1]),
                    value,
                    err: None,
                    approx: !exact,
                    read_err,
                }
            })
            .collect();
        if !approx.is_empty() {
            notes.push(format!(
                "frame {}: bins {} approximate (steps merged over several bins by the renderer)",
                frame.id,
                ranges(&approx)
            ));
        }
        zs.extend(
            gone.iter()
                .filter(|g| same_geometry_as_any(scene, **g, &own)),
        );
        zs.extend(
            stroked
                .iter()
                .filter(|s| same_geometry_as_any(scene, **s, &own)),
        );
        zs.sort_unstable();
        zs.dedup();
        // a component is its fill colour (outlines are often black for all)
        let style = Style {
            fill: Some(colour),
            ..Default::default()
        };
        found.push(Found {
            z: zs,
            bins,
            style: Some(style),
            ..Default::default()
        });
    }
    (found, notes)
}

/// Does primitive `z` have the same outline as one of `zs`?
fn same_geometry_as_any(scene: &Scene, z: usize, zs: &[usize]) -> bool {
    let v = straight_vertices(&scene.primitives[z]);
    zs.iter()
        .any(|o| *o != z && v.is_some() && straight_vertices(&scene.primitives[*o]) == v)
}
