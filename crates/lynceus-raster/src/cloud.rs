//! Point clouds (scatter plots): many small markers of one colour, without error bars,
//! overlapping where the cloud is dense, opaque or translucent.
//!
//! Per ink: the coverage map is thresholded at half the coverage of one marker (translucent
//! markers cover less than the ink, which is read where markers overlap), and its connected
//! blobs are found. The area and the ink mass of one marker are the most common ones among
//! the blobs, and the mean of those single markers is the shape of one marker. A blob of one
//! marker gives its centre directly (the middle of its extent, so a triangle's centre is not
//! its centroid); a blob of several is taken apart one marker at a time by matching that shape
//! (as in CLEAN). Inks that are not clouds are left alone: specks (antialiased edges), filled
//! areas standing on the floor, markers much longer than wide (error bar caps), and dots on
//! a lattice (fill patterns, the gaps of dotted grid lines).

use crate::data::{Cover, background, cover, hex, inks, region};
use crate::points::{Mark, Series, legend_handle};
use crate::{Gray, PxFrame};

/// The point clouds of a frame's coloured inks, except those of `skip` (already read as
/// lines, markers with error bars or stacks).
pub fn clouds(g: &Gray, f: &PxFrame, skip: &[String]) -> Vec<Series> {
    let r = region(g, f);
    if r[2] <= r[0] + 10 || r[3] <= r[1] + 10 {
        return vec![];
    }
    let inner = [
        f.left.a1 + 1,
        f.top.a1 + 1,
        f.right.a0.saturating_sub(1),
        f.bottom.a0.saturating_sub(1),
    ];
    let bg = background(g, r);
    let mut out = Vec::new();
    for ink in inks(g, r) {
        let colour = hex(ink);
        if skip.contains(&colour) {
            continue;
        }
        let c = cover(g, r, bg, ink);
        if let Some(s) = read_ink(g, &c, inner, colour) {
            out.push(s);
        }
    }
    // two inks of about the same colour read the same markers: keep the more used one
    let mut kept: Vec<Series> = Vec::new();
    for s in out {
        let dup = kept.iter().any(|k| {
            let same = s
                .marks
                .iter()
                .filter(|m| {
                    k.marks.iter().any(|n| {
                        (m.centre[0] - n.centre[0]).abs() <= 1.0
                            && (m.centre[1] - n.centre[1]).abs() <= 1.0
                    })
                })
                .count();
            5 * same >= 3 * s.marks.len()
        });
        if !dup {
            kept.push(s);
        }
    }
    kept
}

/// One blob of the thresholded coverage: its pixels (index into the cover) and their weights.
struct Blob {
    px: Vec<(usize, usize, f64)>,
    area: usize,
    mass: f64,
    bb: [usize; 4],
}

/// 8-connected components of the pixels with coverage `thr` or more (cover coordinates).
fn components(
    c: &Cover,
    thr: f32,
    inside: &dyn Fn(usize, usize) -> bool,
) -> Vec<Vec<(usize, usize)>> {
    let (w, h) = (c.w, c.h);
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for i in 0..w * h {
        if seen[i] || c.a[i] < thr || !inside(i % w, i / w) {
            continue;
        }
        let mut comp = Vec::new();
        seen[i] = true;
        stack.push(i);
        while let Some(j) = stack.pop() {
            let (x, y) = (j % w, j / w);
            comp.push((x, y));
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let k = ny as usize * w + nx as usize;
                    if !seen[k] && c.a[k] >= thr && inside(nx as usize, ny as usize) {
                        seen[k] = true;
                        stack.push(k);
                    }
                }
            }
        }
        out.push(comp);
    }
    out
}

/// The most common value of `v` (rounded to `step`), the smallest on a tie.
fn mode(v: &[f64], step: f64) -> Option<f64> {
    let mut counts: std::collections::BTreeMap<i64, usize> = Default::default();
    for x in v {
        *counts.entry((x / step).round() as i64).or_default() += 1;
    }
    // smoothed over neighbouring bins
    let get = |k: i64| counts.get(&k).copied().unwrap_or(0);
    counts
        .keys()
        .map(|&k| (2 * get(k) + get(k - 1) + get(k + 1), k))
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
        .map(|(_, k)| k as f64 * step)
}

