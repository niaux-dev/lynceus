//! Tick labels from pixels: ink components outside the frames, grouped into lines of text and
//! read character by character. Only what tick labels are made of is read: digits (against
//! templates), `.`, `−` and raised exponents. A line holding anything else is left out.

use crate::{Gray, INK};

const GW: usize = 10;
const GH: usize = 14;

struct Template {
    ch: char,
    aspect: f64,
    cells: [f32; GW * GH],
}

fn templates() -> &'static [Template] {
    use std::sync::OnceLock;
    static T: OnceLock<Vec<Template>> = OnceLock::new();
    T.get_or_init(|| {
        include_str!("templates.txt")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                let mut cells = [0f32; GW * GH];
                for (i, c) in f[3].chars().enumerate() {
                    cells[i] = c.to_digit(16).unwrap() as f32 / 15.0;
                }
                Template {
                    ch: f[1].chars().next().unwrap(),
                    aspect: f[2].parse().unwrap(),
                    cells,
                }
            })
            .collect()
    })
}

/// An ink component: pixel box (inclusive) and the pixels.
#[derive(Debug, Clone)]
struct Comp {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    px: Vec<(usize, usize)>,
}

impl Comp {
    fn w(&self) -> usize {
        self.x1 - self.x0 + 1
    }
    fn h(&self) -> usize {
        self.y1 - self.y0 + 1
    }
}

/// One recognised character, pixel units (y down).
#[derive(Debug, Clone)]
pub struct Char {
    pub text: char,
    /// Left edge of the ink.
    pub x0: f64,
    /// Baseline (bottom of the digits of its script level).
    pub baseline: f64,
    /// Font size estimate.
    pub size_px: f64,
    /// Distance to the next character's x0 (last: ink width plus a little).
    pub advance_px: f64,
    /// Match distance (0 perfect).
    pub score: f64,
}

/// One line of recognised text.
#[derive(Debug, Clone)]
pub struct Line {
    pub chars: Vec<Char>,
    /// Height of its normal-script digits, pixels.
    pub digit_h: f64,
}

impl Line {
    /// Right end of the last character's ink.
    pub fn right(&self) -> f64 {
        let c = self.chars.last().unwrap();
        c.x0 + c.advance_px - 0.1 * c.size_px
    }
    pub fn text(&self) -> String {
        self.chars.iter().map(|c| c.text).collect()
    }
}

/// Digits are this tall relative to the font size (DejaVu Sans 0.729, Liberation Sans 0.716).
const DIGIT_EM: f64 = 0.72;

fn components(g: &Gray, mask: &[bool]) -> Vec<Comp> {
    let (w, h) = (g.w, g.h);
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for y0 in 0..h {
        for x0 in 0..w {
            let i = y0 * w + x0;
            if seen[i] || mask[i] || g.d[i] <= INK {
                continue;
            }
            seen[i] = true;
            stack.push((x0, y0));
            let mut c = Comp {
                x0,
                y0,
                x1: x0,
                y1: y0,
                px: vec![],
            };
            while let Some((x, y)) = stack.pop() {
                c.px.push((x, y));
                c.x0 = c.x0.min(x);
                c.x1 = c.x1.max(x);
                c.y0 = c.y0.min(y);
                c.y1 = c.y1.max(y);
                for dy in -1i64..=1 {
                    for dx in -1i64..=1 {
                        let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                        if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                            continue;
                        }
                        let j = ny as usize * w + nx as usize;
                        if !seen[j] && !mask[j] && g.d[j] > INK {
                            seen[j] = true;
                            stack.push((nx as usize, ny as usize));
                        }
                    }
                }
            }
            out.push(c);
        }
    }
    out
}

/// Darkness of the box [x0, x1) x [y0, y1) (pixel units, fractional), averaged onto the
/// template grid.
fn grid(g: &Gray, x0: f64, y0: f64, x1: f64, y1: f64) -> [f32; GW * GH] {
    let mut out = [0f32; GW * GH];
    let (cw, ch) = ((x1 - x0) / GW as f64, (y1 - y0) / GH as f64);
    const SUB: usize = 4;
    for gy in 0..GH {
        for gx in 0..GW {
            let mut s = 0.0f32;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let px = x0 + (gx as f64 + (sx as f64 + 0.5) / SUB as f64) * cw;
                    let py = y0 + (gy as f64 + (sy as f64 + 0.5) / SUB as f64) * ch;
                    let (ix, iy) = (px.floor() as i64, py.floor() as i64);
                    if ix >= 0 && iy >= 0 && (ix as usize) < g.w && (iy as usize) < g.h {
                        s += g.at(ix as usize, iy as usize);
                    }
                }
            }
            out[gy * GW + gx] = s / (SUB * SUB) as f32;
        }
    }
    // normalise to the darkest cell, so thin anti-aliased strokes match the templates
    let m = out.iter().cloned().fold(0.0f32, f32::max);
    if m > 0.0 {
        for v in out.iter_mut() {
            *v = (*v / m).min(1.0);
        }
    }
    out
}

