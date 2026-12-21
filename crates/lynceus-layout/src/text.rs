//! Glyphs -> text runs.
//!
//! A run is a sequence of glyphs (in drawing order) on one baseline, each starting where the
//! previous one ended, with superscripts and subscripts attached (`10⁻¹` is one run with a
//! superscript part). Numbers are parsed from runs, including powers of ten and the Unicode
//! minus.

use lynceus_scene::{Primitive, Scene, round};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    // text drawn again over itself counts once (PAW redraws the axes, labels included, when
    // it superimposes a plot)
    let mut seen = std::collections::HashSet::new();
    let glyphs: Vec<G> = glyphs
        .into_iter()
        .filter(|g| {
            let q = |v: f64| (v * 10.0).round() as i64;
            seen.insert((g.text, q(g.o[0]), q(g.o[1]), q(g.size), q(g.angle)))
        })
        .collect();

    // Runs are built geometrically, not in drawing order (renderers differ: ROOT draws the
    // exponent of "10^{-1}" first, right to left). A run starts at a glyph that no other
    // glyph leads into; the next glyph is the one whose origin is nearest the pen.
    let n = glyphs.len();
    let has_pred: Vec<bool> = (0..n)
        .map(|k| (0..n).any(|p| p != k && leads_into(&glyphs[p], &glyphs[k])))
        .collect();
    // drawing order: renderers draw a text's glyphs one after the other
    let by_z: BTreeMap<usize, usize> = glyphs.iter().enumerate().map(|(k, g)| (g.z, k)).collect();
    let mut taken = vec![false; n];
    let mut out: Vec<TextRun> = Vec::new();
    // then the rest (a glyph some other glyph leads into, whose run was cut short, e.g. a
    // number that collides with its neighbour), full-size glyphs before exponents, so an
    // exponent waits for its base
    let mut rest: Vec<usize> = (0..n).collect();
    rest.sort_by(|a, b| glyphs[*b].size.total_cmp(&glyphs[*a].size).then(a.cmp(b)));
    let starts: Vec<usize> = (0..n).filter(|k| !has_pred[*k]).chain(rest).collect();
    for i in starts {
        if taken[i] {
            continue;
        }
        taken[i] = true;
        let g0 = &glyphs[i];
        let (base, angle, size) = (g0.o, g0.angle, g0.size);
        let mut pen = g0.adv;
        let mut vmin = -0.25 * size;
        let mut vmax = 0.8 * size;
        let mut parts = vec![Part {
            text: g0.text.to_string(),
            script: Script::Normal,
        }];
        let mut zs = vec![g0.z];
        let mut last = i;
        loop {
            let mut best: Option<(f64, usize, Script, f64, f64)> = None;
            for (k, g) in glyphs.iter().enumerate() {
                if taken[k] {
                    continue;
                }
                // a glyph its own predecessor (in drawing order) leads into belongs to that
                // run, not to another text drawn over it (colliding labels)
                if let Some(&q) = g.z.checked_sub(1).and_then(|z| by_z.get(&z))
                    && q != last
                    && leads_into(&glyphs[q], g)
                {
                    continue;
                }
                if let Some((script, u, v)) = join(base, angle, size, pen, g0.color, g) {
                    // a number does not go on after its exponent ("10^{-1}" then "4×10^{-1}"
                    // of a colliding label)
                    let after_exponent = parts.last().is_some_and(|p| p.script == Script::Super)
                        && script == Script::Normal
                        && g.text.chars().all(|c| c.is_ascii_digit());
                    // digits of one number sit tight; a gap between two digits parts two
                    // numbers drawn close together (crowded tick labels, "900" "1000")
                    let digit = |t: &str| t.chars().all(|c| c.is_ascii_digit());
                    let apart = script == Script::Normal
                        && digit(g.text)
                        && digit(glyphs[last].text)
                        && u - pen > 0.01 * size;
                    if after_exponent || apart {
                        continue;
                    }
                    // the glyph drawn next continues the run before any other that fits
                    let d = if g.z == glyphs[last].z + 1 {
                        -1.0
                    } else {
                        (u - pen).abs()
                    };
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, k, script, u, v));
                    }
                }
            }
            let Some((_, k, script, u, v)) = best else {
                break;
            };
            let g = &glyphs[k];
            taken[k] = true;
            last = k;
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
    }
    out
}

/// Does glyph `p` lead into glyph `g` (g continues p's run)? Also when p is a sub- or
/// superscript and g goes back to the bigger baseline ("V_{bias} [V]").
fn leads_into(p: &G, g: &G) -> bool {
    if join(p.o, p.angle, p.size, p.adv, p.color, g).is_some() {
        return true;
    }
    if g.size < 1.1 * p.size || (g.angle - p.angle).abs() > 0.5 || g.color != p.color {
        return false;
    }
    let [u, dv] = rot([g.o[0] - p.o[0], g.o[1] - p.o[1]], -p.angle);
    let s = g.size;
    (u - p.adv).abs() <= 0.35 * s
        && ((-0.8 * s..-0.15 * s).contains(&dv) || (0.05 * s..0.5 * s).contains(&dv))
}

/// Does glyph `g` continue a run with baseline origin `base`, angle and normal font size
/// `size`, whose pen is at `pen` (along the baseline)? Gives its script and local (u, v).
fn join(
    base: [f64; 2],
    angle: f64,
    size: f64,
    pen: f64,
    color: &str,
    g: &G,
) -> Option<(Script, f64, f64)> {
    if (g.angle - angle).abs() > 0.5 || g.color != color {
        return None;
    }
    let [u, v] = rot([g.o[0] - base[0], g.o[1] - base[1]], -angle);
    if (u - pen).abs() > 0.35 * size {
        return None;
    }
    let r = g.size / size;
    let script = if r > 0.9 {
        if v.abs() > 0.1 * size {
            return None;
        }
        Script::Normal
    } else if v > 0.15 * size && v < 0.8 * size {
        Script::Super
    } else if v < -0.05 * size && v > -0.5 * size {
        Script::Sub
    } else {
        return None;
    };
    Some((script, u, v))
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
