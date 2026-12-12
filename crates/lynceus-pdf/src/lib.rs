//! Read one PDF page into a Lynceus [`Scene`], using `hayro-interpret`.
//!
//! The interpreter walks the page's content stream and calls a [`Device`] for every path,
//! glyph run, image and clip. [`SceneDevice`] records those calls as Scene primitives in page
//! coordinates. Type 3 glyphs (matplotlib's default PDF fonts) are kept as glyphs with their
//! Unicode text and are not expanded into paths.

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::kurbo::{Affine, BezPath, Cap, Join, PathEl, Point, Rect, Shape};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint as HPaint, SoftMask, interpret_page,
};
use lynceus_scene::{
    Clip, ImagePixels, Paint, Primitive, SCENE_SCHEMA, Scene, Seg, Source, Stroke, round,
};

/// Images up to this many pixels keep their pixel colours in the scene.
const MAX_IMAGE_PIXELS: u64 = 1 << 16;

/// Why a PDF could not be read.
#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    #[error("not a readable PDF: {0}")]
    Load(String),
    #[error("page {page} out of range (the PDF has {count} pages)")]
    PageOutOfRange { page: usize, count: usize },
}

/// Read page `page` (0-based) of a PDF. `sha256` is stored in the scene's source.
pub fn read_pdf(bytes: &[u8], page: usize, sha256: String) -> Result<Scene, PdfError> {
    let pdf = Pdf::new(bytes.to_vec()).map_err(|e| PdfError::Load(format!("{e:?}")))?;
    let pages = pdf.pages();
    let count = pages.len();
    let pg = pages
        .get(page)
        .ok_or(PdfError::PageOutOfRange { page, count })?;
    let mb = pg.media_box();
    // Page coordinates with the origin at the media box's lower-left corner.
    let to_page = Affine::translate((-mb.x0, -mb.y0));
    let cache = InterpreterCache::new();
    let bbox = Rect::new(0.0, 0.0, mb.width(), mb.height());
    let mut ctx = Context::new(
        to_page,
        bbox,
        &cache,
        pg.xref(),
        InterpreterSettings::default(),
    );
    let mut dev = SceneDevice::default();
    interpret_page(pg, &mut ctx, &mut dev);
    Ok(Scene {
        schema: SCENE_SCHEMA.to_string(),
        source: Source {
            format: "pdf".into(),
            page,
            sha256,
        },
        size: [round(mb.width()), round(mb.height())],
        clips: dev.clips,
        primitives: dev.prims,
    })
}

/// A hayro `Device` that records what is drawn as Scene primitives.
#[derive(Default)]
pub struct SceneDevice {
    pub clips: Vec<Clip>,
    pub prims: Vec<Primitive>,
    stack: Vec<usize>,
}

fn paint(p: &HPaint) -> Paint {
    match p {
        HPaint::Color(c) => {
            let rgba = c.to_rgba().to_rgba8();
            let a = c.to_rgba().components()[3] as f64;
            Paint {
                color: format!("#{:02x}{:02x}{:02x}", rgba[0], rgba[1], rgba[2]),
                alpha: (a * 1000.0).round() / 1000.0,
            }
        }
        HPaint::Pattern(_) => Paint {
            color: "pattern".into(),
            alpha: 1.0,
        },
    }
}

fn pt(p: Point) -> [f64; 2] {
    [round(p.x), round(p.y)]
}

fn rect4(r: Rect) -> [f64; 4] {
    [round(r.x0), round(r.y0), round(r.x1), round(r.y1)]
}

fn segs(path: &BezPath) -> Vec<Seg> {
    path.elements()
        .iter()
        .map(|el| match *el {
            PathEl::MoveTo(p) => Seg::M(pt(p)),
            PathEl::LineTo(p) => Seg::L(pt(p)),
            PathEl::QuadTo(c, p) => {
                let (c, p) = (pt(c), pt(p));
                Seg::Q([c[0], c[1], p[0], p[1]])
            }
            PathEl::CurveTo(c1, c2, p) => {
                let (a, b, p) = (pt(c1), pt(c2), pt(p));
                Seg::C([a[0], a[1], b[0], b[1], p[0], p[1]])
            }
            PathEl::ClosePath => Seg::Z,
        })
        .collect()
}

/// Scale factor of an affine map for lengths (sqrt of |det|).
fn length_scale(t: &Affine) -> f64 {
    let [a, b, c, d, _, _] = t.as_coeffs();
    (a * d - b * c).abs().sqrt()
}

impl SceneDevice {
    fn clip(&self) -> Option<usize> {
        self.stack.last().copied()
    }

    fn push_clip(&mut self, bbox: Rect, is_rect: bool) {
        let parent = self.clip();
        let bbox = match parent {
            Some(i) => {
                let [x0, y0, x1, y1] = self.clips[i].bbox;
                bbox.intersect(Rect::new(x0, y0, x1, y1))
            }
            None => bbox,
        };
        self.clips.push(Clip {
            bbox: rect4(bbox),
            is_rect,
            parent,
        });
        self.stack.push(self.clips.len() - 1);
    }
}

