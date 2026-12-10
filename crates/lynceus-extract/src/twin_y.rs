//! Two y axes over one x axis: line series drawn against the left or the right y axis.
//!
//! Which axis a series belongs to is read from colour where the axes are coloured like their
//! series (tick labels or title); otherwise the drawing order decides: renderers draw the
//! plot of the left axis first and then the one of the second axis on top.

use crate::line::find_lines;
use crate::{ExtractError, Extraction, Extractor, Mapper, Panel, Point, Series};
use lynceus_layout::{Frame, Layout, Side};
use lynceus_scene::Scene;

/// "twin_y/lines": line (or marker) series against a left and a right y axis.
pub struct Lines;

impl Extractor for Lines {
    fn name(&self) -> &'static str {
        "twin_y/lines"
    }
    fn kind(&self) -> &'static str {
        "twin_y"
    }
    fn description(&self) -> &'static str {
        "line series over one x axis, each against the left or the right y axis (by axis colour, else drawing order)"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let mut out = Extraction::new(self.kind(), self.name(), scene);
        for frame in &layout.frames {
            let Some(left) = Mapper::for_frame_in(layout, frame) else {
                continue;
            };
            let Some(right) = left.second_y(frame) else {
                continue;
            };
            let (lines, ignored) = find_lines(scene, layout, frame.id, &frame.data);
            if lines.len() < 2 {
                continue;
            }
            if ignored > 0 {
                out.notes
                    .push(format!("frame {}: ignored {ignored} primitives", frame.id));
            }
            let (lc, rc) = (
                axis_colour(layout, frame, Side::Left),
                axis_colour(layout, frame, Side::Right),
            );
            let colour_of =
                |l: &crate::line::PageLine| l.style.stroke.clone().or(l.style.fill.clone());
            let by_colour: Vec<Option<bool>> = lines
                .iter()
                .map(|l| {
                    let c = colour_of(l);
                    if c.is_some() && c == rc && rc != lc {
                        Some(true)
                    } else if c.is_some() && c == lc && rc != lc {
                        Some(false)
                    } else {
                        None
                    }
                })
                .collect();
            // drawing order: the first series on the left axis, the others on the right
            let on_right: Vec<bool> = by_colour
                .iter()
                .enumerate()
                .map(|(i, c)| c.unwrap_or(i > 0))
                .collect();
            if on_right.iter().all(|r| *r) || on_right.iter().all(|r| !*r) {
                out.notes
                    .push(format!("frame {}: every series on one y axis", frame.id));
            }
            let series = lines
                .into_iter()
                .zip(on_right)
                .map(|(l, r)| {
                    let map = if r { &right } else { &left };
                    Series {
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
                        y2: r,
                    }
                })
                .collect();
            out.panels.push(Panel {
                frame: frame.id,
                bbox: Some(frame.bbox),
                x: left.x_axis.clone(),
                y: left.y_axis.clone(),
                y2: Some(right.y_axis.clone()),
                z: None,
                series,
            });
        }
        if out.panels.is_empty() {
            return Err(ExtractError::NoData(
                "twin_y/lines: no frame with two labelled y axes and two series".into(),
            ));
        }
        Ok(out)
    }
}

/// Colour of an axis's text (tick labels and title), if they all share one.
fn axis_colour(layout: &Layout, frame: &Frame, side: Side) -> Option<String> {
    let a = frame.axes.iter().find(|a| a.side == side)?;
    let runs: Vec<usize> = a
        .ticks
        .iter()
        .filter_map(|t| t.label)
        .chain(a.title_run)
        .collect();
    let first = layout.texts.get(*runs.first()?)?.color.clone();
    runs.iter()
        .all(|r| layout.texts[*r].color == first)
        .then_some(first)
}
