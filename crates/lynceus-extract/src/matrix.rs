//! Matrices (correlation, confusion, migration): a grid of cells over two categorical axes,
//! each cell with its value printed in it, usually also coloured through a colour scale.
//!
//! The printed number is the value: exact to the printed digits, whatever the renderer drew
//! the cells with (an image, rectangles). A cell without a printed number takes the value of
//! its colour through the colour bar ([`crate::colours`]), if there is one, flagged approx.

use crate::colours::colour_bar_for;
use crate::shapes::{Shape, shape};
use crate::{Cell, ExtractError, Extraction, Extractor, Found, Mapper, Read, frame_panels};
use lynceus_layout::{Frame, Layout, Style};
use lynceus_scene::{Primitive, Scene};

/// "matrix/text": a value printed in every cell of a grid over two categorical axes.
pub struct Text;

impl Extractor for Text {
    fn name(&self) -> &'static str {
        "matrix/text"
    }
    fn kind(&self) -> &'static str {
        "matrix"
    }
    fn description(&self) -> &'static str {
        "values printed in the cells of a grid over two categorical axes (else the cell colour through the colour bar)"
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
            return Err(ExtractError::NoData("matrix/text: no cells".into()));
        }
        Ok(x)
    }
}

/// Number of decimals printed in a number.
pub fn decimals(text: &str) -> usize {
    text.split_once('.').map_or(0, |(_, f)| {
        f.chars().take_while(char::is_ascii_digit).count()
    })
}

fn read(scene: &Scene, layout: &Layout, frame: &Frame, map: &Mapper) -> Read {
    let (nx, ny) = (map.x_axis.categories.len(), map.y_axis.categories.len());
    if nx < 2 || ny < 2 {
        return (vec![], vec![]);
    }
    // cell centres on the page: category i at value i
    let cx: Vec<f64> = (0..nx).map(|i| map.x.pos(i as f64)).collect();
    let cy: Vec<f64> = (0..ny).map(|j| map.y.pos(j as f64)).collect();
    let (hx, hy) = (
        0.5 * (cx[nx - 1] - cx[0]).abs() / (nx - 1) as f64,
        0.5 * (cy[ny - 1] - cy[0]).abs() / (ny - 1) as f64,
    );
    // numbers printed inside the frame, not used by the layout (axes, legends)
    let fb = frame.bbox;
    let numbers: Vec<(usize, [f64; 2], f64)> = layout
        .other_texts
        .iter()
        .map(|i| &layout.texts[*i])
        .filter_map(|r| {
            let c = r.center();
            let inside = c[0] > fb[0] && c[0] < fb[2] && c[1] > fb[1] && c[1] < fb[3];
            (inside && r.is_horizontal()).then_some((r.id, c, r.value?))
        })
        .collect();
    let zmap = colour_bar_for(layout, frame);
    // filled rectangles of the frame, for cells without a number
    let rects: Vec<([f64; 4], String)> = frame
        .data
        .iter()
        .filter_map(|z| {
            let p = &scene.primitives[*z];
            match (p, shape(p)) {
                (
                    Primitive::Path { fill: Some(f), .. },
                    Shape::Closed {
                        bbox, rect: true, ..
                    },
                ) => Some((bbox, f.color.clone())),
                _ => None,
            }
        })
        .collect();
    let mut cells = Vec::with_capacity(nx * ny);
    let mut taken = vec![false; numbers.len()];
    let (mut from_colour, mut missing) = (0, 0);
    let mut used_text = vec![];
    for (i, &px) in cx.iter().enumerate() {
        for (j, &py) in cy.iter().enumerate() {
            let best = numbers
                .iter()
                .enumerate()
                .filter(|(k, (_, c, _))| {
                    !taken[*k] && (c[0] - px).abs() < hx && (c[1] - py).abs() < hy
                })
                .min_by(|a, b| {
                    let d = |c: &[f64; 2]| (c[0] - px).hypot(c[1] - py);
                    d(&a.1.1).total_cmp(&d(&b.1.1))
                });
            let (z, z_range, empty, approx) = if let Some((k, (id, _, v))) = best {
                taken[k] = true;
                used_text.push(*id);
                (*v, [*v, *v], false, false)
            } else if let Some(v) = zmap.as_ref().and_then(|zm| {
                rects
                    .iter()
                    .rfind(|(b, _)| b[0] <= px && px <= b[2] && b[1] <= py && py <= b[3])
                    .and_then(|(_, c)| zm.value(c))
            }) {
                from_colour += 1;
                (v.z, v.range, false, true)
            } else {
                missing += 1;
                (0.0, [0.0, 0.0], true, false)
            };
            cells.push(Cell {
                x_lo: i as f64 - 0.5,
                x_hi: i as f64 + 0.5,
                y_lo: j as f64 - 0.5,
                y_hi: j as f64 + 0.5,
                z,
                z_range,
                empty,
                approx,
            });
        }
    }
    if used_text.is_empty() && from_colour == 0 {
        return (vec![], vec![]);
    }
    let mut notes = vec![];
    if from_colour > 0 {
        notes.push(format!(
            "frame {}: {from_colour} cells without a printed value, read from their colour",
            frame.id
        ));
    }
    if missing > 0 {
        notes.push(format!(
            "frame {}: {missing} cells with neither a printed value nor a known colour",
            frame.id
        ));
    }
    let mut z: Vec<usize> = frame.data.clone();
    z.extend(
        used_text
            .iter()
            .flat_map(|i| layout.texts[*i].glyphs.iter().copied()),
    );
    (
        vec![Found {
            z,
            cells,
            style: Some(Style::default()),
            ..Default::default()
        }],
        notes,
    )
}
