//! Points drawn as markers, with optional error bars, read from the pixels of a frame: per
//! coloured ink, the markers are the blobs thicker than the ink's lines (open markers count
//! with their inside), their centres the middle of each blob's extent with the bars through
//! it taken out, and the error bars the thin lines of the ink that run on from a marker along
//! its centre column or row, to their ends or caps.

use crate::data::{Cover, background, cover, hex, inks, region};
use crate::{Gray, PxFrame};

/// One marker read: its box and centre (pixels, y down) and the ends of its error bars.
#[derive(Debug, Clone)]
pub struct Mark {
    /// [x0, y0, x1, y1] of the marker.
    pub bbox: [f64; 4],
    pub centre: [f64; 2],
    /// Vertical bar [top, bottom] (y down), if drawn.
    pub ybar: Option<[f64; 2]>,
    /// Horizontal bar [left, right], if drawn.
    pub xbar: Option<[f64; 2]>,
}

/// The markers of one ink.
#[derive(Debug, Clone)]
pub struct Series {
    /// Ink colour, "#rrggbb".
    pub colour: String,
    pub marks: Vec<Mark>,
    /// Width of the ink's error bar lines, pixels.
    pub width: f64,
    /// Typical marker size [w, h], pixels (the median: one shape per series).
    pub size: [f64; 2],
    /// 1σ of the centres and bar ends [x, y], pixels.
    pub sigma: [f64; 2],
    /// Legend handles of this ink (markers with text right of them, left out of `marks`).
    pub handles: Vec<[f64; 4]>,
    /// Read in black (or dark grey) ink, not a colour.
    pub dark: bool,
}

impl Series {
    /// Whether these look like markers: three or more, most of them with an error bar, and
    /// about as wide as tall (blobs read off stairs are corners and long steps).
    pub fn markers(&self) -> bool {
        let n = self.marks.len();
        let bars = self
            .marks
            .iter()
            .filter(|m| m.ybar.is_some() || m.xbar.is_some())
            .count();
        let [w, h] = self.size;
        if n < 3 || w.max(h) > 2.0 * w.min(h) {
            return false;
        }
        // most with error bars, or many of one size (a profile's short error bars hide
        // inside its markers; the corners of stairs differ in size)
        let alike = self
            .marks
            .iter()
            .filter(|m| {
                let (mw, mh) = (m.bbox[2] - m.bbox[0], m.bbox[3] - m.bbox[1]);
                (mw - w).abs() <= 0.2 * w + 0.5 && (mh - h).abs() <= 0.2 * h + 0.5
            })
            .count();
        2 * bars >= n || (n >= 6 && 5 * alike >= 4 * n)
    }
}

/// Coverage that counts as ink.
const INK: f32 = 0.5;

/// Markers of every coloured ink in a frame that draws some.
/// `extra`: legend handles of what was read before (a band's patch), whose rows hold text.
/// `lines`: colours of the lines read (their dashes are no markers, nor legend handles).
pub fn points(g: &Gray, f: &PxFrame, extra: &[[f64; 4]], lines: &[String]) -> Vec<Series> {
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
        let c = cover(g, r, bg, ink);
        if let Some(s) = read_ink(g, &c, bg, inner, ink) {
            out.push(s);
        }
    }
    // (handles of inks that draw markers: the dashes of a dashed line next to black markers
    // are no legend handles)
    let handles: Vec<[f64; 4]> = out
        .iter()
        .filter(|s| s.markers() && !lines.iter().any(|l| crate::data::near_hex(l, &s.colour)))
        .flat_map(|s| s.handles.clone())
        .chain(extra.iter().copied())
        .collect();
    if let Some(ink) = dark_ink(g, inner, bg)
        && let Some(s) = read_ink(g, &dark_cover(g, r, bg, ink), bg, inner, ink)
        && let Some(mut s) = {
            // its own handles, where they stand in a legend's column with the others
            let mut hs = handles.clone();
            hs.extend(s.handles.iter().filter(|o| {
                handles.iter().any(|h| {
                    let w = (h[2] - h[0]).max(o[2] - o[0]);
                    (0.5 * (h[0] + h[2] - o[0] - o[2])).abs() <= 0.5 * w + 1.0
                        && (0.5 * (h[1] + h[3] - o[1] - o[3])).abs() <= 4.0 * (h[3] - h[1]).max(3.0)
                })
            }));
            no_lines(s, inner, &hs)
        }
    {
        s.dark = true;
        out.push(s);
    }
    out
}

