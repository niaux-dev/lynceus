//! 2D histograms: a grid of filled cells whose colour gives the bin content through a colour
//! bar.
//!
//! Cells are the filled rectangles in the frame. Their edges give the bins, along each axis
//! equal or variable ([`crate::bins::interval_grid`]): an equal-width grid is completed over
//! the frame (empty bins are often not drawn); in a variable binning an undrawn stretch is
//! one bin whose cells are flagged approximate; each drawn cell's
//! colour gives its value through the colour bar next to the frame ([`crate::colours`]).
//! Bins without a drawn cell are empty (0). Values are as exact as the colour levels allow:
//! each cell carries the interval of its level.

use crate::bins::{interval_grid, unique_within};
use crate::colours::colour_bar_for;
use crate::shapes::{Shape, shape};
use crate::{
    Cell, ExtractError, Extraction, Extractor, Found, Mapper, Read, frame_panels, round_sig,
};
use lynceus_layout::{Frame, Layout, Style};
use lynceus_scene::{Primitive, Scene};

/// "hist2d/cells": filled rectangles on a grid, coloured through a colour bar.
pub struct Cells;

impl Extractor for Cells {
    fn name(&self) -> &'static str {
        "hist2d/cells"
    }
    fn kind(&self) -> &'static str {
        "hist2d"
    }
    fn description(&self) -> &'static str {
        "filled rectangles on a grid (equal or variable bins), value from the fill colour through the colour bar; undrawn bins are empty"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let mut x = frame_panels(self, scene, layout, |s, f, m| read(s, layout, f, m))?;
        for p in &mut x.panels {
            let frame = layout.frames.iter().find(|f| f.id == p.frame);
            p.z = frame
                .and_then(|f| colour_bar_for(layout, f))
                .map(|zm| zm.axis);
        }
        x.panels
            .retain(|p| p.series.iter().any(|s| !s.cells.is_empty()));
        if x.panels.is_empty() {
            return Err(ExtractError::NoData("hist2d/cells: no cells".into()));
        }
        Ok(x)
    }
}

/// Index of `v` in sorted `edges` (within half a point).
fn index(edges: &[f64], v: f64) -> Option<usize> {
    let i = edges.partition_point(|e| *e < v - 0.5);
    (i < edges.len() && (edges[i] - v).abs() < 0.5).then_some(i)
}

fn read(scene: &Scene, layout: &Layout, frame: &Frame, map: &Mapper) -> Read {
    let Some(zmap) = colour_bar_for(layout, frame) else {
        return (vec![], vec![]);
    };
    let fb = frame.bbox;
    let covers_frame = |b: &[f64; 4]| {
        b[0] <= fb[0] + 0.5 && b[1] <= fb[1] + 0.5 && b[2] >= fb[2] - 0.5 && b[3] >= fb[3] - 0.5
    };
    // (z, bbox, value) of every filled rectangle whose colour is a level of the colour bar
    let mut rects = Vec::new();
    let mut odd = 0;
    for z in &frame.data {
        let p = &scene.primitives[*z];
        let (
            Primitive::Path { fill: Some(f), .. },
            Shape::Closed {
                bbox, rect: true, ..
            },
        ) = (p, shape(p))
        else {
            continue;
        };
        if covers_frame(&bbox) {
            continue;
        }
        match zmap.value(&f.color) {
            Some(v) => rects.push((*z, bbox, v)),
            None => odd += 1,
        }
    }
    if rects.is_empty() {
        return (vec![], vec![]);
    }
    let mut notes = vec![];
    if odd > 0 {
        notes.push(format!(
            "frame {}: {odd} rectangles with colours not on the colour bar",
            frame.id
        ));
    }
    let edges = |lo: usize, hi: usize| {
        let e = unique_within(rects.iter().flat_map(|r| [r.1[lo], r.1[hi]]).collect(), 0.1);
        let over: Vec<bool> = e
            .windows(2)
            .map(|p| {
                let m = 0.5 * (p[0] + p[1]);
                rects.iter().any(|r| r.1[lo] <= m && r.1[hi] >= m)
            })
            .collect();
        // cells spanning exactly one interval: renderers draw one rectangle per bin
        let exact: Vec<f64> = e
            .windows(2)
            .map(|p| {
                rects
                    .iter()
                    .filter(|r| (r.1[lo] - p[0]).abs() < 0.05 && (r.1[hi] - p[1]).abs() < 0.05)
                    .count() as f64
            })
            .collect();
        interval_grid(e, &over, &exact, Some([fb[lo], fb[hi]]), 1.0)
    };
    let (gx, gy) = (edges(0, 2), edges(1, 3));
    let (xe, ye) = (gx.edges, gy.edges);
    let (nx, ny) = (xe.len() - 1, ye.len() - 1);
    let mut grid: Vec<Option<crate::colours::ZValue>> = vec![None; nx * ny];
    let mut misplaced = 0;
    for (_, b, v) in &rects {
        match (
            index(&xe, b[0]),
            index(&xe, b[2]),
            index(&ye, b[1]),
            index(&ye, b[3]),
        ) {
            (Some(i0), Some(i1), Some(j0), Some(j1)) if i1 > i0 && j1 > j0 => {
                for i in i0..i1 {
                    for j in j0..j1 {
                        grid[i * ny + j] = Some(*v);
                    }
                }
            }
            _ => misplaced += 1,
        }
    }
    if misplaced > 0 {
        notes.push(format!(
            "frame {}: {misplaced} cells off the bin grid",
            frame.id
        ));
    }
    let xv: Vec<f64> = xe.iter().map(|p| map.x_value(*p)).collect();
    let yv: Vec<f64> = ye.iter().map(|p| round_sig(map.y.value(*p))).collect();
    let mut cells = Vec::with_capacity(nx * ny);
    for i in 0..nx {
        for j in 0..ny {
            let (z, z_range, empty, approx) = match grid[i * ny + j] {
                Some(v) => (
                    round_sig(v.z),
                    [round_sig(v.range[0]), round_sig(v.range[1])],
                    false,
                    v.approx,
                ),
                None => (0.0, [0.0, 0.0], true, gx.guessed[i] || gy.guessed[j]),
            };
            cells.push(Cell {
                x_lo: xv[i].min(xv[i + 1]),
                x_hi: xv[i].max(xv[i + 1]),
                y_lo: yv[j].min(yv[j + 1]),
                y_hi: yv[j].max(yv[j + 1]),
                z,
                z_range,
                empty,
                approx,
            });
        }
    }
    (
        vec![Found {
            z: rects.iter().map(|r| r.0).collect(),
            cells,
            style: Some(Style::default()),
            ..Default::default()
        }],
        notes,
    )
}
