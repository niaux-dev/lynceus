//! Extractions as Mneme items (the Daedalus common data model, `mneme/plot/1` with a
//! `mneme/record/1` record): stage `extracted`, method `direct` (values computed from the
//! figure's own vector drawing through the axis calibration), the input file as source.
//!
//! The description says what was drawn (panels, axes, series and their marks) and the data
//! table holds one row per point or bin, so the item compares directly with any other Mneme
//! item of the same plot, whoever made it.

use lynceus_extract::{AxisInfo, Extraction, Series};
use lynceus_layout::{Scale, Side};
use mneme::{Column, ColumnData, Origin, PlotDescription, Table};
use serde_json::{Value, json};

/// Who may see an extracted item. Lynceus cannot know this for a figure from an unknown
/// author, so callers always say it.
#[derive(Debug, Clone, PartialEq)]
pub struct Confidentiality {
    /// "open", "internal" or "restricted".
    pub level: String,
    /// Access groups, required unless the level is "open".
    pub groups: Vec<String>,
}

impl Confidentiality {
    pub fn open() -> Self {
        Confidentiality {
            level: "open".into(),
            groups: vec![],
        }
    }

    /// Parse "open" or "<level>:<group>[,<group>...]".
    pub fn parse(s: &str) -> Result<Self, String> {
        let (level, groups) = s.split_once(':').unwrap_or((s, ""));
        let mut groups: Vec<String> = groups
            .split(',')
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(String::from)
            .collect();
        groups.sort();
        groups.dedup();
        match level {
            "open" if groups.is_empty() => Ok(Confidentiality::open()),
            "open" => Err("an open item has no access groups".into()),
            "internal" | "restricted" if !groups.is_empty() => Ok(Confidentiality {
                level: level.into(),
                groups,
            }),
            "internal" | "restricted" => Err(format!(
                "a {level} item needs access groups: {level}:<group>[,<group>...]"
            )),
            _ => Err(format!(
                "confidentiality {level:?}: use open, internal:<groups> or restricted:<groups>"
            )),
        }
    }
}

/// Options for [`to_item`].
#[derive(Debug, Clone)]
pub struct ItemOptions {
    pub confidentiality: Confidentiality,
    /// Creation time (RFC 3339 UTC); now if None.
    pub at: Option<String>,
    /// Item title.
    pub title: Option<String>,
}

/// Items up to this many data cells (rows × columns) are written as JSON, larger ones as
/// Parquet: the rule of the Daedalus libraries (Mneme's `save`).
pub const JSON_MAX_CELLS: usize = 1000;

/// File suffix an item is written with: ".mneme.json" when small, else ".mneme.parquet".
pub fn file_suffix(item: &mneme::Item) -> &'static str {
    let cols = item.data.columns.len();
    let rows = item.data.columns.first().map_or(0, |c| c.data.len());
    if rows * cols <= JSON_MAX_CELLS {
        ".mneme.json"
    } else {
        ".mneme.parquet"
    }
}