/// Black marks on the frame's edge (where its lines meet tick marks) or in the text of a
/// legend entry (right of another ink's legend handle, in its row) are no markers; None if
/// fewer than three marks are left.
fn no_lines(mut s: Series, inner: [usize; 4], handles: &[[f64; 4]]) -> Option<Series> {
    let cy = |h: &[f64; 4]| 0.5 * (h[1] + h[3]);
    // (a patch is wider than its text is tall)
    let hv = |h: &[f64; 4]| (h[3] - h[1]).max(3.0);
    // the next entry's handle, under or over a handle
    let column = |m: &Mark, h: &[f64; 4]| {
        (m.centre[0] - 0.5 * (h[0] + h[2])).abs() <= 0.5 * (h[2] - h[0]) + 1.0
            && (m.centre[1] - cy(h)).abs() <= 4.0 * hv(h)
    };
    let mut hs = handles.to_vec();
    hs.extend(
        s.marks
            .iter()
            .filter(|m| handles.iter().any(|h| column(m, h)))
            .map(|m| m.bbox),
    );
    s.marks.retain(|m| {
        // frame corners and ticks run into the frame (a data point cut by it carries bars)
        let edge = (m.bbox[0] < inner[0] as f64
            || m.bbox[1] < inner[1] as f64
            || m.bbox[2] > inner[2] as f64 + 1.0
            || m.bbox[3] > inner[3] as f64 + 1.0)
            && m.ybar.is_none()
            && m.xbar.is_none();
        let text = hs.iter().any(|h| {
            let w = (h[2] - h[0]).max(h[3] - h[1]).max(3.0);
            let row = (m.centre[1] - cy(h)).abs() <= hv(h)
                && m.centre[0] > h[2]
                && m.centre[0] < h[2] + 30.0 * w;
            row || column(m, h) || *h == m.bbox
        });
        !edge && !text
    });
    (s.marks.len() >= 3).then_some(s)
}

/// Coverage of a dark ink: colourless pixels only (a light fill's colour is no blend of black
/// and the background, though its lightness may be).
fn dark_cover(g: &Gray, r: [usize; 4], bg: [f32; 3], ink: [f32; 3]) -> Cover {
    let mut c = cover(g, r, bg, ink);
    for y in r[1]..=r[3] {
        for x in r[0]..=r[2] {
            if g.chroma(x, y) >= 0.1 {
                c.a[(y - r[1]) * c.w + (x - r[0])] = 0.0;
            }
        }
    }
    c
}

/// Markers in black ink only (over a stack of fills, whose colours are no markers).
pub fn dark_points(g: &Gray, f: &PxFrame) -> Option<Series> {
    let r = region(g, f);
    if r[2] <= r[0] + 10 || r[3] <= r[1] + 10 {
        return None;
    }
    let inner = [
        f.left.a1 + 1,
        f.top.a1 + 1,
        f.right.a0.saturating_sub(1),
        f.bottom.a0.saturating_sub(1),
    ];
    let bg = background(g, r);
    let ink = dark_ink(g, inner, bg)?;
    let mut s = no_lines(
        read_ink(g, &dark_cover(g, r, bg, ink), bg, inner, ink)?,
        inner,
        &[],
    )?;
    s.dark = true;
    Some(s)
}

/// Black (or dark grey) markers inside a frame (data points drawn in black over coloured
/// histograms): the mean of the dark colourless pixels inside the frame's lines, if there are
/// enough of them in a light frame.
pub(crate) fn dark_ink(g: &Gray, inner: [usize; 4], bg: [f32; 3]) -> Option<[f32; 3]> {
    let luma = |p: [f32; 3]| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
    if luma(bg) < 0.6 || inner[2] <= inner[0] + 4 || inner[3] <= inner[1] + 4 {
        return None;
    }
    // (two pixels in from the frame lines: their anti-aliased edges)
    let (mut n, mut s) = (0usize, [0.0f32; 3]);
    for y in inner[1] + 2..inner[3].saturating_sub(1) {
        for x in inner[0] + 2..inner[2].saturating_sub(1) {
            let p = g.rgb[y * g.w + x];
            if g.chroma(x, y) < 0.1 && luma(p) < 0.25 {
                n += 1;
                for (a, v) in s.iter_mut().zip(p) {
                    *a += v;
                }
            }
        }
    }
    (n >= 30).then(|| s.map(|v| v / n as f32))
}

/// Pixel grid of one ink: coverage, and the chessboard distance of each pixel of the ink mask
/// (enclosed holes filled) to the nearest pixel outside.
struct Ink<'a> {
    c: &'a Cover,
    dist: Vec<u32>,
    g: &'a Gray,
    bg: [f32; 3],
}

