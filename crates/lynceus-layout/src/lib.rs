//! Layout: what a figure is made of, before any plot-kind-specific reading.
//!
//! From a [`Scene`] this finds
//! - text runs (glyphs joined into lines, numbers parsed),
//! - axes frames (the rectangles data is clipped to),
//! - per frame: ticks on each side, their labels, the page→data calibration of each axis
//!   (linear or log10, chosen by fit residual), axis limits and axis titles,
//! - grid lines and the data primitives of each frame,
//! - legends: label runs with the handle drawn next to them and its style.
//!
//! Everything is deterministic: candidates are visited in drawing order and ties are broken
//! by position, never by hash order.

use std::collections::BTreeMap;

use lynceus_scene::{Primitive, Scene, Seg, round};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod colourbar;
pub mod strokefont;
pub mod text;
pub use colourbar::{ColourBar, Stop};
pub use text::{Part, Script, TextRun};

/// Schema identifier of the serialised layout.
pub const LAYOUT_SCHEMA: &str = "lynceus/layout/1";

/// Layout of one figure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Layout {
    pub schema: String,
    pub texts: Vec<TextRun>,
    pub frames: Vec<Frame>,
    pub legends: Vec<Legend>,
    /// Colour bars (colour → value scales of 2D histograms, matrices, filled contours).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colour_bars: Vec<ColourBar>,
    /// Text runs not used as tick label, axis title, offset or legend label (titles, annotations).
    pub other_texts: Vec<usize>,
}

/// An axes rectangle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Frame {
    pub id: usize,
    /// [x0, y0, x1, y1] in page coordinates.
    pub bbox: [f64; 4],
    /// Scene clip indices that make up this frame.
    pub clips: Vec<usize>,
    /// Axes found on the frame's sides (bottom, left, top, right), only sides with ticks.
    pub axes: Vec<Axis>,
    /// z of grid lines.
    pub grid: Vec<usize>,
    /// z of data primitives (clipped to the frame, not grid).
    pub data: Vec<usize>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Bottom,
    Left,
    Top,
    Right,
}

