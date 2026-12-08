//! Scatter plots: clouds of small markers (closed shapes or "x"/"+" crosses), one series per
//! colour and shape, without error bars.

use crate::markers::{ErrorBars, marker_panels};
use crate::{ExtractError, Extraction, Extractor};
use lynceus_layout::Layout;
use lynceus_scene::Scene;

/// "scatter/markers": one marker per point, grouped by colour and shape.
pub struct Markers;

impl Extractor for Markers {
    fn name(&self) -> &'static str {
        "scatter/markers"
    }
    fn kind(&self) -> &'static str {
        "scatter"
    }
    fn description(&self) -> &'static str {
        "a small marker or cross per point, one series per colour and shape, no error bars"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        marker_panels(self, scene, layout, ErrorBars::No)
    }
}
