//! Profiles: the mean of y in bins of x, drawn as a marker per bin with the uncertainty of
//! the mean as a vertical error bar and the bin as a horizontal one. A profile always has
//! errors: a point without a vertical bar has one shorter than its marker (ROOT leaves those
//! out), and is flagged `err_partial`.

use crate::markers::{ErrorBars, marker_panels};
use crate::{ExtractError, Extraction, Extractor};
use lynceus_layout::Layout;
use lynceus_scene::Scene;

/// "profile/errorbar": a marker per bin, vertical and horizontal error bars.
pub struct ErrorBar;

impl Extractor for ErrorBar {
    fn name(&self) -> &'static str {
        "profile/errorbar"
    }
    fn kind(&self) -> &'static str {
        "profile"
    }
    fn description(&self) -> &'static str {
        "a marker per bin at the mean, vertical error bar (uncertainty of the mean), horizontal bar (the bin)"
    }
    fn extract(&self, scene: &Scene, layout: &Layout) -> Result<Extraction, ExtractError> {
        let x = marker_panels(self, scene, layout, ErrorBars::ExpectY)?;
        let binned = x
            .panels
            .iter()
            .flat_map(|p| &p.series)
            .any(|s| s.points.iter().any(|p| p.xerr.is_some()));
        if !binned {
            return Err(ExtractError::NoData(
                "profile/errorbar: no horizontal error bars (bins) found".into(),
            ));
        }
        Ok(x)
    }
}
