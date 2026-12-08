//! Bar charts: filled rectangles over the categories of a categorical axis, vertical or
//! horizontal; single, grouped (side by side) or stacked.
//!
//! A bar's value is read at its far end on the value axis. Bars sharing a category and the
//! same position across it form a stack. Renderers draw a stack in two ways, both read here:
//! each part from its base to its top (matplotlib `bar(bottom=...)`), or each running sum from
//! zero, the largest first so the smaller ones lie on top (ROOT `THStack`). Either way the far
//! ends, sorted, are the running sums, and their differences the parts' own values.

use crate::shapes::{Shape, hidden, shape};
use crate::{
    BarValue, ExtractError, Extraction, Extractor, Found, Mapper, Read, frame_panels, group_by,
    round_sig,
};
use lynceus_layout::{Frame, Layout, Style};
use lynceus_scene::{Primitive, Scene};

/// "bar/rect": filled rectangles, one fill colour per series.
pub struct Rect;

impl Extractor for Rect {
    fn name(&self) -> &'static str {
        "bar/rect"
    }
    fn kind(&self) -> &'static str {
        "bar"
    }
    fn description(&self) -> &'static str {
        "filled rectangles over a categorical axis, one colour per series (single, grouped or stacked; vertical or horizontal)"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let x = frame_panels(self, scene, layout, read)?;
        if x.panels
            .iter()
            .all(|p| p.series.iter().all(|s| s.bars.is_empty()))
        {
            return Err(ExtractError::NoData("bar/rect: no bars".into()));
        }
        Ok(x)
    }
}

/// One rectangle: z, fill colour, centre across the category axis and far end on the value
/// axis (page coordinates).
struct Bar {
    z: usize,
    colour: String,
    centre: f64,
    far: f64,
}

fn read(scene: &Scene, frame: &Frame, map: &Mapper) -> Read {
    // the categorical axis says which way the bars stand
    let vertical = if !map.x_axis.categories.is_empty() && map.y_axis.categories.is_empty() {
        true
    } else if !map.y_axis.categories.is_empty() && map.x_axis.categories.is_empty() {
        false
    } else {
        return (vec![], vec![]);
    };
    let (cats, cat_cal, val_cal) = if vertical {
        (&map.x_axis.categories, &map.x, &map.y)
    } else {
        (&map.y_axis.categories, &map.y, &map.x)
    };
    let rects: Vec<usize> = frame
        .data
        .iter()
        .copied()
        .filter(|z| {
            matches!(scene.primitives[*z], Primitive::Path { fill: Some(_), .. })
                && matches!(
                    shape(&scene.primitives[*z]),
                    Shape::Closed { rect: true, .. }
                )
        })
        .collect();
    let gone = hidden(scene, &rects);
    let bars: Vec<Bar> = rects
        .iter()
        .filter(|z| !gone.contains(z))
        .filter_map(|&z| {
            let Primitive::Path {
                fill: Some(f),
                bbox,
                ..
            } = &scene.primitives[z]
            else {
                return None;
            };
            let (c0, c1, v0, v1) = if vertical {
                (bbox[0], bbox[2], bbox[1], bbox[3])
            } else {
                (bbox[1], bbox[3], bbox[0], bbox[2])
            };
            // the far end has the larger value
            let far = if val_cal.value(v1) >= val_cal.value(v0) {
                v1
            } else {
                v0
            };
            Some(Bar {
                z,
                colour: f.color.clone(),
                centre: 0.5 * (c0 + c1),
                far,
            })
        })
        .collect();
    // stacks: same category, same position across it
    let category = |b: &Bar| {
        let v = cat_cal.value(b.centre);
        let i = v.round();
        (i >= 0.0 && (i as usize) < cats.len() && (v - i).abs() < 0.5).then_some(i as usize)
    };
    let stacks = group_by(&(0..bars.len()).collect::<Vec<_>>(), |i| {
        category(&bars[i]).map(|c| (c, (bars[i].centre * 2.0).round() as i64))
    });
    // value of each bar: its far end less the next lower far end of its stack
    let mut value: Vec<Option<(f64, f64)>> = vec![None; bars.len()];
    for (_, members) in &stacks {
        let mut m = members.clone();
        m.sort_by(|a, b| {
            val_cal
                .value(bars[*a].far)
                .total_cmp(&val_cal.value(bars[*b].far))
        });
        let mut below = 0.0;
        for i in m {
            let top = val_cal.value(bars[i].far);
            value[i] = Some((round_sig(top - below), round_sig(below)));
            below = top;
        }
    }
    let series = group_by(&(0..bars.len()).collect::<Vec<_>>(), |i| {
        value[i].map(|_| bars[i].colour.clone())
    });
    let mut found: Vec<Found> = series
        .into_iter()
        .map(|(colour, members)| {
            let mut m = members;
            m.sort_by_key(|i| (category(&bars[*i]), bars[*i].z));
            Found {
                z: m.iter().map(|i| bars[*i].z).collect(),
                bars: m
                    .iter()
                    .map(|i| {
                        let (value, base) = value[*i].expect("grouped");
                        BarValue {
                            category: cats[category(&bars[*i]).expect("grouped")].clone(),
                            value,
                            base,
                        }
                    })
                    .collect(),
                style: Some(Style {
                    fill: Some(colour),
                    ..Default::default()
                }),
                ..Default::default()
            }
        })
        .collect();
    // a stack lists its parts from the bottom up, whatever order they were drawn in
    let base = |f: &Found| f.bars.iter().map(|b| b.base).sum::<f64>();
    found.sort_by(|a, b| base(a).total_cmp(&base(b)));
    (found, vec![])
}
