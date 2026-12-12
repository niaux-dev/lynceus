//! The Lynceus Scene IR: the vector primitives of one figure (one PDF page or one SVG),
//! in page coordinates, independent of the file format they came from.
//!
//! Coordinates are in points (1/72 inch), origin at the bottom-left corner of the page,
//! y pointing up (PDF convention). Primitives are kept in drawing order; `z` is the index
//! of the primitive in that order. Every number is rounded to [`PRECISION`] points so the
//! serialised scene is stable.
//!
//! The JSON form has the schema `lynceus/scene/1` (see `schemas/scene-1.json`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Schema identifier written into every serialised scene.
pub const SCENE_SCHEMA: &str = "lynceus/scene/1";

/// Coordinates and sizes are rounded to this many points (1e-6 pt).
pub const PRECISION: f64 = 1e-6;

/// Round a coordinate to [`PRECISION`]; maps -0.0 to 0.0 so output is stable.
pub fn round(v: f64) -> f64 {
    let r = (v / PRECISION).round() / (1.0 / PRECISION);
    if r == 0.0 { 0.0 } else { r }
}

/// One figure: page size, clip regions and the ordered primitives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Scene {
    /// Always [`SCENE_SCHEMA`].
    pub schema: String,
    /// Where the scene was read from.
    pub source: Source,
    /// Page (or SVG canvas) size in points: [width, height].
    pub size: [f64; 2],
    /// Clip regions. A primitive's `clip` indexes into this list.
    pub clips: Vec<Clip>,
    /// Paths, glyphs and images in drawing order.
    pub primitives: Vec<Primitive>,
}

/// Input file the scene came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Source {
    /// "pdf", "svg" or "png".
    pub format: String,
    /// Page index (0-based); 0 for SVG and PNG.
    pub page: usize,
    /// sha256 of the input bytes, as "sha256:<hex>".
    pub sha256: String,
}

/// A clip region: the bounding box of the clip path, intersected with its parent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    /// [x0, y0, x1, y1] in page coordinates.
    pub bbox: [f64; 4],
    /// True if the clip path is an axis-aligned rectangle (matplotlib axes clips are).
    pub is_rect: bool,
    /// Enclosing clip, if any.
    pub parent: Option<usize>,
}

/// A colour with opacity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Paint {
    /// "#rrggbb", or "pattern" for pattern and shading paints.
    pub color: String,
    /// 0..1, including the graphics-state opacity.
    pub alpha: f64,
}

/// Stroke style of a path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stroke {
    pub paint: Paint,
    /// Line width in page points.
    pub width: f64,
    /// Dash pattern in page points; empty for solid lines.
    pub dash: Vec<f64>,
    pub dash_offset: f64,
}

/// A path segment, in page coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum Seg {
    /// move to [x, y]
    M([f64; 2]),
    /// line to [x, y]
    L([f64; 2]),
    /// quadratic curve: [cx, cy, x, y]
    Q([f64; 4]),
    /// cubic curve: [c1x, c1y, c2x, c2y, x, y]
    C([f64; 6]),
    /// close the subpath
    Z,
}

/// A drawn element.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Primitive {
    /// A filled and/or stroked path.
    Path {
        z: usize,
        clip: Option<usize>,
        segs: Vec<Seg>,
        /// [x0, y0, x1, y1] of the geometry (control points included, stroke width not).
        bbox: [f64; 4],
        fill: Option<Paint>,
        stroke: Option<Stroke>,
        /// 1σ uncertainty of the vertex positions [x, y] in page points, where the geometry was
        /// measured rather than given (raster input); None for vector input.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sigma: Option<[f64; 2]>,
    },
    /// One glyph with the text it stands for.
    Glyph {
        z: usize,
        clip: Option<usize>,
        /// Unicode text of the glyph ("" if the font gives none).
        text: String,
        /// Origin (baseline start) in page coordinates.
        origin: [f64; 2],
        /// Font size in page points.
        size: f64,
        /// Advance width in page points (distance to the next glyph's origin), if the font gives it.
        advance: Option<f64>,
        /// Rotation of the baseline in degrees, counter-clockwise (90 for y-axis labels).
        angle: f64,
        paint: Paint,
    },
    /// A raster image: where it is, and the pixel colours of a small one (a colour bar).
    Image {
        z: usize,
        clip: Option<usize>,
        bbox: [f64; 4],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pixels: Option<ImagePixels>,
    },
}

/// Pixel colours of an image, row by row from the top, as "#rrggbb".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImagePixels {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<String>,
}