impl Ink<'_> {
    fn a(&self, x: usize, y: usize) -> f32 {
        if x < self.c.x0 || y < self.c.y0 || x >= self.c.x0 + self.c.w || y >= self.c.y0 + self.c.h
        {
            return 0.0;
        }
        self.c.a[(y - self.c.y0) * self.c.w + (x - self.c.x0)]
    }

    /// Coverage with the holes of the mask filled (the inside of an open marker counts).
    fn solid(&self, x: usize, y: usize) -> f32 {
        if x < self.c.x0 || y < self.c.y0 || x >= self.c.x0 + self.c.w || y >= self.c.y0 + self.c.h
        {
            return 0.0;
        }
        let i = (y - self.c.y0) * self.c.w + (x - self.c.x0);
        if self.dist[i] > 0 { 1.0 } else { self.c.a[i] }
    }

    /// Whether another ink covers this pixel (it is neither this ink nor the background, nor
    /// a light grid line).
    fn hidden(&self, x: usize, y: usize) -> bool {
        if x >= self.g.w || y >= self.g.h || self.a(x, y) >= INK {
            return false;
        }
        let p = self.g.rgb[y * self.g.w + x];
        let d: f32 = (0..3).map(|k| (p[k] - self.bg[k]).powi(2)).sum();
        d.sqrt() > 0.3
    }
}

/// Fill the holes of the ink mask (the insides of open markers, split by a bar or not), up to
/// `max_hole` pixels each.
fn fill_holes(c: &Cover, max_hole: usize) -> Vec<bool> {
    let (w, h) = (c.w, c.h);
    let mut filled: Vec<bool> = c.a.iter().map(|v| *v > INK).collect();
    let mut seen = vec![false; w * h];
    let mut stack = Vec::new();
    let mut comp = Vec::new();
    for i in 0..w * h {
        if filled[i] || seen[i] {
            continue;
        }
        comp.clear();
        let mut border = false;
        seen[i] = true;
        stack.push(i);
        while let Some(j) = stack.pop() {
            comp.push(j);
            let (x, y) = (j % w, j / w);
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                border = true;
            }
            // 4-connected background (an 8-connected ink ring encloses it)
            let nb = [
                (x > 0).then(|| j - 1),
                (x + 1 < w).then(|| j + 1),
                (y > 0).then(|| j - w),
                (y + 1 < h).then(|| j + w),
            ];
            for k in nb.into_iter().flatten() {
                if !filled[k] && !seen[k] {
                    seen[k] = true;
                    stack.push(k);
                }
            }
        }
        if !border && comp.len() <= max_hole {
            for &j in &comp {
                filled[j] = true;
            }
        }
    }
    filled
}

/// Chessboard distance transform: 1 on the outer pixels of the mask, growing inward.
fn distance(m: &[bool], w: usize, h: usize) -> Vec<u32> {
    const BIG: u32 = u32::MAX / 2;
    let mut d: Vec<u32> = m.iter().map(|v| if *v { BIG } else { 0 }).collect();
    let at = |d: &Vec<u32>, x: i64, y: i64| -> u32 {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
            0
        } else {
            d[y as usize * w + x as usize]
        }
    };
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let i = y as usize * w + x as usize;
            if d[i] == 0 {
                continue;
            }
            let m = at(&d, x - 1, y)
                .min(at(&d, x - 1, y - 1))
                .min(at(&d, x, y - 1))
                .min(at(&d, x + 1, y - 1));
            d[i] = d[i].min(m + 1);
        }
    }
    for y in (0..h as i64).rev() {
        for x in (0..w as i64).rev() {
            let i = y as usize * w + x as usize;
            if d[i] == 0 {
                continue;
            }
            let m = at(&d, x + 1, y)
                .min(at(&d, x + 1, y + 1))
                .min(at(&d, x, y + 1))
                .min(at(&d, x - 1, y + 1));
            d[i] = d[i].min(m + 1);
        }
    }
    d
}

