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
        let mut x = frame_panels(self, scene, layout, read)?;
        if x.panels.len() < 2 {
            return Err(ExtractError::NoData(
                "ratio/panels: fewer than two panels with data".into(),
            ));
        }
        // a measured drawing (raster input): marks without a ratio point below them are no
        // data (legend handles and letters), and bins holding several data points are split
        let measured = x.panels[0]
            .series
            .iter()
            .any(|s| s.bins.iter().any(|b| b.read_err.is_some()));
        if measured {
            let below: Vec<f64> = x.panels[1]
                .series
                .iter()
                .flat_map(|s| s.points.iter().map(|p| p.x))
                .collect();
            let (main, rest) = x.panels.split_at_mut(1);
            let _ = rest;
            keep_aligned(&mut main[0].series, &below);
            split_by_points(&mut main[0].series);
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

/// Main-panel points with no ratio point at their x (within an eighth of the distance from that
/// ratio point to its nearest neighbour), or farther from it than another point, when most
/// points have one: legend handles and the letters of the legend read as markers.
fn keep_aligned(series: &mut [crate::Series], below: &[f64]) {
    if below.len() < 3 {
        return;
    }
    let mut xs = below.to_vec();
    xs.sort_by(f64::total_cmp);
    // the ratio point a main-panel x belongs to, and how far off it is
    let partner = |x: f64| -> Option<(usize, f64)> {
        let i = xs.partition_point(|v| *v < x);
        [i.wrapping_sub(1), i]
            .into_iter()
            .filter_map(|j| {
                let c = *xs.get(j)?;
                let spacing = [j.wrapping_sub(1), j + 1]
                    .into_iter()
                    .filter_map(|k| xs.get(k))
                    .map(|n| (n - c).abs())
                    .fold(f64::INFINITY, f64::min);
                ((x - c).abs() <= spacing / 8.0).then_some((j, (x - c).abs()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };
    for s in series.iter_mut().filter(|s| !s.points.is_empty()) {
        let ps: Vec<Option<(usize, f64)>> = s.points.iter().map(|p| partner(p.x)).collect();
        if ps.iter().filter(|p| p.is_some()).count() * 2 < s.points.len() {
            continue;
        }
        // one point per ratio point: the closest
        let keep: Vec<bool> = ps
            .iter()
            .map(|p| p.is_some_and(|(j, d)| !ps.iter().flatten().any(|(k, e)| *k == j && *e < d)))
            .collect();
        let mut k = 0;
        s.points.retain(|_| {
            k += 1;
            keep[k - 1]
        });
    }
}

/// A measured histogram (raster input: bins with a reading uncertainty) whose bin holds the
/// centres of two or more data points: the steps between those bins were too small to see
/// (heights equal to the pixel), and every data point sits at the middle of its bin. The bin
/// is split so that each point is the middle of its part: edges chained from both ends
/// (e_i = 2 c_i - e_{i-1}) and averaged. Vector drawings keep their exact bins.
fn split_by_points(found: &mut [crate::Series]) {
    let xs: Vec<f64> = {
        let mut v: Vec<f64> = found
            .iter()
            .flat_map(|f| f.points.iter().map(|p| p.x))
            .collect();
        v.sort_by(f64::total_cmp);
        v
    };
    for f in found.iter_mut() {
        if f.bins.is_empty() || f.bins.iter().any(|b| b.read_err.is_none()) {
            continue;
        }
        let mut out = Vec::with_capacity(f.bins.len());
        for b in &f.bins {
            let (lo, hi) = (b.lo.min(b.hi), b.lo.max(b.hi));
            // centres well inside the bin (a point on an edge belongs to no part)
            let cs: Vec<f64> = xs.iter().copied().filter(|x| *x > lo && *x < hi).collect();
            let k = cs.len();
            if k < 2 {
                out.push(b.clone());
                continue;
            }
            let mut fwd = vec![lo; k + 1];
            for i in 1..=k {
                fwd[i] = 2.0 * cs[i - 1] - fwd[i - 1];
            }
            let mut bwd = vec![hi; k + 1];
            for i in (0..k).rev() {
                bwd[i] = 2.0 * cs[i] - bwd[i + 1];
            }
            let mut e: Vec<f64> = (0..=k).map(|i| 0.5 * (fwd[i] + bwd[i])).collect();
            e[0] = lo;
            e[k] = hi;
            // every part must hold its point, in order
            if !(0..k).all(|i| e[i] < cs[i] && cs[i] < e[i + 1]) {
                out.push(b.clone());
                continue;
            }
            for w in e.windows(2) {
                let mut nb = b.clone();
                nb.lo = w[0];
                nb.hi = w[1];
                nb.approx = true;
                out.push(nb);
            }
        }
        f.bins = out;
    }
}