impl Primitive {
    pub fn z(&self) -> usize {
        match self {
            Primitive::Path { z, .. } | Primitive::Glyph { z, .. } | Primitive::Image { z, .. } => {
                *z
            }
        }
    }
}

impl Scene {
    /// Serialise as compact JSON (stable: field order is fixed, numbers rounded).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("scene serialises")
    }

    /// Serialise as indented JSON.
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("scene serialises")
    }

    /// All glyph texts concatenated in drawing order (handy in tests and for a quick look).
    pub fn text(&self) -> String {
        self.primitives
            .iter()
            .filter_map(|p| match p {
                Primitive::Glyph { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Line-oriented text dump: one line per clip and per primitive, for golden tests and
    /// for reading a scene by eye. Numbers use the shortest form that round-trips.
    ///
    /// ```text
    /// scene lynceus/scene/1 pdf page=0 size=324x252 sha256:…
    /// clip 0 rect [41.17 38.72 314.28 314.28] parent=-
    /// path 12 clip=0 fill=- stroke=#1b9e77@1/1.5 dash=[] | M 41.2 80.1 L 55.3 90.2 …
    /// glyph 40 clip=- "L" at 227.1 230.6 size=9 angle=0 #000000@1
    /// ```
    pub fn to_text(&self) -> String {
        fn opt(c: Option<usize>) -> String {
            c.map_or("-".into(), |c| c.to_string())
        }
        fn nums(v: &[f64]) -> String {
            v.iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        }
        fn paint(p: &Paint) -> String {
            format!("{}@{}", p.color, p.alpha)
        }
        let mut out = format!(
            "scene {} {} page={} size={}x{} {}\n",
            self.schema,
            self.source.format,
            self.source.page,
            self.size[0],
            self.size[1],
            self.source.sha256
        );
        for (i, c) in self.clips.iter().enumerate() {
            out += &format!(
                "clip {i} {} [{}] parent={}\n",
                if c.is_rect { "rect" } else { "path" },
                nums(&c.bbox),
                opt(c.parent)
            );
        }
        for p in &self.primitives {
            match p {
                Primitive::Path {
                    z,
                    clip,
                    segs,
                    fill,
                    stroke,
                    ..
                } => {
                    let fill = fill.as_ref().map_or("-".into(), paint);
                    let stroke = stroke.as_ref().map_or("-".into(), |s| {
                        format!("{}/{} dash=[{}]", paint(&s.paint), s.width, nums(&s.dash))
                    });
                    let d: Vec<String> = segs
                        .iter()
                        .map(|g| match g {
                            Seg::M(v) => format!("M {}", nums(v)),
                            Seg::L(v) => format!("L {}", nums(v)),
                            Seg::Q(v) => format!("Q {}", nums(v)),
                            Seg::C(v) => format!("C {}", nums(v)),
                            Seg::Z => "Z".into(),
                        })
                        .collect();
                    out += &format!(
                        "path {z} clip={} fill={fill} stroke={stroke} | {}\n",
                        opt(*clip),
                        d.join(" ")
                    );
                }
                Primitive::Glyph {
                    z,
                    clip,
                    text,
                    origin,
                    size,
                    advance,
                    angle,
                    paint: p,
                } => {
                    let adv = advance.map_or("-".into(), |a| a.to_string());
                    out += &format!(
                        "glyph {z} clip={} {:?} at {} size={size} adv={adv} angle={angle} {}\n",
                        opt(*clip),
                        text,
                        nums(origin),
                        paint(p)
                    );
                }
                Primitive::Image {
                    z,
                    clip,
                    bbox,
                    pixels,
                } => {
                    out += &format!("image {z} clip={} [{}]", opt(*clip), nums(bbox));
                    if let Some(px) = pixels {
                        out += &format!(" pixels={}x{}", px.width, px.height);
                    }
                    out.push('\n');
                }
            }
        }
        out
    }

    /// JSON Schema of the serialised scene.
    pub fn json_schema() -> String {
        let schema = schemars::schema_for!(Scene);
        serde_json::to_string_pretty(&schema).expect("schema serialises") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_is_stable() {
        assert_eq!(round(-0.0), 0.0);
        assert_eq!(round(-1e-9), 0.0);
        assert_eq!(round(1.23456789), 1.234568);
        assert_eq!(round(0.1 + 0.2), 0.3);
    }

    #[test]
    fn seg_json_is_compact() {
        let s = serde_json::to_string(&vec![Seg::M([1.0, 2.0]), Seg::Z]).unwrap();
        assert_eq!(s, r#"[{"M":[1.0,2.0]},"Z"]"#);
    }
}