/// Width of the ink's thin lines: the most common width across of long straight runs of
/// constant width (a bar, not a marker a bar runs through), 1 if there are none.
pub(crate) fn line_width(c: &Cover) -> usize {
    let (w, h) = (c.w, c.h);
    let on = |x: usize, y: usize| c.a[y * w + x] > INK;
    // width of the run through (x, y) along x (`horiz`) or y
    let width = |x: usize, y: usize, horiz: bool| -> usize {
        if !on(x, y) {
            return 0;
        }
        let (mut a, mut b) = (0usize, 0usize);
        if horiz {
            while x > a && on(x - a - 1, y) {
                a += 1;
            }
            while x + b + 1 < w && on(x + b + 1, y) {
                b += 1;
            }
        } else {
            while y > a && on(x, y - a - 1) {
                a += 1;
            }
            while y + b + 1 < h && on(x, y + b + 1) {
                b += 1;
            }
        }
        a + b + 1
    };
    let mut hist = [0usize; 9];
    // a line of width n stays n wide (n + 1 with anti-aliasing) for 2n + 3 pixels each way
    let mut count = |n: usize, ok: bool| {
        if ok && n < 9 {
            hist[n] += 1;
        }
    };
    for y in 0..h {
        let mut x = 0;
        while x < w {
            if !on(x, y) {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < w && on(x, y) {
                x += 1;
            }
            let n = x - x0;
            let mid = x0 + n / 2;
            let reach = 2 * n + 3;
            let ok = n <= 8
                && y >= reach
                && y + reach < h
                && (1..=reach).all(|k| {
                    let (u, d) = (width(mid, y - k, true), width(mid, y + k, true));
                    u >= 1 && u <= n + 1 && d >= 1 && d <= n + 1
                });
            count(n, ok);
        }
    }
    for x in 0..w {
        let mut y = 0;
        while y < h {
            if !on(x, y) {
                y += 1;
                continue;
            }
            let y0 = y;
            while y < h && on(x, y) {
                y += 1;
            }
            let n = y - y0;
            let mid = y0 + n / 2;
            let reach = 2 * n + 3;
            let ok = n <= 8
                && x >= reach
                && x + reach < w
                && (1..=reach).all(|k| {
                    let (l, r) = (width(x - k, mid, false), width(x + k, mid, false));
                    l >= 1 && l <= n + 1 && r >= 1 && r <= n + 1
                });
            count(n, ok);
        }
    }
    (1..9)
        .max_by_key(|n| (hist[*n], usize::MAX - n))
        .filter(|n| hist[*n] > 0)
        .unwrap_or(1)
}

pub(crate) fn read_ink(
    g: &Gray,
    c: &Cover,
    bg: [f32; 3],
    inner: [usize; 4],
    ink: [f32; 3],
) -> Option<Series> {
    let (w, h) = (c.w, c.h);
    let side = w.min(h);
    let filled = fill_holes(c, (side / 8).pow(2));
    let dist = distance(&filled, w, h);
    let lw = line_width(c);
    // a marker's core lies deeper inside the ink than any line reaches
    let t = (lw as u32).div_ceil(2) + 1;
    let ink_px = Ink { c, dist, g, bg };
    // cores: 8-connected pixels at depth t or more
    let mut lab = vec![usize::MAX; w * h];
    let mut cores: Vec<[usize; 4]> = Vec::new();
    let mut areas: Vec<usize> = Vec::new();
    let mut stack = Vec::new();
    for i in 0..w * h {
        if ink_px.dist[i] < t || lab[i] != usize::MAX {
            continue;
        }
        let id = cores.len();
        let mut bb = [usize::MAX, usize::MAX, 0, 0];
        let mut area = 0usize;
        lab[i] = id;
        stack.push(i);
        while let Some(j) = stack.pop() {
            let (x, y) = (j % w, j / w);
            area += 1;
            bb = [bb[0].min(x), bb[1].min(y), bb[2].max(x), bb[3].max(y)];
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let k = ny as usize * w + nx as usize;
                    if ink_px.dist[k] >= t && lab[k] == usize::MAX {
                        lab[k] = id;
                        stack.push(k);
                    }
                }
            }
        }
        // a bar drawn through the marker whose antialiased edges make it a pixel wider than
        // the line width reaches the core's depth along its middle: cut the core's thin
        // rows (or columns) off, where it is less than half as wide as at its widest
        let (bw, bh) = (bb[2] - bb[0] + 1, bb[3] - bb[1] + 1);
        if bw.max(bh) > 2 * bw.min(bh) && bw.min(bh) >= 2 {
            let rows = bh > bw;
            let n = if rows { bh } else { bw };
            let mut widths = vec![0usize; n];
            for y in bb[1]..=bb[3] {
                for x in bb[0]..=bb[2] {
                    if lab[y * w + x] == id {
                        widths[if rows { y - bb[1] } else { x - bb[0] }] += 1;
                    }
                }
            }
            let widest = widths.iter().copied().max().unwrap_or(0);
            let mut nb = [usize::MAX, usize::MAX, 0, 0];
            area = 0;
            for y in bb[1]..=bb[3] {
                for x in bb[0]..=bb[2] {
                    if lab[y * w + x] != id {
                        continue;
                    }
                    let k = if rows { y - bb[1] } else { x - bb[0] };
                    if 2 * widths[k] < widest {
                        lab[y * w + x] = usize::MAX - 1;
                    } else {
                        area += 1;
                        nb = [nb[0].min(x), nb[1].min(y), nb[2].max(x), nb[3].max(y)];
                    }
                }
            }
            bb = nb;
        }
        cores.push([bb[0] + c.x0, bb[1] + c.y0, bb[2] + c.x0, bb[3] + c.y0]);
        areas.push(area);
    }
    // markers are small: a core wider than a tenth of the frame is a filled area
    let big = (side / 10).max(4);
    let keep: Vec<bool> = cores
        .iter()
        .map(|b| b[2] - b[0] < big && b[3] - b[1] < big)
        .collect();
    // one marker shape per ink: a core much smaller than most is where a cap crosses its bar
    // (or a marker mostly hidden), not a marker
    let mut sizes: Vec<usize> = areas
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(a, _)| *a)
        .collect();
    if sizes.is_empty() {
        return None;
    }
    sizes.sort_unstable();
    // (among the sizes near the median of those above specks: a few much larger blobs, the
    // letters of a legend with their holes filled, do not set the size)
    let big: Vec<usize> = sizes.iter().copied().filter(|a| *a >= 4).collect();
    if !big.is_empty() {
        let med = big[big.len() / 2];
        sizes.retain(|a| *a <= 2 * med);
    }
    let typical = sizes[(sizes.len() * 9 / 10).min(sizes.len() - 1)];
    let ids: Vec<usize> = (0..cores.len())
        .filter(|i| keep[*i] && areas[*i] * 3 >= typical)
        .collect();
    let mut marks: Vec<Mark> = ids
        .iter()
        .filter_map(|&i| mark(&ink_px, &lab, i, cores[i], t as usize, lw, inner))
        .collect();
    // legend handles: a marker with text right of it
    // bars through every marker
    let boxes: Vec<[f64; 4]> = marks.iter().map(|m| m.bbox).collect();
    for m in marks.iter_mut() {
        m.ybar = bar(&ink_px, m, lw, true, &boxes, inner);
        m.xbar = bar(&ink_px, m, lw, false, &boxes, inner);
    }
    let handles: Vec<[f64; 4]> = marks
        .iter()
        .filter(|m| legend_handle(g, m, inner, &boxes))
        .map(|m| m.bbox)
        .collect();
    marks.retain(|m| !handles.contains(&m.bbox));
    if marks.is_empty() {
        return None;
    }
    marks.sort_by(|a, b| a.centre[0].total_cmp(&b.centre[0]));
    // a horizontal bar that runs on into its neighbour's bar stops at that neighbour's
    // marker; bars meeting that way end where they meet: halfway between the two (bins that
    // tile the axis, as a profile's)
    for i in 0..marks.len() {
        let Some([mut l, mut r]) = marks[i].xbar else {
            continue;
        };
        let cy = marks[i].centre[1];
        let meets = |n: &Mark, end: f64| {
            (n.centre[1] - cy).abs() <= 0.5 * (n.bbox[3] - n.bbox[1]) + 1.0
                && (end - n.bbox[0]).abs().min((end - n.bbox[2]).abs()) <= 1.5
        };
        if let Some(n) = marks.get(i + 1)
            && meets(n, r)
        {
            r = 0.5 * (marks[i].centre[0] + n.centre[0]);
        }
        if i > 0 && meets(&marks[i - 1], l) {
            l = 0.5 * (marks[i].centre[0] + marks[i - 1].centre[0]);
        }
        marks[i].xbar = Some([l, r]);
    }
    let med = |f: &dyn Fn(&Mark) -> f64| {
        let mut v: Vec<f64> = marks.iter().map(f).collect();
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let size = [
        med(&|m| m.bbox[2] - m.bbox[0]),
        med(&|m| m.bbox[3] - m.bbox[1]),
    ];
    Some(Series {
        colour: hex(ink),
        marks,
        width: lw as f64,
        size,
        sigma: [0.3, 0.3],
        handles,
        dark: false,
    })
}

