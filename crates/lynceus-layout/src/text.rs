//! Glyphs -> text runs.
//!
//! A run is a sequence of glyphs (in drawing order) on one baseline, each starting where the
//! previous one ended, with superscripts and subscripts attached (`10⁻¹` is one run with a
//! superscript part). Numbers are parsed from runs, including powers of ten and the Unicode
//! minus.

use lynceus_scene::{Primitive, Scene, round};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Position of a part of a run relative to its baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Script {
    Normal,
    Super,
    Sub,
}

/// A piece of a run in one script position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Part {
    pub text: String,
    pub script: Script,
}

/// One line of text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextRun {
    /// Index in `Layout::texts`.
    pub id: usize,
    /// Text with superscripts as `^{…}` and subscripts as `_{…}`.
    pub text: String,
    pub parts: Vec<Part>,
    /// Numeric value, if the text is a number (`0.5`, `−2`, `10^{−1}`, `2×10^{3}`).
    pub value: Option<f64>,
    /// [x0, y0, x1, y1] in page coordinates (approximate vertically: baseline-based).
    pub bbox: [f64; 4],
    /// Baseline origin of the first glyph.
    pub origin: [f64; 2],
    /// Baseline rotation in degrees (90 for y-axis titles).
    pub angle: f64,
    /// Font size of the normal-script glyphs.
    pub size: f64,
    pub color: String,
    /// z of the glyphs.
    pub glyphs: Vec<usize>,
}

impl TextRun {
    pub fn center(&self) -> [f64; 2] {
        [
            (self.bbox[0] + self.bbox[2]) / 2.0,
            (self.bbox[1] + self.bbox[3]) / 2.0,
        ]
    }
    pub fn is_horizontal(&self) -> bool {
        self.angle.abs() < 1.0
    }
    pub fn is_vertical(&self) -> bool {
        (self.angle - 90.0).abs() < 1.0
    }
}

struct G<'a> {
    z: usize,
    text: &'a str,
    o: [f64; 2],
    size: f64,
    adv: f64,
    angle: f64,
    color: &'a str,
}

fn rot(p: [f64; 2], deg: f64) -> [f64; 2] {
    let (s, c) = deg.to_radians().sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

/// Group the scene's glyphs into text runs.
pub fn runs(scene: &Scene) -> Vec<TextRun> {
    let glyphs: Vec<G> = scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Glyph {
                z,
                text,
                origin,
                size,
                advance,
                angle,
                paint,
                ..
            } => Some(G {
                z: *z,
                text,
                o: *origin,
                size: *size,
                adv: advance.unwrap_or(0.6 * size),
                angle: *angle,
                color: &paint.color,
            }),
            _ => None,
        })
        .collect();

    let mut out: Vec<TextRun> = Vec::new();
    let mut i = 0;
    while i < glyphs.len() {
        let g0 = &glyphs[i];
        let (base, angle, size) = (g0.o, g0.angle, g0.size);
        // run-local frame: u along the baseline, v up
        let local = |p: [f64; 2]| rot([p[0] - base[0], p[1] - base[1]], -angle);
        let mut pen = g0.adv;
        let mut vmin = -0.25 * size;
        let mut vmax = 0.8 * size;
        let mut parts = vec![Part {
            text: g0.text.to_string(),
            script: Script::Normal,
        }];
        let mut zs = vec![g0.z];
        let mut j = i + 1;
        while j < glyphs.len() {
            let g = &glyphs[j];
            if (g.angle - angle).abs() > 0.5 || g.color != g0.color {
                break;
            }
            let [u, v] = local(g.o);
            if (u - pen).abs() > 0.35 * size {
                break;
            }
            let r = g.size / size;
            let script = if r > 0.9 {
                if v.abs() > 0.1 * size {
                    break;
                }
                Script::Normal
            } else if v > 0.15 * size && v < 0.8 * size {
                Script::Super
            } else if v < -0.05 * size && v > -0.5 * size {
                Script::Sub
            } else {
                break;
            };
            vmin = vmin.min(v - 0.25 * g.size);
            vmax = vmax.max(v + 0.8 * g.size);
            match parts.last_mut() {
                Some(p) if p.script == script => p.text.push_str(g.text),
                _ => parts.push(Part {
                    text: g.text.to_string(),
                    script,
                }),
            }
            pen = u + g.adv;
            zs.push(g.z);
            j += 1;
        }
        // bounding box of the run's local rectangle, back in page coordinates
        let corners = [[0.0, vmin], [pen, vmin], [pen, vmax], [0.0, vmax]].map(|c| {
            let p = rot(c, angle);
            [p[0] + base[0], p[1] + base[1]]
        });
        let xs = corners.map(|c| c[0]);
        let ys = corners.map(|c| c[1]);
        let fold = |v: [f64; 4], f: fn(f64, f64) -> f64| v.into_iter().reduce(f).unwrap();
        let bbox = [
            round(fold(xs, f64::min)),
            round(fold(ys, f64::min)),
            round(fold(xs, f64::max)),
            round(fold(ys, f64::max)),
        ];
        let text = display(&parts);
        if !text.trim().is_empty() {
            out.push(TextRun {
                id: out.len(),
                value: parse_number(&parts),
                text: text.trim().to_string(),
                parts,
                bbox,
                origin: base,
                angle: round(angle),
                size,
                color: g0.color.to_string(),
                glyphs: zs,
            });
        }
        i = j;
    }
    out
}