impl Side {
    /// "x" for bottom/top, "y" for left/right.
    pub fn dir(self) -> &'static str {
        match self {
            Side::Bottom | Side::Top => "x",
            Side::Left | Side::Right => "y",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Scale {
    Linear,
    Log,
}

/// Page coordinate along the axis = `offset + slope * t`, with t = value (linear) or
/// log10(value) (log).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Calibration {
    pub scale: Scale,
    pub offset: f64,
    pub slope: f64,
    /// Largest distance (points) between a labelled tick and the fitted line.
    pub residual_pt: f64,
    /// Number of labelled ticks used.
    pub n: usize,
}

impl Calibration {
    /// Data value at page coordinate `pos`.
    pub fn value(&self, pos: f64) -> f64 {
        let t = (pos - self.offset) / self.slope;
        match self.scale {
            Scale::Linear => t,
            Scale::Log => 10f64.powf(t),
        }
    }
    /// Page coordinate of data value `v`.
    pub fn pos(&self, v: f64) -> f64 {
        let t = match self.scale {
            Scale::Linear => v,
            Scale::Log => v.log10(),
        };
        self.offset + self.slope * t
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tick {
    /// z of the tick mark.
    pub z: usize,
    /// Page coordinate along the axis (x for bottom/top, y for left/right).
    pub pos: f64,
    pub length: f64,
    pub major: bool,
    /// Drawn into the frame rather than out of it.
    pub inward: bool,
    /// Text run of the label.
    pub label: Option<usize>,
    /// Label value (times the axis multiplier).
    pub value: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Axis {
    pub side: Side,
    pub ticks: Vec<Tick>,
    pub calibration: Option<Calibration>,
    /// Data values at the frame edges [low, high] (left→right, bottom→top).
    pub lim: Option<[f64; 2]>,
    /// Axis title, e.g. "Q [ke]".
    pub title: Option<String>,
    pub title_run: Option<usize>,
    /// Title split into quantity name and unit ("Q", "ke").
    pub name: Option<String>,
    pub unit: Option<String>,
    /// Scale factor from an offset text like "1e3" or "×10^{3}" at the axis end.
    pub multiplier: Option<f64>,
    /// The axis labels are text, not numbers (categories).
    pub categorical: bool,
    /// Categories in axis order: on labelled ticks (matplotlib), or centred between two
    /// ticks at the bin edges (ROOT).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<Category>,
}

/// A category of a categorical axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Category {
    pub label: String,
    /// Text run of the label.
    pub run: usize,
    /// Page coordinate of the category centre along the axis.
    pub pos: f64,
}

/// Drawing style of a legend handle or of a data series.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Style {
    pub stroke: Option<String>,
    pub stroke_width: Option<f64>,
    pub dash: Vec<f64>,
    pub fill: Option<String>,
    /// Marker shape signature (segment ops and size), if the handle has a marker.
    pub marker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LegendEntry {
    pub label: String,
    pub run: usize,
    /// z of the handle primitives.
    pub handle: Vec<usize>,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Legend {
    /// Frame the legend sits in (or is nearest to).
    pub frame: Option<usize>,
    /// z of the legend box, if drawn.
    pub box_z: Option<usize>,
    pub entries: Vec<LegendEntry>,
}

/// Compute the layout of a scene.
pub fn layout(scene: &Scene) -> Layout {
    let texts = text::runs(scene);
    let mut used = vec![false; texts.len()];
    let mut frames = find_frames(scene);
    for f in &mut frames {
        for side in [Side::Bottom, Side::Left, Side::Top, Side::Right] {
            if let Some(ax) = axis(scene, f, side, &texts, &mut used) {
                f.axes.push(ax);
            }
        }
    }
    // colour bars, with their own axes and titles (before the frames' titles: a frame's
    // right axis looks into the same gap)
    let mut colour_bars = colourbar::find(scene, &frames, &texts, &mut used);
    for cb in &mut colour_bars {
        title(cb.bbox, &mut cb.axis, &texts, &mut used);
    }
    // text inside a frame (a legend, a panel label) is no axis title; bottom and left axes
    // take their titles first (the right axis of one panel and the left axis of the next
    // look for a title in the same gap)
    let boxes: Vec<[f64; 4]> = frames.iter().map(|f| f.bbox).collect();
    let inside: Vec<bool> = texts
        .iter()
        .map(|r| {
            let [cx, cy] = r.center();
            !used[r.id]
                && boxes
                    .iter()
                    .any(|b| cx > b[0] && cx < b[2] && cy > b[1] && cy < b[3])
        })
        .collect();
    for (u, i) in used.iter_mut().zip(&inside) {
        *u |= *i;
    }
    for pass in [[Side::Bottom, Side::Left], [Side::Top, Side::Right]] {
        for f in &mut frames {
            for ax in f.axes.iter_mut().filter(|a| pass.contains(&a.side)) {
                title(f.bbox, ax, &texts, &mut used);
            }
        }
    }
    // texts inside frames stay free for legends and the rest
    for (u, i) in used.iter_mut().zip(&inside) {
        if *i {
            *u = false;
        }
    }
    // grid lines run at ticks: a line across the frame elsewhere is data (an error bar as
    // long as the frame is high)
    for f in &mut frames {
        let ticks = |sides: [Side; 2]| -> Vec<f64> {
            f.axes
                .iter()
                .filter(|a| sides.contains(&a.side))
                .flat_map(|a| a.ticks.iter().map(|t| t.pos))
                .collect()
        };
        let (xt, yt) = (
            ticks([Side::Bottom, Side::Top]),
            ticks([Side::Left, Side::Right]),
        );
        let [x0, y0, x1, y1] = f.bbox;
        // at a tick, or on the frame's own edge (frame outlines drawn as single strokes)
        let near = |v: f64, ts: &[f64], e: [f64; 2]| {
            ts.is_empty() || ts.iter().chain(&e).any(|t| (t - v).abs() < 0.05)
        };
        let (grid, moved): (Vec<usize>, Vec<usize>) =
            f.grid.iter().partition(|z| match &scene.primitives[**z] {
                Primitive::Path { segs, .. } => segment(segs).is_none_or(|(a, b)| {
                    if (a[0] - b[0]).abs() < 1e-3 {
                        near(a[0], &xt, [x0, x1])
                    } else {
                        near(a[1], &yt, [y0, y1])
                    }
                }),
                _ => true,
            });
        if !moved.is_empty() {
            f.grid = grid;
            f.data.extend(moved);
            f.data.sort_unstable();
        }
    }
    // in an unclipped frame the tick marks drawn inward sit among the data: take out every
    // mark at a tick (axes are often drawn twice, so not only the tick's own z)
    for f in frames.iter_mut().filter(|f| f.clips.is_empty()) {
        let [x0, y0, x1, y1] = f.bbox;
        let mut at: std::collections::BTreeSet<(Side, i64)> = std::collections::BTreeSet::new();
        // mirrored axes (ticks on all sides) repeat the ticks of the opposite side
        let opposite = |s: Side| match s {
            Side::Bottom => Side::Top,
            Side::Top => Side::Bottom,
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        for a in &f.axes {
            for t in &a.ticks {
                at.insert((a.side, key(t.pos)));
                at.insert((opposite(a.side), key(t.pos)));
            }
        }
        f.data.retain(|z| {
            let Primitive::Path { segs, .. } = &scene.primitives[*z] else {
                return true;
            };
            let Some((a, b)) = segment(segs) else {
                return true;
            };
            let on = |v: f64, e: f64| (v - e).abs() < TOL;
            let hit = if (a[0] - b[0]).abs() < TOL {
                (on(a[1], y0) || on(b[1], y0)) && at.contains(&(Side::Bottom, key(a[0])))
                    || (on(a[1], y1) || on(b[1], y1)) && at.contains(&(Side::Top, key(a[0])))
            } else if (a[1] - b[1]).abs() < TOL {
                (on(a[0], x0) || on(b[0], x0)) && at.contains(&(Side::Left, key(a[1])))
                    || (on(a[0], x1) || on(b[0], x1)) && at.contains(&(Side::Right, key(a[1])))
            } else {
                false
            };
            !hit
        });
    }
    let legends = legends(scene, &frames, &texts, &mut used);
    // a legend drawn inside an unclipped frame is not data
    for l in &legends {
        let Some(f) = l.frame else { continue };
        if !frames[f].clips.is_empty() {
            continue;
        }
        // a handle is drawn in one go: what lies between its first and last primitive is
        // part of it (the error bar arms of a ROOT "lep" handle)
        let mut out: std::collections::BTreeSet<usize> = l
            .entries
            .iter()
            .filter_map(|e| Some((*e.handle.iter().min()?, *e.handle.iter().max()?)))
            .flat_map(|(a, b)| a..=b)
            .filter(|z| frames[f].data.contains(z))
            .collect();
        if let Some(bz) = l.box_z {
            out.insert(bz);
            // the box may be painted twice (fill, then outline), as one shape
            if let Primitive::Path { segs, .. } = &scene.primitives[bz] {
                for z in &frames[f].data {
                    if let Primitive::Path { segs: s2, .. } = &scene.primitives[*z]
                        && s2 == segs
                    {
                        out.insert(*z);
                    }
                }
            }
            if let Some(bb) = bbox_of(&scene.primitives[bz]) {
                // drawn after the box and inside it (data under the legend stays data)
                for z in frames[f].data.iter().filter(|z| **z > bz) {
                    if let Some(q) = bbox_of(&scene.primitives[*z])
                        && q[0] >= bb[0] - TOL
                        && q[1] >= bb[1] - TOL
                        && q[2] <= bb[2] + TOL
                        && q[3] <= bb[3] + TOL
                    {
                        out.insert(*z);
                    }
                }
            }
        }
        frames[f].data.retain(|z| !out.contains(z));
    }
    let other_texts = (0..texts.len()).filter(|i| !used[*i]).collect();
    Layout {
        schema: LAYOUT_SCHEMA.into(),
        texts,
        frames,
        legends,
        colour_bars,
        other_texts,
    }
}

// ---------------------------------------------------------------- helpers

fn bbox_of(p: &Primitive) -> Option<[f64; 4]> {
    match p {
        Primitive::Path { bbox, .. } | Primitive::Image { bbox, .. } => Some(*bbox),
        Primitive::Glyph { .. } => None,
    }
}

/// A two-point straight path: (start, end).
fn segment(segs: &[Seg]) -> Option<([f64; 2], [f64; 2])> {
    match segs {
        [Seg::M(a), Seg::L(b)] => Some((*a, *b)),
        _ => None,
    }
}

/// A grid line of a frame: a straight stroke across (95 % of) the frame.
fn is_grid(p: &Primitive, fb: [f64; 4]) -> bool {
    match p {
        Primitive::Path {
            segs,
            stroke: Some(_),
            fill: None,
            ..
        } => segment(segs).is_some_and(|(a, b)| {
            let (w, h) = (fb[2] - fb[0], fb[3] - fb[1]);
            ((a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() >= 0.95 * h)
                || ((a[1] - b[1]).abs() < 1e-3 && (a[0] - b[0]).abs() >= 0.95 * w)
        }),
        _ => false,
    }
}

fn same_box(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(&b).all(|(u, v)| (u - v).abs() < TOL)
}

/// A path that is just the outline of its axis-aligned bounding box.
fn is_rect(segs: &[Seg], bbox: [f64; 4]) -> bool {
    let mut pts = Vec::new();
    for s in segs {
        match s {
            Seg::M(p) | Seg::L(p) => pts.push(*p),
            Seg::Z => {}
            _ => return false,
        }
    }
    let [x0, y0, x1, y1] = bbox;
    let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    let at_corner = |p: &[f64; 2]| {
        corners
            .iter()
            .position(|c| (c[0] - p[0]).abs() < TOL && (c[1] - p[1]).abs() < TOL)
    };
    if !(4..=5).contains(&pts.len()) {
        return false;
    }
    let mut hit = [false; 4];
    for p in &pts {
        match at_corner(p) {
            Some(i) => hit[i] = true,
            None => return false,
        }
    }
    hit.iter().all(|h| *h)
}

/// Number of sides of a box with tick-like marks (see below): short straight segments
/// perpendicular to the side, with one end on it.
fn tick_sides(scene: &Scene, b: [f64; 4]) -> usize {
    let [x0, y0, x1, y1] = b;
    let mut n = [0usize; 4];
    for p in &scene.primitives {
        let Primitive::Path { segs, .. } = p else {
            continue;
        };
        let Some((a, c)) = segment(segs) else {
            continue;
        };
        if (a[0] - c[0]).abs() < TOL {
            let len = (a[1] - c[1]).abs();
            if (0.5..=15.0).contains(&len) && a[0] > x0 - TOL && a[0] < x1 + TOL {
                for (i, e) in [(0, y0), (2, y1)] {
                    if (a[1] - e).abs() < TOL || (c[1] - e).abs() < TOL {
                        n[i] += 1;
                    }
                }
            }
        } else if (a[1] - c[1]).abs() < TOL {
            let len = (a[0] - c[0]).abs();
            if (0.5..=15.0).contains(&len) && a[1] > y0 - TOL && a[1] < y1 + TOL {
                for (i, e) in [(1, x0), (3, x1)] {
                    if (a[0] - e).abs() < TOL || (c[0] - e).abs() < TOL {
                        n[i] += 1;
                    }
                }
            }
        }
    }
    // three ticks on a side, or two on a side next to three on another (a ratio panel's short
    // y axis: 0 and 2) count
    let three = n.iter().filter(|k| **k >= 3).count();
    let two = n.iter().filter(|k| **k >= 2).count();
    if three >= 1 && two >= 2 {
        two.max(three)
    } else {
        three
    }
}

fn key(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}

// ---------------------------------------------------------------- frames

fn find_frames(scene: &Scene) -> Vec<Frame> {
    // rectangle clips big enough to be axes, grouped by their box; a clip to the whole page
    // is none (PAW sets one for each zone of a divided picture)
    let [w, h] = scene.size;
    let mut by_box: BTreeMap<[i64; 4], Vec<usize>> = BTreeMap::new();
    let mut order: Vec<[i64; 4]> = Vec::new();
    for (i, c) in scene.clips.iter().enumerate() {
        let [x0, y0, x1, y1] = c.bbox;
        let page = x0 <= 1.0 && y0 <= 1.0 && x1 >= w - 1.0 && y1 >= h - 1.0;
        if c.is_rect && !page && x1 - x0 >= 20.0 && y1 - y0 >= 20.0 {
            let k = c.bbox.map(key);
            if !by_box.contains_key(&k) {
                order.push(k);
            }
            by_box.entry(k).or_default().push(i);
        }
    }
    // frame of each clip: the clip itself or its nearest frame ancestor
    let mut frame_of_clip: Vec<Option<usize>> = vec![None; scene.clips.len()];
    let mut frames: Vec<Frame> = Vec::new();
    for k in &order {
        let clips = by_box[k].clone();
        let c0 = &scene.clips[clips[0]];
        let id = frames.len();
        for c in &clips {
            frame_of_clip[*c] = Some(id);
        }
        frames.push(Frame {
            id,
            bbox: c0.bbox,
            clips,
            axes: vec![],
            grid: vec![],
            data: vec![],
        });
    }
    for i in 0..scene.clips.len() {
        if frame_of_clip[i].is_none() {
            let mut p = scene.clips[i].parent;
            while let Some(j) = p {
                if let Some(f) = frame_of_clip[j] {
                    frame_of_clip[i] = Some(f);
                    break;
                }
                p = scene.clips[j].parent;
            }
        }
    }
    for p in &scene.primitives {
        let (z, clip) = match p {
            Primitive::Path { z, clip, .. } | Primitive::Image { z, clip, .. } => (*z, *clip),
            Primitive::Glyph { .. } => continue,
        };
        let Some(f) = clip.and_then(|c| frame_of_clip[c]) else {
            continue;
        };
        if is_grid(p, frames[f].bbox) {
            frames[f].grid.push(z);
        } else {
            frames[f].data.push(z);
        }
    }
    // Frames drawn without a clip path (some renderers, ROOT for one, cut the data to the
    // frame themselves): stroked axis-aligned rectangles with tick marks on two sides or more.
    // Their data is every unclipped primitive inside the rectangle; tick marks and legends
    // drawn inside are taken out again once found (see `layout`).
    let mut boxes: Vec<[f64; 4]> = frames.iter().map(|f| f.bbox).collect();
    for p in &scene.primitives {
        let Primitive::Path {
            segs,
            bbox,
            stroke: Some(_),
            ..
        } = p
        else {
            continue;
        };
        let [x0, y0, x1, y1] = *bbox;
        if x1 - x0 < 20.0
            || y1 - y0 < 20.0
            || !is_rect(segs, *bbox)
            || boxes.iter().any(|b| same_box(*b, *bbox))
            || tick_sides(scene, *bbox) < 2
        {
            continue;
        }
        boxes.push(*bbox);
        let mut f = Frame {
            id: frames.len(),
            bbox: *bbox,
            clips: vec![],
            axes: vec![],
            grid: vec![],
            data: vec![],
        };
        for q in &scene.primitives {
            let (z, clip, qb) = match q {
                Primitive::Path { z, clip, bbox, .. } | Primitive::Image { z, clip, bbox, .. } => {
                    (*z, *clip, *bbox)
                }
                Primitive::Glyph { .. } => continue,
            };
            // centre inside: a marker on the frame edge sticks out of it
            let (cx, cy) = ((qb[0] + qb[2]) / 2.0, (qb[1] + qb[3]) / 2.0);
            let inside = cx >= x0 - TOL && cy >= y0 - TOL && cx <= x1 + TOL && cy <= y1 + TOL;
            // the frame's own box, and anything that covers it (page background), is not data
            let covers =
                qb[0] <= x0 + TOL && qb[1] <= y0 + TOL && qb[2] >= x1 - TOL && qb[3] >= y1 - TOL;
            if clip.is_some() || !inside || covers {
                continue;
            }
            if is_grid(q, *bbox) {
                f.grid.push(z);
            } else {
                f.data.push(z);
            }
        }
        frames.push(f);
    }
    // frames that hold nothing are not axes
    frames.retain(|f| !f.data.is_empty() || !f.grid.is_empty());
    for (i, f) in frames.iter_mut().enumerate() {
        f.id = i;
    }
    frames
}

// ---------------------------------------------------------------- axes

const TOL: f64 = 0.05;

fn axis(
    scene: &Scene,
    frame: &Frame,
    side: Side,
    texts: &[TextRun],
    used: &mut [bool],
) -> Option<Axis> {
    let [x0, y0, x1, y1] = frame.bbox;
    // tick marks: short axis-parallel segments touching this side, not clipped to the frame
    let mut seen: BTreeMap<i64, usize> = BTreeMap::new();
    let mut ticks: Vec<Tick> = Vec::new();
    for p in &scene.primitives {
        let Primitive::Path {
            z,
            clip,
            segs,
            stroke,
            ..
        } = p
        else {
            continue;
        };
        if clip.is_some_and(|c| frame.clips.contains(&c)) {
            continue;
        }
        let Some((a, b)) = segment(segs) else {
            continue;
        };
        let (along, edge_end, other_end, edge) = match side {
            Side::Bottom | Side::Top => {
                if (a[0] - b[0]).abs() > TOL {
                    continue;
                }
                let edge = if side == Side::Bottom { y0 } else { y1 };
                let (e, o) = if (a[1] - edge).abs() < TOL {
                    (a[1], b[1])
                } else {
                    (b[1], a[1])
                };
                (a[0], e, o, edge)
            }
            Side::Left | Side::Right => {
                if (a[1] - b[1]).abs() > TOL {
                    continue;
                }
                let edge = if side == Side::Left { x0 } else { x1 };
                let (e, o) = if (a[0] - edge).abs() < TOL {
                    (a[0], b[0])
                } else {
                    (b[0], a[0])
                };
                (a[1], e, o, edge)
            }
        };
        let (lo, hi) = match side {
            Side::Bottom | Side::Top => (x0, x1),
            Side::Left | Side::Right => (y0, y1),
        };
        let length = (other_end - edge_end).abs();
        if (edge_end - edge).abs() > TOL || !(0.5..=15.0).contains(&length) {
            continue;
        }
        if along < lo - TOL || along > hi + TOL {
            continue;
        }
        let outward_sign = match side {
            Side::Bottom | Side::Left => -1.0,
            Side::Top | Side::Right => 1.0,
        };
        let inward = (other_end - edge_end) * outward_sign < 0.0;
        // a tick is often drawn twice (fill + stroke): keep one, preferring the stroke
        let k = key(along);
        match seen.get(&k) {
            Some(&i) => {
                if stroke.is_some() && ticks[i].length <= length {
                    ticks[i].z = *z;
                    ticks[i].length = length;
                }
            }
            None => {
                seen.insert(k, ticks.len());
                ticks.push(Tick {
                    z: *z,
                    pos: along,
                    length: round(length),
                    major: true,
                    inward,
                    label: None,
                    value: None,
                });
            }
        }
    }
    // a value label centred just outside the side at `pos`
    let labelled = |pos: f64| {
        texts.iter().any(|r| {
            if used[r.id] || r.value.is_none() || !r.is_horizontal() {
                return false;
            }
            let [rx0, ry0, rx1, ry1] = r.bbox;
            let [cx, cy] = r.center();
            let reach = 15.0 + 0.6 * r.size + 4.0;
            match side {
                // centred on the mark (tighter than for label assignment)
                Side::Bottom => {
                    ry1 < y0 + 0.5 && ry1 > y0 - reach && (cx - pos).abs() < 0.3 * r.size
                }
                Side::Top => ry0 > y1 - 0.5 && ry0 < y1 + reach && (cx - pos).abs() < 0.3 * r.size,
                Side::Left => rx1 < x0 + 0.5 && rx1 > x0 - reach && (cy - pos).abs() < 0.3 * r.size,
                Side::Right => {
                    rx0 > x1 - 0.5 && rx0 < x1 + reach && (cy - pos).abs() < 0.3 * r.size
                }
            }
        })
    };
    // Tick marks are drawn in one colour (the axis colour); where the data is not clipped,
    // marks of another colour ending on the edge are data (error bars), not ticks, unless
    // labelled and tick-sized (major and minor ticks can differ in colour, e.g. after matplotlib's
    // tick_params(colors=...), which colours the major ticks only).
    {
        let colour = |t: &Tick| match &scene.primitives[t.z] {
            Primitive::Path {
                stroke: Some(s), ..
            } => Some(s.paint.color.clone()),
            Primitive::Path { fill: Some(f), .. } => Some(f.color.clone()),
            _ => None,
        };
        let mut count: BTreeMap<Option<String>, usize> = BTreeMap::new();
        for t in &ticks {
            *count.entry(colour(t)).or_default() += 1;
        }
        // most common colour; ties go to the first in order (deterministic)
        if let Some(main) = count
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|c| c.0.clone())
        {
            // another colour's mark stays if labelled and tick-sized (a major tick is at
            // most about twice a minor one; an error bar from the edge is much longer)
            let lmain = ticks
                .iter()
                .filter(|t| colour(t) == main)
                .map(|t| t.length)
                .fold(0.0, f64::max);
            // ... and no labelled mark of the main colour next to it takes that label
            let main_labelled: Vec<f64> = ticks
                .iter()
                .filter(|t| colour(t) == main && labelled(t.pos))
                .map(|t| t.pos)
                .collect();
            ticks.retain(|t| {
                colour(t) == main
                    || (labelled(t.pos)
                        && t.length <= 2.5 * lmain + 0.5
                        && main_labelled.iter().all(|p| (p - t.pos).abs() > 6.0))
            });
        }
    }
    // Marks longer than the longest mostly-labelled tick length are not ticks either (equal
    // error bars at the frame edge, e.g. a profile's x errors).
    {
        // Tick marks come in a few lengths (major, minor). Where the data is not clipped, an
        // error bar or a line can also end on the frame edge: an unlabelled mark whose length no
        // other mark shares is not a tick.
        if ticks.len() >= 4 {
            let mut count: BTreeMap<i64, usize> = BTreeMap::new();
            for t in &ticks {
                *count.entry(key(t.length)).or_default() += 1;
            }
            let keep: Vec<bool> = ticks
                .iter()
                .map(|t| count[&key(t.length)] >= 2 || labelled(t.pos))
                .collect();
            if keep.iter().filter(|k| **k).count() >= 2 {
                let mut i = 0;
                ticks.retain(|_| {
                    i += 1;
                    keep[i - 1]
                });
            }
        }
        let mut groups: BTreeMap<i64, (usize, usize)> = BTreeMap::new(); // length -> (n, labelled)
        for t in &ticks {
            let g = groups.entry(key(t.length)).or_default();
            g.0 += 1;
            g.1 += labelled(t.pos) as usize;
        }
        if let Some((&major, _)) = groups
            .iter()
            .rev()
            .find(|(_, (n, l))| *l >= 1 && 2 * l > *n)
        {
            ticks.retain(|t| key(t.length) <= major);
        }
    }
    if ticks.is_empty() {
        return None;
    }
    ticks.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    let lmax = ticks.iter().map(|t| t.length).fold(0.0, f64::max);
    for t in &mut ticks {
        t.major = t.length > 0.8 * lmax;
    }
    let out_len = ticks
        .iter()
        .filter(|t| !t.inward)
        .map(|t| t.length)
        .fold(0.0, f64::max);

    // labels: runs just outside the side, centred on a tick; numbers first, text
    // (categories) only if no number labels the side. Minor ticks take number labels
    // only (log axes spanning less than a decade label minor ticks, "3×10^{1}").
    let mut cands: Vec<(bool, f64, usize, usize)> = Vec::new(); // (is text, distance, tick, run)
    let mut far: Vec<bool> = Vec::new(); // number label only within the wider PAW reach
    for (ti, t) in ticks.iter().enumerate() {
        for r in texts.iter().filter(|r| {
            !used[r.id]
                && (r.is_horizontal() || rotated_ok(r, side))
                && (t.major || r.value.is_some())
        }) {
            let [rx0, ry0, rx1, ry1] = r.bbox;
            let [_, cy] = r.center();
            let cx = anchor(r, side);
            // tick length + label pad (matplotlib: 3.5 pt) + a little; PAW writes the number
            // labels of a log axis lower (room for exponents), about a label height more,
            // used only where the near reach finds fewer than two number labels
            let near = out_len + 0.6 * r.size + 4.0;
            let reach = if r.value.is_some() {
                out_len + 1.2 * r.size + 4.0
            } else {
                near
            };
            let half_w = if r.is_horizontal() {
                0.5 * (rx1 - rx0) + 0.3 * r.size
            } else {
                0.6 * r.size
            };
            // a bottom/top label reaches into the frame's x span; the y labels of a
            // panel below (ratio plots) end left of it
            let inside_x = rx1 > x0 + 0.5 && rx0 < x1 - 0.5;
            let d = match side {
                Side::Bottom if ry1 < y0 + 0.5 && ry1 > y0 - reach && inside_x => {
                    ((cx - t.pos).abs() < half_w).then(|| (cx - t.pos).abs())
                }
                Side::Top if ry0 > y1 - 0.5 && ry0 < y1 + reach && inside_x => {
                    ((cx - t.pos).abs() < half_w).then(|| (cx - t.pos).abs())
                }
                Side::Left if rx1 < x0 + 0.5 && rx1 > x0 - reach => {
                    ((cy - t.pos).abs() < 0.6 * r.size).then(|| (cy - t.pos).abs())
                }
                Side::Right if rx0 > x1 - 0.5 && rx0 < x1 + reach => {
                    ((cy - t.pos).abs() < 0.6 * r.size).then(|| (cy - t.pos).abs())
                }
                _ => None,
            };
            if let Some(d) = d {
                let gap = match side {
                    Side::Bottom => y0 - ry1,
                    Side::Top => ry0 - y1,
                    Side::Left => x0 - rx1,
                    Side::Right => rx0 - x1,
                };
                cands.push((r.value.is_none(), d, ti, r.id));
                far.push(gap > near);
            }
        }
    }
    let mut near_runs: Vec<usize> = cands
        .iter()
        .zip(&far)
        .filter(|(c, f)| !c.0 && !**f)
        .map(|(c, _)| c.3)
        .collect();
    near_runs.sort_unstable();
    near_runs.dedup();
    if near_runs.len() >= 2 {
        let keep: Vec<bool> = far.iter().map(|f| !f).collect();
        let mut i = 0;
        cands.retain(|_| {
            i += 1;
            keep[i - 1]
        });
    }
    if cands.iter().any(|c| !c.0) {
        cands.retain(|c| !c.0);
    }
    // major ticks pick first; minor ticks only take labels left over
    cands.sort_by(|a, b| {
        (!ticks[a.2].major)
            .cmp(&!ticks[b.2].major)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    let mut run_taken = vec![false; texts.len()];
    for (_, _, ti, ri) in cands {
        if ticks[ti].label.is_none() && !run_taken[ri] {
            ticks[ti].label = Some(ri);
            ticks[ti].value = texts[ri].value;
            run_taken[ri] = true;
        }
    }
    let labelled: Vec<usize> = ticks.iter().filter_map(|t| t.label).collect();
    for r in &labelled {
        used[*r] = true;
    }
    let mut categorical =
        !labelled.is_empty() && labelled.iter().all(|r| texts[*r].value.is_none());
    let mut categories: Vec<Category> = if categorical {
        ticks
            .iter()
            .filter_map(|t| {
                t.label.map(|r| Category {
                    label: texts[r].text.clone(),
                    run: r,
                    pos: t.pos,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    if labelled.is_empty() {
        // ROOT labels the bins of a category axis: ticks at the bin edges, each label centred
        // between two neighbouring ticks
        categories = between_ticks(frame.bbox, side, &ticks, texts, used, out_len);
        categorical = !categories.is_empty();
    }

    // offset text at the axis end ("1e3", "×10^{3}")
    let multiplier = offset_text(frame.bbox, side, texts, used);
    if let Some(m) = multiplier {
        for t in &mut ticks {
            t.value = t.value.map(|v| v * m);
        }
    }
    let calibration = calibrate(&ticks, texts);
    let lim = calibration.as_ref().map(|c| {
        let (a, b) = match side {
            Side::Bottom | Side::Top => (x0, x1),
            Side::Left | Side::Right => (y0, y1),
        };
        [round_sig(c.value(a)), round_sig(c.value(b))]
    });
    Some(Axis {
        side,
        ticks,
        calibration,
        lim,
        title: None,
        title_run: None,
        name: None,
        unit: None,
        multiplier,
        categorical,
        categories,
    })
}

/// Rotated tick labels: only under or over a frame (long x category labels).
fn rotated_ok(r: &TextRun, side: Side) -> bool {
    matches!(side, Side::Bottom | Side::Top) && r.angle.abs() > 1.0 && r.angle.abs() < 91.0
}

/// Where a label is attached along a bottom or top axis: the centre of a horizontal label,
/// else the end nearest the axis (a rotated label hangs from its tick by that end; text
/// reading up to the right ends at its top right, text reading down to the right starts at
/// its top left).
fn anchor(r: &TextRun, side: Side) -> f64 {
    let [rx0, _, rx1, _] = r.bbox;
    if r.is_horizontal() || (r.angle.abs() - 90.0).abs() < 1.0 {
        return r.center()[0];
    }
    match (side, r.angle > 0.0) {
        (Side::Bottom, true) | (Side::Top, false) => rx1,
        _ => rx0,
    }
}

/// Text labels centred between neighbouring major ticks, just outside `side` (category bins
/// drawn with ticks at their edges). Every bin but at most one must carry a label; the labels
/// are marked used.
fn between_ticks(
    fb: [f64; 4],
    side: Side,
    ticks: &[Tick],
    texts: &[TextRun],
    used: &mut [bool],
    out_len: f64,
) -> Vec<Category> {
    let [x0, y0, x1, y1] = fb;
    let edges: Vec<f64> = ticks.iter().filter(|t| t.major).map(|t| t.pos).collect();
    if edges.len() < 3 {
        return Vec::new();
    }
    // candidates per bin; labels of one axis are written at one angle, which keeps out a
    // horizontal axis title that ends under the last bin of rotated labels
    let style = |r: &TextRun| r.angle.round() as i64;
    let mut per_bin: Vec<(f64, Vec<(f64, usize)>)> = Vec::new();
    for w in edges.windows(2) {
        let (mid, half) = (0.5 * (w[0] + w[1]), 0.5 * (w[1] - w[0]));
        let cands = texts
            .iter()
            .filter(|r| {
                !used[r.id] && (r.is_horizontal() || rotated_ok(r, side)) && r.value.is_none()
            })
            .filter_map(|r| {
                let [rx0, ry0, rx1, ry1] = r.bbox;
                let [_, cy] = r.center();
                let cx = anchor(r, side);
                let reach = out_len + 1.2 * r.size + 6.0;
                let (outside, c) = match side {
                    Side::Bottom => (ry1 < y0 + 0.5 && ry1 > y0 - reach, cx),
                    Side::Top => (ry0 > y1 - 0.5 && ry0 < y1 + reach, cx),
                    Side::Left => (rx1 < x0 + 0.5 && rx1 > x0 - reach, cy),
                    Side::Right => (rx0 > x1 - 0.5 && rx0 < x1 + reach, cy),
                };
                let d = (c - mid).abs();
                (outside && d < 0.25 * half.abs()).then_some((d, r.id))
            })
            .collect();
        per_bin.push((mid, cands));
    }
    let mut votes: BTreeMap<i64, usize> = BTreeMap::new();
    for (_, c) in &per_bin {
        let keys: std::collections::BTreeSet<_> =
            c.iter().map(|(_, r)| style(&texts[*r])).collect();
        for k in keys {
            *votes.entry(k).or_default() += 1;
        }
    }
    let Some(best_style) = votes
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map(|v| *v.0)
    else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (mid, c) in per_bin {
        if let Some((_, r)) = c
            .into_iter()
            .filter(|(_, r)| style(&texts[*r]) == best_style)
            .min_by(|a, b| a.0.total_cmp(&b.0))
        {
            found.push(Category {
                label: texts[r].text.clone(),
                run: r,
                pos: mid,
            });
        }
    }
    if found.len() + 1 < edges.len() - 1 || found.len() < 2 {
        return Vec::new();
    }
    for c in &found {
        used[c.run] = true;
    }
    found
}

/// Round to 12 significant digits (hides float noise of the inverse map).
fn round_sig(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let p = 11 - v.abs().log10().floor() as i32;
    let f = 10f64.powi(p);
    (v * f).round() / f
}

fn offset_text(fb: [f64; 4], side: Side, texts: &[TextRun], used: &mut [bool]) -> Option<f64> {
    let [x0, y0, x1, y1] = fb;
    let (w, h) = (x1 - x0, y1 - y0);
    for r in texts.iter() {
        if used[r.id] || !r.is_horizontal() {
            continue;
        }
        let t = r.text.replace(' ', "");
        let looks = t.starts_with("1e")
            || t.starts_with("×10")
            || t.starts_with("x10")
            || t.starts_with("1e\u{2212}");
        if !looks {
            continue;
        }
        let [cx, cy] = r.center();
        let near = match side {
            Side::Bottom => cx > x1 - 0.25 * w && cy < y0,
            Side::Left => cy > y1 && cx < x0 + 0.25 * w,
            Side::Right => cy > y1 && cx > x1 - 0.25 * w,
            Side::Top => false,
        };
        if !near {
            continue;
        }
        let parts: Vec<Part> = r
            .parts
            .iter()
            .map(|p| Part {
                text: p.text.trim_start_matches(['×', 'x']).to_string(),
                script: p.script,
            })
            .collect();
        if let Some(v) = text::parse_number(&parts) {
            used[r.id] = true;
            let _ = h;
            return Some(v);
        }
    }
    None
}

/// A log axis spanning less than a decade or two, labelled at one power of ten only (ROOT):
/// the unlabelled ticks next to it are read as 2..9 × 10^n and must fit a log line.
fn log_from_one_decade(ticks: &[Tick], value: f64, pos: f64) -> Option<Calibration> {
    let e = value.log10();
    if value <= 0.0 || (e - e.round()).abs() > 1e-9 {
        return None;
    }
    let e = e.round();
    let at = ticks.iter().position(|t| (t.pos - pos).abs() < 1e-6)?;
    let mut pts: Vec<(f64, f64)> = vec![(e, pos)];
    // below the label: 9, 8, ..., 2 × 10^(e-1), 10^(e-1), 9 × 10^(e-2), ...
    let down = |i: usize| -> f64 {
        let (d, k) = ((i / 9) as f64, i % 9);
        e - 1.0 - d + ((9 - k) as f64).log10()
    };
    for (i, t) in ticks[at + 1..].iter().enumerate() {
        // values above 10^e: 2..9 × 10^e, 10^(e+1), 2..9 × 10^(e+1), ...
        let (d, k) = (i / 9, i % 9);
        let v = if k == 8 {
            e + d as f64 + 1.0
        } else {
            e + d as f64 + ((k + 2) as f64).log10()
        };
        pts.push((v, t.pos));
    }
    for (i, t) in ticks[..at].iter().rev().enumerate() {
        pts.push((down(i), t.pos));
    }
    if pts.len() < 4 {
        return None;
    }
    let (offset, slope, res) = fit(&pts);
    if !slope.is_finite() || slope == 0.0 || res > 0.3 {
        return None;
    }
    Some(Calibration {
        scale: Scale::Log,
        offset,
        slope,
        residual_pt: round(res),
        n: 1,
    })
}

fn fit(pts: &[(f64, f64)]) -> (f64, f64, f64) {
    // least squares pos = offset + slope * t; returns (offset, slope, max residual)
    let n = pts.len() as f64;
    let (st, sp) = pts.iter().fold((0.0, 0.0), |(a, b), (t, p)| (a + t, b + p));
    let (mt, mp) = (st / n, sp / n);
    let (sxx, sxy) = pts.iter().fold((0.0, 0.0), |(a, b), (t, p)| {
        (a + (t - mt) * (t - mt), b + (t - mt) * (p - mp))
    });
    let slope = sxy / sxx;
    let offset = mp - slope * mt;
    let res = pts
        .iter()
        .map(|(t, p)| (offset + slope * t - p).abs())
        .fold(0.0, f64::max);
    (offset, slope, res)
}

fn calibrate(ticks: &[Tick], texts: &[TextRun]) -> Option<Calibration> {
    let pts: Vec<(f64, f64, usize)> = ticks
        .iter()
        .filter_map(|t| Some((t.value?, t.pos, t.label?)))
        .collect();
    let mut distinct: Vec<i64> = pts.iter().map(|p| key(p.0 * 1e3)).collect();
    distinct.dedup();
    if distinct.len() == 1 {
        return log_from_one_decade(ticks, pts[0].0, pts[0].1);
    }
    if distinct.len() < 2 {
        return None;
    }
    let lin: Vec<(f64, f64)> = pts.iter().map(|p| (p.0, p.1)).collect();
    let (lo, ls, lr) = fit(&lin);
    let log = if pts.iter().all(|p| p.0 > 0.0) {
        let l: Vec<(f64, f64)> = pts.iter().map(|p| (p.0.log10(), p.1)).collect();
        Some(fit(&l))
    } else {
        None
    };
    // With only two labels both fits are exact; powers of ten written as 10^{n} mean log.
    let pow10_labels = pts.iter().all(|p| {
        texts[p.2].parts.iter().any(|q| q.script == Script::Super) && texts[p.2].text.contains("10")
    });
    // ... and so do unlabelled ticks at 2..9 × 10^n (log minor ticks, e.g. ROOT labelling
    // only "1" and "10")
    let log_minors = log.is_some_and(|(o, sl, _)| {
        let free: Vec<f64> = ticks
            .iter()
            .filter(|t| t.label.is_none())
            .map(|t| t.pos)
            .collect();
        free.len() >= 4
            && 5 * free
                .iter()
                .filter(|pos| {
                    let v = (*pos - o) / sl; // log10 of the value
                    let m = 10f64.powf(v - v.floor()); // mantissa in [1, 10)
                    let k = m.round();
                    (2.0..=9.0).contains(&k)
                        && (sl * ((k * 10f64.powf(v.floor())).log10() - v)).abs() < 0.3
                })
                .count()
                >= 4 * free.len()
    });
    let choose_log = match log {
        Some((_, _, gr)) if pts.len() == 2 => {
            pow10_labels || log_minors || gr + 1e-9 < lr && lr > 0.05
        }
        Some((_, _, gr)) => gr < lr,
        None => false,
    };
    let (mut scale, (mut offset, mut slope, mut res)) = if choose_log {
        (Scale::Log, log.unwrap())
    } else {
        (Scale::Linear, (lo, ls, lr))
    };
    let mut n = pts.len();
    // The labelled ticks must form an even sequence (equal steps in value, or in log10 of the
    // value): a fit off by more than a tenth of the label spacing means a label was misread
    // (raster input). With four labels or more, the one label whose removal leaves an even
    // sequence is dropped; otherwise there is no calibration.
    let mut pos: Vec<f64> = pts.iter().map(|p| p.1).collect();
    pos.sort_by(f64::total_cmp);
    let mut gaps: Vec<f64> = pos
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|g| *g > TOL)
        .collect();
    gaps.sort_by(f64::total_cmp);
    let tol = gaps.get(gaps.len() / 2).map_or(f64::INFINITY, |g| 0.1 * g);
    if res > tol {
        if pts.len() < 4 {
            return None;
        }
        // in either scale: the misread label may have decided the scale (a "3" among
        // 1, 10, 100 fits a line better than a log)
        let scales: &[Scale] = if pts.iter().all(|p| p.0 > 0.0) {
            &[Scale::Linear, Scale::Log]
        } else {
            &[Scale::Linear]
        };
        let pts = &pts;
        let (sc, best) = scales
            .iter()
            .flat_map(|sc| {
                let t = |v: f64| if *sc == Scale::Log { v.log10() } else { v };
                (0..pts.len()).map(move |skip| {
                    let rest: Vec<(f64, f64)> = pts
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != skip)
                        .map(|(_, p)| (t(p.0), p.1))
                        .collect();
                    (*sc, fit(&rest))
                })
            })
            .min_by(|a, b| a.1.2.total_cmp(&b.1.2))?;
        if best.2 > tol {
            return None;
        }
        scale = sc;
        (offset, slope, res) = best;
        n -= 1;
    }
    if !slope.is_finite() || slope == 0.0 {
        return None;
    }
    Some(Calibration {
        scale,
        offset,
        slope,
        residual_pt: round(res),
        n,
    })
}

// ---------------------------------------------------------------- titles

fn split_title(t: &str) -> (String, String) {
    if let Some(i) = t.rfind(" [")
        && t.ends_with(']')
    {
        return (t[..i].to_string(), t[i + 2..t.len() - 1].to_string());
    }
    (t.to_string(), String::new())
}

fn title(fb: [f64; 4], ax: &mut Axis, texts: &[TextRun], used: &mut [bool]) {
    let [x0, y0, x1, y1] = fb;
    // outer edge of this axis' tick labels; titles may come a little closer than the labels'
    // approximate boxes suggest (ROOT puts an x title right under the last labels)
    let labels: Vec<&TextRun> = ax
        .ticks
        .iter()
        .filter_map(|t| t.label)
        .map(|i| &texts[i])
        .collect();
    // a title can be much smaller than the labels (PAW shrinks a long title to fit a short
    // ratio panel): the gap to the labels scales with the bigger of the two
    let label_size = labels.iter().map(|l| l.size).fold(0.0, f64::max);
    let mut best: Option<(f64, usize)> = None;
    for r in texts.iter() {
        if used[r.id] {
            continue;
        }
        let far = 4.0 * r.size.max(label_size);
        let [cx, cy] = r.center();
        let [rx0, ry0, rx1, ry1] = r.bbox;
        let d = match ax.side {
            Side::Bottom if r.is_horizontal() && cx > x0 && cx < x1 => {
                let edge = labels.iter().map(|l| l.bbox[1]).fold(y0, f64::min);
                (ry1 <= edge + 0.3 * r.size && ry1 > edge - 3.0 * r.size).then_some(edge - ry1)
            }
            Side::Top if r.is_horizontal() && cx > x0 && cx < x1 => {
                let edge = labels.iter().map(|l| l.bbox[3]).fold(y1, f64::max);
                (ry0 >= edge - 0.3 * r.size && ry0 < edge + 3.0 * r.size).then_some(ry0 - edge)
            }
            // ROOT sizes the title offset from the labels' real widths, so a rotated title
            // can reach into the widest labels' approximate boxes
            Side::Left if r.is_vertical() && cy > y0 && cy < y1 => {
                let edge = labels.iter().map(|l| l.bbox[0]).fold(x0, f64::min);
                (rx1 <= edge + 0.6 * r.size && rx1 > edge - far).then_some(edge - rx1)
            }
            // ROOT's colour-bar title can reach into the widest labels' approximate boxes
            Side::Right
                if (r.is_vertical() || (r.angle + 90.0).abs() < 1.0) && cy > y0 && cy < y1 =>
            {
                let edge = labels.iter().map(|l| l.bbox[2]).fold(x1, f64::max);
                (rx0 >= edge - 0.6 * r.size && rx0 < edge + far).then_some(rx0 - edge)
            }
            _ => None,
        };
        if let Some(d) = d
            && best.is_none_or(|(bd, _)| d < bd)
        {
            best = Some((d, r.id));
        }
    }
    if let Some((_, i)) = best {
        used[i] = true;
        let t = texts[i].text.clone();
        let (name, unit) = split_title(&t);
        ax.title = Some(t);
        ax.title_run = Some(i);
        ax.name = Some(name);
        ax.unit = Some(unit);
    }
}

// ---------------------------------------------------------------- legends

/// Marker signature: the segment ops and the size of a small closed path.
/// Marker shape signature: segment ops and bbox size, e.g. "MLLLZ:5.7x5.7".
pub fn marker_sig(segs: &[Seg], bbox: [f64; 4]) -> String {
    let ops: String = segs
        .iter()
        .map(|s| match s {
            Seg::M(_) => 'M',
            Seg::L(_) => 'L',
            Seg::Q(_) => 'Q',
            Seg::C(_) => 'C',
            Seg::Z => 'Z',
        })
        .collect();
    format!("{ops}:{:.1}x{:.1}", bbox[2] - bbox[0], bbox[3] - bbox[1])
}

/// Style of a set of primitives (a legend handle or a data series' members).
pub fn style_of(scene: &Scene, zs: &[usize]) -> Style {
    let mut st = Style::default();
    for z in zs {
        let Some(Primitive::Path {
            segs,
            bbox,
            fill,
            stroke,
            ..
        }) = scene.primitives.get(*z)
        else {
            continue;
        };
        let small = bbox[2] - bbox[0] < 12.0 && bbox[3] - bbox[1] < 12.0;
        let line = segment(segs).is_some() || !segs.iter().any(|s| matches!(s, Seg::Z));
        if let Some(s) = stroke
            && line
            && !small
        {
            st.stroke = Some(s.paint.color.clone());
            st.stroke_width = Some(s.width);
            st.dash = s.dash.clone();
        } else if small && segs.iter().any(|s| matches!(s, Seg::Z | Seg::C(_))) {
            st.marker = Some(marker_sig(segs, *bbox));
            if let Some(f) = fill {
                st.fill = Some(f.color.clone());
            } else if let Some(s) = stroke {
                st.stroke.get_or_insert(s.paint.color.clone());
            }
        } else if let Some(f) = fill
            && !small
        {
            st.fill = Some(f.color.clone());
        } else if let Some(s) = stroke {
            st.stroke.get_or_insert(s.paint.color.clone());
            st.stroke_width.get_or_insert(s.width);
        }
    }
    st
}

/// Does a legend box `b` hold an entry with bounding box `e`? It must enclose its left edge
/// and its height; long labels may run past the right edge of a box sized too small (ROOT
/// sizes the box from its own text estimate), so most but not all of it is enough.
/// Does box `b` hold all of frame `f` (a pad or page background, not a legend box)?
fn holds_frame(b: [f64; 4], f: [f64; 4]) -> bool {
    b[0] <= f[0] + TOL && b[1] <= f[1] + TOL && b[2] >= f[2] - TOL && b[3] >= f[3] - TOL
}

/// Is segment a-b perpendicular to an edge of frame `f`, with one end on it?
fn tick_like(f: [f64; 4], a: [f64; 2], b: [f64; 2]) -> bool {
    let on = |v: f64, e: f64| (v - e).abs() < 0.05;
    let within = |v: f64, lo: f64, hi: f64| v > lo - 0.05 && v < hi + 0.05;
    if (a[0] - b[0]).abs() < 1e-3 && within(a[0], f[0], f[2]) {
        [a[1], b[1]].iter().any(|y| on(*y, f[1]) || on(*y, f[3]))
    } else if (a[1] - b[1]).abs() < 1e-3 && within(a[1], f[1], f[3]) {
        [a[0], b[0]].iter().any(|x| on(*x, f[0]) || on(*x, f[2]))
    } else {
        false
    }
}

/// Does box `b` lie inside frame `f` with a side on one of its edges (bars on their
/// baseline)? Legend boxes and handles float inside the frame.
fn on_edge(f: [f64; 4], b: [f64; 4]) -> bool {
    let inside = b[0] > f[0] - 0.5 && b[1] > f[1] - 0.5 && b[2] < f[2] + 0.5 && b[3] < f[3] + 0.5;
    inside && (0..4).any(|i| (b[i] - f[i]).abs() < 0.5)
}

fn holds(b: [f64; 4], e: [f64; 4]) -> bool {
    b[0] < e[0] && b[1] < e[1] && b[3] > e[3] && b[2] - e[0] > 0.6 * (e[2] - e[0])
}

/// Largest drawing-order distance between a legend label and its handle inside unclipped data.
const HANDLE_Z: usize = 12;

fn legends(scene: &Scene, frames: &[Frame], texts: &[TextRun], used: &mut [bool]) -> Vec<Legend> {
    // primitives clipped to a frame are data; in an unclipped frame a handle may sit among
    // the data, so those are candidates too
    let in_frame_data: std::collections::BTreeSet<usize> = frames
        .iter()
        .filter(|f| !f.clips.is_empty())
        .flat_map(|f| f.data.iter().chain(&f.grid).copied())
        .collect();
    let unclipped_data: std::collections::BTreeSet<usize> = frames
        .iter()
        .filter(|f| f.clips.is_empty())
        .flat_map(|f| f.data.iter().copied())
        .collect();
    // vertices of the polylines among unclipped data: a marker sitting on one is a data
    // point, not a legend handle (a panel label "(b)" next to the last point of a curve)
    let on_curve: std::collections::BTreeSet<(i64, i64)> = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Path {
                z,
                segs,
                fill: None,
                ..
            } if unclipped_data.contains(z) && segs.len() >= 3 => Some(segs),
            _ => None,
        })
        .filter(|segs| segs.iter().all(|s| matches!(s, Seg::M(_) | Seg::L(_))))
        .flat_map(|segs| {
            segs.iter().filter_map(|s| match s {
                Seg::M(p) | Seg::L(p) => Some((key(p[0]), key(p[1]))),
                _ => None,
            })
        })
        .collect();
    let mut entries: Vec<(LegendEntry, [f64; 4])> = Vec::new();
    for r in texts.iter() {
        if used[r.id] || !r.is_horizontal() {
            continue;
        }
        let s = r.size;
        let mid = r.origin[1] + 0.3 * s;
        let x_text = r.bbox[0];
        // inside a legend box, handles are drawn after the box; anything before it is data
        // the legend covers (renderers that do not clip the data, ROOT)
        let box_before = scene
            .primitives
            .iter()
            .filter_map(|p| match p {
                Primitive::Path {
                    z,
                    bbox,
                    fill: Some(_),
                    segs,
                    ..
                } if segs.iter().any(|s| matches!(s, Seg::Z))
                    && holds(*bbox, r.bbox)
                    && !frames.iter().any(|f| {
                        same_box(f.bbox, *bbox)
                            || on_edge(f.bbox, *bbox)
                            || holds_frame(*bbox, f.bbox)
                    })
                    && (bbox[2] - bbox[0]) < scene.size[0] * 0.9 =>
                {
                    Some(*z)
                }
                _ => None,
            })
            .max()
            .unwrap_or(0);
        // a legend draws its labels after its box: text drawn before the box is data text the
        // legend covers (e.g. the value labels of bars)
        if r.glyphs.iter().all(|g| *g < box_before) {
            continue;
        }
        let mut handle = Vec::new();
        for p in &scene.primitives {
            let Primitive::Path { z, bbox, segs, .. } = p else {
                continue;
            };
            if in_frame_data.contains(z) || *z < box_before {
                continue;
            }
            // among unclipped data, a handle is drawn next to its label (an entry is drawn as
            // label and handle together), not with the data much earlier
            let (g0, g1) = (
                r.glyphs.iter().copied().min().unwrap_or(0),
                r.glyphs.iter().copied().max().unwrap_or(0),
            );
            let after = *z > g1 && *z - g1 <= HANDLE_Z;
            if unclipped_data.contains(z) && !after && !(*z < g0 && g0 - *z <= HANDLE_Z) {
                continue;
            }
            // data standing on a frame edge (a bar on its baseline) is not a handle
            if unclipped_data.contains(z) && frames.iter().any(|f| on_edge(f.bbox, *bbox)) {
                continue;
            }
            let centre = (
                key((bbox[0] + bbox[2]) / 2.0),
                key((bbox[1] + bbox[3]) / 2.0),
            );
            if unclipped_data.contains(z)
                && segs.iter().any(|s| matches!(s, Seg::Z))
                && on_curve.contains(&centre)
            {
                continue;
            }
            // a short straight segment is a tick mark (e.g. of a colour bar), not a handle;
            // legend line handles are about two font sizes long
            if segment(segs).is_some_and(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < s) {
                continue;
            }
            // nor is a segment standing on a frame edge (a tick mark, maybe drawn again)
            if segment(segs).is_some_and(|(a, b)| frames.iter().any(|f| tick_like(f.bbox, a, b))) {
                continue;
            }
            let cy = (bbox[1] + bbox[3]) / 2.0;
            let (w, h) = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
            // handles sit just left of the label: matplotlib centres them about 1.8 font sizes
            // left (handle length 2, pad 0.8), ROOT's margin column puts a marker about 2.6 and
            // a line's start about 4.4 font sizes left
            if bbox[2] <= x_text + 0.1
                && bbox[2] > x_text - 3.0 * s
                && bbox[0] > x_text - 6.0 * s
                && (cy - mid).abs() < 0.6 * s
                && h < 2.0 * s
                && w > 0.0
            {
                handle.push(*z);
            }
        }
        // unclipped: handles drawn right after the label win over data drawn just before it
        let g1 = r.glyphs.iter().copied().max().unwrap_or(0);
        if handle.iter().any(|z| *z > g1 && unclipped_data.contains(z)) {
            handle.retain(|z| *z > g1 || !unclipped_data.contains(z));
        }
        if handle.is_empty() {
            continue;
        }
        used[r.id] = true;
        let style = style_of(scene, &handle);
        let mut bb = r.bbox;
        for z in &handle {
            if let Some(b) = bbox_of(&scene.primitives[*z]) {
                bb = [
                    bb[0].min(b[0]),
                    bb[1].min(b[1]),
                    bb[2].max(b[2]),
                    bb[3].max(b[3]),
                ];
            }
        }
        entries.push((
            LegendEntry {
                label: r.text.clone(),
                run: r.id,
                handle,
                style,
            },
            bb,
        ));
    }
    // group entries into legends: a box drawn around them, or else one legend per frame
    let mut out: Vec<Legend> = Vec::new();
    let mut box_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (e, bb) in entries {
        let boxz = scene.primitives.iter().find_map(|p| match p {
            Primitive::Path {
                z,
                bbox,
                fill: Some(_),
                clip: None,
                segs,
                ..
            } if segs.iter().any(|s| matches!(s, Seg::Z))
                && holds(*bbox, bb)
                && !frames.iter().any(|f| {
                    f.bbox == *bbox || on_edge(f.bbox, *bbox) || holds_frame(*bbox, f.bbox)
                })
                && (bbox[2] - bbox[0]) < scene.size[0] * 0.9 =>
            {
                Some(*z)
            }
            _ => None,
        });
        let [cx, cy] = [(bb[0] + bb[2]) / 2.0, (bb[1] + bb[3]) / 2.0];
        let frame = frames
            .iter()
            .min_by(|a, b| dist(a.bbox, cx, cy).total_cmp(&dist(b.bbox, cx, cy)))
            .map(|f| f.id);
        let slot = match boxz {
            Some(bz) => *box_of.entry(bz).or_insert_with(|| {
                out.push(Legend {
                    frame,
                    box_z: Some(bz),
                    entries: vec![],
                });
                out.len() - 1
            }),
            None => match out
                .iter()
                .position(|l| l.box_z.is_none() && l.frame == frame)
            {
                Some(i) => i,
                None => {
                    out.push(Legend {
                        frame,
                        box_z: None,
                        entries: vec![],
                    });
                    out.len() - 1
                }
            },
        };
        out[slot].entries.push(e);
    }
    out
}

fn dist(b: [f64; 4], x: f64, y: f64) -> f64 {
    let dx = (b[0] - x).max(0.0).max(x - b[2]);
    let dy = (b[1] - y).max(0.0).max(y - b[3]);
    dx.hypot(dy)
}

impl Layout {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("layout serialises")
    }
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("layout serialises")
    }
    pub fn json_schema() -> String {
        serde_json::to_string_pretty(&schemars::schema_for!(Layout)).expect("schema") + "\n"
    }

    /// Short text summary: frames, axes (scale, limits, title, labelled ticks) and legends.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        for f in &self.frames {
            s += &format!(
                "frame {} [{}] data={} grid={}\n",
                f.id,
                f.bbox.map(|v| v.to_string()).join(" "),
                f.data.len(),
                f.grid.len()
            );
            for a in &f.axes {
                let cal = a.calibration.as_ref().map_or("-".into(), |c| {
                    let sc = match c.scale {
                        Scale::Linear => "linear",
                        Scale::Log => "log",
                    };
                    format!("{sc} residual={}pt n={}", c.residual_pt, c.n)
                });
                let lim = a.lim.map_or("-".into(), |l| format!("[{} {}]", l[0], l[1]));
                let labels: Vec<String> = a
                    .ticks
                    .iter()
                    .filter_map(|t| t.label.map(|r| self.texts[r].text.clone()))
                    .collect();
                let labels = if labels.is_empty() {
                    a.categories.iter().map(|c| c.label.clone()).collect()
                } else {
                    labels
                };
                let side = match a.side {
                    Side::Bottom => "bottom",
                    Side::Left => "left",
                    Side::Top => "top",
                    Side::Right => "right",
                };
                s += &format!(
                    "  axis {side} ({}) ticks={} major={} {cal} lim={lim}{}{} title={:?} labels={:?}\n",
                    a.side.dir(),
                    a.ticks.len(),
                    a.ticks.iter().filter(|t| t.major).count(),
                    a.multiplier
                        .map_or(String::new(), |m| format!(" multiplier={m}")),
                    if a.categorical { " categorical" } else { "" },
                    a.title.as_deref().unwrap_or("-"),
                    labels
                );
            }
        }
        for cb in &self.colour_bars {
            let a = &cb.axis;
            let cal = a.calibration.as_ref().map_or("-".into(), |c| {
                let sc = match c.scale {
                    Scale::Linear => "linear",
                    Scale::Log => "log",
                };
                format!("{sc} residual={}pt n={}", c.residual_pt, c.n)
            });
            s += &format!(
                "colour bar [{}] stops={} {cal} lim={} title={:?}\n",
                cb.bbox.map(|v| v.to_string()).join(" "),
                cb.stops.len(),
                a.lim.map_or("-".into(), |l| format!("[{} {}]", l[0], l[1])),
                a.title.as_deref().unwrap_or("-"),
            );
        }
        for (i, l) in self.legends.iter().enumerate() {
            s += &format!("legend {i} frame={:?} box={:?}\n", l.frame, l.box_z);
            for e in &l.entries {
                s += &format!("  {:?} {:?}\n", e.label, e.style);
            }
        }
        if !self.other_texts.is_empty() {
            let t: Vec<&str> = self
                .other_texts
                .iter()
                .map(|i| self.texts[*i].text.as_str())
                .collect();
            s += &format!("other texts {t:?}\n");
        }
        s
    }
}
