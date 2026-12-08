//! Marker plots: repeated small closed shapes per series, with optional vertical and
//! horizontal error bars (and caps) through their centres.

use crate::errorbars::{error_bars, partial};
use crate::shapes::marker;
use crate::{
    ExtractError, Extraction, Extractor, Mapper, Panel, Point, Series, assign_labels, group_by,
    series_style,
};
use lynceus_layout::Layout;
use lynceus_scene::Scene;

/// "markers/errorbar": markers grouped by colour and shape, error bars of the same colour.
pub struct ErrorBar;

impl Extractor for ErrorBar {
    fn name(&self) -> &'static str {
        "markers/errorbar"
    }
    fn kind(&self) -> &'static str {
        "markers"
    }
    fn description(&self) -> &'static str {
        "small closed markers per series, optional error bars and caps in the series colour"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let mut out = Extraction::new(self.kind(), self.name(), scene);
        for frame in &layout.frames {
            let Some(map) = Mapper::for_frame(frame) else {
                continue;
            };
            let groups = group_by(&frame.data, |z| {
                marker(&scene.primitives[z]).map(|m| (m.colour, m.sig))
            });
            let mut used = 0;
            let mut found: Vec<(Vec<usize>, Vec<Point>)> = Vec::new();
            for ((colour, _), zs) in &groups {
                let centres: Vec<[f64; 2]> = zs
                    .iter()
                    .map(|z| marker(&scene.primitives[*z]).expect("marker").centre)
                    .collect();
                let bars = error_bars(scene, &frame.data, &centres, Some(colour));
                let part = partial(frame, &bars);
                let points = centres
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let mut p = Point::new(map.data(*c));
                        p.yerr = bars.y[i].map(|[a, b]| map.y_err(*c, a, b));
                        p.xerr = bars.x[i].map(|[a, b]| map.x_err(*c, a, b));
                        p.err_partial = part[i];
                        p
                    })
                    .collect();
                let mut all = zs.clone();
                all.extend(&bars.used);
                all.sort_unstable();
                used += all.len();
                found.push((all, points));
            }
            if frame.data.len() > used {
                out.notes.push(format!(
                    "frame {}: ignored {} primitives",
                    frame.id,
                    frame.data.len() - used
                ));
            }
            if found.is_empty() {
                continue;
            }
            // styles from the markers only, as legend handles show them
            let styles: Vec<_> = groups
                .iter()
                .map(|(_, zs)| series_style(scene, zs))
                .collect();
            let labels = assign_labels(layout, frame.id, &styles);
            let series = found
                .into_iter()
                .zip(styles)
                .zip(labels)
                .map(|(((z, points), style), label)| Series {
                    label,
                    style,
                    z,
                    points,
                    bins: vec![],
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
                    ExtractError::NoData("no markers in any frame".into())
                } else {
                    ExtractError::NoFrame
                },
            );
        }
        Ok(out)
    }
}
