//! Colour bars: the strip that maps colours to values (z of a 2D histogram, a matrix, filled
//! contours), with its own value axis.
//!
//! A strip is either a small image with its pixels in the scene (matplotlib draws the
//! gradient as an image) or a run of filled rectangles stacked along one direction (ROOT's
//! palette). Its axis is found like any frame axis, on the strip's long side.

use crate::{Axis, Frame, Side, TextRun, axis, is_rect, key};
use lynceus_scene::{Primitive, Scene};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A colour bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColourBar {
    /// [x0, y0, x1, y1] of the strip.
    pub bbox: [f64; 4],
    /// The value axis along the strip.
    pub axis: Axis,
    /// Colours along the strip, low page coordinate first.
    pub stops: Vec<Stop>,
    /// z of the primitives the strip is drawn with.
    pub z: Vec<usize>,
}

/// A colour and the page interval along the strip it covers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stop {
    pub lo: f64,
    pub hi: f64,
    pub colour: String,
}

const MIN_STOPS: usize = 8;

fn outside_frames(b: [f64; 4], frames: &[Frame]) -> bool {
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    !frames
        .iter()
        .any(|f| cx > f.bbox[0] && cx < f.bbox[2] && cy > f.bbox[1] && cy < f.bbox[3])
}

/// Merge neighbouring intervals of the same colour.
fn merged(mut stops: Vec<Stop>) -> Vec<Stop> {
    stops.sort_by(|a, b| a.lo.total_cmp(&b.lo));
    let mut out: Vec<Stop> = Vec::new();
    for s in stops {
        match out.last_mut() {
            Some(l) if l.colour == s.colour && (s.lo - l.hi).abs() < 0.5 => l.hi = s.hi,
            _ => out.push(s),
        }
    }
    out
}

/// Colour maps are equal-width levels; an image of one is resampled to whole pixels, which
/// moves each level boundary by up to a pixel (`step`). The level count is the smallest one
/// (at least the number of stops; neighbouring levels of one colour merge into one stop) on
/// whose equal-width grid every stop boundary lies within a pixel; the boundaries are then put
/// back on that grid, from `lo` to `hi` (the outline the levels fill: the image itself is
/// snapped to whole pixels, so its ends are not the levels' ends). Rounding each stop's
/// width to a typical level width instead fails when levels are only a little wider than a
/// pixel (runs of one and two pixels).
fn equal_levels(stops: Vec<Stop>, lo: f64, hi: f64, step: f64) -> Vec<Stop> {
    if stops.len() < MIN_STOPS || step <= 0.0 {
        return stops;
    }
    let len = hi - lo;
    if len <= 0.0 {
        return stops;
    }
    let pixels = (len / step).round() as usize;
    let fits = |n: usize| -> Option<Vec<usize>> {
        let mut at = vec![0usize];
        for s in &stops[..stops.len() - 1] {
            let x = s.hi - lo;
            let i = (x * n as f64 / len).round() as usize;
            if i <= *at.last().unwrap()
                || i >= n
                || (x - i as f64 * len / n as f64).abs() > 1.01 * step
            {
                return None;
            }
            at.push(i);
        }
        at.push(n);
        Some(at)
    };
    let Some((n, at)) =
        (stops.len()..=pixels.max(stops.len())).find_map(|n| fits(n).map(|a| (n, a)))
    else {
        return stops;
    };
    stops
        .into_iter()
        .enumerate()
        .map(|(j, s)| Stop {
            lo: lo + len * at[j] as f64 / n as f64,
            hi: lo + len * at[j + 1] as f64 / n as f64,
            colour: s.colour,
        })
        .collect()
}

/// A colour strip: bbox, vertical, stops, z of its primitives, pixel size (an image).
type Strip = ([f64; 4], bool, Vec<Stop>, Vec<usize>, Option<f64>);

