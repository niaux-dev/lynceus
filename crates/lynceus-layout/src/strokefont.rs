//! Stroke text: text drawn as polylines, read back as glyphs.
//!
//! Some plotting systems draw text with a stroke (vector) font, so the file holds no glyphs,
//! only short stroked paths: CERNLIB's HIGZ (PAW) does this by default. [`recognise`] matches
//! runs of such paths against the character shapes of the font (`stroke_font.txt`, made by
//! `tools/gen_stroke_font.py`) and replaces each matched group by a [`Primitive::Glyph`], so
//! text runs, tick labels and titles are found the usual way.
//!
//! Matching, per character: the strokes of a template and the same number of consecutive
//! paths are resampled to points evenly spaced along each stroke; the template is scaled and
//! moved onto the paths (least squares; text upright or turned by 90 degrees) and accepted if
//! the remaining distance is small against the character height. Shapes that do not fix a
//! scale and position on their own (straight strokes: `-`, `/`, `l`; tiny ones: `.`) are only
//! read next to a recognised character, where its size, angle and the pen position after it
//! (or before it) are known. Single characters standing alone are kept only where they are
//! unlikely to be a plot marker (a digit, or a letter other than o, x).

use std::sync::OnceLock;

use lynceus_scene::{Paint, Primitive, Scene, Seg, round};

/// Points per stroke after resampling.
const N: usize = 12;
/// Cap height in em: a glyph's font size is its cap height / CAP_EM.
const CAP_EM: f64 = 0.72;
/// Largest RMS distance (in cap heights) of a freely placed character.
const FREE_RESID: f64 = 0.045;
/// Largest RMS distance of a character placed at a known pen position and size.
const FIXED_RESID: f64 = 0.07;
/// Largest path (points) that can be part of a character.
const MAX_SIZE: f64 = 40.0;
/// Shapes standing alone that are as likely a plot marker as a character.
const MARKER_LIKE: &[char] = &['o', 'O', 'x', 'X', '+', '*', '.', '-', '=', 'v'];

/// Template and path points, paired.
type Pairs = (Vec<[f64; 2]>, Vec<[f64; 2]>);

struct Template {
    ch: char,
    adv: f64,
    /// The strokes' vertices, and the strokes resampled to N points each.
    raw: Vec<Vec<[f64; 2]>>,
    sampled: Vec<Vec<[f64; 2]>>,
    strokes: usize,
    /// Fixes no scale and position on its own (straight or tiny).
    weak: bool,
}

struct Font {
    glyphs: Vec<Template>,
    space: f64,
}

fn font() -> &'static Font {
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| {
        let mut glyphs = Vec::new();
        let mut space = 0.5;
        for line in include_str!("stroke_font.txt").lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let mut f = line.split('\t');
            let ch = f
                .next()
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .and_then(char::from_u32)
                .expect("stroke_font.txt: code point");
            let adv: f64 = f
                .next()
                .and_then(|a| a.parse().ok())
                .expect("stroke_font.txt: advance");
            let strokes: Vec<Vec<[f64; 2]>> = f
                .next()
                .unwrap_or("")
                .split(';')
                .filter(|s| !s.trim().is_empty())
                .map(|s| {
                    s.split_whitespace()
                        .map(|p| {
                            let (x, y) = p.split_once(',').expect("stroke_font.txt: point");
                            [x.parse().unwrap(), y.parse().unwrap()]
                        })
                        .collect()
                })
                .collect();
            if ch == ' ' {
                space = adv;
                continue;
            }
            let (lo, hi) = bounds(strokes.iter().flatten());
            let diag = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2)).sqrt();
            let weak = diag < 0.3 || (strokes.len() == 1 && straight(&strokes[0]));
            glyphs.push(Template {
                ch,
                adv,
                sampled: strokes.iter().map(|s| resample(s)).collect(),
                strokes: strokes.len(),
                raw: strokes,
                weak,
            });
        }
        Font { glyphs, space }
    })
}