/// The marker around a core (component `id` of `lab`): the ink pixels within t − 1 of the
/// core (the ink opened by that radius: lines and caps thinner than the core drop out), its
/// extent refined by the coverage of its outermost rows and columns.
fn mark(
    ink: &Ink,
    lab: &[usize],
    id: usize,
    core: [usize; 4],
    t: usize,
    lw: usize,
    inner: [usize; 4],
) -> Option<Mark> {
    let c = ink.c;
    let r = t.saturating_sub(1);
    let in_core = |x: usize, y: usize| -> bool {
        x >= c.x0
            && y >= c.y0
            && x < c.x0 + c.w
            && y < c.y0 + c.h
            && lab[(y - c.y0) * c.w + (x - c.x0)] == id
    };
    let x0 = core[0].saturating_sub(r).max(c.x0);
    let x1 = (core[2] + r).min(c.x0 + c.w - 1);
    let y0 = core[1].saturating_sub(r).max(c.y0);
    let y1 = (core[3] + r).min(c.y0 + c.h - 1);
    let near = |x: usize, y: usize| -> bool {
        (x.saturating_sub(r)..=x + r).any(|u| (y.saturating_sub(r)..=y + r).any(|v| in_core(u, v)))
    };
    let mut cols: Vec<f32> = vec![0.0; x1 - x0 + 1];
    let mut rows: Vec<f32> = vec![0.0; y1 - y0 + 1];
    for y in y0..=y1 {
        for x in x0..=x1 {
            let a = ink.a(x, y);
            if a > 0.0 && near(x, y) {
                cols[x - x0] = cols[x - x0].max(a);
                rows[y - y0] = rows[y - y0].max(a);
            }
        }
    }
    let extent = |v: &[f32], o: usize| -> Option<[f64; 2]> {
        let a = v.iter().position(|q| *q >= 0.1)?;
        let b = v.iter().rposition(|q| *q >= 0.1)?;
        // an edge column covered partly moves the edge in by what it lacks
        Some([
            (o + a) as f64 + 1.0 - v[a].min(1.0) as f64,
            (o + b) as f64 + v[b].min(1.0) as f64,
        ])
    };
    let [ex0, ex1] = extent(&cols, x0)?;
    let [mut ey0, mut ey1] = extent(&rows, y0)?;
    if let Some(tip) = triangle_tip(ink, [ex0, ey0, ex1, ey1], lw) {
        if tip < ey0 {
            ey0 = tip;
        } else {
            ey1 = tip;
        }
    }
    let centre = [0.5 * (ex0 + ex1), 0.5 * (ey0 + ey1)];
    // inside the frame (a marker cut by the frame line is read with the visible part)
    if centre[0] < inner[0] as f64 - 1.0
        || centre[0] > inner[2] as f64 + 2.0
        || centre[1] < inner[1] as f64 - 1.0
        || centre[1] > inner[3] as f64 + 2.0
    {
        return None;
    }
    Some(Mark {
        bbox: [ex0, ey0, ex1, ey1],
        centre,
        ybar: None,
        xbar: None,
    })
}

