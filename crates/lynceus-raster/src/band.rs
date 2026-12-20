//! Bands from raster input: translucent fills around a central curve (an uncertainty band, a
//! model range).
//!
//! A band of an ink is drawn as `F = α·ink + (1−α)·bg` (α from the ink's coverage histogram,
//! the fill level). Where two bands overlap, one is composited over the other; where the
//! band's own outline (or curve) lies on it, that ink is composited over `F`. A pixel belongs
//! to the band of an ink if it is one of those base colours, or a blend of one with an opaque
//! ink drawn on top (the curve, another curve, black markers and their bars). The band is the
//! largest connected area of such pixels; per column its upper and lower edge are where the
//! area ends, to the sub-pixel from the anti-aliased boundary pixel. Edges hidden by something
//! drawn on top (a marker, a legend) are interpolated from the neighbouring columns. A drawn
//! outline (half of it lies outside the polygon, where it looks like the fill) is measured
//! from its inner half and taken off.
//!
//! The band is then taken out of the image (each pixel replaced by what it would be without
//! the fill), so the curves and markers drawn over it are read as on a plain background.
//!
//! Pixels, y down, pixel `i` spans `[i, i+1)` here.

use crate::data::{background, hex, hue_chroma, hue_dist, inks, region};
use crate::{Gray, PxFrame};

/// One band read in a frame.
#[derive(Debug, Clone)]
pub struct Band {
    /// Ink colour, "#rrggbb" (the colour of its curve).
    pub colour: String,
    /// Opacity of the fill.
    pub alpha: f64,
    /// Polygon vertices: [x, upper y, lower y] (pixels, y down), x increasing.
    pub cols: Vec<[f64; 3]>,
    /// 1σ position uncertainty [x, y] in pixels.
    pub sigma: [f64; 2],
    /// Boxes of patches of the fill away from the band (its legend handle), pixels.
    pub handles: Vec<[f64; 4]>,
}

type Rgb = [f32; 3];

fn mix(a: f32, ink: Rgb, under: Rgb) -> Rgb {
    [
        a * ink[0] + (1.0 - a) * under[0],
        a * ink[1] + (1.0 - a) * under[1],
        a * ink[2] + (1.0 - a) * under[2],
    ]
}

fn dist(a: Rgb, b: Rgb) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// `p` as `from + t·(to − from)`: (t, distance from the segment's line).
fn on_seg(p: Rgb, from: Rgb, to: Rgb) -> (f32, f32) {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if dd < 1e-6 {
        return (0.0, dist(p, from));
    }
    let q = [p[0] - from[0], p[1] - from[1], p[2] - from[2]];
    let t = (q[0] * d[0] + q[1] * d[1] + q[2] * d[2]) / dd;
    let r = [q[0] - t * d[0], q[1] - t * d[1], q[2] - t * d[2]];
    (t, (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt())
}

/// Colour distance that still counts as the same colour.
const SAME: f32 = 0.06;
/// Fill levels read as bands.
const ALPHA: std::ops::RangeInclusive<f32> = 0.08..=0.7;

/// A band candidate: its ink, fill level and the colours its pixels take.
struct Fill {
    ink: Rgb,
    alpha: f32,
    /// The fill itself.
    f: Rgb,
    /// The fill with its own ink drawn over it at the fill level (its outline).
    edge: Rgb,
    /// Fill colours where it overlaps other bands (either one on top).
    over: Vec<Rgb>,
}

/// What a pixel is with respect to a fill.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Px {
    /// Not the fill.
    No,
    /// The fill (or an overlap or outline of it), with nothing on top.
    Base,
    /// The fill over something grey (a grid line, text): what is under it.
    Over(Rgb),
    /// Something grey drawn over the fill (a grid line): its colour and opacity.
    Veil(Rgb, f32),
    /// The fill under an opaque ink: `base + t·(opaque − base)`, t in (0, 1). Index of the
    /// opaque colour.
    Under(usize, f32),
    /// Mostly an opaque ink drawn over the fill (the core of a curve over it): no band pixel,
    /// but the band goes on through it.
    Ink,
    /// An anti-aliased boundary pixel: `bg + t·(F − bg)`.
    Edge(f32),
}

