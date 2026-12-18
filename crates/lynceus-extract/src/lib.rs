//! Lynceus extractors: from a [`Scene`] and its [`Layout`] to the numbers behind a plot.
//!
//! One plot kind can have several extractors, one per way of drawing it (renderers write
//! the same plot differently). Every extractor builds on the shared tooling here, and new
//! sub-tasks go here first when more than one extractor can use them:
//!
//! - [`Mapper`]: page coordinates → data values through the layout's axis calibrations,
//! - [`shapes`]: what a primitive is (polyline, segment, closed shape, marker centre),
//! - [`errorbars`]: error bars and caps through point centres,
//! - [`bins`]: stairs outlines and equal-width bin grids,
//! - [`colours`]: colour → value through a colour bar,
//! - [`group_by`] and [`series_style`]: split a frame's data primitives into series,
//! - [`assign_labels`]: match series to legend entries by style,
//! - [`Extraction`]: the common output (`lynceus/extraction/1`),
//! - [`registry`]: every extractor, looked up by plot kind.
//!
//! The input is a [`Scene`], whatever produced it, so a future raster front end that
//! vectorises an image into a Scene reuses all of this unchanged.

pub mod band;
pub mod bar;
pub mod bins;
pub mod colours;
pub mod contour;
pub mod errorbars;
pub mod hist1d;
pub mod hist2d;
pub mod hist_stacked;
pub mod line;
pub mod markers;
pub mod matrix;
pub mod multipanel;
pub mod pie;
pub mod profile;
pub mod ratio;
pub mod registry;
pub mod scatter;
pub mod shapes;
pub mod twin_y;

use lynceus_layout::{Axis, Calibration, Frame, Layout, Scale, Side, Style, style_of};
use lynceus_scene::{Scene, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use registry::{Extractor, extract, extractors};

/// Schema identifier of [`Extraction`].
pub const SCHEMA: &str = "lynceus/extraction/1";

/// Numbers read from one figure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Extraction {
    pub schema: String,
    /// Plot kind, e.g. "line".
    pub kind: String,
    /// Extractor that produced this, e.g. "line/polyline".
    pub extractor: String,
    pub source: Source,
    /// Page (or SVG canvas) size in points, [width, height]: with each panel's `bbox` it
    /// places the data back on the source drawing.
    #[serde(default)]
    pub page_size: [f64; 2],
    /// One panel per axes frame with data.
    pub panels: Vec<Panel>,
    /// Things the extractor skipped or was unsure about.
    pub notes: Vec<String>,
}

/// The data of one axes frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Panel {
    /// Layout frame id.
    pub frame: usize,
    /// The frame [x0, y0, x1, y1] in page points, origin at the page's bottom-left corner.
    /// Each axis's `lim` holds its values at the frame's edges, so frame and limits together
    /// are the page ↔ data mapping. None for a drawing without axes (a pie).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[f64; 4]>,
    pub x: AxisInfo,
    pub y: AxisInfo,
    /// Second y axis (on the right), for series drawn against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y2: Option<AxisInfo>,
    /// Colour axis (a colour bar), for values drawn as colours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<AxisInfo>,
    pub series: Vec<Series>,
}

/// The axis a panel's values are expressed in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AxisInfo {
    pub side: Side,
    pub scale: Scale,
    pub lim: [f64; 2],
    pub title: Option<String>,
    pub name: Option<String>,
    pub unit: Option<String>,
    /// Category labels of a categorical axis, in page order; category i has value i.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
}

/// One data series.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Series {
    /// Legend label, if the series has a legend entry.
    pub label: Option<String>,
    pub style: Style,
    /// z of the scene primitives the series was read from.
    pub z: Vec<usize>,
    /// Points as drawn (markers, polyline vertices); empty for series drawn as stairs.
    pub points: Vec<Point>,
    /// Bins, for binned series (histograms).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bins: Vec<Bin>,
    /// Lower and upper edge of a shaded band around the series (e.g. an uncertainty band).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub band: Vec<BandPoint>,
    /// Bars over the categories of a categorical axis (bar charts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bars: Vec<BarValue>,
    /// Cells of a 2D grid with a value each (2D histograms, matrices).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<Cell>,
    /// Wedges of a pie chart, each a share of the whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wedges: Vec<WedgeValue>,
    /// Separate lines of one series, each [x, y] in drawing order (the contour lines of one
    /// level: closed loops, or open where the frame or an inline label cuts them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pieces: Vec<Vec<[f64; 2]>>,
    /// Where the series' line is not drawn because a label sits on it (inline contour
    /// labels): [x0, y0, x1, y1] in data coordinates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<[f64; 4]>,
    /// The values are on the panel's second y axis.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub y2: bool,
}