/// Best digit for an ink box: (char, distance). Distance is the mean squared cell difference
/// plus an aspect-ratio penalty.
fn read_digit(g: &Gray, x0: f64, y0: f64, x1: f64, y1: f64) -> (char, f64) {
    let r = read_digit_(g, x0, y0, x1, y1);
    if std::env::var_os("LYNCEUS_RASTER_DEBUG").is_some() {
        eprintln!("digit {} {:.3} {}x{}", r.0, r.1, x1 - x0, y1 - y0);
    }
    r
}
fn read_digit_(g: &Gray, x0: f64, y0: f64, x1: f64, y1: f64) -> (char, f64) {
    let aspect = (x1 - x0) / (y1 - y0);
    // a narrow upright stroke: "1" of a font without a foot (Helvetica, Arial), whose small
    // flag may vanish at low resolution
    if aspect < 0.4 {
        return ('1', 0.0);
    }
    let cells = grid(g, x0, y0, x1, y1);
    // a small glyph is blurred by its pixels: blur the templates alike (sigma = 0.5 px in
    // grid cells)
    let sigma = 0.5 * GH as f64 / (y1 - y0);
    let mut best = ('?', f64::INFINITY);
    for t in templates() {
        let tc = blur(
            &t.cells,
            sigma,
            (GW as f64 / (x1 - x0)) / (GH as f64 / (y1 - y0)),
        );
        let d: f32 = cells
            .iter()
            .zip(&tc)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
            / (GW * GH) as f32;
        let pa = (aspect / t.aspect).ln();
        let score = d as f64 + 0.05 * pa * pa;
        if score < best.1 {
            best = (t.ch, score);
        }
    }
    best
}

/// Gaussian blur of a template grid: `sigma` cells vertically, `sigma * rx` horizontally
/// (cells are not square), renormalised to its darkest cell.
fn blur(c: &[f32; GW * GH], sigma: f64, rx: f64) -> [f32; GW * GH] {
    if sigma < 0.3 {
        return *c;
    }
    fn kernel(s: f64) -> Vec<f32> {
        let r = (2.5 * s).ceil() as i64;
        let k: Vec<f64> = (-r..=r)
            .map(|i| (-(i * i) as f64 / (2.0 * s * s)).exp())
            .collect();
        let sum: f64 = k.iter().sum();
        k.iter().map(|v| (v / sum) as f32).collect()
    }
    let (ky, kx) = (kernel(sigma), kernel((sigma * rx).max(0.3)));
    let (ry, rxr) = ((ky.len() / 2) as i64, (kx.len() / 2) as i64);
    let mut tmp = [0f32; GW * GH];
    for y in 0..GH {
        for x in 0..GW {
            let mut v = 0.0;
            for (i, k) in kx.iter().enumerate() {
                let xx = x as i64 + i as i64 - rxr;
                if (0..GW as i64).contains(&xx) {
                    v += k * c[y * GW + xx as usize];
                }
            }
            tmp[y * GW + x] = v;
        }
    }
    let mut out = [0f32; GW * GH];
    for y in 0..GH {
        for x in 0..GW {
            let mut v = 0.0;
            for (i, k) in ky.iter().enumerate() {
                let yy = y as i64 + i as i64 - ry;
                if (0..GH as i64).contains(&yy) {
                    v += k * tmp[yy as usize * GW + x];
                }
            }
            out[y * GW + x] = v;
        }
    }
    let m = out.iter().cloned().fold(0.0f32, f32::max);
    if m > 0.0 {
        for v in out.iter_mut() {
            *v /= m;
        }
    }
    out
}

/// Score above which a component is not a digit.
const MAX_SCORE: f64 = 0.11;