fn classify(p: Rgb, fl: &Fill, bg: Rgb, opaque: &[Rgb]) -> Px {
    let bases = std::iter::once(fl.f)
        .chain(std::iter::once(fl.edge))
        .chain(fl.over.iter().copied());
    let mut best = (f32::INFINITY, Px::No);
    for b in bases {
        let d = dist(p, b);
        if d < SAME && d < best.0 {
            best = (d, Px::Base);
        }
        for (k, o) in opaque.iter().enumerate() {
            if dist(b, *o) < 0.15 {
                continue;
            }
            let (t, r) = on_seg(p, b, *o);
            // only where the base still shows enough to be told from the others
            if (0.08..0.75).contains(&t) && r < 0.04 && r + 0.01 < best.0 {
                best = (r + 0.01, Px::Under(k, t));
            } else if (0.75..1.1).contains(&t) && r < 0.05 && best.1 == Px::No {
                best = (f32::INFINITY, Px::Ink);
            }
        }
    }
    if best.1 == Px::No {
        // the fill over grey: p = α·ink + (1−α)·q with q colourless and darker than the
        // background
        let a = fl.alpha;
        let q = [0, 1, 2].map(|k| (p[k] - a * fl.ink[k]) / (1.0 - a));
        let (lo, hi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        let ql = (q[0] + q[1] + q[2]) / 3.0;
        let bl = (bg[0] + bg[1] + bg[2]) / 3.0;
        if hi - lo < 0.05 && lo > -0.02 && ql < bl - 0.03 {
            return Px::Over(q.map(|v| v.clamp(0.0, 1.0)));
        }
        // grey over the fill: p = β·G + (1−β)·F, G colourless: F + (p − F)/β is grey
        let c = |v: Rgb| {
            let m = (v[0] + v[1] + v[2]) / 3.0;
            [v[0] - m, v[1] - m, v[2] - m]
        };
        let d = [p[0] - fl.f[0], p[1] - fl.f[1], p[2] - fl.f[2]];
        let (cf, cd) = (c(fl.f), c(d));
        let dd = cd[0] * cd[0] + cd[1] * cd[1] + cd[2] * cd[2];
        let dn = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if dd > 1e-6 && dn > 0.03 {
            let sc = -(cf[0] * cd[0] + cf[1] * cd[1] + cf[2] * cd[2]) / dd;
            let res = [0, 1, 2].map(|k| cf[k] + sc * cd[k]);
            let rr = (res[0] * res[0] + res[1] * res[1] + res[2] * res[2]).sqrt();
            if sc >= 1.12 && rr < 0.02 * sc {
                let gq = [0, 1, 2].map(|k| fl.f[k] + sc * d[k]);
                let gl = (gq[0] + gq[1] + gq[2]) / 3.0;
                if (-0.02..=1.02).contains(&gl) && gl < bl - 0.05 {
                    return Px::Veil([gl.clamp(0.0, 1.0); 3], 1.0 / sc);
                }
            }
        }
        let (t, r) = on_seg(p, bg, fl.f);
        if (0.03..0.95).contains(&t) && r < 0.03 {
            return Px::Edge(t);
        }
    }
    best.1
}

/// The background under bands: the most common colourless colour (a light fill can cover
/// more of the frame than the background, and has little chroma).
fn plain(g: &Gray, r: [usize; 4]) -> Option<Rgb> {
    let mut counts = std::collections::BTreeMap::<[u8; 3], (usize, [f32; 3])>::new();
    for y in r[1]..=r[3] {
        for x in r[0]..=r[2] {
            let p = g.rgb[y * g.w + x];
            if p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]) > 0.04 {
                continue;
            }
            let k = p.map(|v| (v * 31.0).round() as u8);
            let e = counts.entry(k).or_insert((0, [0.0; 3]));
            e.0 += 1;
            for (a, v) in e.1.iter_mut().zip(p) {
                *a += v;
            }
        }
    }
    let area = (r[2] - r[0] + 1) * (r[3] - r[1] + 1);
    let (n, s) = counts
        .values()
        .fold((0usize, [1.0f32; 3]), |m, v| if v.0 > m.0 { *v } else { m });
    (n * 20 >= area).then(|| s.map(|v| v / n as f32))
}

