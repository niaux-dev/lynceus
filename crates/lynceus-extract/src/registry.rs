//! Every extractor, by plot kind. A kind can have several extractors (one per way of
//! drawing it); [`extract`] tries them in order and returns the first that succeeds.

use crate::{ExtractError, Extraction};
use lynceus_layout::Layout;
use lynceus_scene::Scene;

/// One extractor: reads one plot kind drawn one way.
pub trait Extractor: Sync {
    /// Unique name, "<kind>/<variant>", e.g. "line/polyline".
    fn name(&self) -> &'static str;
    /// Plot kind it reads.
    fn kind(&self) -> &'static str;
    /// What drawings it expects, one line.
    fn description(&self) -> &'static str;
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError>;
}

static EXTRACTORS: &[&dyn Extractor] = &[
    &crate::line::Polyline,
    &crate::markers::ErrorBar,
    &crate::hist1d::Stairs,
    &crate::hist1d::Points,
    &crate::scatter::Markers,
    &crate::hist_stacked::Stairs,
    &crate::band::Fill,
    &crate::profile::ErrorBar,
    &crate::ratio::Panels,
    &crate::bar::Rect,
    &crate::twin_y::Lines,
    &crate::multipanel::Lines,
    &crate::hist2d::Cells,
    &crate::matrix::Text,
    &crate::pie::Wedges,
    &crate::contour::Lines,
];

/// All extractors, in the order they are tried.
pub fn extractors() -> &'static [&'static dyn Extractor] {
    EXTRACTORS
}

/// Run the extractors of `kind` in order; the first success wins, else the first error.
pub fn extract(kind: &str, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
    let mut first_err = None;
    for e in EXTRACTORS.iter().filter(|e| e.kind() == kind) {
        match e.extract(scene, layout) {
            Ok(x) => return Ok(x),
            Err(err) => {
                first_err.get_or_insert(err);
            }
        }
    }
    Err(first_err.unwrap_or_else(|| ExtractError::UnknownKind(kind.into())))
}