fn read_ink(g: &Gray, c: &Cover, inner: [usize; 4], colour: String) -> Option<Series> {
    let (w, h) = (c.w, c.h);
    let inside = |x: usize, y: usize| {
        let (gx, gy) = (x + c.x0, y + c.y0);
        gx >= inner[0] && gx <= inner[2] && gy >= inner[1] && gy <= inner[3]
    };
    // coverage of one marker: the most common peak coverage of the ink's blobs (a
    // translucent marker covers less than the ink, read where markers overlap; the edge
    // pixels of small markers cover less than their middles)
    if (0..w * h).filter(|&i| c.a[i] >= 0.15).count() < 30 {
        return None;
    }
    let comps = components(c, 0.15, &inside);
    // specks (blends at the edges of other inks) are no markers
    let min_area = if comps.iter().filter(|b| b.len() >= 4).count() >= 10 {
        4
    } else {
        1
    };
    let peaks: Vec<f64> = comps
        .iter()
        .filter(|b| b.len() >= min_area)
        .map(|b| {
            b.iter()
                .map(|&(x, y)| c.a[y * w + x] as f64)
                .fold(0.0, f64::max)
        })
        .collect();
    // (blobs that never get past 0.3 are halos and blends, not markers)
    let peaks: Vec<f64> = peaks.into_iter().filter(|v| *v >= 0.3).collect();
    let a1 = mode(&peaks, 0.05)?.clamp(0.3, 1.0);
    let thr = (0.5 * a1) as f32;
    // blobs: 8-connected pixels over the threshold
    let blobs: Vec<Blob> = components(c, thr, &inside)
        .into_iter()
        .map(|comp| {
            let mut b = Blob {
                px: Vec::with_capacity(comp.len()),
                area: comp.len(),
                mass: 0.0,
                bb: [usize::MAX, usize::MAX, 0, 0],
            };
            for (x, y) in comp {
                let wt = (c.a[y * w + x] as f64 / a1).min(1.0);
                b.px.push((x, y, wt));
                b.mass += wt;
                b.bb = [
                    b.bb[0].min(x),
                    b.bb[1].min(y),
                    b.bb[2].max(x),
                    b.bb[3].max(y),
                ];
            }
            b
        })
        .collect();
    if blobs.len() < 8 {
        return None;
    }
    // one marker: the most common blob area, and the mass and extent of blobs of that area
    let areas: Vec<f64> = blobs
        .iter()
        .filter(|b| b.area >= min_area)
        .map(|b| b.area as f64)
        .collect();
    // (single pixels are antialiased edges of lines and fills, not markers)
    let a_one = mode(&areas, 1.0)?;
    if a_one < 2.0 {
        return None;
    }
    let single: Vec<&Blob> = blobs
        .iter()
        .filter(|b| (b.area as f64 - a_one).abs() <= (0.25 * a_one).max(1.0))
        .collect();
    // most markers of a cloud stand alone somewhere; if hardly any blob is one marker, the
    // ink is no cloud (or its marker is misjudged)
    if single.len() < 10 || 10 * single.len() < blobs.len() {
        return None;
    }
    // a filled area (a histogram, maybe cut into pieces by grid lines drawn over it) holds
    // most of the ink in large blobs, some standing on the floor (a dense cloud's middle
    // does not reach down to it)
    let total: f64 = blobs.iter().map(|b| b.mass).sum();
    let floor = inner[3].saturating_sub(2 + c.y0);
    let large: Vec<&Blob> = blobs
        .iter()
        .filter(|b| b.area as f64 > 20.0 * a_one)
        .collect();
    if 2.0 * large.iter().map(|b| b.mass).sum::<f64>() > total
        && large.iter().any(|b| b.bb[3] >= floor)
    {
        return None;
    }
    let med = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let m_one = med(single.iter().map(|b| b.mass).collect()).max(0.5);
    let size_w = med(single
        .iter()
        .map(|b| (b.bb[2] - b.bb[0] + 1) as f64)
        .collect());
    let size_h = med(single
        .iter()
        .map(|b| (b.bb[3] - b.bb[1] + 1) as f64)
        .collect());
    // markers are small and about as wide as tall: else lines, steps or filled areas
    let side = (inner[2] - inner[0]).min(inner[3] - inner[1]) as f64;
    if size_w.max(size_h) > 0.08 * side || size_w.max(size_h) > 2.0 * size_w.min(size_h) {
        return None;
    }
    // the shape of one marker: the mean of the single markers' pixels around their middles
    let tpl = Template::from_singles(&single);
    // the markers in each blob
    let mut marks: Vec<Mark> = Vec::new();
    let half = [0.5 * size_w, 0.5 * size_h];
    for b in &blobs {
        // specks (blends at the edges of other inks, a marker's tip cut off by another) are
        // no markers
        if b.mass < 0.4 * m_one {
            continue;
        }
        let k = ((b.mass / m_one).round() as usize).max(1);
        // a blob much longer than a run of k markers could be is a line or a fill, not markers
        let ext = (b.bb[2] - b.bb[0] + 1).max(b.bb[3] - b.bb[1] + 1) as f64;
        if ext > (k as f64 + 1.0) * size_w.max(size_h) + 2.0 && k == 1 {
            continue;
        }
        let single_like = k == 1 && (b.area as f64 - a_one).abs() <= (0.25 * a_one).max(1.0);
        let centres: Vec<[f64; 2]> = match &tpl {
            Some(t) if !single_like => t.clean(b, m_one),
            _ => split(&b.px, k).iter().map(|g| middle(g)).collect(),
        };
        for [x, y] in centres {
            let centre = [x + c.x0 as f64, y + c.y0 as f64];
            marks.push(Mark {
                bbox: [
                    centre[0] - half[0],
                    centre[1] - half[1],
                    centre[0] + half[0],
                    centre[1] + half[1],
                ],
                centre,
                ybar: None,
                xbar: None,
            });
        }
    }
    // legend handles: a marker with text right of it
    marks.retain(|m| !legend_handle(g, m, inner, &[]));
    if marks.len() < 8 || lattice(&marks) {
        return None;
    }
    marks.sort_by(|a, b| a.centre[0].total_cmp(&b.centre[0]));
    Some(Series {
        colour,
        marks,
        width: 1.0,
        size: [size_w, size_h],
        sigma: [0.3, 0.3],
        handles: vec![],
        dark: false,
    })
}

