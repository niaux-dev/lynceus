//! Several panels side by side or stacked, each with its own axes and the same line series;
//! one legend (in one of the panels) names the series of all of them.

use crate::line::find_lines;
use crate::{
    ExtractError, Extraction, Extractor, Mapper, Panel, Point, Series, assign_labels_shared,
};
use lynceus_layout::Layout;
use lynceus_scene::Scene;

/// "multipanel/lines": line (or marker) series in every panel, named from a shared legend.
pub struct Lines;

impl Extractor for Lines {
    fn name(&self) -> &'static str {
        "multipanel/lines"
    }
    fn kind(&self) -> &'static str {
        "multipanel"
    }
    fn description(&self) -> &'static str {
        "line series in two or more panels, each with its own axes, named from one shared legend"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let mut out = Extraction::new(self.kind(), self.name(), scene);
        for frame in &layout.frames {
            let Some(map) = Mapper::for_frame_in(layout, frame) else {
                continue;
            };
            let (lines, ignored) = find_lines(scene, layout, frame.id, &frame.data);
            if lines.is_empty() {
                continue;
            }
            if ignored > 0 {
                out.notes
                    .push(format!("frame {}: ignored {ignored} primitives", frame.id));
            }
            let styles: Vec<_> = lines.iter().map(|l| l.style.clone()).collect();
            let labels = assign_labels_shared(layout, &styles);
            let series = lines
                .into_iter()
                .zip(labels)
                .map(|(l, label)| Series {
                    label,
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
                    y2: false,
                })
                .collect();
            out.panels.push(Panel {
                frame: frame.id,
                bbox: Some(frame.bbox),
                x: map.x_axis.clone(),
                y: map.y_axis.clone(),
                y2: None,
                z: None,
                series,
            });
        }
        if out.panels.len() < 2 {
            return Err(ExtractError::NoData(
                "multipanel/lines: fewer than two panels with series".into(),
            ));
        }
        Ok(out)
    }
}