/// Bands in a frame, and the image with them taken out (None if there is none).
pub fn bands(g: &Gray, f: &PxFrame) -> (Vec<Band>, Option<Gray>) {
    let r = region(g, f);
    if r[2] <= r[0] + 20 || r[3] <= r[1] + 20 {
        return (vec![], None);
    }
    let inner = [
        f.left.a1 + 1,
        f.top.a1 + 1,
        f.right.a0.saturating_sub(1),
        f.bottom.a0.saturating_sub(1),
    ];
    if inner[2] <= inner[0] + 20 || inner[3] <= inner[1] + 20 {
        return (vec![], None);
    }
    let bg = plain(g, inner).unwrap_or_else(|| background(g, inner));
    // each ink as drawn opaque: its most saturated pixels (a large band of it holds many
    // more pixels than its curve, and these are less saturated)
    let ks: Vec<Rgb> = inks(g, inner)
        .into_iter()
        .map(|k| {
            let (hk, _) = hue_chroma(k);
            let mut best = 0.0f32;
            let mut sel: Vec<Rgb> = Vec::new();
            for y in inner[1]..=inner[3] {
                for x in inner[0]..=inner[2] {
                    let p = g.rgb[y * g.w + x];
                    let (hp, cp) = hue_chroma(p);
                    if cp < 0.2 || hue_dist(hp, hk) > 15.0 {
                        continue;
                    }
                    if cp > best + 0.03 {
                        best = cp;
                        sel.retain(|q| hue_chroma(*q).1 >= best - 0.03);
                    }
                    if cp >= best - 0.03 {
                        sel.push(p);
                    }
                }
            }
            if sel.len() < 10 {
                return k;
            }
            let n = sel.len() as f32;
            sel.iter()
                .fold([0.0f32; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]])
                .map(|v| v / n)
        })
        .collect();
    let mut fills: Vec<Fill> = Vec::new();
    for ink in &ks {
        let c = crate::data::cover(g, inner, bg, *ink);
        let Some(a) = crate::data::fill_level(&c) else {
            continue;
        };
        if !ALPHA.contains(&a) {
            continue;
        }
        let fc = mix(a, *ink, bg);
        fills.push(Fill {
            ink: *ink,
            alpha: a,
            f: fc,
            edge: mix(a, *ink, fc),
            over: vec![],
        });
    }
    if fills.is_empty() {
        return (vec![], None);
    }
    let n = fills.len();
    for i in 0..n {
        let mut over = Vec::new();
        for j in 0..n {
            if i != j {
                over.push(mix(fills[j].alpha, fills[j].ink, fills[i].f));
                over.push(mix(fills[i].alpha, fills[i].ink, fills[j].f));
            }
        }
        fills[i].over = over;
    }
    // opaque colours drawn over bands: every ink, black
    let mut opaque: Vec<Rgb> = ks.clone();
    opaque.push([0.0; 3]);
    let (w, h) = (inner[2] - inner[0] + 1, inner[3] - inner[1] + 1);
    let at = |x: usize, y: usize| g.rgb[(inner[1] + y) * g.w + inner[0] + x];
    let mut clean = g.rgb.clone();
    let mut out = Vec::new();
    for fl in &fills {
        let cls: Vec<Px> = (0..w * h)
            .map(|i| classify(at(i % w, i / w), fl, bg, &opaque))
            .collect();
        let dark: Vec<bool> = (0..w * h)
            .map(|i| {
                let p = at(i % w, i / w);
                opaque.iter().any(|o| dist(p, *o) < 0.12)
            })
            .collect();
        let Some(span) = track(&cls, &dark, w, h, fl.alpha) else {
            continue;
        };
        // what lies next to the band where its edge shows: the background, another band
        let outside: Vec<Rgb> = std::iter::once(bg)
            .chain(fills.iter().filter(|o| o.ink != fl.ink).map(|o| o.f))
            .collect();
        if let Some(mut b) = read_band(
            g,
            fl,
            &outside,
            &cls,
            &span,
            inner,
            [f.left.c, f.right.c],
            w,
            h,
        ) {
            b.handles = patches(&cls, &span, inner, w, h);
            out.push(b);
        }
        // take every pixel of this fill out of the image (its legend patch too)
        for (i, c) in cls.iter().enumerate() {
            let k = (inner[1] + i / w) * g.w + inner[0] + i % w;
            match *c {
                Px::Base | Px::Edge(_) => clean[k] = bg,
                Px::Over(q) => clean[k] = q,
                Px::Veil(gq, b) => clean[k] = mix(b, gq, bg),
                Px::Under(o, t) => clean[k] = mix(t, opaque[o], bg),
                Px::No | Px::Ink => {}
            }
        }
    }
    if out.is_empty() {
        return (vec![], None);
    }
    let d = clean
        .iter()
        .map(|p| 1.0 - (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]))
        .collect();
    let g2 = Gray {
        w: g.w,
        h: g.h,
        d,
        rgb: clean,
        ppm: g.ppm,
    };
    (out, Some(g2))
}