/// `k` centres of a blob's weighted pixels: k-means from a spread-out start (the pixel
/// farthest from the blob's centre, then each time the pixel farthest from the centres so
/// far).
fn split(px: &[(usize, usize, f64)], k: usize) -> Vec<Vec<(usize, usize, f64)>> {
    let mean = |pts: &[&(usize, usize, f64)]| -> Option<[f64; 2]> {
        let m: f64 = pts.iter().map(|p| p.2).sum();
        (m > 0.0).then(|| {
            [
                pts.iter().map(|p| p.0 as f64 * p.2).sum::<f64>() / m,
                pts.iter().map(|p| p.1 as f64 * p.2).sum::<f64>() / m,
            ]
        })
    };
    let all: Vec<&(usize, usize, f64)> = px.iter().collect();
    let Some(c0) = mean(&all) else {
        return vec![];
    };
    if k == 1 || px.len() < 2 * k {
        return vec![px.to_vec()];
    }
    let d2 = |p: &(usize, usize, f64), c: &[f64; 2]| {
        (p.0 as f64 - c[0]).powi(2) + (p.1 as f64 - c[1]).powi(2)
    };
    let far = |cs: &[[f64; 2]]| -> [f64; 2] {
        let p = px
            .iter()
            .max_by(|a, b| {
                let da = cs.iter().map(|c| d2(a, c)).fold(f64::MAX, f64::min);
                let db = cs.iter().map(|c| d2(b, c)).fold(f64::MAX, f64::min);
                da.total_cmp(&db)
            })
            .unwrap();
        [p.0 as f64, p.1 as f64]
    };
    let mut cs = vec![far(&[c0])];
    while cs.len() < k {
        let n = far(&cs);
        cs.push(n);
    }
    let assign = |cs: &[[f64; 2]]| -> Vec<Vec<(usize, usize, f64)>> {
        let mut groups: Vec<Vec<(usize, usize, f64)>> = vec![Vec::new(); cs.len()];
        for p in px {
            let j = (0..cs.len())
                .min_by(|&a, &b| d2(p, &cs[a]).total_cmp(&d2(p, &cs[b])))
                .unwrap();
            groups[j].push(*p);
        }
        groups
    };
    for _ in 0..15 {
        let groups = assign(&cs);
        let next: Vec<[f64; 2]> = groups
            .iter()
            .zip(&cs)
            .map(|(g, c)| mean(&g.iter().collect::<Vec<_>>()).unwrap_or(*c))
            .collect();
        let moved = next
            .iter()
            .zip(&cs)
            .any(|(a, b)| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 0.01);
        cs = next;
        if !moved {
            break;
        }
    }
    assign(&cs).into_iter().filter(|g| !g.is_empty()).collect()
}