/// The extraction as a Mneme plot item.
pub fn to_item(x: &Extraction, opts: &ItemOptions) -> Result<mneme::Item, mneme::Error> {
    let mut panels = Vec::new();
    let mut series = Vec::new();
    let mut t = Rows::default();
    let mut approx: Vec<String> = Vec::new();
    let mut cut: Vec<String> = Vec::new();
    let mut levels: Vec<String> = Vec::new();
    let mut hidden: Vec<String> = Vec::new();
    let mut frames: Vec<Value> = Vec::new();
    for (pi, p) in x.panels.iter().enumerate() {
        // Mneme puts a bar chart's categories on x, also for horizontal bars (a grid with
        // categories on both axes, a matrix, keeps them)
        let (px, py) = if p.y.categories.is_empty() || !p.x.categories.is_empty() {
            (&p.x, &p.y)
        } else {
            (&p.y, &p.x)
        };
        // a matrix is read like a table: its first row at the top (Mneme `y_origin: top`)
        let top = x.kind == "matrix";
        let mut ya = axis(py);
        if top && let Some(c) = ya.categories.as_mut() {
            c.reverse();
        }
        let ny = p.y.categories.len() as f64;
        if let Some(bbox) = p.bbox {
            // where this panel sits on the page, in the item's own axes (after the swap and
            // flip above), so a viewer can lay a redraw of the item over the source drawing
            let mut f = serde_json::Map::new();
            f.insert("panel".into(), json!(pi));
            f.insert("bbox".into(), json!(bbox));
            f.insert("x".into(), placement(px, None));
            f.insert("y".into(), placement(py, top.then_some(ny)));
            if let Some(y2) = &p.y2 {
                f.insert("y2".into(), placement(y2, None));
            }
            frames.push(Value::Object(f));
        }
        if x.kind == "pie" {
            // a pie has no axes
            panels.push(mneme::Panel::default());
        } else {
            panels.push(mneme::Panel {
                x: axis(px),
                y: ya,
                y2: p.y2.as_ref().map(axis),
                ..Default::default()
            });
        }
        for s in &p.series {
            let si = series.len() as i64;
            let name = s.label.clone().unwrap_or_else(|| format!("series {si}"));
            // a shaded band is its own Mneme series (x, y_lo, y_hi), next to its central curve
            if !s.band.is_empty() {
                if !s.points.is_empty() {
                    let mut ms = mneme::Series::new(&name, "line");
                    ms.panel = pi;
                    ms.style = style(s);
                    series.push(ms);
                    let li = series.len() as i64 - 1;
                    for pt in &s.points {
                        t.push(li, Some(pt.x), None, None, Some(pt.y), None, None);
                    }
                }
                let mut ms = mneme::Series::new(&name, "band");
                ms.panel = pi;
                ms.style = style(s);
                series.push(ms);
                let bi = series.len() as i64 - 1;
                for b in &s.band {
                    t.push_band(bi, b.x, b.lo, b.hi);
                }
                continue;
            }
            if !s.pieces.is_empty() {
                // contour lines: Mneme has no mark for lines of a level (its "contour" is the
                // sampled function, which a drawing does not show), so each separate line is
                // a "line" series named after its level
                for piece in &s.pieces {
                    let mut ms = mneme::Series::new(&name, "line");
                    ms.panel = pi;
                    ms.style = style(s);
                    series.push(ms);
                    let li = series.len() as i64 - 1;
                    for q in piece {
                        t.push(li, Some(q[0]), None, None, Some(q[1]), None, None);
                    }
                }
                if !s.gaps.is_empty() {
                    hidden.push(format!("{} of {name:?}", s.gaps.len()));
                }
                levels.push(name);
                continue;
            }
            if !s.wedges.is_empty() {
                let mut ms = mneme::Series::new(&name, "wedge");
                ms.panel = pi;
                series.push(ms);
                for w in &s.wedges {
                    t.push(si, None, None, None, Some(w.value), None, None);
                    *t.label.last_mut().expect("pushed") = Some(w.label.clone());
                }
                continue;
            }
            if !s.cells.is_empty() {
                let mut ms = mneme::Series::new(&name, "cells");
                ms.panel = pi;
                series.push(ms);
                for c in &s.cells {
                    if top {
                        let mut c = c.clone();
                        (c.y_lo, c.y_hi) = (ny - 1.0 - c.y_hi, ny - 1.0 - c.y_lo);
                        t.push_cell(si, &c);
                    } else {
                        t.push_cell(si, c);
                    }
                }
                let n = s.cells.iter().filter(|c| c.approx).count();
                if n > 0 {
                    approx.push(if x.kind == "matrix" {
                        format!("{n} cells of {name:?} (no printed value: from the colour)")
                    } else {
                        format!("{n} cells of {name:?} (colour not on the colour bar)")
                    });
                }
                continue;
            }
            if !s.bars.is_empty() {
                let mut ms = mneme::Series::new(&name, "bar");
                ms.panel = pi;
                ms.style = style(s);
                series.push(ms);
                for b in &s.bars {
                    t.push(si, None, None, None, Some(b.value), None, None);
                    *t.label.last_mut().expect("pushed") = Some(b.category.clone());
                }
                continue;
            }
            // what the series is drawn as, in Mneme's marks
            let mark = if !s.bins.is_empty() {
                "hist"
            } else if ["line", "twin_y", "multipanel"].contains(&x.kind.as_str()) {
                "line"
            } else {
                "markers"
            };
            let mut ms = mneme::Series::new(&name, mark);
            ms.panel = pi;
            if s.y2 {
                ms.y_axis = "y2".into();
            }
            ms.style = style(s);
            series.push(ms);
            if mark == "hist" {
                for b in &s.bins {
                    t.push(si, None, Some(b.lo), Some(b.hi), Some(b.value), None, b.err);
                }
                let n = s.bins.iter().filter(|b| b.approx).count();
                if n > 0 {
                    approx.push(format!("{n} bins of {name:?}"));
                }
            } else {
                for pt in &s.points {
                    t.push(si, Some(pt.x), None, None, Some(pt.y), pt.xerr, pt.yerr);
                }
                let n = s.points.iter().filter(|p| p.err_partial).count();
                if n > 0 {
                    cut.push(format!("{n} points of {name:?}"));
                }
            }
        }
    }
    let mut desc = PlotDescription::new(&x.kind, panels, series);
    if x.kind == "hist_stacked" {
        // y holds each component's own counts; the drawing stacks them in series order
        desc.extra.insert("stacked".into(), json!(true));
    }
    if let Some(p) = x
        .panels
        .iter()
        .find(|p| p.series.iter().any(|s| !s.bars.is_empty()))
    {
        // y holds each bar's own value; stacked bars sit on the ones before them
        let stacked = p.series.iter().flat_map(|s| &s.bars).any(|b| b.base != 0.0);
        let mode = if stacked {
            "stacked"
        } else if p.series.len() > 1 {
            "grouped"
        } else {
            "single"
        };
        let orientation = if p.y.categories.is_empty() {
            "vertical"
        } else {
            "horizontal"
        };
        desc.extra.insert("mode".into(), json!(mode));
        desc.extra.insert("orientation".into(), json!(orientation));
    }
    if let Some(z) = x.panels.iter().find_map(|p| p.z.as_ref()) {
        // the colour axis: Mneme panels have x and y only
        desc.extra
            .insert("z_label".into(), json!(z.title.clone().unwrap_or_default()));
        desc.extra.insert(
            "z_scale".into(),
            json!(match z.scale {
                Scale::Linear => "linear",
                Scale::Log => "log",
            }),
        );
        desc.extra.insert("z_lim".into(), json!(z.lim));
    }
    if x.kind == "matrix" {
        desc.extra.insert("y_origin".into(), json!("top"));
    }
    if !levels.is_empty() {
        // contour levels, innermost first; their lines are the "line" series of that name
        desc.extra.insert("contour_levels".into(), json!(levels));
    }
    if x.kind == "pie" {
        // a drawing shows shares: y is each wedge's share of the whole, not the number
        desc.extra.insert("normalised".into(), json!(true));
    }
    let mut detail = format!("lynceus extractor {}", x.extractor);
    if x.panels
        .iter()
        .any(|p| p.series.iter().any(|s| !s.cells.is_empty()))
    {
        detail += if x.kind == "matrix" {
            "; z as printed in the cells (to the printed digits); cells without a printed value \
             from their colour through the colour bar (flagged approximate)"
        } else {
            "; z read from fill colours through the colour bar: the colour levels quantise \
                   it, so a true value lies anywhere in its colour's level (z is the level's \
                   middle); undrawn cells are empty (z = 0)"
        };
    }
    if !hidden.is_empty() {
        detail += &format!(
            "; contour lines broken where an inline label hides them: {}",
            hidden.join(", ")
        );
    }
    if !approx.is_empty() {
        detail += &format!(
            "; approximate (drawing merged steps): {}",
            approx.join(", ")
        );
    }
    // read from a picture: how precisely it pins the numbers down (the extraction's
    // `read_err`; Mneme rows have no column for it yet)
    let read: Vec<&lynceus_extract::BinReadErr> = x
        .panels
        .iter()
        .flat_map(|p| &p.series)
        .flat_map(|s| &s.bins)
        .filter_map(|b| b.read_err.as_ref())
        .collect();
    if !read.is_empty() {
        let max = |f: fn(&lynceus_extract::BinReadErr) -> f64| {
            read.iter().map(|r| f(r)).fold(0.0, f64::max)
        };
        detail += &format!(
            "; measured from a raster image: reading uncertainty (1 sigma) up to {:.3e} in y \
             and {:.3e} in the bin edges",
            max(|r| r.value),
            max(|r| r.lo.max(r.hi))
        );
    }
    if !cut.is_empty() {
        detail += &format!(
            "; error bars not fully drawn (cut at the frame edge or hidden by the marker; true errors may be larger): {}",
            cut.join(", ")
        );
    }
    let origin = Origin {
        stage: "extracted".into(),
        method: Some(json!({"name": "direct", "detail": detail})),
        producer: json!({"tool": "lynceus", "version": crate::VERSION}),
        sources: vec![json!({
            "kind": "document",
            "format": x.source.format,
            "page": x.source.page,
            "sha256": x.source.sha256,
            "locator": {
                "page": x.source.page,
                "page_size": x.page_size,
                "frames": frames,
            },
        })],
        labels: json!({"confidentiality": {
            "level": opts.confidentiality.level,
            "groups": opts.confidentiality.groups,
        }}),
        title: opts.title.clone(),
        by: String::new(),
        at: opts.at.clone().unwrap_or_else(now),
    };
    mneme::plot_item(&desc, t.table(), &origin)
}