fn bounds<'a>(pts: impl Iterator<Item = &'a [f64; 2]>) -> ([f64; 2], [f64; 2]) {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// All points within 3% of the chord's length from the chord.
fn straight(s: &[[f64; 2]]) -> bool {
    let (a, b) = (s[0], s[s.len() - 1]);
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    len > 0.0
        && s.iter()
            .all(|p| ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]).abs() / len <= 0.03 * len)
}

/// N points evenly spaced along a polyline.
fn resample(s: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut cum = vec![0.0];
    for w in s.windows(2) {
        let d = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
        cum.push(cum.last().unwrap() + d);
    }
    let total = *cum.last().unwrap();
    (0..N)
        .map(|i| {
            let t = total * i as f64 / (N - 1) as f64;
            let k = cum.partition_point(|c| *c < t).clamp(1, s.len().max(2) - 1);
            if s.len() < 2 {
                return s[0];
            }
            let seg = cum[k] - cum[k - 1];
            let f = if seg > 0.0 {
                ((t - cum[k - 1]) / seg).clamp(0.0, 1.0)
            } else {
                0.0
            };
            [
                s[k - 1][0] + f * (s[k][0] - s[k - 1][0]),
                s[k - 1][1] + f * (s[k][1] - s[k - 1][1]),
            ]
        })
        .collect()
}

/// Corresponding points of a template and paths: the vertices where a stroke has as many as
/// the template's (the same font: the same vertices, so no drift along the stroke), else
/// both resampled.
fn pair(
    t: &Template,
    raw: &[Vec<[f64; 2]>],
    sampled: &[Vec<[f64; 2]>],
    angle: f64,
) -> (Vec<[f64; 2]>, Vec<[f64; 2]>) {
    let (mut tp, mut pp) = (Vec::new(), Vec::new());
    for j in 0..t.strokes {
        if t.raw[j].len() == raw[j].len() {
            tp.extend(t.raw[j].iter().map(|q| rot(*q, angle)));
            pp.extend_from_slice(&raw[j]);
        } else {
            tp.extend(t.sampled[j].iter().map(|q| rot(*q, angle)));
            pp.extend_from_slice(&sampled[j]);
        }
    }
    (tp, pp)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        (v[m - 1] + v[m]) / 2.0
    }
}

fn rot(p: [f64; 2], deg: f64) -> [f64; 2] {
    if deg == 0.0 { p } else { [-p[1], p[0]] }
}

/// A character found: which paths (primitive indices `first..first+strokes`), placement.
#[derive(Clone, Debug)]
struct Found {
    first: usize,
    strokes: usize,
    ch: char,
    adv: f64,
    s: f64,
    o: [f64; 2],
    angle: f64,
    resid: f64,
    weak: bool,
}

/// Choose among fits of the same paths by the neighbours: the size they have, else their case.
fn settle(found: &mut [Found], free: &[Vec<Found>]) {
    for k in 0..found.len() {
        let c = &found[k];
        let alts: Vec<&Found> = free[c.first]
            .iter()
            .filter(|a| a.strokes == c.strokes && a.angle == c.angle)
            .collect();
        if alts.len() < 2 {
            continue;
        }
        let prev = (k > 0
            && found[k - 1].first + found[k - 1].strokes == c.first
            && found[k - 1].angle == c.angle)
            .then(|| &found[k - 1]);
        let next = (k + 1 < found.len()
            && c.first + c.strokes == found[k + 1].first
            && found[k + 1].angle == c.angle)
            .then(|| &found[k + 1]);
        let refs: Vec<&Found> = prev.into_iter().chain(next).collect();
        if refs.is_empty() {
            continue;
        }
        let rs = refs.iter().map(|r| r.s.ln()).sum::<f64>() / refs.len() as f64;
        let lower = refs.iter().any(|r| r.ch.is_lowercase());
        let digits = refs.iter().all(|r| r.ch.is_ascii_digit() || r.ch == '.');
        let score = |a: &Found| {
            let case = if a.ch.is_alphabetic() && a.ch.is_lowercase() != lower {
                0.01
            } else {
                0.0
            };
            // a digit among digits (0 O), a letter among letters
            let kind = if a.ch.is_ascii_digit() != digits {
                0.05
            } else {
                0.0
            };
            (a.s.ln() - rs).abs() + a.resid + case + kind
        };
        let best = alts
            .iter()
            .min_by(|a, b| score(a).total_cmp(&score(b)))
            .unwrap();
        found[k] = (*best).clone();
    }
}