/// The middle of a marker's pixels: the centre of its extent (a triangle's centre is not its
/// centroid), each edge placed within its outermost row or column by that row's coverage.
fn middle(px: &[(usize, usize, f64)]) -> [f64; 2] {
    let along = |f: &dyn Fn(&(usize, usize, f64)) -> usize| -> f64 {
        let lo = px.iter().map(f).min().unwrap_or(0);
        let hi = px.iter().map(f).max().unwrap_or(0);
        let edge = |v: usize| {
            px.iter()
                .filter(|p| f(p) == v)
                .map(|p| p.2)
                .fold(0.0, f64::max)
        };
        let a = lo as f64 + 1.0 - edge(lo);
        let b = hi as f64 + edge(hi);
        0.5 * (a + b)
    };
    [along(&|p| p.0), along(&|p| p.1)]
}

/// The mean shape of one marker (weights 0..1 on a square grid of odd side around its
/// middle), for finding markers that overlap.
struct Template {
    side: usize,
    w: Vec<f64>,
    /// Σ w², the correlation of the template with itself.
    norm: f64,
    /// Where the middle lies in the anchor pixel (mean over the single markers).
    frac: [f64; 2],
}

impl Template {
    fn from_singles(single: &[&Blob]) -> Option<Template> {
        let ext = single
            .iter()
            .map(|b| (b.bb[2] - b.bb[0]).max(b.bb[3] - b.bb[1]) + 1)
            .max()?;
        let r = ext / 2 + 1;
        let side = 2 * r + 1;
        let mut w = vec![0.0f64; side * side];
        let mut n = 0usize;
        let mut frac = [0.0f64; 2];
        for b in single {
            let [mx, my] = middle(&b.px);
            // anchor: the pixel the middle lies in
            let (ax, ay) = (mx.floor() as i64, my.floor() as i64);
            frac[0] += mx - mx.floor();
            frac[1] += my - my.floor();
            for &(x, y, v) in &b.px {
                let (u, q) = (x as i64 - ax + r as i64, y as i64 - ay + r as i64);
                if u >= 0 && q >= 0 && (u as usize) < side && (q as usize) < side {
                    w[q as usize * side + u as usize] += v;
                }
            }
            n += 1;
        }
        if n == 0 {
            return None;
        }
        w.iter_mut().for_each(|v| *v /= n as f64);
        let norm: f64 = w.iter().map(|v| v * v).sum();
        let frac = frac.map(|v| v / n as f64);
        (norm > 0.0).then_some(Template {
            side,
            w,
            norm,
            frac,
        })
    }