/// How one of the item's axes lies on the page: `along` the page's "x" (left to right) or
/// "y" (bottom to top), with `edges` the values at the frame's lower and upper edge in that
/// direction and the axis `scale` ("linear" or "log"; a categorical axis is linear in the
/// category index). `flip_n`: the item counts categories from the other end (a matrix read
/// top down), so index i is the drawing's n - 1 - i.
fn placement(a: &AxisInfo, flip_n: Option<f64>) -> Value {
    let along = match a.side {
        Side::Bottom | Side::Top => "x",
        Side::Left | Side::Right => "y",
    };
    let edges = match flip_n {
        Some(n) => [n - 1.0 - a.lim[0], n - 1.0 - a.lim[1]],
        None => a.lim,
    };
    json!({
        "along": along,
        "scale": match a.scale {
            Scale::Linear => "linear",
            Scale::Log => "log",
        },
        "edges": edges,
    })
}

fn axis(a: &AxisInfo) -> mneme::Axis {
    let mut m = mneme::Axis {
        label: a.title.clone().unwrap_or_default(),
        symbol: a.name.clone(),
        unit: a.unit.clone(),
        scale: match a.scale {
            Scale::Linear => "linear",
            Scale::Log => "log",
        }
        .into(),
        lim: Some(a.lim),
        ..Default::default()
    };
    if !a.categories.is_empty() {
        m.scale = "category".into();
        m.categories = Some(a.categories.clone());
        m.lim = None;
    }
    m
}