fn display(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|p| match p.script {
            Script::Normal => p.text.clone(),
            Script::Super => format!("^{{{}}}", p.text),
            Script::Sub => format!("_{{{}}}", p.text),
        })
        .collect()
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{2009}' && *c != '\u{202f}')
        .map(|c| match c {
            '\u{2212}' | '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' => '-',
            c => c,
        })
        .collect()
}

/// Parse a number from run parts: plain decimals, `1e3`, `10^{n}`, `m×10^{n}`.
pub fn parse_number(parts: &[Part]) -> Option<f64> {
    let base: String = parts
        .iter()
        .filter(|p| p.script == Script::Normal)
        .map(|p| clean(&p.text))
        .collect();
    let sup: Vec<&Part> = parts.iter().filter(|p| p.script == Script::Super).collect();
    if parts.iter().any(|p| p.script == Script::Sub) {
        return None;
    }
    match sup.as_slice() {
        [] => plain(&base),
        [e] if parts.last().is_some_and(|p| p.script == Script::Super) => {
            let exp = plain(&clean(&e.text))?;
            let mant = base.strip_suffix("10")?;
            let mant = mant.trim_end_matches(['×', '·', '⋅', 'x', '*']);
            let m = if mant.is_empty() {
                1.0
            } else if mant == "-" {
                -1.0
            } else if mant.len() < base.len() - 2 {
                // there was a multiplication sign
                plain(mant)?
            } else {
                return None;
            };
            Some(m * 10f64.powf(exp))
        }
        _ => None,
    }
}

fn plain(s: &str) -> Option<f64> {
    let s = s.strip_prefix('+').unwrap_or(s);
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || ".-eE+".contains(c)) {
        return None;
    }
    if !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(parts: &[(&str, Script)]) -> Vec<Part> {
        parts
            .iter()
            .map(|(t, s)| Part {
                text: t.to_string(),
                script: *s,
            })
            .collect()
    }

    #[test]
    fn numbers() {
        use Script::*;
        assert_eq!(parse_number(&p(&[("0.5", Normal)])), Some(0.5));
        assert_eq!(parse_number(&p(&[("\u{2212}2", Normal)])), Some(-2.0));
        assert_eq!(
            parse_number(&p(&[("10", Normal), ("\u{2212}1", Super)])),
            Some(0.1)
        );
        assert_eq!(
            parse_number(&p(&[("10", Normal), ("3", Super)])),
            Some(1000.0)
        );
        assert_eq!(
            parse_number(&p(&[("2×10", Normal), ("3", Super)])),
            Some(2000.0)
        );
        assert_eq!(parse_number(&p(&[("1e3", Normal)])), Some(1000.0));
        assert_eq!(parse_number(&p(&[("Layout B", Normal)])), None);
        assert_eq!(parse_number(&p(&[("e", Normal)])), None);
        assert_eq!(parse_number(&p(&[("110", Normal), ("2", Super)])), None);
    }
}
