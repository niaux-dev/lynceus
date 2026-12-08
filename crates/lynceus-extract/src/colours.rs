//! Colour → value through a colour bar: shared by everything that encodes a value in a fill
//! colour (2D histograms, matrices, filled contours).
//!
//! A colour bar is a strip of colour levels along a calibrated axis. A colour drawn in the
//! plot is looked up among the strip's levels; its value is the middle of the level's
//! interval on the axis (in log space on a log axis), and the interval is how far the true
//! value can be from it: colours quantise values to the levels.

use crate::{AxisInfo, axis_info};
use lynceus_layout::{Calibration, ColourBar, Frame, Layout, Scale};

/// A colour bar ready to map colours to values.
pub struct ZMap<'a> {
    pub bar: &'a ColourBar,
    pub cal: Calibration,
    pub axis: AxisInfo,
}

/// The value of one colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZValue {
    /// Middle of the colour's level.
    pub z: f64,
    /// The level's interval [lo, hi].
    pub range: [f64; 2],
    /// The colour is not one of the strip's own (the nearest level was taken).
    pub approx: bool,
}

/// Colours further apart than this (RGB distance, 0-255 per channel) are not the same level.
const MAX_COLOUR_DISTANCE: f64 = 24.0;

fn rgb(c: &str) -> Option<[f64; 3]> {
    let h = c.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(f64::from);
    Some([p(0)?, p(2)?, p(4)?])
}

/// The colour bar next to a frame: beside it (overlapping its height) or below/above it
/// (overlapping its width), the nearest one.
pub fn colour_bar_for<'a>(layout: &'a Layout, frame: &Frame) -> Option<ZMap<'a>> {
    let f = frame.bbox;
    let gap = |b: &[f64; 4]| {
        let overlap_y = b[1].max(f[1]) < b[3].min(f[3]);
        let overlap_x = b[0].max(f[0]) < b[2].min(f[2]);
        if overlap_y {
            Some((b[0] - f[2]).max(f[0] - b[2]))
        } else if overlap_x {
            Some((b[1] - f[3]).max(f[1] - b[3]))
        } else {
            None
        }
    };
    let bar = layout
        .colour_bars
        .iter()
        .filter_map(|cb| Some((gap(&cb.bbox)?, cb)))
        .filter(|(g, _)| *g > -1.0)
        .min_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    Some(ZMap {
        bar,
        cal: bar.axis.calibration.clone()?,
        axis: axis_info(&bar.axis, bar.bbox)?,
    })
}

impl ZMap<'_> {
    /// Value of a drawn colour: its level on the strip (the nearest level within
    /// [`MAX_COLOUR_DISTANCE`] if it is not exactly one of them).
    pub fn value(&self, colour: &str) -> Option<ZValue> {
        let stops = &self.bar.stops;
        let (i, approx) = match stops.iter().position(|s| s.colour == colour) {
            Some(i) => (i, false),
            None => {
                let c = rgb(colour)?;
                let (i, d) = stops
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| {
                        let q = rgb(&s.colour)?;
                        let d = (0..3).map(|k| (q[k] - c[k]).powi(2)).sum::<f64>().sqrt();
                        Some((i, d))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))?;
                if d > MAX_COLOUR_DISTANCE {
                    return None;
                }
                (i, true)
            }
        };
        let s = &stops[i];
        let (a, b) = (self.cal.value(s.lo), self.cal.value(s.hi));
        let z = match self.cal.scale {
            Scale::Log => (a * b).sqrt(),
            Scale::Linear => (a + b) / 2.0,
        };
        Some(ZValue {
            z,
            range: [a.min(b), a.max(b)],
            approx,
        })
    }
}