fn style(s: &Series) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    if let Some(c) = s.style.stroke.as_ref().or(s.style.fill.as_ref()) {
        m.insert("color".into(), json!(c));
    }
    if !s.style.dash.is_empty() {
        m.insert("dash".into(), json!(s.style.dash));
    }
    if s.style.marker.is_some() {
        m.insert("marker".into(), json!(true));
    }
    m
}

/// Long-format rows, columns in Mneme's canonical order.
#[derive(Default)]
struct Rows {
    series: Vec<Option<i64>>,
    /// Category of a bar.
    label: Vec<Option<String>>,
    x: Vec<Option<f64>>,
    x_lo: Vec<Option<f64>>,
    x_hi: Vec<Option<f64>>,
    y: Vec<Option<f64>>,
    y_lo: Vec<Option<f64>>,
    y_hi: Vec<Option<f64>>,
    ex_lo: Vec<Option<f64>>,
    ex_hi: Vec<Option<f64>>,
    ey_lo: Vec<Option<f64>>,
    ey_hi: Vec<Option<f64>>,
    z: Vec<Option<f64>>,
}

impl Rows {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        s: i64,
        x: Option<f64>,
        lo: Option<f64>,
        hi: Option<f64>,
        y: Option<f64>,
        ex: Option<[f64; 2]>,
        ey: Option<[f64; 2]>,
    ) {
        self.series.push(Some(s));
        self.label.push(None);
        self.x.push(x);
        self.x_lo.push(lo);
        self.x_hi.push(hi);
        self.y.push(y);
        self.y_lo.push(None);
        self.y_hi.push(None);
        self.ex_lo.push(ex.map(|e| e[0]));
        self.ex_hi.push(ex.map(|e| e[1]));
        self.ey_lo.push(ey.map(|e| e[0]));
        self.ey_hi.push(ey.map(|e| e[1]));
        self.z.push(None);
    }

    /// A row of a 2D grid: a cell's edges and value.
    fn push_cell(&mut self, s: i64, c: &lynceus_extract::Cell) {
        self.push(s, None, Some(c.x_lo), Some(c.x_hi), None, None, None);
        *self.y_lo.last_mut().expect("pushed") = Some(c.y_lo);
        *self.y_hi.last_mut().expect("pushed") = Some(c.y_hi);
        *self.z.last_mut().expect("pushed") = Some(c.z);
    }

    /// A row of a band: lower and upper edge at x.
    fn push_band(&mut self, s: i64, x: f64, lo: f64, hi: f64) {
        self.push(s, Some(x), None, None, None, None, None);
        *self.y_lo.last_mut().expect("pushed") = Some(lo);
        *self.y_hi.last_mut().expect("pushed") = Some(hi);
    }

    fn table(self) -> Table {
        let mut columns = vec![Column {
            name: "series".into(),
            data: ColumnData::Int64(self.series),
        }];
        if self.label.iter().any(Option::is_some) {
            columns.push(Column {
                name: "label".into(),
                data: ColumnData::Utf8(self.label),
            });
        }
        for (name, v) in [
            ("x", self.x),
            ("x_lo", self.x_lo),
            ("x_hi", self.x_hi),
            ("y", self.y),
            ("y_lo", self.y_lo),
            ("y_hi", self.y_hi),
            ("z", self.z),
            ("ex_lo", self.ex_lo),
            ("ex_hi", self.ex_hi),
            ("ey_lo", self.ey_lo),
            ("ey_hi", self.ey_hi),
        ] {
            if v.iter().any(Option::is_some) {
                columns.push(Column {
                    name: name.into(),
                    data: ColumnData::Float64(v),
                });
            }
        }
        Table { columns }
    }
}

/// Current time, RFC 3339 UTC to the second.
fn now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confidentiality_parses() {
        assert_eq!(
            Confidentiality::parse("open").unwrap(),
            Confidentiality::open()
        );
        let c = Confidentiality::parse("internal:b,a,a").unwrap();
        assert_eq!(c.groups, vec!["a", "b"]);
        assert!(Confidentiality::parse("internal").is_err());
        assert!(Confidentiality::parse("open:a").is_err());
        assert!(Confidentiality::parse("secret:a").is_err());
    }

    #[test]
    fn now_is_rfc3339() {
        let n = now();
        assert_eq!(n.len(), 20);
        assert!(n.ends_with('Z') && n.starts_with("20"));
    }
}