/// Colour strips.
fn strips(scene: &Scene, frames: &[Frame]) -> Vec<Strip> {
    let mut out = Vec::new();
    // images with their pixels: the middle column (row) of a vertical (horizontal) strip
    for p in &scene.primitives {
        let Primitive::Image {
            z,
            bbox,
            pixels: Some(px),
            ..
        } = p
        else {
            continue;
        };
        let (w, h) = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
        if !outside_frames(*bbox, frames) || px.width == 0 || px.height == 0 {
            continue;
        }
        let vertical = h > 3.0 * w;
        if !vertical && w <= 3.0 * h {
            continue;
        }
        let (n, step) = if vertical {
            (px.height as usize, h / px.height as f64)
        } else {
            (px.width as usize, w / px.width as f64)
        };
        let stops: Vec<Stop> = (0..n)
            .map(|i| {
                let colour = if vertical {
                    // rows from the top
                    px.rgb[i * px.width as usize + px.width as usize / 2].clone()
                } else {
                    px.rgb[(px.height as usize / 2) * px.width as usize + i].clone()
                };
                let (lo, hi) = if vertical {
                    (bbox[3] - (i + 1) as f64 * step, bbox[3] - i as f64 * step)
                } else {
                    (bbox[0] + i as f64 * step, bbox[0] + (i + 1) as f64 * step)
                };
                Stop { lo, hi, colour }
            })
            .collect();
        let stops = merged(stops);
        if stops.len() >= MIN_STOPS {
            out.push((*bbox, vertical, stops, vec![*z], Some(step)));
        }
    }
    // runs of filled rectangles sharing their extent across the strip
    let rects: Vec<(usize, [f64; 4], String)> = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Path {
                z,
                segs,
                bbox,
                fill: Some(f),
                ..
            } if is_rect(segs, *bbox) && outside_frames(*bbox, frames) => {
                Some((*z, *bbox, f.color.clone()))
            }
            _ => None,
        })
        .collect();
    for vertical in [true, false] {
        let (a, b, lo, hi) = if vertical { (0, 2, 1, 3) } else { (1, 3, 0, 2) };
        let mut groups: std::collections::BTreeMap<(i64, i64), Vec<usize>> = Default::default();
        for (i, r) in rects.iter().enumerate() {
            // strips are long along the axis: each piece is wider across than along
            if r.1[b] - r.1[a] > 0.0 && r.1[hi] - r.1[lo] < r.1[b] - r.1[a] {
                groups
                    .entry((key(r.1[a]), key(r.1[b])))
                    .or_default()
                    .push(i);
            }
        }
        for (_, mut g) in groups {
            g.sort_by(|i, j| rects[*i].1[lo].total_cmp(&rects[*j].1[lo]));
            // the longest contiguous run
            let mut run: Vec<usize> = Vec::new();
            let mut best: Vec<usize> = Vec::new();
            for i in g {
                if run
                    .last()
                    .is_some_and(|l| (rects[*l].1[hi] - rects[i].1[lo]).abs() > 0.5)
                {
                    if run.len() > best.len() {
                        best = std::mem::take(&mut run);
                    }
                    run.clear();
                }
                run.push(i);
            }
            if run.len() > best.len() {
                best = run;
            }
            let colours: std::collections::BTreeSet<&str> =
                best.iter().map(|i| rects[*i].2.as_str()).collect();
            if best.len() < MIN_STOPS || colours.len() < MIN_STOPS {
                continue;
            }
            let bb = best.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |m, i| {
                    let r = rects[*i].1;
                    [
                        m[0].min(r[0]),
                        m[1].min(r[1]),
                        m[2].max(r[2]),
                        m[3].max(r[3]),
                    ]
                },
            );
            let stops = merged(
                best.iter()
                    .map(|i| Stop {
                        lo: rects[*i].1[lo],
                        hi: rects[*i].1[hi],
                        colour: rects[*i].2.clone(),
                    })
                    .collect(),
            );
            out.push((
                bb,
                vertical,
                stops,
                best.iter().map(|i| rects[*i].0).collect(),
                None,
            ));
        }
    }
    out
}