/// One wedge of a pie chart: its label and its share of the full turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WedgeValue {
    pub label: String,
    /// Angle over the full turn (the shares add up to 1).
    pub value: f64,
    pub colour: String,
}

/// One cell of a 2D grid: its x and y edges and its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cell {
    pub x_lo: f64,
    pub x_hi: f64,
    pub y_lo: f64,
    pub y_hi: f64,
    pub z: f64,
    /// The values the cell's colour stands for (a colour level); [z, z] if not drawn.
    pub z_range: [f64; 2],
    /// Not drawn (empty).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub empty: bool,
    /// The colour is not exactly one of the colour bar's levels (the nearest was taken).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approx: bool,
}

/// One bar: its category and value (a stacked bar's own part, not the running sum).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BarValue {
    pub category: String,
    pub value: f64,
    /// Where the bar starts: 0, or the sum of the parts below it in a stack.
    pub base: f64,
}

/// One position of a shaded band: its lower and upper edge at x.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BandPoint {
    pub x: f64,
    pub lo: f64,
    pub hi: f64,
}

/// One bin of a binned series.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bin {
    pub lo: f64,
    pub hi: f64,
    pub value: f64,
    /// Error bar below and above the value (as distances), if drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<[f64; 2]>,
    /// The drawing does not pin the value down exactly (e.g. the renderer merged steps
    /// of nearly equal height); off by at most a fraction of a point on the page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approx: bool,
    /// Reading uncertainty (1σ, data units) where the drawing was measured, not given (raster
    /// input): how precisely the picture pins the value and the edges down. Apart from `err`,
    /// which is an error bar drawn in the figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_err: Option<BinReadErr>,
}

/// Reading uncertainty of a bin (1σ, data units).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BinReadErr {
    pub lo: f64,
    pub hi: f64,
    pub value: f64,
}

/// One data point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    /// Error bar below and above y (as distances), if drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yerr: Option<[f64; 2]>,
    /// Error bar left and right of x (as distances), if drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xerr: Option<[f64; 2]>,
    /// An error bar is not fully drawn: cut at the edge of a frame the renderer cut the data
    /// to itself (no clip path), or left out because it is shorter than the marker while other
    /// points of the series have one. The drawn part is given; the true error may be larger.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub err_partial: bool,
}

impl Point {
    pub fn new(p: [f64; 2]) -> Self {
        Point {
            x: p[0],
            y: p[1],
            yerr: None,
            xerr: None,
            err_partial: false,
        }
    }
}

/// Why an extractor could not read a figure.
#[derive(Debug, thiserror::Error, Clone, PartialEq)]
pub enum ExtractError {
    #[error("no extractor for plot kind {0:?}")]
    UnknownKind(String),
    #[error("no axes frame with calibrated x and y axes")]
    NoFrame,
    #[error("{0}")]
    NoData(String),
}

impl ExtractError {
    /// Stable machine-readable code.
    pub fn code(&self) -> &'static str {
        match self {
            ExtractError::UnknownKind(_) => "unknown_kind",
            ExtractError::NoFrame => "no_frame",
            ExtractError::NoData(_) => "no_data",
        }
    }
}

// ---------------------------------------------------------------- mapping

/// Page → data mapping of one frame, from its x and y axis calibrations.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapper {
    /// Frame [x0, y0, x1, y1] in page coordinates.
    pub bbox: [f64; 4],
    pub x: Calibration,
    pub y: Calibration,
    pub x_axis: AxisInfo,
    pub y_axis: AxisInfo,
    /// The renderer cut the data to the frame itself (no clip path): what lies beyond the
    /// frame is drawn on its edge.
    pub cut: bool,
}

impl Mapper {
    /// Bottom (else top) x axis and left (else right) y axis, both calibrated.
    pub fn for_frame(frame: &Frame) -> Option<Mapper> {
        Mapper::from_axes(
            frame,
            pick(frame, [Side::Bottom, Side::Top])?,
            pick(frame, [Side::Left, Side::Right])?,
        )
    }