/// The tip of a triangle marker pointing up or down, which the opening of the marker cuts
/// off (with a bar along the same line, the tip is not told from the bar by depth): the ink
/// across each step narrows in a straight line from the base to the tip, so a line fit to the
/// widths of the steps wider than a bar, run on to zero width, gives the tip (y, pixels).
/// None for a marker widest in its middle (circles, squares, diamonds).
fn triangle_tip(ink: &Ink, b: [f64; 4], lw: usize) -> Option<f64> {
    // the opening also cut the base's corners: look wider than the marker read
    let pad = 0.5 * (b[2] - b[0]);
    let (x0, x1) = (
        (b[0] - pad).floor().max(0.0) as usize,
        (b[2] + pad).ceil() as usize,
    );
    let (y0, y1) = (b[1].floor().max(0.0) as usize, b[3].ceil() as usize);
    if y1 < y0 + 4 {
        return None;
    }
    let w: Vec<f64> = (y0..y1)
        .map(|y| (x0..x1).map(|x| ink.solid(x, y) as f64).sum())
        .collect();
    // steps an x error bar runs along (ink on both sides of the marker) say nothing of its shape
    let along = |y: usize| x0 >= 2 && ink.a(x0 - 2, y) >= INK && ink.a(x1 + 1, y) >= INK;
    let shape: Vec<bool> = (y0..y1).map(|y| !along(y)).collect();
    let wmax = (0..w.len())
        .filter(|i| shape[*i])
        .map(|i| w[i])
        .fold(0.0, f64::max);
    // where the widest steps are: at one end for a triangle
    let wide: Vec<usize> = (0..w.len())
        .filter(|i| shape[*i] && w[*i] >= 0.9 * wmax)
        .collect();
    if wide.is_empty() {
        return None;
    }
    let mid = wide.iter().sum::<usize>() as f64 / wide.len() as f64 / (w.len() - 1) as f64;
    let up = if mid >= 0.7 {
        true
    } else if mid <= 0.3 {
        false
    } else {
        return None;
    };
    // the narrowing steps, from the tip side to the widest
    let lo = lw as f64 + 1.5;
    let pts: Vec<(f64, f64)> = (0..w.len())
        .filter(|i| {
            shape[*i]
                && w[*i] > lo
                && w[*i] < 0.85 * wmax
                && ((*i as f64) < mid * (w.len() - 1) as f64) == up
        })
        .map(|i| ((y0 + i) as f64 + 0.5, w[i]))
        .collect();
    let h = b[3] - b[1];
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len() as f64;
    let (sy, sw) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (my, mw) = (sy / n, sw / n);
    let (sxy, sxx) = pts.iter().fold((0.0, 0.0), |a, p| {
        (a.0 + (p.0 - my) * (p.1 - mw), a.1 + (p.0 - my).powi(2))
    });
    if sxx <= 0.0 {
        return None;
    }
    let slope = sxy / sxx;
    // widening towards the base: down the page for a triangle pointing up
    if (slope > 0.0) != up || slope.abs() < 0.5 {
        return None;
    }
    let tip = my - mw / slope;
    let ok = if up {
        tip <= b[1] + 0.5 && tip >= b[1] - 0.6 * h
    } else {
        tip >= b[3] - 0.5 && tip <= b[3] + 0.6 * h
    };
    ok.then_some(tip)
}