/// Best scale and offset of (turned) template points `rt` onto `p`; RMS distance / scale.
fn fit_free(rt: &[[f64; 2]], p: &[[f64; 2]]) -> Option<(f64, [f64; 2], f64)> {
    let n = rt.len() as f64;
    let mt = rt
        .iter()
        .fold([0.0, 0.0], |a, q| [a[0] + q[0] / n, a[1] + q[1] / n]);
    let mp = p
        .iter()
        .fold([0.0, 0.0], |a, q| [a[0] + q[0] / n, a[1] + q[1] / n]);
    let (mut num, mut den) = (0.0, 0.0);
    for (a, b) in rt.iter().zip(p) {
        let (ta, pb) = ([a[0] - mt[0], a[1] - mt[1]], [b[0] - mp[0], b[1] - mp[1]]);
        num += ta[0] * pb[0] + ta[1] * pb[1];
        den += ta[0] * ta[0] + ta[1] * ta[1];
    }
    if den <= 0.0 || num <= 0.0 {
        return None;
    }
    let s = num / den;
    let o = [mp[0] - s * mt[0], mp[1] - s * mt[1]];
    Some((s, o, resid(rt, p, s, o)))
}

fn resid(rt: &[[f64; 2]], p: &[[f64; 2]], s: f64, o: [f64; 2]) -> f64 {
    let sq: f64 = rt
        .iter()
        .zip(p)
        .map(|(a, b)| (s * a[0] + o[0] - b[0]).powi(2) + (s * a[1] + o[1] - b[1]).powi(2))
        .sum();
    (sq / rt.len() as f64).sqrt() / s
}

/// Polyline points of a path that could be a stroke of a character: not clipped, or clipped
/// only to the whole page (`open[clip]`; PAW sets one per zone of a divided picture).
fn stroke_points(p: &Primitive, open: &[bool]) -> Option<Vec<[f64; 2]>> {
    let Primitive::Path {
        clip,
        segs,
        bbox,
        fill: None,
        stroke: Some(_),
        ..
    } = p
    else {
        return None;
    };
    if clip.is_some_and(|c| !open.get(c).copied().unwrap_or(false)) {
        return None;
    }
    if bbox[2] - bbox[0] > MAX_SIZE || bbox[3] - bbox[1] > MAX_SIZE {
        return None;
    }
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(segs.len());
    for (k, s) in segs.iter().enumerate() {
        match (k, s) {
            (0, Seg::M(q)) => pts.push(*q),
            (k, Seg::L(q)) if k > 0 => {
                if pts.last() != Some(q) {
                    pts.push(*q)
                }
            }
            (k, Seg::Z) if k > 0 && k == segs.len() - 1 => {
                if pts.last() != pts.first() {
                    pts.push(pts[0])
                }
            }
            _ => return None,
        }
    }
    (pts.len() >= 2).then_some(pts)
}