    /// As [`Mapper::for_frame`], but an axis without tick labels is taken from another frame
    /// of the layout that spans the same range on the page: stacked panels share their x
    /// axis (labelled on the lowest panel only), panels side by side their y axis.
    pub fn for_frame_in(layout: &Layout, frame: &Frame) -> Option<Mapper> {
        let same = |a: f64, b: f64| (a - b).abs() < 0.5;
        let shared = |sides: [Side; 2], lo: usize, hi: usize| {
            pick(frame, sides).or_else(|| {
                layout
                    .frames
                    .iter()
                    .filter(|f| {
                        f.id != frame.id
                            && same(f.bbox[lo], frame.bbox[lo])
                            && same(f.bbox[hi], frame.bbox[hi])
                    })
                    .find_map(|f| pick(f, sides))
            })
        };
        Mapper::from_axes(
            frame,
            shared([Side::Bottom, Side::Top], 0, 2)?,
            shared([Side::Left, Side::Right], 1, 3)?,
        )
    }

    /// The same x mapping with the frame's right y axis, when the y axis in use is the left
    /// one and the right one is labelled on its own (a second y axis, not a mirror).
    pub fn second_y(&self, frame: &Frame) -> Option<Mapper> {
        if self.y_axis.side != Side::Left {
            return None;
        }
        let a = frame
            .axes
            .iter()
            .find(|a| a.side == Side::Right && calibration(a).is_some())?;
        Some(Mapper {
            y: calibration(a)?,
            y_axis: axis_info(a, frame.bbox)?,
            ..self.clone()
        })
    }

    fn from_axes(frame: &Frame, x: &Axis, y: &Axis) -> Option<Mapper> {
        Some(Mapper {
            bbox: frame.bbox,
            x: calibration(x)?,
            y: calibration(y)?,
            x_axis: axis_info(x, frame.bbox)?,
            y_axis: axis_info(y, frame.bbox)?,
            cut: frame.clips.is_empty(),
        })
    }

    /// Data value of page point `p`, rounded to 12 significant digits.
    pub fn data(&self, p: [f64; 2]) -> [f64; 2] {
        [round_sig(self.x.value(p[0])), round_sig(self.y.value(p[1]))]
    }

    /// Data x of page x.
    pub fn x_value(&self, px: f64) -> f64 {
        round_sig(self.x.value(px))
    }

    /// Data y of page y; on a log axis, heights below the frame (where zero is drawn) are 0,
    /// and so are heights on its floor where the renderer cut the data to the frame.
    pub fn y_value(&self, py: f64) -> f64 {
        let floor = if self.cut {
            self.bbox[1] + 0.05
        } else {
            self.bbox[1] - 0.5
        };
        if self.y.scale == Scale::Log && py < floor {
            return 0.0;
        }
        round_sig(self.y.value(py))
    }

    /// 1σ in data units of a page x known to `sigma` points.
    pub fn x_sigma(&self, px: f64, sigma: f64) -> f64 {
        round_sig(0.5 * (self.x.value(px + sigma) - self.x.value(px - sigma)).abs())
    }

    /// 1σ in data units of a page y known to `sigma` points; 0 where the height reads as 0
    /// on a log axis (below or on its floor).
    pub fn y_sigma(&self, py: f64, sigma: f64) -> f64 {
        if self.y_value(py) == 0.0 && self.y.scale == Scale::Log {
            return 0.0;
        }
        round_sig(0.5 * (self.y.value(py + sigma) - self.y.value(py - sigma)).abs())
    }

    /// Data distance below/above `p` of the page interval [y0, y1] around it.
    pub fn y_err(&self, p: [f64; 2], y0: f64, y1: f64) -> [f64; 2] {
        let v = self.y.value(p[1]);
        let (lo, hi) = (self.y.value(y0.min(y1)), self.y.value(y0.max(y1)));
        // a bar drawn on one side only ends at the centre: no rounding below zero
        [round_sig((v - lo).max(0.0)), round_sig((hi - v).max(0.0))]
    }

    /// Data distance left/right of `p` of the page interval [x0, x1] around it.
    pub fn x_err(&self, p: [f64; 2], x0: f64, x1: f64) -> [f64; 2] {
        let v = self.x.value(p[0]);
        let (lo, hi) = (self.x.value(x0.min(x1)), self.x.value(x0.max(x1)));
        // a bar drawn on one side only ends at the centre: no rounding below zero
        [round_sig((v - lo).max(0.0)), round_sig((hi - v).max(0.0))]
    }
}

