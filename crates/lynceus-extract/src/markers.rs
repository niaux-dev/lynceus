//! Marker plots: repeated small closed shapes per series, with optional vertical and
//! horizontal error bars (and caps) through their centres.

use crate::errorbars::{Bars, error_bars, partial};
use crate::shapes::marker;
use crate::{
    ExtractError, Extraction, Extractor, Found, Mapper, Point, frame_panels, group_by, series_style,
};
use lynceus_layout::{Frame, Layout};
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
        marker_panels(self, scene, layout, ErrorBars::Read)
    }
}

/// Which error bars to read with markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorBars {
    /// None (scatter plots).
    No,
    /// Where drawn.
    Read,
    /// Where drawn; the plot kind always has vertical ones, so a point without one has an
    /// error shorter than its marker (some renderers then leave it out) and is flagged.
    ExpectY,
}

/// Every frame's markers as series, grouped by colour and shape, each labelled from the
/// legend, with error bars of the series colour through the centres as `bars` says. Shared
/// by the extractors of point-like plots (markers, scatter, profiles).
pub fn marker_panels(
    e: &dyn Extractor,
    scene: &Scene,
    layout: &Layout,
    bars: ErrorBars,
) -> Result<Extraction, ExtractError> {
    frame_panels(e, scene, layout, |scene, frame, map| {
        (read_markers(scene, frame, map, &frame.data, bars), vec![])
    })
}

/// The markers among `zs` of one frame as series, grouped by colour and shape, with the error
/// bars of the series colour through their centres as `bars` says. The series style is that
/// of the markers alone, as legend handles show them.
pub fn read_markers(
    scene: &Scene,
    frame: &Frame,
    map: &Mapper,
    zs: &[usize],
    bars: ErrorBars,
) -> Vec<Found> {
    let groups = group_by(zs, |z| {
        marker(&scene.primitives[z]).map(|m| (m.colour, m.sig))
    });
    let mut found = Vec::new();
    for ((colour, _), mzs) in &groups {
        let centres: Vec<[f64; 2]> = mzs
            .iter()
            .map(|z| marker(&scene.primitives[*z]).expect("marker").centre)
            .collect();
        let found_bars = if bars != ErrorBars::No {
            // bars in the markers' colour; else bars of any colour through the centres
            // (ROOT draws a histogram's markers and error bars in different colours)
            let own = error_bars(scene, zs, &centres, Some(colour));
            if own.used.is_empty() {
                error_bars(scene, zs, &centres, None)
            } else {
                own
            }
        } else {
            Bars {
                y: vec![None; centres.len()],
                x: vec![None; centres.len()],
                used: vec![],
            }
        };
        let part = partial(frame, &found_bars, bars == ErrorBars::ExpectY);
        let points = centres
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut p = Point::new(map.data(*c));
                p.yerr = found_bars.y[i].map(|[a, b]| map.y_err(*c, a, b));
                p.xerr = found_bars.x[i].map(|[a, b]| map.x_err(*c, a, b));
                p.err_partial = part[i];
                p
            })
            .collect();
        let mut all = mzs.clone();
        all.extend(&found_bars.used);
        all.sort_unstable();
        found.push(Found {
            z: all,
            points,
            style: Some(series_style(scene, mzs)),
            ..Default::default()
        });
    }
    found
}