impl<'a> Device<'a> for SceneDevice {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let path = props.transform * path.clone();
        let segs = segs(&path);
        let clip = self.clip();
        let scale = length_scale(&props.transform);
        let p = paint(&props.paint);
        let stroke = |s: &hayro_interpret::StrokeProps| Stroke {
            paint: p.clone(),
            width: round(s.line_width as f64 * scale),
            dash: s
                .dash_array
                .iter()
                .map(|d| round(*d as f64 * scale))
                .collect(),
            dash_offset: round(s.dash_offset as f64 * scale),
        };
        let (fill, stroke) = match mode {
            // hayro replaces the fill of a zero-area path (e.g. matplotlib's tick markers, which
            // are filled and stroked) by a hairline stroke of the path's bounding-box diagonal:
            // bevel join, butt cap, 1 device unit wide. Record it as the fill it was.
            DrawMode::Stroke(s)
                if s.line_join == Join::Bevel
                    && s.line_cap == Cap::Butt
                    && (s.line_width as f64 * scale - 1.0).abs() < 1e-3
                    && s.dash_array.is_empty()
                    && matches!(segs.as_slice(), [Seg::M(_), Seg::L(_)]) =>
            {
                (Some(p.clone()), None)
            }
            DrawMode::Fill(_) => (Some(p.clone()), None),
            DrawMode::Stroke(s) => (None, Some(stroke(s))),
            DrawMode::FillAndStroke(_, s) => (Some(p.clone()), Some(stroke(s))),
            DrawMode::Invisible => return,
        };
        // PDF "B" (fill + stroke) reaches the device as a fill followed by a stroke of the
        // same path: merge them into one primitive.
        if fill.is_none()
            && let Some(Primitive::Path {
                segs: s0,
                fill: Some(_),
                stroke: st @ None,
                clip: c0,
                ..
            }) = self.prims.last_mut()
            && *s0 == segs
            && *c0 == clip
        {
            *st = stroke;
            return;
        }
        self.prims.push(Primitive::Path {
            z: self.prims.len(),
            clip,
            bbox: rect4(path.bounding_box()),
            segs,
            fill,
            stroke,
            sigma: None,
        });
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        // hayro hands clip paths over in device (= page) coordinates.
        self.push_clip(clip_path.path.bounding_box(), false);
    }

    fn push_clip_rect(&mut self, rect: &Rect) {
        self.push_clip(*rect, true);
    }

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        if matches!(mode, DrawMode::Invisible) {
            return;
        }
        let p = paint(&props.paint);
        let clip = self.clip();
        for g in run.glyphs() {
            let t = props.transform * g.transform();
            let [a, b, c, d, _, _] = t.as_coeffs();
            let text = match g.as_unicode() {
                Some(BfString::Char(ch)) => ch.to_string(),
                Some(BfString::String(s)) => s,
                None => String::new(),
            };
            // Glyph space is 1000 units per em.
            let size = (c * c + d * d).sqrt() * 1000.0;
            let advance = match &**g {
                Glyph::Outline(o) => o.advance_width(),
                Glyph::Type3(t) => t.advance_width(),
            }
            .map(|w| round(w as f64 * (a * a + b * b).sqrt()));
            let angle = b.atan2(a).to_degrees();
            self.prims.push(Primitive::Glyph {
                z: self.prims.len(),
                clip,
                text,
                origin: pt(t * Point::ZERO),
                size: round(size),
                advance,
                angle: round(angle),
                paint: p.clone(),
            });
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        // The transform maps the image's pixel space (width x height) to the page.
        let (w, h) = (image.width() as f64, image.height() as f64);
        let r = (props.transform * Rect::new(0.0, 0.0, w, h).to_path(0.1)).bounding_box();
        // small images (a colour bar's gradient) keep their pixels: colours are data there
        let mut pixels = None;
        if let Image::Raster(raster) = &image
            && image.width() as u64 * image.height() as u64 <= MAX_IMAGE_PIXELS
        {
            raster.with_rgba(
                |data, _| {
                    pixels = Some(match data {
                        ImageData::Rgb(d) => ImagePixels {
                            width: d.width,
                            height: d.height,
                            rgb: d
                                .data
                                .chunks(3)
                                .map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]))
                                .collect(),
                        },
                        ImageData::Luma(d) => ImagePixels {
                            width: d.width,
                            height: d.height,
                            rgb: d
                                .data
                                .iter()
                                .map(|v| format!("#{v:02x}{v:02x}{v:02x}"))
                                .collect(),
                        },
                    })
                },
                None,
            );
        }
        self.prims.push(Primitive::Image {
            z: self.prims.len(),
            clip: self.clip(),
            bbox: rect4(r),
            pixels,
        });
    }

    fn pop_clip(&mut self) {
        self.stack.pop();
    }

    fn pop_transparency_group(&mut self) {}
}