/// The first calibrated (or categorical) axis of `frame` on one of `sides`.
fn pick(frame: &Frame, sides: [Side; 2]) -> Option<&Axis> {
    sides.iter().find_map(|s| {
        frame
            .axes
            .iter()
            .find(|a| a.side == *s && calibration(a).is_some())
    })
}

/// The axis calibration; a categorical axis maps category i (in page order) to value i.
fn calibration(a: &Axis) -> Option<Calibration> {
    if let (Some(c), Some(_)) = (&a.calibration, a.lim) {
        return Some(c.clone());
    }
    if a.categories.len() < 2 {
        return None;
    }
    let n = a.categories.len() as f64;
    let mi = (n - 1.0) / 2.0;
    let mp = a.categories.iter().map(|c| c.pos).sum::<f64>() / n;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, c) in a.categories.iter().enumerate() {
        sxy += (i as f64 - mi) * (c.pos - mp);
        sxx += (i as f64 - mi).powi(2);
    }
    let slope = sxy / sxx;
    let offset = mp - slope * mi;
    let residual_pt = a
        .categories
        .iter()
        .enumerate()
        .map(|(i, c)| (offset + slope * i as f64 - c.pos).abs())
        .fold(0.0, f64::max);
    Some(Calibration {
        scale: Scale::Linear,
        offset,
        slope,
        residual_pt,
        n: a.categories.len(),
    })
}

fn axis_info(a: &Axis, fb: [f64; 4]) -> Option<AxisInfo> {
    let c = calibration(a)?;
    // a categorical axis: values at the frame edges, as for a calibrated one
    let (lo, hi) = match a.side {
        Side::Bottom | Side::Top => (fb[0], fb[2]),
        Side::Left | Side::Right => (fb[1], fb[3]),
    };
    let lim = a
        .lim
        .unwrap_or([round_sig(c.value(lo)), round_sig(c.value(hi))]);
    Some(AxisInfo {
        side: a.side,
        scale: c.scale,
        lim,
        title: a.title.clone(),
        name: a.name.clone(),
        unit: a.unit.clone(),
        categories: a.categories.iter().map(|c| c.label.clone()).collect(),
    })
}

/// Round to 12 significant digits (hides float noise of the inverse map).
pub fn round_sig(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let p = 11 - v.abs().log10().floor() as i32;
    let f = 10f64.powi(p);
    (v * f).round() / f
}

// ---------------------------------------------------------------- series

/// Split primitives into groups by `key` (None drops the primitive), in order of first z.
pub fn group_by<K: PartialEq>(
    zs: &[usize],
    key: impl Fn(usize) -> Option<K>,
) -> Vec<(K, Vec<usize>)> {
    let mut out: Vec<(K, Vec<usize>)> = Vec::new();
    for &z in zs {
        let Some(k) = key(z) else { continue };
        match out.iter_mut().find(|(g, _)| *g == k) {
            Some((_, v)) => v.push(z),
            None => out.push((k, vec![z])),
        }
    }
    out
}

/// Style of a series, in the same terms as legend handles (see [`style_of`]).
pub fn series_style(scene: &Scene, zs: &[usize]) -> Style {
    style_of(scene, zs)
}

/// How well a series style matches a legend handle style; None if the colours differ.
pub fn style_match(series: &Style, handle: &Style) -> Option<u32> {
    let colours = |s: &Style| [s.stroke.clone(), s.fill.clone()];
    let shared = colours(series)
        .iter()
        .flatten()
        .any(|c| colours(handle).iter().flatten().any(|d| d == c));
    if !shared {
        return None;
    }
    let mut score: u32 = 1;
    if series.stroke.is_some() && series.stroke == handle.stroke {
        score += 1;
    }
    if series.fill.is_some() && series.fill == handle.fill {
        score += 1;
    }
    if series.stroke.is_some() && handle.stroke.is_some() && series.dash == handle.dash {
        score += 2;
    }
    if series.marker.is_some() && series.marker == handle.marker {
        score += 2;
    }
    if series.marker.is_some() != handle.marker.is_some() {
        score = score.saturating_sub(1);
    }
    Some(score)
}