/// Patches of plain fill away from the band (legend handles): components of 30 or more
/// fill pixels outside the band's columns or more than 2 px off its run there.
fn patches(
    cls: &[Px],
    span: &[(usize, usize, usize)],
    inner: [usize; 4],
    w: usize,
    h: usize,
) -> Vec<[f64; 4]> {
    let mut run = vec![None; w];
    for &(x, a, b) in span {
        run[x] = Some((a, b));
    }
    let mut a = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let away = run[x].is_none_or(|(t, b)| y + 2 < t || y > b + 2);
            if away && cls[y * w + x] == Px::Base {
                a[y * w + x] = 1.0;
            }
        }
    }
    let cv = crate::data::Cover {
        x0: inner[0],
        y0: inner[1],
        w,
        h,
        a,
    };
    let (lab, boxes) = crate::data::components(&cv, 0.5);
    let mut n = vec![0usize; boxes.len()];
    for l in lab.into_iter().filter(|l| *l != usize::MAX) {
        n[l] += 1;
    }
    boxes
        .iter()
        .zip(n)
        .filter(|(b, n)| {
            let (bw, bh) = (b[2] - b[0] + 1, b[3] - b[1] + 1);
            // a solid rectangle, twice as wide as tall (no piece cut off along the band edge)
            *n >= 60 && bw >= 2 * bh && bh >= 4 && *n * 10 >= bw * bh * 6
        })
        .map(|(b, _)| {
            [
                b[0] as f64,
                b[1] as f64,
                b[2] as f64 + 1.0,
                b[3] as f64 + 1.0,
            ]
        })
        .collect()
}

/// A column's band pixels: (column, first, last).
type ColRun = (usize, usize, usize);