/// Group components into lines and read them.
pub fn read_lines(g: &Gray, mask: &[bool]) -> Vec<Line> {
    // single pixels are specks, unless solid with an antialiased halo (a small font's dot)
    let solid_dot = |c: &Comp| {
        let (x, y) = c.px[0];
        let mut halo = 0.0;
        for yy in y.saturating_sub(1)..=(y + 1).min(g.h - 1) {
            for xx in x.saturating_sub(1)..=(x + 1).min(g.w - 1) {
                if (xx, yy) != (x, y) {
                    halo += g.d[yy * g.w + xx];
                }
            }
        }
        g.d[y * g.w + x] > 0.8 && halo >= 0.3
    };
    let mut comps: Vec<Comp> = components(g, mask)
        .into_iter()
        .filter(|c| c.px.len() >= 2 || solid_dot(c))
        .collect();
    comps = merge_broken(comps);
    comps.sort_by_key(|c| (c.x0, c.y0));
    let n = comps.len();
    // components much taller than most (words of a rotated axis title run together) join no
    // line: next to one, digits would look like dots
    let mut hs: Vec<usize> = comps.iter().map(|c| c.h()).filter(|h| *h >= 4).collect();
    hs.sort_unstable();
    let tall = hs.get(hs.len() / 2).map_or(usize::MAX, |m| (5 * m) / 2);
    // union components that sit next to each other on a line: vertical overlap, small gap
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..n {
        for j in (i + 1)..n {
            let (a, b) = (&comps[i], &comps[j]);
            if a.h() > tall || b.h() > tall {
                continue;
            }
            let hmax = a.h().max(b.h()) as f64;
            if b.x0 as f64 > a.x1 as f64 + 0.6 * hmax + 1.0 {
                continue;
            }
            let ov = (a.y1.min(b.y1) as i64 - a.y0.max(b.y0) as i64 + 1) as f64;
            if ov <= 0.0 {
                continue;
            }
            let hmin = a.h().min(b.h()) as f64;
            let gap = b.x0 as f64 - a.x1 as f64 - 1.0;
            // a small component next to a big one is an exponent, a minus or a dot only;
            // otherwise heights must be alike (labels next to an axis title are not one line)
            let flat = |c: &Comp| c.w() as f64 >= 1.5 * c.h() as f64 || c.h() as f64 <= 0.3 * hmax;
            let alike = hmin >= 0.4 * hmax || flat(a) || flat(b);
            let reach = if flat(a) || flat(b) { hmax } else { hmin };
            // a multiplication sign (between a mantissa and "10"): square, shorter than its
            // neighbour and inside its height, set apart by a space each side
            let times = |c: &Comp, o: &Comp| {
                let (w, h) = (c.w() as f64, c.h() as f64);
                (0.7 * h..=1.4 * h).contains(&w)
                    && h >= 0.45 * o.h() as f64
                    && h <= 0.85 * o.h() as f64
                    && c.y0 > o.y0
                    && c.y1 < o.y1
            };
            let wide = (times(a, b) || times(b, a)) && gap <= 0.8 * hmax + 1.5;
            if alike && (gap <= 0.45 * reach + 1.5 || wide) && gap >= -(a.w().min(b.w()) as f64) {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                parent[ri.max(rj)] = ri.min(rj);
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for i in 0..n {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut lines = Vec::new();
    for (_, idx) in groups {
        let cs: Vec<&Comp> = idx.iter().map(|i| &comps[*i]).collect();
        if let Some(l) = read_line(g, &cs) {
            lines.push(l);
        }
    }
    // tick labels share one font size: a lone tall "digit" much taller than the labels of
    // several characters is a word of a rotated axis title read as a "1"
    let mut hs: Vec<f64> = lines
        .iter()
        .filter(|l| l.chars.len() >= 2)
        .map(|l| l.digit_h)
        .collect();
    if hs.len() >= 3 {
        hs.sort_by(f64::total_cmp);
        let med = hs[hs.len() / 2];
        lines.retain(|l| l.digit_h <= 1.6 * med);
    }
    lines.sort_by(|a, b| {
        a.chars[0]
            .baseline
            .total_cmp(&b.chars[0].baseline)
            .then(a.chars[0].x0.total_cmp(&b.chars[0].x0))
    });
    lines
}

/// One digit cut out of touching digits: (left x, digit, match distance).
type Piece = (f64, char, f64);

/// Split a component of touching digits into k equal-width pieces (digits share one width in
/// most fonts), cutting at the column with least ink near each equal division; the k whose
/// worst piece reads best wins. Gives (x0, digit, score) per piece.
fn split_digits(g: &Gray, c: &Comp) -> Option<Vec<Piece>> {
    let (w, h) = (c.w() as f64, c.h() as f64);
    // where digits touch, only anti-aliased (light) pixels join them; the hollow of a "0"
    // has little ink too, but dark pixels: cut at the column whose darkest pixel is lightest
    let mut col = vec![0.0f64; c.w()];
    for &(x, y) in &c.px {
        col[x - c.x0] = col[x - c.x0].max(g.at(x, y) as f64);
    }
    let mut best: Option<(f64, Vec<Piece>)> = None;
    for k in 2..=8usize {
        let pitch = w / k as f64;
        if pitch < 0.55 * h || pitch > 1.0 * h {
            continue;
        }
        // two ways to cut: at equal divisions (touching digits of one width), or at the
        // lightest column near each division
        for refine in [false, true] {
            let mut cuts = vec![0usize];
            for i in 1..k {
                let m = (i as f64 * pitch).round() as i64;
                let r = if refine {
                    (0.2 * pitch).round().max(1.0) as i64
                } else {
                    0
                };
                let lo = (m - r).max(1) as usize;
                let hi = ((m + r) as usize).min(c.w() - 1);
                let cut = (lo..=hi).min_by(|a, b| col[*a].total_cmp(&col[*b]))?;
                cuts.push(cut);
            }
            cuts.push(c.w());
            let mut out = Vec::new();
            let mut worst = 0.0f64;
            for p in cuts.windows(2) {
                // drop the light joining columns at both ends
                let (mut pa, mut pb) = (p[0], p[1]);
                while pb > pa + 1 && col[pa] < 0.5 {
                    pa += 1;
                }
                while pb > pa + 1 && col[pb - 1] < 0.5 {
                    pb -= 1;
                }
                let (a, b) = (c.x0 + pa, c.x0 + pb);
                if b <= a + 1 {
                    worst = f64::INFINITY;
                    break;
                }
                // trim the piece to its ink
                let ink: Vec<&(usize, usize)> =
                    c.px.iter().filter(|(x, _)| *x >= a && *x < b).collect();
                let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
                for (x, y) in ink {
                    x0 = x0.min(*x);
                    x1 = x1.max(*x);
                    y0 = y0.min(*y);
                    y1 = y1.max(*y);
                }
                if x0 == usize::MAX {
                    worst = f64::INFINITY;
                    break;
                }
                let (ch, s) = read_digit(g, x0 as f64, y0 as f64, x1 as f64 + 1.0, y1 as f64 + 1.0);
                worst = worst.max(s);
                out.push((x0 as f64, ch, s));
            }
            if worst <= MAX_SCORE && best.as_ref().is_none_or(|b| worst < b.0) {
                best = Some((worst, out));
            }
        }
    }
    best.map(|b| b.1)
}

/// Thin strokes of a small glyph can break apart at low resolution (the "2" and "3" of a
/// serif exponent): join components stacked on each other, overlapping in x by half the
/// narrower one, with at most two pixels between them.
fn merge_broken(mut comps: Vec<Comp>) -> Vec<Comp> {
    loop {
        let mut merged = false;
        'outer: for i in 0..comps.len() {
            for j in 0..comps.len() {
                if i == j {
                    continue;
                }
                let (a, b) = (&comps[i], &comps[j]);
                let ox = a.x1.min(b.x1) as i64 - a.x0.max(b.x0) as i64 + 1;
                let gap = b.y0 as i64 - a.y1 as i64 - 1;
                if ox as f64 >= 0.5 * a.w().min(b.w()) as f64 && (0..=2).contains(&gap) {
                    let b = comps.remove(j);
                    let a = &mut comps[if j < i { i - 1 } else { i }];
                    a.x0 = a.x0.min(b.x0);
                    a.x1 = a.x1.max(b.x1);
                    a.y0 = a.y0.min(b.y0);
                    a.y1 = a.y1.max(b.y1);
                    a.px.extend(b.px);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            return comps;
        }
    }
}

/// Read one line of components; None if anything in it is not a tick-label character.
fn read_line(g: &Gray, cs: &[&Comp]) -> Option<Line> {
    if std::env::var_os("LYNCEUS_RASTER_DEBUG").is_some() {
        let b: Vec<String> = cs
            .iter()
            .map(|c| format!("[{} {} {} {}]", c.x0, c.y0, c.x1, c.y1))
            .collect();
        eprintln!("line {}", b.join(" "));
    }
    let maxh = cs.iter().map(|c| c.h()).max()? as f64;
    if !(4.0..=80.0).contains(&maxh) {
        return None;
    }
    // the line's baseline: bottom of its full-height characters
    let big: Vec<&&Comp> = cs.iter().filter(|c| c.h() as f64 >= 0.8 * maxh).collect();
    let mut bottoms: Vec<usize> = big.iter().map(|c| c.y1).collect();
    bottoms.sort();
    let baseline = bottoms[bottoms.len() / 2] as f64 + 1.0;
    let top = baseline - maxh;
    // classify components; exponent ones are kept apart for a second pass
    enum K {
        Digit(char, f64),
        Times,
        Dot,
        Minus,
        Sup,
        Split,
    }
    let mut kinds: Vec<K> = Vec::new();
    let mut pieces: Vec<(f64, char, f64)> = Vec::new();
    for c in cs {
        let (h, w) = (c.h() as f64, c.w() as f64);
        let bottom = c.y1 as f64 + 1.0;
        let mid = (c.y0 as f64 + bottom) / 2.0;
        if is_times(g, c, top, baseline, maxh) {
            kinds.push(K::Times);
        } else if h >= 0.8 * maxh && (bottom - baseline).abs() <= 1.5 {
            let (ch, s) = read_digit(g, c.x0 as f64, c.y0 as f64, c.x1 as f64 + 1.0, bottom);
            if s > MAX_SCORE && w > 0.8 * h {
                // digits touching each other (small text): split into equal-width pieces
                if let Some(ds) = split_digits(g, c) {
                    for (x0, ch, s) in ds {
                        pieces.push((x0, ch, s));
                    }
                    kinds.push(K::Split);
                    continue;
                }
            }
            if s > MAX_SCORE {
                if std::env::var_os("LYNCEUS_RASTER_DEBUG").is_some() {
                    eprintln!(
                        "reject digit {ch} {s:.3} box {}x{} at {},{}",
                        c.w(),
                        c.h(),
                        c.x0,
                        c.y0
                    );
                }
                return None;
            }
            kinds.push(K::Digit(ch, s));
        } else if h <= 0.3 * maxh && w <= 0.4 * maxh && (bottom - baseline).abs() <= 1.5 {
            kinds.push(K::Dot);
        } else if h <= 0.3 * maxh
            && w >= 1.5 * h
            && mid > top + 0.25 * maxh
            && mid < baseline - 0.25 * maxh
        {
            kinds.push(K::Minus);
        } else if bottom < baseline - 0.2 * maxh && h < 0.85 * maxh {
            kinds.push(K::Sup);
        } else {
            if std::env::var_os("LYNCEUS_RASTER_DEBUG").is_some() {
                eprintln!(
                    "reject comp {}x{} at {},{} maxh {maxh} base {baseline}",
                    c.w(),
                    c.h(),
                    c.x0,
                    c.y0
                );
            }
            return None;
        }
    }
    // exponent: components raised above the baseline, read as their own small line
    let sup: Vec<&Comp> = cs
        .iter()
        .zip(&kinds)
        .filter(|(_, k)| matches!(k, K::Sup))
        .map(|(c, _)| *c)
        .collect();
    let mut sup_chars: Vec<Char> = Vec::new();
    if !sup.is_empty() {
        // height of the exponent's digits (a raised minus alone is not an exponent)
        let is_minus = |c: &Comp| c.w() as f64 >= 1.5 * c.h() as f64 && c.h() as f64 <= 0.3 * maxh;
        let sh = sup
            .iter()
            .filter(|c| !is_minus(c))
            .map(|c| c.h())
            .max()
            .unwrap_or(0) as f64;
        if sh == 0.0 {
            return None;
        }
        let sbig: Vec<&&Comp> = sup.iter().filter(|c| c.h() as f64 >= 0.8 * sh).collect();
        if sbig.is_empty() {
            return None;
        }
        let sbase = sbig.iter().map(|c| c.y1).max().unwrap() as f64 + 1.0;
        for c in &sup {
            let h = c.h() as f64;
            let bottom = c.y1 as f64 + 1.0;
            let ch = if is_minus(c) {
                '−'
            } else if h >= 0.8 * sh {
                let (ch, s) = read_digit(g, c.x0 as f64, c.y0 as f64, c.x1 as f64 + 1.0, bottom);
                if s > MAX_SCORE {
                    return None;
                }
                ch
            } else {
                return None;
            };
            sup_chars.push(Char {
                text: ch,
                x0: c.x0 as f64,
                baseline: sbase,
                size_px: sh / DIGIT_EM,
                advance_px: 0.0,
                score: 0.0,
            });
        }
    }
    let size = maxh / DIGIT_EM;
    let mut chars: Vec<Char> = cs
        .iter()
        .zip(&kinds)
        .filter_map(|(c, k)| {
            let (text, score) = match k {
                K::Digit(ch, s) => (*ch, *s),
                K::Times => ('×', 0.0),
                K::Dot => ('.', 0.0),
                K::Minus => ('−', 0.0),
                K::Sup | K::Split => return None,
            };
            Some(Char {
                text,
                x0: c.x0 as f64,
                baseline,
                size_px: size,
                advance_px: 0.0,
                score,
            })
        })
        .collect();
    for (x0, ch, sc) in &pieces {
        chars.push(Char {
            text: *ch,
            x0: *x0,
            baseline,
            size_px: size,
            advance_px: 0.0,
            score: *sc,
        });
    }
    if !chars.iter().any(|c| c.text.is_ascii_digit()) {
        return None;
    }
    chars.extend(sup_chars);
    chars.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    // advances: up to the next character; the last one gets its ink width and a little
    let right = cs.iter().map(|c| c.x1 as f64 + 1.0).fold(0.0, f64::max);
    for i in 0..chars.len() {
        chars[i].advance_px = if i + 1 < chars.len() {
            chars[i + 1].x0 - chars[i].x0
        } else {
            right - chars[i].x0 + 0.1 * chars[i].size_px
        };
    }
    Some(Line {
        chars,
        digit_h: maxh,
    })
}

/// A multiplication sign ("6×10¹", log axes labelled between decades): about as wide as
/// tall, shorter than a digit and off both the baseline and the digits' top, with ink at its
/// centre and towards its four corners but not at the middles of its sides.
fn is_times(g: &Gray, c: &Comp, top: f64, baseline: f64, maxh: f64) -> bool {
    let (w, h) = (c.w() as f64, c.h() as f64);
    let bottom = c.y1 as f64 + 1.0;
    if !(0.35 * maxh..=0.8 * maxh).contains(&h)
        || !(0.7 * h..=1.4 * h).contains(&w)
        || bottom > baseline - 1.0
        || (c.y0 as f64) < top + 1.0
        || h < 5.0
    {
        return false;
    }
    let at = |fx: f64, fy: f64| {
        let x = (c.x0 as f64 + fx * (w - 1.0)).round() as usize;
        let y = (c.y0 as f64 + fy * (h - 1.0)).round() as usize;
        // darkest in a 3×3 neighbourhood
        let mut d = 0.0f32;
        for yy in y.saturating_sub(1)..=(y + 1).min(g.h - 1) {
            for xx in x.saturating_sub(1)..=(x + 1).min(g.w - 1) {
                d = d.max(g.at(xx, yy));
            }
        }
        d
    };
    let ink = 0.35;
    at(0.5, 0.5) > ink
        && [(0.1, 0.1), (0.9, 0.1), (0.1, 0.9), (0.9, 0.9)]
            .iter()
            .all(|(x, y)| at(*x, *y) > ink)
        && [(0.5, 0.0), (0.0, 0.5), (1.0, 0.5), (0.5, 1.0)]
            .iter()
            .all(|(x, y)| at(*x, *y) < ink)
}

/// Pixels per inch from the tick labels, assuming 10 pt digits (a common default).
pub fn estimate_dpi(lines: &[Line]) -> Option<f64> {
    let mut hs: Vec<f64> = lines.iter().map(|l| l.digit_h).collect();
    if hs.is_empty() {
        return None;
    }
    hs.sort_by(|a, b| a.total_cmp(b));
    let h = hs[hs.len() / 2];
    Some(h / (10.0 * DIGIT_EM) * 72.0)
}