/// A legend handle: dark text a little right of the marker, on its row.
///
/// Columns of the other markers of the ink (`boxes`) a marker size or more away (centre to
/// centre) do not count: a neighbouring black marker and its error bar are no text (letters
/// read as markers sit closer together).
pub(crate) fn legend_handle(g: &Gray, m: &Mark, inner: [usize; 4], boxes: &[[f64; 4]]) -> bool {
    let s = (m.bbox[2] - m.bbox[0]).max(m.bbox[3] - m.bbox[1]).max(3.0);
    // inside the frame only (its lines and tick marks are no text)
    let x0 = (m.bbox[2] + 0.5 * s) as usize;
    let x1 = ((m.bbox[2] + 6.0 * s) as usize).min(inner[2].saturating_sub(3));
    let y0 = ((m.centre[1] - s).max(0.0) as usize).max(inner[1] + 3);
    let y1 = ((m.centre[1] + s) as usize).min(inner[3].saturating_sub(3));
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let mut dark = 0usize;
    let other = |x: usize| {
        let xf = x as f64 + 0.5;
        boxes
            .iter()
            .any(|b| 0.5 * (b[0] + b[2]) - m.centre[0] >= s && xf >= b[0] - 1.5 && xf <= b[2] + 1.5)
    };
    for y in y0..=y1 {
        for x in x0..=x1.max(x0) {
            if x >= g.w || other(x) {
                continue;
            }
            let p = g.rgb[y * g.w + x];
            let (mx, mn) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
            if mx < 0.45 && mx - mn < 0.15 {
                dark += 1;
            }
        }
    }
    dark as f64 >= 1.5 * s
}