/// The scene with stroke-font text replaced by glyphs (unchanged if there is none).
pub fn recognise(scene: &Scene) -> Scene {
    let f = font();
    let prims = &scene.primitives;
    let [w, h] = scene.size;
    let mut open: Vec<bool> = Vec::with_capacity(scene.clips.len());
    for c in &scene.clips {
        let [x0, y0, x1, y1] = c.bbox;
        let page = c.is_rect && x0 <= 1.0 && y0 <= 1.0 && x1 >= w - 1.0 && y1 >= h - 1.0;
        open.push(
            page && c
                .parent
                .is_none_or(|q| open.get(q).copied().unwrap_or(false)),
        );
    }
    let cand: Vec<Option<Vec<[f64; 2]>>> = prims.iter().map(|p| stroke_points(p, &open)).collect();
    if cand.iter().all(|c| c.is_none()) {
        return scene.clone();
    }
    let samples: Vec<Option<Vec<[f64; 2]>>> = cand
        .iter()
        .map(|c| c.as_ref().map(|s| resample(s)))
        .collect();
    let n = prims.len();
    // template and path points of paths i..i+k, if all of them are candidates
    let points = |t: &Template, i: usize, angle: f64| -> Option<Pairs> {
        let k = t.strokes;
        if i + k > n || cand[i..i + k].iter().any(|c| c.is_none()) {
            return None;
        }
        let raw: Vec<Vec<[f64; 2]>> = cand[i..i + k].iter().map(|c| c.clone().unwrap()).collect();
        let sampled: Vec<Vec<[f64; 2]>> = samples[i..i + k]
            .iter()
            .map(|c| c.clone().unwrap())
            .collect();
        Some(pair(t, &raw, &sampled, angle))
    };

    // 1. characters that place themselves: best free fit per start path
    let mut free: Vec<Vec<Found>> = vec![Vec::new(); n];
    for i in 0..n {
        if cand[i].is_none() {
            continue;
        }
        for t in f.glyphs.iter().filter(|t| !t.weak) {
            for angle in [0.0, 90.0] {
                let Some((rt, p)) = points(t, i, angle) else {
                    continue;
                };
                if let Some((s, o, r)) = fit_free(&rt, &p)
                    && r <= FREE_RESID
                    && (1.5..=MAX_SIZE).contains(&s)
                {
                    free[i].push(Found {
                        first: i,
                        strokes: t.strokes,
                        ch: t.ch,
                        adv: t.adv,
                        s,
                        o,
                        angle,
                        resid: r,
                        weak: false,
                    });
                }
            }
        }
    }
    // best cover of the paths: fewest paths left over, then least distance
    let mut best: Vec<(usize, f64, Option<usize>)> = vec![(0, 0.0, None); n + 1];
    // best[i]: cost of paths i..n; choice = index into free[i]
    for i in (0..n).rev() {
        let skip = (
            best[i + 1].0 + cand[i].is_some() as usize,
            best[i + 1].1,
            None,
        );
        let mut b = skip;
        for (k, c) in free[i].iter().enumerate() {
            let next = &best[i + c.strokes];
            let cost = (next.0, next.1 + c.resid, Some(k));
            if (cost.0, cost.1) < (b.0, b.1) {
                b = cost;
            }
        }
        best[i] = b;
    }
    let mut found: Vec<Found> = Vec::new();
    let mut i = 0;
    while i < n {
        match best[i].2 {
            Some(k) => {
                let c = free[i][k].clone();
                i += c.strokes;
                found.push(c);
            }
            None => i += 1,
        }
    }

    // shapes alike up to scale (o O, c C, s S, x X, ...): the size of the neighbours decides;
    // the same shape (l I): the case of the neighbours
    for _ in 0..2 {
        settle(&mut found, &free);
    }

    // 2. characters next to recognised ones, placed by the pen: forwards and backwards
    let mut taken = vec![false; n];
    for c in &found {
        taken[c.first..c.first + c.strokes]
            .iter_mut()
            .for_each(|t| *t = true);
    }
    let fixed = |i: usize,
                 k: usize,
                 s: f64,
                 o: [f64; 2],
                 angle: f64,
                 taken: &[bool],
                 t: &Template|
     -> Option<f64> {
        if i + k > n || taken[i..i + k].iter().any(|t| *t) {
            return None;
        }
        let (rt, p) = points(t, i, angle)?;
        let r = resid(&rt, &p, s, o);
        (r <= FIXED_RESID).then_some(r)
    };
    // the same shape in both cases (l I): the case of the neighbour
    let case = |t: &Template, c: &Found| {
        if t.ch.is_alphabetic()
            && c.ch.is_alphabetic()
            && t.ch.is_lowercase() != c.ch.is_lowercase()
        {
            0.01
        } else {
            0.0
        }
    };
    loop {
        found.sort_by_key(|c| c.first);
        let mut added: Option<Found> = None;
        'outer: for c in &found {
            let dir = rot([1.0, 0.0], c.angle);
            // after c
            let at = c.first + c.strokes;
            for gap in [0.0, f.space] {
                let pen = (c.adv + gap) * c.s;
                let o = [c.o[0] + pen * dir[0], c.o[1] + pen * dir[1]];
                let mut b: Option<(f64, &Template)> = None;
                for t in &f.glyphs {
                    if let Some(r) = fixed(at, t.strokes, c.s, o, c.angle, &taken, t)
                        && b.is_none_or(|b| r + case(t, c) < b.0 + case(b.1, c))
                    {
                        b = Some((r, t));
                    }
                }
                if let Some((r, t)) = b {
                    added = Some(Found {
                        first: at,
                        strokes: t.strokes,
                        ch: t.ch,
                        adv: t.adv,
                        s: c.s,
                        o,
                        angle: c.angle,
                        resid: r,
                        weak: t.weak,
                    });
                    break 'outer;
                }
            }
            // before c
            let mut b: Option<(f64, &Template, [f64; 2])> = None;
            for t in &f.glyphs {
                if t.strokes > c.first {
                    continue;
                }
                for gap in [0.0, f.space] {
                    let pen = (t.adv + gap) * c.s;
                    let o = [c.o[0] - pen * dir[0], c.o[1] - pen * dir[1]];
                    if let Some(r) =
                        fixed(c.first - t.strokes, t.strokes, c.s, o, c.angle, &taken, t)
                        && b.is_none_or(|b| r + case(t, c) < b.0 + case(b.1, c))
                    {
                        b = Some((r, t, o));
                    }
                }
            }
            if let Some((r, t, o)) = b {
                added = Some(Found {
                    first: c.first - t.strokes,
                    strokes: t.strokes,
                    ch: t.ch,
                    adv: t.adv,
                    s: c.s,
                    o,
                    angle: c.angle,
                    resid: r,
                    weak: t.weak,
                });
                break 'outer;
            }
        }
        let Some(a) = added else { break };
        taken[a.first..a.first + a.strokes]
            .iter_mut()
            .for_each(|t| *t = true);
        found.push(a);
    }
    found.sort_by_key(|c| c.first);

    // 3. single characters: keep those unlikely to be a marker
    let near = |a: &Found, b: &Found| {
        (a.first + a.strokes == b.first || b.first + b.strokes == a.first)
            && (a.angle - b.angle).abs() < 1.0
            && ((a.o[0] - b.o[0]).powi(2) + (a.o[1] - b.o[1]).powi(2)).sqrt() < 3.0 * a.s.max(b.s)
    };
    let keep: Vec<bool> = (0..found.len())
        .map(|k| {
            let c = &found[k];
            let alone = !(k > 0 && near(&found[k - 1], c))
                && !(k + 1 < found.len() && near(c, &found[k + 1]));
            !alone || (!c.weak && !MARKER_LIKE.contains(&c.ch))
        })
        .collect();
    let found: Vec<Found> = found
        .into_iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(c, _)| c)
        .collect();
    if found.is_empty() {
        return scene.clone();
    }

    // 4. runs: characters drawn one after the other on one baseline get one size and baseline,
    // and their origins at the pen positions (single fits jitter by a few hundredths of the
    // height, which would part a number); a gap of one space width becomes a space
    let mut found = found;
    let mut space_before = vec![false; found.len()];
    let mut k = 0;
    while k < found.len() {
        let mut e = k + 1;
        let mut pens = vec![0.0];
        let mut cum = 0.0;
        while e < found.len() {
            let (a, b) = (&found[e - 1], &found[e]);
            if b.first != a.first + a.strokes
                || (a.angle - b.angle).abs() > 0.5
                || (a.s / b.s).ln().abs() > 0.15
            {
                break;
            }
            let (dir, nrm) = (rot([1.0, 0.0], a.angle), rot([0.0, 1.0], a.angle));
            let d = [b.o[0] - a.o[0], b.o[1] - a.o[1]];
            let (along, across) = (d[0] * dir[0] + d[1] * dir[1], d[0] * nrm[0] + d[1] * nrm[1]);
            if across.abs() > 0.15 * a.s.max(b.s) {
                break;
            }
            let gap = along / a.s - a.adv;
            let digit = |c: char| c.is_ascii_digit() || c == '.';
            let space = if gap.abs() < 0.25 {
                false
            } else if (gap - f.space).abs() < 0.25 && !(digit(a.ch) && digit(b.ch)) {
                // (numbers a space apart are two labels: tick labels are written one by one)
                true
            } else {
                break;
            };
            space_before[e] = space;
            cum += a.adv + if space { f.space } else { 0.0 };
            pens.push(cum);
            e += 1;
        }
        if e - k >= 2 {
            let angle = found[k].angle;
            let (dir, nrm) = (rot([1.0, 0.0], angle), rot([0.0, 1.0], angle));
            let s = median(found[k..e].iter().map(|c| c.s).collect());
            let across = median(
                found[k..e]
                    .iter()
                    .map(|c| c.o[0] * nrm[0] + c.o[1] * nrm[1])
                    .collect(),
            );
            let along0 = median(
                found[k..e]
                    .iter()
                    .zip(&pens)
                    .map(|(c, p)| c.o[0] * dir[0] + c.o[1] * dir[1] - p * s)
                    .collect(),
            );
            for (c, p) in found[k..e].iter_mut().zip(&pens) {
                let u = along0 + p * s;
                c.o = [u * dir[0] + across * nrm[0], u * dir[1] + across * nrm[1]];
                c.s = s;
            }
        }
        k = e;
    }

    // HIGZ raises a superscript by about 0.9 of its base's font size, higher than other
    // renderers: lower it to a usual raise, so text runs take it as an exponent ("10^{-1}")
    let mut k = 1;
    while k < found.len() {
        let a = &found[k - 1];
        let b = &found[k];
        let contiguous = b.first == a.first + a.strokes && (a.angle - b.angle).abs() < 0.5;
        let nrm = rot([0.0, 1.0], a.angle);
        let size = a.s / CAP_EM;
        let v = (b.o[0] - a.o[0]) * nrm[0] + (b.o[1] - a.o[1]) * nrm[1];
        if !contiguous || b.s > 0.85 * a.s || !(0.75 * size..1.05 * size).contains(&v) {
            k += 1;
            continue;
        }
        let shift = v - 0.6 * size;
        let small = b.s;
        let mut j = k;
        loop {
            found[j].o = [
                found[j].o[0] - shift * nrm[0],
                found[j].o[1] - shift * nrm[1],
            ];
            let next = j + 1;
            if next >= found.len()
                || found[next].first != found[j].first + found[j].strokes
                || (found[next].s / small).ln().abs() > 0.15
            {
                break;
            }
            j = next;
        }
        k = j + 1;
    }

    // a space where the size changes (after a subscript or superscript: "V_{bias} (V)")
    for k in 1..found.len() {
        let (a, b) = (&found[k - 1], &found[k]);
        if space_before[k] || b.first != a.first + a.strokes || (a.angle - b.angle).abs() > 0.5 {
            continue;
        }
        let dir = rot([1.0, 0.0], a.angle);
        let gap = (b.o[0] - a.o[0]) * dir[0] + (b.o[1] - a.o[1]) * dir[1] - a.adv * a.s;
        // only back to a bigger size (a superscript starts right after its base)
        space_before[k] = b.s > 1.15 * a.s
            && [a.s, b.s]
                .iter()
                .any(|sz| (gap - f.space * sz).abs() < 0.2 * sz);
    }

    // 5. the new scene: glyphs in place of their strokes; text drawn again over itself (PAW
    // redraws axes when it superimposes a plot) only once
    let mut start: Vec<Option<usize>> = vec![None; n];
    let mut inner = vec![false; n];
    for (k, c) in found.iter().enumerate() {
        let again = found[..k].iter().any(|b| {
            b.ch == c.ch
                && (b.angle - c.angle).abs() < 0.5
                && (b.s / c.s).ln().abs() < 0.05
                && ((b.o[0] - c.o[0]).powi(2) + (b.o[1] - c.o[1]).powi(2)).sqrt() < 0.05 * c.s
        });
        if again {
            inner[c.first..c.first + c.strokes]
                .iter_mut()
                .for_each(|t| *t = true);
            continue;
        }
        start[c.first] = Some(k);
        inner[c.first + 1..c.first + c.strokes]
            .iter_mut()
            .for_each(|t| *t = true);
    }
    let mut out: Vec<Primitive> = Vec::with_capacity(n);
    let glyph =
        |text: String, o: [f64; 2], s: f64, adv: f64, angle: f64, paint: Paint| Primitive::Glyph {
            z: 0,
            clip: None,
            text,
            origin: [round(o[0]), round(o[1])],
            size: round(s / CAP_EM),
            advance: Some(round(adv * s)),
            angle,
            paint,
        };
    for (i, p) in prims.iter().enumerate() {
        if inner[i] {
            continue;
        }
        let Some(k) = start[i] else {
            out.push(p.clone());
            continue;
        };
        let c = &found[k];
        let Primitive::Path {
            stroke: Some(st), ..
        } = p
        else {
            unreachable!()
        };
        if space_before[k] {
            let b = &found[k - 1];
            let dir = rot([1.0, 0.0], b.angle);
            let pen = [b.o[0] + b.adv * b.s * dir[0], b.o[1] + b.adv * b.s * dir[1]];
            // on the baseline and at the size of the text after it (a space after a
            // subscript belongs to the text that follows: "V_{bias} (V)")
            let nrm = rot([0.0, 1.0], b.angle);
            let v = (c.o[0] - pen[0]) * nrm[0] + (c.o[1] - pen[1]) * nrm[1];
            let pen = [pen[0] + v * nrm[0], pen[1] + v * nrm[1]];
            out.push(glyph(
                " ".into(),
                pen,
                c.s,
                f.space,
                b.angle,
                st.paint.clone(),
            ));
        }
        out.push(glyph(
            c.ch.to_string(),
            c.o,
            c.s,
            c.adv,
            c.angle,
            st.paint.clone(),
        ));
    }
    for (z, p) in out.iter_mut().enumerate() {
        match p {
            Primitive::Path { z: pz, .. }
            | Primitive::Glyph { z: pz, .. }
            | Primitive::Image { z: pz, .. } => *pz = z,
        }
    }
    Scene {
        primitives: out,
        ..scene.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lynceus_scene::{SCENE_SCHEMA, Source, Stroke};

    /// `text` written in the stroke font the way HIGZ does: one path per stroke, coordinates
    /// in steps of 0.25 pt; `s` is the cap height in points.
    fn write(out: &mut Vec<Primitive>, text: &str, s: f64, at: [f64; 2], angle: f64) {
        let f = font();
        let q = |v: f64| (v * 4.0).round() / 4.0;
        let mut pen = 0.0;
        for ch in text.chars() {
            if ch == ' ' {
                pen += f.space;
                continue;
            }
            let t = f
                .glyphs
                .iter()
                .find(|t| t.ch == ch)
                .expect("character in the font");
            for st in &t.raw {
                let pts: Vec<[f64; 2]> = st
                    .iter()
                    .map(|p| {
                        let r = rot([(p[0] + pen) * s, p[1] * s], angle);
                        [q(at[0] + r[0]), q(at[1] + r[1])]
                    })
                    .collect();
                let (lo, hi) = bounds(pts.iter());
                let segs = pts
                    .iter()
                    .enumerate()
                    .map(|(k, p)| if k == 0 { Seg::M(*p) } else { Seg::L(*p) })
                    .collect();
                out.push(Primitive::Path {
                    z: out.len(),
                    clip: None,
                    segs,
                    bbox: [lo[0], lo[1], hi[0], hi[1]],
                    fill: None,
                    stroke: Some(Stroke {
                        paint: Paint {
                            color: "#000000".into(),
                            alpha: 1.0,
                        },
                        width: 0.25,
                        dash: vec![],
                        dash_offset: 0.0,
                    }),
                    sigma: None,
                });
            }
            pen += t.adv;
        }
    }

    fn scene(prims: Vec<Primitive>) -> Scene {
        Scene {
            schema: SCENE_SCHEMA.into(),
            source: Source {
                format: "pdf".into(),
                page: 0,
                sha256: String::new(),
            },
            size: [400.0, 300.0],
            clips: vec![],
            primitives: prims,
        }
    }

    fn texts(s: &Scene) -> String {
        s.primitives
            .iter()
            .filter_map(|p| match p {
                Primitive::Glyph { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_titles_and_numbers() {
        let mut p = Vec::new();
        write(&mut p, "Q (ke)", 7.0, [100.0, 20.0], 0.0);
        let s = recognise(&scene(p));
        assert_eq!(texts(&s), "Q (ke)");
        assert!(
            s.primitives
                .iter()
                .all(|p| matches!(p, Primitive::Glyph { .. }))
        );
    }

    #[test]
    fn reads_turned_text() {
        let mut p = Vec::new();
        write(&mut p, "Entries / bin", 8.0, [20.0, 100.0], 90.0);
        let s = recognise(&scene(p));
        assert_eq!(texts(&s), "Entries / bin");
        let Primitive::Glyph { angle, .. } = &s.primitives[0] else {
            panic!("glyph")
        };
        assert_eq!(*angle, 90.0);
    }

    #[test]
    fn tick_labels_stay_apart() {
        let mut p = Vec::new();
        for (k, v) in ["0", "100", "200"].iter().enumerate() {
            write(&mut p, v, 6.0, [50.0 + 60.0 * k as f64, 20.0], 0.0);
        }
        let s = recognise(&scene(p));
        let runs = crate::text::runs(&s);
        let got: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(got, ["0", "100", "200"]);
    }

    #[test]
    fn text_drawn_twice_counts_once() {
        let mut p = Vec::new();
        write(&mut p, "15", 6.0, [50.0, 20.0], 0.0);
        write(&mut p, "15", 6.0, [50.0, 20.0], 0.0);
        assert_eq!(texts(&recognise(&scene(p))), "15");
    }

    #[test]
    fn lone_marker_shapes_stay_paths() {
        let mut p = Vec::new();
        write(&mut p, "o", 3.0, [50.0, 50.0], 0.0);
        write(&mut p, "x", 3.0, [80.0, 50.0], 0.0);
        let s = recognise(&scene(p));
        assert_eq!(texts(&s), "");
    }
}