/// Legend label of each series style: best-matching entry first, each entry used once.
/// Legends of `frame` are used, and legends that belong to no frame.
pub fn assign_labels(layout: &Layout, frame: usize, styles: &[Style]) -> Vec<Option<String>> {
    // a legend labels the series of its own frame (in a ratio plot, the main panel's legend
    // does not name the ratio points); a legend that belongs to no frame labels them all
    let legends: Vec<_> = layout
        .legends
        .iter()
        .filter(|l| l.frame.is_none_or(|f| f == frame))
        .collect();
    let entries: Vec<_> = legends.iter().flat_map(|l| &l.entries).collect();
    label_from(&entries, styles)
}

/// Legend label of each series style from any legend of the figure: panels that share one
/// legend (a multi-panel figure with the legend in one panel).
pub fn assign_labels_shared(layout: &Layout, styles: &[Style]) -> Vec<Option<String>> {
    let entries: Vec<_> = layout.legends.iter().flat_map(|l| &l.entries).collect();
    label_from(&entries, styles)
}

fn label_from(entries: &[&lynceus_layout::LegendEntry], styles: &[Style]) -> Vec<Option<String>> {
    let mut pairs: Vec<(u32, usize, usize)> = Vec::new(); // (score, series, entry)
    for (si, s) in styles.iter().enumerate() {
        for (ei, e) in entries.iter().enumerate() {
            if let Some(sc) = style_match(s, &e.style) {
                pairs.push((sc, si, ei));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out = vec![None; styles.len()];
    let mut taken = vec![false; entries.len()];
    for (_, si, ei) in pairs {
        if out[si].is_none() && !taken[ei] {
            out[si] = Some(entries[ei].label.clone());
            taken[ei] = true;
        }
    }
    out
}

// ---------------------------------------------------------------- frames

/// One series as a reader found it in a frame, before it is labelled from the legend.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// z of the primitives it was read from.
    pub z: Vec<usize>,
    pub points: Vec<Point>,
    pub bins: Vec<Bin>,
    pub band: Vec<BandPoint>,
    pub bars: Vec<BarValue>,
    pub cells: Vec<Cell>,
    pub pieces: Vec<Vec<[f64; 2]>>,
    pub gaps: Vec<[f64; 4]>,
    /// Label to use if the legend has none for it (a label drawn on the series itself).
    pub label: Option<String>,
    /// Style to match legend entries with, if not that of all its primitives.
    pub style: Option<Style>,
}

/// What a reader found in one frame (series in output order), and notes about it.
pub type Read = (Vec<Found>, Vec<String>);

/// Run `read` on every frame with calibrated axes and label the series it finds from the
/// legend: the common driver of the extractors.
pub fn frame_panels(
    e: &dyn Extractor,
    scene: &Scene,
    layout: &Layout,
    read: impl Fn(&Scene, &Frame, &Mapper) -> Read,
) -> Result<Extraction, ExtractError> {
    let mut out = Extraction::new(e.kind(), e.name(), scene);
    for frame in &layout.frames {
        let Some(map) = Mapper::for_frame_in(layout, frame) else {
            continue;
        };
        let (found, notes) = read(scene, frame, &map);
        out.notes.extend(notes);
        if found.is_empty() {
            continue;
        }
        let used: usize = found.iter().map(|f| f.z.len()).sum();
        if frame.data.len() > used {
            out.notes.push(format!(
                "frame {}: ignored {} primitives",
                frame.id,
                frame.data.len() - used
            ));
        }
        let styles: Vec<_> = found
            .iter()
            .map(|f| f.style.clone().unwrap_or_else(|| series_style(scene, &f.z)))
            .collect();
        let labels = assign_labels(layout, frame.id, &styles);
        let series = found
            .into_iter()
            .zip(styles)
            .zip(labels)
            .map(|((f, style), label)| Series {
                label: label.or(f.label),
                style,
                z: f.z,
                points: f.points,
                bins: f.bins,
                band: f.band,
                bars: f.bars,
                cells: f.cells,
                wedges: vec![],
                pieces: f.pieces,
                gaps: f.gaps,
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
    if out.panels.is_empty() {
        return Err(
            if layout
                .frames
                .iter()
                .any(|f| Mapper::for_frame_in(layout, f).is_some())
            {
                ExtractError::NoData(format!("{}: nothing of this drawing found", e.name()))
            } else {
                ExtractError::NoFrame
            },
        );
    }
    Ok(out)
}

// ---------------------------------------------------------------- output

impl Extraction {
    pub fn new(kind: &str, extractor: &str, scene: &Scene) -> Self {
        Extraction {
            schema: SCHEMA.into(),
            kind: kind.into(),
            extractor: extractor.into(),
            source: scene.source.clone(),
            page_size: scene.size,
            panels: vec![],
            notes: vec![],
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("extraction serialises")
    }
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("extraction serialises")
    }
    pub fn json_schema() -> String {
        serde_json::to_string_pretty(&schemars::schema_for!(Extraction)).expect("schema") + "\n"
    }

    /// Line-oriented dump: one line per panel, series and point.
    pub fn to_text(&self) -> String {
        let mut s = format!("extraction {} by {}\n", self.kind, self.extractor);
        let ax = |a: &AxisInfo| {
            format!(
                "{:?} {} [{} {}]",
                a.title.as_deref().unwrap_or(""),
                match a.scale {
                    Scale::Linear => "linear",
                    Scale::Log => "log",
                },
                a.lim[0],
                a.lim[1]
            )
        };
        for p in &self.panels {
            s += &format!("panel frame={} x={} y={}", p.frame, ax(&p.x), ax(&p.y));
            if let Some(y2) = &p.y2 {
                s += &format!(" y2={}", ax(y2));
            }
            if let Some(z) = &p.z {
                s += &format!(" z={}", ax(z));
            }
            s.push('\n');
            for se in &p.series {
                let st = &se.style;
                let mut n = format!("n={}", se.points.len());
                if !se.bins.is_empty() {
                    n += &format!(" bins={}", se.bins.len());
                }
                if !se.band.is_empty() {
                    n += &format!(" band={}", se.band.len());
                }
                if !se.bars.is_empty() {
                    n += &format!(" bars={}", se.bars.len());
                }
                if !se.cells.is_empty() {
                    n += &format!(" cells={}", se.cells.len());
                }
                if !se.wedges.is_empty() {
                    n += &format!(" wedges={}", se.wedges.len());
                }
                if !se.pieces.is_empty() {
                    n += &format!(" pieces={}", se.pieces.len());
                }
                if se.y2 {
                    n += " y2";
                }
                s += &format!(
                    "  series {:?} {n} stroke={} dash={:?} fill={} marker={}\n",
                    se.label.as_deref().unwrap_or(""),
                    st.stroke.as_deref().unwrap_or("-"),
                    st.dash,
                    st.fill.as_deref().unwrap_or("-"),
                    st.marker.as_deref().unwrap_or("-"),
                );
                for b in &se.bins {
                    s += &format!("    bin [{} {}] {}", b.lo, b.hi, b.value);
                    if let Some([a, c]) = b.err {
                        s += &format!(" err -{a} +{c}");
                    }
                    if b.approx {
                        s += " approx";
                    }
                    s.push('\n');
                }
                for b in &se.band {
                    s += &format!("    band {} [{} {}]\n", b.x, b.lo, b.hi);
                }
                for w in &se.wedges {
                    s += &format!("    wedge {:?} {} {}\n", w.label, w.value, w.colour);
                }
                for c in &se.cells {
                    s += &format!(
                        "    cell [{} {}] [{} {}] {} in [{} {}]{}{}\n",
                        c.x_lo,
                        c.x_hi,
                        c.y_lo,
                        c.y_hi,
                        c.z,
                        c.z_range[0],
                        c.z_range[1],
                        if c.empty { " empty" } else { "" },
                        if c.approx { " approx" } else { "" }
                    );
                }
                for b in &se.bars {
                    s += &format!("    bar {:?} {} base {}\n", b.category, b.value, b.base);
                }
                for pt in &se.points {
                    s += &format!("    {} {}", pt.x, pt.y);
                    if let Some([a, b]) = pt.yerr {
                        s += &format!(" yerr -{a} +{b}");
                    }
                    if let Some([a, b]) = pt.xerr {
                        s += &format!(" xerr -{a} +{b}");
                    }
                    if pt.err_partial {
                        s += " err_partial";
                    }
                    s.push('\n');
                }
            }
        }
        for n in &self.notes {
            s += &format!("note {n}\n");
        }
        s
    }
}