    /// Markers in a blob, one at a time (as in CLEAN): the best match of the template with
    /// what is left of the blob, refined to a fraction of a pixel, then the template taken
    /// away there; until what is left holds less than half a marker.
    fn clean(&self, b: &Blob, m_one: f64) -> Vec<[f64; 2]> {
        let r = self.side / 2;
        let x0 = b.bb[0].saturating_sub(r);
        let y0 = b.bb[1].saturating_sub(r);
        let gw = b.bb[2] + r + 1 - x0;
        let gh = b.bb[3] + r + 1 - y0;
        let mut res = vec![0.0f64; gw * gh];
        for &(x, y, v) in &b.px {
            res[(y - y0) * gw + (x - x0)] = v;
        }
        let mut left: f64 = b.mass;
        let corr = |res: &[f64], cx: usize, cy: usize| -> f64 {
            let mut s = 0.0;
            for q in 0..self.side {
                let yy = cy + q;
                if yy < r || yy - r >= gh {
                    continue;
                }
                for u in 0..self.side {
                    let xx = cx + u;
                    if xx < r || xx - r >= gw {
                        continue;
                    }
                    s += self.w[q * self.side + u] * res[(yy - r) * gw + (xx - r)];
                }
            }
            s
        };
        // correlation at every grid pixel
        let mut cmap: Vec<f64> = (0..gw * gh).map(|i| corr(&res, i % gw, i / gw)).collect();
        let mut out = Vec::new();
        let max_n = ((b.mass / m_one).ceil() as usize) * 2 + 2;
        while left >= 0.5 * m_one && out.len() < max_n {
            let (i, best) =
                cmap.iter().enumerate().fold(
                    (0, f64::MIN),
                    |m, (i, v)| if *v > m.1 { (i, *v) } else { m },
                );
            if best < 0.35 * self.norm {
                break;
            }
            let (cx, cy) = (i % gw, i / gw);
            // parabola through the neighbours
            let at = |x: usize, y: usize| cmap.get(y * gw + x).copied().unwrap_or(0.0);
            let off = |l: f64, m: f64, h: f64| {
                let d = l - 2.0 * m + h;
                if d < 0.0 {
                    (0.5 * (l - h) / d).clamp(-0.5, 0.5)
                } else {
                    0.0
                }
            };
            let dx = if cx > 0 && cx + 1 < gw {
                off(at(cx - 1, cy), best, at(cx + 1, cy))
            } else {
                0.0
            };
            let dy = if cy > 0 && cy + 1 < gh {
                off(at(cx, cy - 1), best, at(cx, cy + 1))
            } else {
                0.0
            };
            out.push([
                (x0 + cx) as f64 + self.frac[0] + dx,
                (y0 + cy) as f64 + self.frac[1] + dy,
            ]);
            // take the marker away, then update the correlation around it
            for q in 0..self.side {
                let yy = cy + q;
                if yy < r || yy - r >= gh {
                    continue;
                }
                for u in 0..self.side {
                    let xx = cx + u;
                    if xx < r || xx - r >= gw {
                        continue;
                    }
                    let k = (yy - r) * gw + (xx - r);
                    let take = res[k].min(self.w[q * self.side + u]);
                    res[k] -= take;
                    left -= take;
                }
            }
            for yy in cy.saturating_sub(2 * r)..(cy + 2 * r + 1).min(gh) {
                for xx in cx.saturating_sub(2 * r)..(cx + 2 * r + 1).min(gw) {
                    cmap[yy * gw + xx] = corr(&res, xx, yy);
                }
            }
        }
        out
    }
}

/// Whether the markers sit on a regular lattice (a fill pattern of dots, the gaps of dotted
/// grid lines): most of them have their nearest neighbour at one of a few offsets.
fn lattice(marks: &[Mark]) -> bool {
    let mut cells: std::collections::HashMap<(i64, i64), Vec<usize>> = Default::default();
    let cell = 16.0;
    for (i, m) in marks.iter().enumerate() {
        cells
            .entry(((m.centre[0] / cell) as i64, (m.centre[1] / cell) as i64))
            .or_default()
            .push(i);
    }
    let mut offs: std::collections::HashMap<(i64, i64), usize> = Default::default();
    for (i, m) in marks.iter().enumerate() {
        let (cx, cy) = ((m.centre[0] / cell) as i64, (m.centre[1] / cell) as i64);
        let mut best: Option<(f64, [f64; 2])> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in cells.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if j == i {
                        continue;
                    }
                    let d = [
                        marks[j].centre[0] - m.centre[0],
                        marks[j].centre[1] - m.centre[1],
                    ];
                    let r = d[0].hypot(d[1]);
                    if best.is_none_or(|b| r < b.0) {
                        best = Some((r, d));
                    }
                }
            }
        }
        if let Some((_, d)) = best {
            // the same offset either way round
            let (u, v) = (d[0].round() as i64, d[1].round() as i64);
            let key = if (u, v) < (-u, -v) { (-u, -v) } else { (u, v) };
            *offs.entry(key).or_default() += 1;
        }
    }
    // (dotted lines run two ways, and a spacing between whole pixels rounds two ways: four
    // offsets; a random cloud spreads over many)
    let mut counts: Vec<usize> = offs.into_values().collect();
    counts.sort_unstable_by(|a, b| b.cmp(a));
    let top: usize = counts.iter().take(4).sum();
    10 * top > 7 * marks.len()
}