/// The band's pixels per column: (column, first and last band pixel). Per column, runs of
/// band pixels and opaque ink on them (a curve, a marker drawn over the band), with two or
/// more band pixels; from the column with the most band pixels, each next column takes the
/// run overlapping the last one taken (a legend patch, another band's pixels in the same
/// column are other runs).
fn track(
    cls: &[Px],
    dark: &[bool],
    w: usize,
    h: usize,
    alpha: f32,
) -> Option<Vec<(usize, usize, usize)>> {
    let member = |i: usize| {
        matches!(
            cls[i],
            Px::Base | Px::Under(..) | Px::Over(_) | Px::Veil(..)
        )
    };
    // runs per column: (first member, last member, members)
    let runs: Vec<Vec<(usize, usize, usize)>> = (0..w)
        .map(|x| {
            let mut out = Vec::new();
            let mut cur: Option<(usize, usize, usize)> = None;
            for y in 0..=h {
                let i = y * w + x;
                let on = y < h && (member(i) || dark[i] || cls[i] == Px::Ink);
                if on {
                    if member(i) {
                        cur = Some(match cur {
                            None => (y, y, 1),
                            Some((a, _, n)) => (a, y, n + 1),
                        });
                    } else if cur.is_none() {
                        // opaque ink above the first band pixel: wait for one
                        continue;
                    }
                } else if let Some(c) = cur.take()
                    && c.2 >= 2
                {
                    out.push(c);
                }
            }
            out
        })
        .collect();
    // from the column with the most band pixels; a start in a legend patch tracks little:
    // then from the best column of the runs not yet tracked, a few times
    let mut runs = runs;
    let mut best: Option<(usize, Vec<ColRun>)> = None;
    for _ in 0..4 {
        let Some((x0, r0)) = runs
            .iter()
            .enumerate()
            .filter_map(|(x, rs)| rs.iter().max_by_key(|r| r.2).map(|r| (x, *r)))
            .max_by_key(|(x, r)| (r.2, usize::MAX - x))
        else {
            break;
        };
        let picked = track_from(&runs, x0, r0, w);
        let n: usize = picked.iter().flatten().map(|r| r.2).sum();
        let out: Vec<(usize, usize, usize)> = picked
            .iter()
            .enumerate()
            .filter_map(|(x, r)| r.map(|r| (x, r.0, r.1)))
            .collect();
        let wide = out.last().map_or(0, |l| l.0 - out[0].0 + 1);
        // a band, not a line: several pixels tall in most columns
        let mut tall: Vec<usize> = out.iter().map(|c| c.2 - c.1 + 1).collect();
        tall.sort_unstable();
        let tall = tall.get(tall.len() / 2).copied().unwrap_or(0);
        // with smooth edges (a cloud of translucent markers has none)
        // (steep edges step steadily: the step changes little from column to column; in
        // nearly half the columns, as markers and curves over the edges break it)
        let bend = |a: usize, b: usize, c: usize| (c as i64 - 2 * b as i64 + a as i64).abs() <= 2;
        let smooth = out
            .windows(3)
            .filter(|p| {
                p[2].0 == p[0].0 + 2 && bend(p[0].1, p[1].1, p[2].1) && bend(p[0].2, p[1].2, p[2].2)
            })
            .count();
        // or one area under many markers (a light fill: translucent markers are more opaque),
        // where a cloud of markers is many
        let one = smooth * 20 < out.len() * 9 && alpha <= 0.5 && {
            let mut a = vec![0.0f32; w * h];
            for &(x, y0, y1) in &out {
                for y in y0..=y1 {
                    a[y * w + x] = 1.0;
                }
            }
            let cv = crate::data::Cover {
                x0: 0,
                y0: 0,
                w,
                h,
                // (a curve over it joins its halves)
                a: (0..w * h)
                    .map(|i| {
                        let on = member(i) || dark[i] || cls[i] == Px::Ink;
                        if a[i] > 0.0 && on { 1.0 } else { 0.0 }
                    })
                    .collect(),
            };
            let (lab, boxes) = crate::data::components(&cv, 0.5);
            let mut cnt = vec![0usize; boxes.len()];
            for (i, l) in lab.into_iter().enumerate() {
                if l != usize::MAX && member(i) {
                    cnt[l] += 1;
                }
            }
            cnt.iter().max().is_some_and(|m| m * 10 >= n * 6)
        };
        if n >= 200 && wide * 10 >= w * 3 && tall >= 5 && (smooth * 20 >= out.len() * 9 || one) {
            if best.as_ref().is_none_or(|b| n > b.0) {
                best = Some((n, out));
            }
            break;
        }
        // leave the runs tracked out
        for (x, r) in picked.iter().enumerate() {
            if let Some(r) = r {
                runs[x].retain(|q| q != r);
            }
        }
    }
    best.map(|b| b.1)
}

