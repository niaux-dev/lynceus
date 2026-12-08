//! Ratio plots: a main panel with histograms and data points, and below it a panel of
//! their ratio, both on the same x axis (tick labels on the lower panel only).
//!
//! Every panel is read the same way: histograms drawn as stairs (outline or filled area)
//! and markers with their error bars. The lower panel's x calibration is shared with the
//! main panel ([`Mapper::for_frame_in`]).

use crate::hist1d::read_stairs;
use crate::markers::{ErrorBars, read_markers};
use crate::{ExtractError, Extraction, Extractor, Mapper, Read, frame_panels};
use lynceus_layout::{Frame, Layout};
use lynceus_scene::Scene;

/// "ratio/panels": stacked panels of stairs histograms and markers with error bars.
pub struct Panels;

impl Extractor for Panels {
    fn name(&self) -> &'static str {
        "ratio/panels"
    }
    fn kind(&self) -> &'static str {
        "ratio"
    }
    fn description(&self) -> &'static str {
        "main panel (stairs histograms, markers with error bars) over a ratio panel sharing its x axis"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let x = frame_panels(self, scene, layout, read)?;
        if x.panels.len() < 2 {
            return Err(ExtractError::NoData(
                "ratio/panels: fewer than two panels with data".into(),
            ));
        }
        Ok(x)
    }
}

fn read(scene: &Scene, frame: &Frame, map: &Mapper) -> Read {
    let (mut found, notes) = read_stairs(scene, frame, map);
    let used: Vec<usize> = found.iter().flat_map(|f| f.z.iter().copied()).collect();
    let rest: Vec<usize> = frame
        .data
        .iter()
        .copied()
        .filter(|z| !used.contains(z))
        .collect();
    found.extend(read_markers(scene, frame, map, &rest, ErrorBars::ExpectY));
    (found, notes)
}