/// The error bar of a marker along y (`vertical`) or x: the thin ink that runs on from the
/// marker's edge along its centre line (after a small gap at most, which some renderers leave
/// around the marker), both ways, to its end, or to the middle of a cap across it.
fn bar(
    ink: &Ink,
    m: &Mark,
    lw: usize,
    vertical: bool,
    boxes: &[[f64; 4]],
    inner: [usize; 4],
) -> Option<[f64; 2]> {
    let c = ink.c;
    let half = (lw as f64 / 2.0 + 1.0).ceil() as i64;
    let (ca, along_lo, along_hi) = if vertical {
        (m.centre[0], m.bbox[1], m.bbox[3])
    } else {
        (m.centre[1], m.bbox[0], m.bbox[2])
    };
    let size = if vertical {
        m.bbox[2] - m.bbox[0]
    } else {
        m.bbox[3] - m.bbox[1]
    };
    let a = |along: i64, across: i64| -> f32 {
        if along < 0 || across < 0 {
            return 0.0;
        }
        let (x, y) = if vertical {
            (across as usize, along as usize)
        } else {
            (along as usize, across as usize)
        };
        ink.a(x, y)
    };
    let mid = ca.floor() as i64;
    // ink across the bar's line at one step along it
    let line = |s: i64| -> f32 { (mid - half..=mid + half).map(|k| a(s, k)).sum() };
    // a cap: ink well beyond the line's width across, at one step
    let wide = |s: i64| -> f32 {
        let reach = (size.max(4.0) as i64) + half;
        (mid - reach..=mid + reach).map(|k| a(s, k)).sum()
    };
    // inside the frame's lines (a bar run on under a fill must not end on the frame line)
    let (lim_lo, lim_hi) = if vertical {
        (
            c.y0.max(inner[1]) as i64,
            (c.y0 + c.h).min(inner[3] + 1) as i64 - 1,
        )
    } else {
        (
            c.x0.max(inner[0]) as i64,
            (c.x0 + c.w).min(inner[2] + 1) as i64 - 1,
        )
    };
    // another marker on the line stops the bar
    let other = |s: f64| {
        boxes.iter().any(|b| {
            let (lo, hi, alo, ahi) = if vertical {
                (b[0], b[2], b[1], b[3])
            } else {
                (b[1], b[3], b[0], b[2])
            };
            lo <= ca && ca <= hi && alo <= s && s <= ahi && !(alo == along_lo && ahi == along_hi)
        })
    };
    // another ink across the line's middle
    let covered = |s: i64| -> bool {
        (mid - 1..=mid + 1).any(|k| {
            if s < 0 || k < 0 {
                return false;
            }
            let (x, y) = if vertical {
                (k as usize, s as usize)
            } else {
                (s as usize, k as usize)
            };
            ink.hidden(x, y)
        })
    };
    let gap_max = (0.5 * size).max(2.0) as i64 + 1;
    // a cap: a step with ink well beyond the bar's own width `base` across
    let is_cap = |base: f32, r: i64| wide(r) >= (2.0 * base + 1.0).max(2.0 * lw as f32 + 2.0);
    let run = |dir: i64| -> Option<f64> {
        let start = if dir < 0 {
            along_lo.floor() as i64 - 1
        } else {
            along_hi.ceil() as i64
        };
        let mut s = start;
        let mut last: Option<i64> = None;
        let mut gap = 0i64;
        let mut first = true;
        let mut in_cap = false;
        let mut cap_from: Option<i64> = None;
        // the bar's own width across (ink summed over a step)
        let mut base = lw as f32;
        // plain bar steps seen (a cap comes after some, not at the marker's edge)
        let mut plain = 0;
        loop {
            if s < lim_lo || s > lim_hi || other(s as f64 + 0.5) {
                break;
            }
            if line(s) >= 0.5 {
                last = Some(s);
                gap = 0;
                first = false;
                // a cap of this ink ends the bar: pass over its rows, then stop
                let l = line(s);
                if l >= 1.0 {
                    base = base.min(l);
                }
                if wide(s) < 2.0 * base + 1.0 {
                    plain += 1;
                }
                if plain >= 2 && is_cap(base, s) {
                    in_cap = true;
                    cap_from.get_or_insert(s);
                } else if in_cap {
                    last = Some(s - dir);
                    break;
                }
            } else if in_cap {
                break;
            } else if covered(s) {
                // under another series' ink: the bar may run on beneath it
            } else {
                gap += 1;
                let allowed = if first { gap_max } else { 1 };
                if gap > allowed {
                    break;
                }
            }
            s += dir;
        }
        let end = last?;
        if cap_from.is_none() && is_cap(base, end) {
            // a cap right at the marker's edge, with no plain bar before it
            let mut c0 = end;
            while (c0 - end).abs() <= lw as i64
                && (c0 - dir - start) * dir >= 0
                && is_cap(base, c0 - dir)
            {
                c0 -= dir;
            }
            cap_from = Some(c0);
        }
        if let Some(c0) = cap_from {
            // a cap across the end: the middle of its ink beyond the bar's own, over its
            // steps and the half-covered ones on either side
            let (mut wsum, mut psum) = (0.0f64, 0.0f64);
            let (a, b) = if dir < 0 {
                (end - 1, c0 + 1)
            } else {
                (c0 - 1, end + 1)
            };
            for r in a..=b {
                let extra = (wide(r) - line(r).min(base)).max(0.0) as f64;
                wsum += extra;
                psum += extra * (r as f64 + 0.5);
            }
            if wsum > 0.0 {
                return Some(psum / wsum);
            }
        }
        // else the end of the line, to the part of a pixel it covers
        let frac = (line(end) / base.max(0.5)).min(1.0) as f64;
        Some(if dir < 0 {
            end as f64 + 1.0 - frac
        } else {
            end as f64 + frac
        })
    };
    let lo = run(-1);
    let hi = run(1);
    if lo.is_none() && hi.is_none() {
        return None;
    }
    let centre = if vertical { m.centre[1] } else { m.centre[0] };
    // a cap's middle read from a cap at the marker's edge may fall a little inside it
    Some([
        lo.unwrap_or(centre).min(centre),
        hi.unwrap_or(centre).max(centre),
    ])
}