/// The colour bars of a figure, with their axes; their tick labels are marked used.
pub fn find(
    scene: &Scene,
    frames: &[Frame],
    texts: &[TextRun],
    used: &mut [bool],
) -> Vec<ColourBar> {
    let mut out = Vec::new();
    for (bbox, vertical, stops, z, step) in strips(scene, frames) {
        // the outline drawn around the strip (matplotlib) is where the ticks start
        let outline = scene
            .primitives
            .iter()
            .filter_map(|p| match p {
                Primitive::Path { z: pz, bbox: b, .. } if !z.contains(pz) => Some(*b),
                _ => None,
            })
            .filter(|b| (0..4).all(|i| (b[i] - bbox[i]).abs() < 1.0))
            .min_by(|a, b| {
                let d = |q: &[f64; 4]| (0..4).map(|i| (q[i] - bbox[i]).abs()).sum::<f64>();
                d(a).total_cmp(&d(b))
            });
        let strip = Frame {
            id: usize::MAX,
            bbox: outline.unwrap_or(bbox),
            clips: vec![],
            axes: vec![],
            grid: vec![],
            data: vec![],
        };
        let sides = if vertical {
            [Side::Right, Side::Left]
        } else {
            [Side::Bottom, Side::Top]
        };
        let ax = sides.iter().find_map(|s| {
            let mut trial = used.to_vec();
            let a = axis(scene, &strip, *s, texts, &mut trial)?;
            a.calibration.as_ref()?;
            used.copy_from_slice(&trial);
            Some(a)
        });
        // a strip drawn as an image is snapped to whole device pixels: its levels are equal
        // parts of the outline, which the axis is drawn along; pixels are where the levels
        // were sampled, within a pixel
        let (a, b) = if vertical { (1, 3) } else { (0, 2) };
        let range = outline.unwrap_or(bbox);
        let stops = match step {
            Some(step) => {
                let mut st = equal_levels(stops, range[a], range[b], step);
                if let (Some(f), Some(l)) = (st.first().map(|s| s.lo), st.last().map(|s| s.hi))
                    && (f != range[a] || l != range[b])
                {
                    // no equal grid fits: the pixels as drawn, stretched over the outline
                    let k = (range[b] - range[a]) / (l - f);
                    for s in &mut st {
                        (s.lo, s.hi) = (range[a] + (s.lo - f) * k, range[a] + (s.hi - f) * k);
                    }
                }
                st
            }
            None => stops,
        };
        let bbox = range;
        if let Some(axis) = ax {
            out.push(ColourBar {
                bbox,
                axis,
                stops,
                z,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` equal levels resampled (nearest pixel) onto `pixels` pixels of a strip `len` long.
    fn resampled(n: usize, pixels: usize, len: f64) -> Vec<Stop> {
        let step = len / pixels as f64;
        let mut stops: Vec<Stop> = Vec::new();
        for p in 0..pixels {
            let level = ((p as f64 + 0.5) * n as f64 / pixels as f64) as usize;
            let colour = format!("#{level:06x}");
            match stops.last_mut() {
                Some(l) if l.colour == colour => l.hi += step,
                _ => stops.push(Stop {
                    lo: p as f64 * step,
                    hi: (p + 1) as f64 * step,
                    colour,
                }),
            }
        }
        stops
    }

    #[test]
    fn equal_levels_recovers_the_grid() {
        for (n, pixels) in [
            (256, 256),
            (256, 282),
            (256, 330),
            (256, 600),
            (10, 283),
            (37, 50),
        ] {
            let len = 235.0;
            let stops = equal_levels(resampled(n, pixels, len), 0.0, len, len / pixels as f64);
            assert_eq!(stops.len(), n, "{n} levels on {pixels} pixels");
            for (i, s) in stops.iter().enumerate() {
                assert!(
                    (s.lo - len * i as f64 / n as f64).abs() < 1e-9,
                    "{n}/{pixels} level {i}"
                );
            }
        }
    }
}