/// Runs picked per column, tracked left and right from (x0, r0).
fn track_from(
    runs: &[Vec<(usize, usize, usize)>],
    x0: usize,
    r0: (usize, usize, usize),
    w: usize,
) -> Vec<Option<(usize, usize, usize)>> {
    let mut picked: Vec<Option<(usize, usize, usize)>> = vec![None; w];
    picked[x0] = Some(r0);
    for dir in [-1i64, 1] {
        let mut last = r0;
        let mut miss = 0;
        let mut x = x0 as i64 + dir;
        while x >= 0 && (x as usize) < w {
            let rs = &runs[x as usize];
            let best = rs
                .iter()
                .filter(|r| r.0 <= last.1 + 2 && last.0 <= r.1 + 2)
                .max_by_key(|r| r.1.min(last.1) as i64 - r.0.max(last.0) as i64);
            match best {
                Some(r) => {
                    picked[x as usize] = Some(*r);
                    last = *r;
                    miss = 0;
                }
                None => {
                    miss += 1;
                    if miss > 6 {
                        break;
                    }
                }
            }
            x += dir;
        }
    }
    picked
}

/// Upper and lower edge of the band per column.
#[allow(clippy::too_many_arguments)]
fn read_band(
    g: &Gray,
    fl: &Fill,
    outside: &[Rgb],
    cls: &[Px],
    span: &[(usize, usize, usize)],
    inner: [usize; 4],
    sides: [f64; 2],
    w: usize,
    h: usize,
) -> Option<Band> {
    let is_bg = |x: usize, y: usize| {
        let p = g.rgb[(inner[1] + y) * g.w + inner[0] + x];
        outside.iter().any(|o| dist(p, *o) < 0.04)
    };
    // per column: top and bottom edge where shown (trusted)
    let mut cols: Vec<(usize, Option<f64>, Option<f64>)> = Vec::new();
    let mut raws: Vec<[f64; 2]> = Vec::new();
    let mut thick = Vec::new();
    for &(x, y0, y1) in span {
        // boundary pixels beyond the last member pixel add their coverage
        let mut top = y0 as f64;
        let mut yy = y0;
        while yy > 0 {
            match cls[(yy - 1) * w + x] {
                Px::Edge(t) if y0 - yy < 2 => {
                    top -= t as f64;
                    yy -= 1;
                }
                _ => break,
            }
        }
        // clipped by the frame: the edge is the frame's
        let top_ok = yy == 0 || is_bg(x, yy - 1);
        let mut bot = y1 as f64 + 1.0;
        let mut yy = y1;
        while yy + 1 < h {
            match cls[(yy + 1) * w + x] {
                Px::Edge(t) if yy - y1 < 2 => {
                    bot += t as f64;
                    yy += 1;
                }
                _ => break,
            }
        }
        let bot_ok = yy + 1 >= h || is_bg(x, yy + 1);
        // the outline's inner half: pixels at either end closer to the outline colour
        let run = |it: &mut dyn Iterator<Item = usize>| {
            let mut s = 0.0f64;
            for y in it {
                let p = g.rgb[(inner[1] + y) * g.w + inner[0] + x];
                let (t, r) = on_seg(p, fl.f, fl.edge);
                if r > 0.05 || t < 0.15 {
                    break;
                }
                s += t.min(1.0) as f64;
            }
            s
        };
        let et = run(&mut (y0..=y1));
        let eb = run(&mut (y0..=y1).rev());
        if top_ok {
            thick.push(et);
        }
        if bot_ok {
            thick.push(eb);
        }
        raws.push([top, bot]);
        cols.push((x, top_ok.then_some(top), bot_ok.then_some(bot)));
    }
    if cols.len() < 10 {
        return None;
    }
    // an outline drawn: most trusted ends show its inner half
    thick.sort_by(f64::total_cmp);
    let half = thick.get(thick.len() / 2).copied().unwrap_or(0.0);
    let shift = if half >= 0.4 { half } else { 0.0 };
    // a band, not a filled histogram: off the floor over much of its width
    let floor = (inner[3] - inner[1]) as f64 - 1.5;
    let off = raws.iter().filter(|r| r[1] < floor).count();
    if off * 2 < cols.len() {
        return None;
    }
    // hidden edges: interpolated between the shown ones, as read beyond the last shown one
    let interp = |v: Vec<(f64, Option<f64>, f64)>| -> Vec<Option<f64>> {
        let known: Vec<(f64, f64)> = v
            .iter()
            .filter_map(|(x, y, _)| y.map(|y| (*x, y)))
            .collect();
        v.iter()
            .map(|(x, y, raw)| {
                y.or_else(|| {
                    let i = known.partition_point(|k| k.0 < *x);
                    if i == 0 || i == known.len() {
                        return Some(*raw);
                    }
                    let (a, b) = (known[i - 1], known[i]);
                    Some(a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0))
                })
            })
            .collect()
    };
    let xs: Vec<f64> = cols.iter().map(|c| c.0 as f64 + 0.5).collect();
    let tops = interp(
        xs.iter()
            .zip(&cols)
            .zip(&raws)
            .map(|((x, c), r)| (*x, c.1, r[0]))
            .collect(),
    );
    let bots = interp(
        xs.iter()
            .zip(&cols)
            .zip(&raws)
            .map(|((x, c), r)| (*x, c.2, r[1]))
            .collect(),
    );
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for ((x, t), b) in xs.iter().zip(tops).zip(bots) {
        if let (Some(t), Some(b)) = (t, b) {
            pts.push([
                x + inner[0] as f64,
                t + shift + inner[1] as f64,
                b - shift + inner[1] as f64,
            ]);
        }
    }
    if pts.len() < 10 {
        return None;
    }
    // the band reaches the frame where it runs to it
    let n = pts.len();
    if pts[0][0] - (inner[0] as f64 + 0.5) < 1.5 {
        pts[0][0] = sides[0];
    }
    if (inner[2] as f64 + 0.5) - pts[n - 1][0] < 1.5 {
        pts[n - 1][0] = sides[1];
    }
    Some(Band {
        colour: hex(fl.ink),
        alpha: fl.alpha as f64,
        cols: simplify(&pts, 0.35),
        sigma: [0.5, 0.4],
        handles: vec![],
    })
}

/// Columns kept so both edges stay within `tol` of the full ones (Douglas–Peucker on both
/// edges at once).
fn simplify(p: &[[f64; 3]], tol: f64) -> Vec<[f64; 3]> {
    if p.len() <= 2 {
        return p.to_vec();
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut st = vec![(0usize, p.len() - 1)];
    while let Some((a, b)) = st.pop() {
        let mut worst = (0.0, 0usize);
        for i in a + 1..b {
            let u = (p[i][0] - p[a][0]) / (p[b][0] - p[a][0]);
            let d = (1..3)
                .map(|k| (p[i][k] - (p[a][k] + u * (p[b][k] - p[a][k]))).abs())
                .fold(0.0, f64::max);
            if d > worst.0 {
                worst = (d, i);
            }
        }
        if worst.0 > tol {
            keep[worst.1] = true;
            st.push((a, worst.1));
            st.push((worst.1, b));
        }
    }
    p.iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(v, _)| *v)
        .collect()
}
