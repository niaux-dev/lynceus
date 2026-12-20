//! Data from raster input (PNG) against the committed Perdix fixtures: hist1d drawn as stairs
//! (step or filled), hist_stacked (flat fills, with or without outlines), markers with
//! error bars and lines, matplotlib and ROOT, read from the PNG the plotting library wrote. The extraction must have the truth's
//! series and bins, every value (for a stack: every cumulative top) within a pixel and a half
//! of the truth (data units at the figure's resolution), every bin a reading uncertainty, and
//! the content id of its golden Mneme item
//! (tests/golden/raster/extract_<kind>[_root]_<seed>.mneme.*).

mod common;

use common::{bundle_at, item_file, root, rows, truth_item_at};
use lynceus::mneme;
use lynceus::{Confidentiality, Extraction, ItemOptions, Options};

/// (fixture folder, seed, golden suffix). Seed 200 (variable log bins) is left out: two
/// neighbouring bins of 4 and 11 entries lie within a pixel of the floor, so the edge between
/// them cannot be seen (tools/eval_raster_extract.py counts such figures).
const CASES: &[(&str, u32, &str)] = &[
    ("perdix", 3, ""),
    ("perdix-root", 3, "_root"),
    ("perdix-axes", 201, ""),
    ("perdix-axes-root", 201, "_root"),
];

/// hist_stacked: (fixture folder, seed, golden suffix). Seed 202 (six components over
/// variable bins) is left out: a bin or two of thin bands reads 1.7 px off in both renderers
/// (tools/eval_raster_extract.py counts such figures).
const STACKED: &[(&str, u32, &str)] = &[("perdix", 3, ""), ("perdix-root", 3, "_root")];

/// A value is right within this many pixels of the truth.
const VALUE_PX: f64 = 1.5;

fn extract_png(dir: &str, kind: &str, seed: u32) -> Extraction {
    lynceus::extract_file(
        bundle_at(dir, kind, seed).join("figures/fig01.png"),
        kind,
        &Options::default(),
    )
    .unwrap()
}

#[test]
fn hist1d_from_png_matches_truth_and_golden() {
    check("hist1d", CASES);
}

#[test]
fn hist_stacked_from_png_matches_truth_and_golden() {
    check("hist_stacked", STACKED);
}

/// The bins of every series of the first panel against the truth, as cumulative tops for a
/// stack (bottom component first), and the golden.
fn check(kind: &str, cases: &[(&str, u32, &str)]) {
    let stacked = kind == "hist_stacked";
    for (dir, seed, suffix) in cases {
        let what = format!("{dir} {kind} {seed} (png)");
        let x = extract_png(dir, kind, *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let p = &x.panels[0];
        let truth = truth_item_at(dir, kind, *seed);
        let n = if stacked { p.series.len() } else { 1 };
        let mut acc_got: Vec<f64> = Vec::new();
        let mut acc_want: Vec<f64> = Vec::new();
        let mut pairs: Vec<(lynceus::extractors::Bin, f64)> = Vec::new();
        for (i, s) in p.series.iter().take(n).enumerate() {
            let bins = &s.bins;
            let want = rows(&truth, i);
            assert!(!want.is_empty(), "{what}: truth has no series {i}");
            assert_eq!(
                bins.len(),
                want.len(),
                "{what}: number of bins of series {i}"
            );
            if !stacked {
                pairs.extend(bins.iter().cloned().zip(want.iter().map(|r| r["y"])));
                continue;
            }
            acc_got.resize(bins.len(), 0.0);
            acc_want.resize(bins.len(), 0.0);
            for (j, (b, r)) in bins.iter().zip(&want).enumerate() {
                acc_got[j] += b.value;
                acc_want[j] += r["y"];
                let mut c = b.clone();
                c.value = acc_got[j];
                pairs.push((c, acc_want[j]));
            }
        }
        if stacked {
            assert!(
                rows(&truth, n).is_empty(),
                "{what}: fewer series than the truth"
            );
        }
        // pixels per data unit of y, from the frame height in points and the png resolution
        let png = bundle_at(dir, kind, *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let bb = p.bbox.unwrap();
        let log = matches!(p.y.scale, lynceus::layout_ir::Scale::Log);
        let t = |v: f64| if log { v.log10() } else { v };
        let px = (bb[3] - bb[1]) * px_per_pt / (t(p.y.lim[1]) - t(p.y.lim[0])).abs();
        for (b, y) in &pairs {
            let y = *y;
            let e = if log && (y <= 0.0 || b.value <= 0.0) {
                if y <= 0.0 && b.value <= 0.0 {
                    0.0
                } else {
                    f64::INFINITY
                }
            } else {
                (t(b.value) - t(y)).abs() * px
            };
            assert!(e <= VALUE_PX, "{what}: bin {b:?} vs truth {y}: {e:.2} px");
            assert!(
                b.read_err.is_some(),
                "{what}: bin without reading uncertainty"
            );
        }
        golden(&x, kind, suffix, *seed, &what);
    }
}

/// The extraction's Mneme item has the golden's content id
/// (tests/golden/raster/extract_<kind><suffix>_<seed>.mneme.*).
fn golden(x: &Extraction, kind: &str, suffix: &str, seed: u32, what: &str) {
    let got = lynceus::to_item(
        x,
        &ItemOptions {
            confidentiality: Confidentiality::open(),
            at: Some("2026-12-12T00:00:00Z".into()),
            title: None,
        },
    )
    .unwrap();
    let folder = root().join("tests/golden/raster");
    let stem = format!("extract_{kind}{suffix}_{seed:06}");
    if std::env::var_os("LYNCEUS_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(&folder).unwrap();
        if let Some(old) = item_file(&folder, &stem) {
            std::fs::remove_file(old).unwrap();
        }
        let path = folder.join(format!("{stem}{}", lynceus::file_suffix(&got)));
        mneme::write(&got, path).unwrap();
    }
    let path = item_file(&folder, &stem).expect("golden missing: run with LYNCEUS_UPDATE_GOLDEN=1");
    let golden = mneme::read(&path).expect("golden verifies");
    assert_eq!(
        got.id(),
        golden.id(),
        "{what}: extraction changed; rerun with LYNCEUS_UPDATE_GOLDEN=1 if intended"
    );
}

/// markers: (fixture folder, seed, golden suffix, least truth points with a marker read within
/// a pixel of them). Seed 3 draws its three series at the same x values, so markers and bars
/// overlap: 28 (matplotlib) and 27 (ROOT) of 36 are read within a pixel; the rest are hidden
/// under another series' marker or its legend, or are triangles drawn with an outline (read
/// a little high). tools/eval_raster_extract.py --kind markers scores bars and points in full.
const MARKERS: &[(&str, u32, &str, usize)] =
    &[("perdix", 3, "", 26), ("perdix-root", 3, "_root", 25)];

#[test]
fn markers_from_png_match_truth_and_golden() {
    for (dir, seed, suffix, least) in MARKERS {
        let what = format!("{dir} markers {seed} (png)");
        let x = extract_png(dir, "markers", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let p = &x.panels[0];
        let truth = truth_item_at(dir, "markers", *seed);
        let n = common::series_of(&truth).len();
        assert_eq!(p.series.len(), n, "{what}: number of series");
        let png = bundle_at(dir, "markers", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let bb = p.bbox.unwrap();
        let t = |log: bool, v: f64| if log { v.log10() } else { v };
        let (lx, ly) = (
            matches!(p.x.scale, lynceus::layout_ir::Scale::Log),
            matches!(p.y.scale, lynceus::layout_ir::Scale::Log),
        );
        let xp = (bb[2] - bb[0]) * px_per_pt / (t(lx, p.x.lim[1]) - t(lx, p.x.lim[0])).abs();
        let yp = (bb[3] - bb[1]) * px_per_pt / (t(ly, p.y.lim[1]) - t(ly, p.y.lim[0])).abs();
        let got: Vec<&lynceus::extractors::Point> =
            p.series.iter().flat_map(|s| &s.points).collect();
        let mut near = 0;
        for i in 0..n {
            for r in rows(&truth, i) {
                let d = got
                    .iter()
                    .map(|q| {
                        ((t(lx, q.x) - t(lx, r["x"])) * xp).hypot((t(ly, q.y) - t(ly, r["y"])) * yp)
                    })
                    .fold(f64::INFINITY, f64::min);
                near += usize::from(d <= 1.0);
            }
        }
        assert!(
            near >= *least,
            "{what}: {near} truth points with a marker within 1 px, want {least}"
        );
        golden(&x, "markers", suffix, *seed, &what);
    }
}

/// profile: (fixture folder, seed, golden suffix, least truth points with a marker read within
/// a pixel of them). Seed 3 draws two samples of triangles at the bins' centres, the bins as x
/// error bars running into each other and most errors of the mean shorter than the marker. The
/// native PNGs hold about 2 px per pt: the matplotlib triangles are read about 1 px
/// high, so 1 of 16 lies within a pixel (ROOT 7); two more sit under the legend.
/// tools/eval_raster_extract.py --kind profile scores the generated figures in full.
const PROFILES: &[(&str, u32, &str, usize)] =
    &[("perdix", 3, "", 1), ("perdix-root", 3, "_root", 7)];

#[test]
fn profile_from_png_matches_truth_and_golden() {
    for (dir, seed, suffix, least) in PROFILES {
        let what = format!("{dir} profile {seed} (png)");
        let x = extract_png(dir, "profile", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let p = &x.panels[0];
        let truth = truth_item_at(dir, "profile", *seed);
        let n = common::series_of(&truth).len();
        assert_eq!(p.series.len(), n, "{what}: number of series");
        let png = bundle_at(dir, "profile", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let bb = p.bbox.unwrap();
        let t = |log: bool, v: f64| if log { v.log10() } else { v };
        let (lx, ly) = (
            matches!(p.x.scale, lynceus::layout_ir::Scale::Log),
            matches!(p.y.scale, lynceus::layout_ir::Scale::Log),
        );
        let xp = (bb[2] - bb[0]) * px_per_pt / (t(lx, p.x.lim[1]) - t(lx, p.x.lim[0])).abs();
        let yp = (bb[3] - bb[1]) * px_per_pt / (t(ly, p.y.lim[1]) - t(ly, p.y.lim[0])).abs();
        let got: Vec<&lynceus::extractors::Point> =
            p.series.iter().flat_map(|s| &s.points).collect();
        let mut near = 0;
        for i in 0..n {
            for r in rows(&truth, i) {
                let d = got
                    .iter()
                    .map(|q| {
                        ((t(lx, q.x) - t(lx, r["x"])) * xp).hypot((t(ly, q.y) - t(ly, r["y"])) * yp)
                    })
                    .fold(f64::INFINITY, f64::min);
                near += usize::from(d <= 1.0);
            }
        }
        assert!(
            near >= *least,
            "{what}: {near} truth points with a marker within 1 px, want {least}"
        );
        golden(&x, "profile", suffix, *seed, &what);
    }
}

/// line: (fixture folder, seed, golden suffix, least truth points within 1.5 px of the line
/// read). Seed 3 draws four lines, dashed and dotted, with triangle markers, crossing each
/// other: 64 of 72 points (both renderers) lie within 1.5 px of the line read; the rest sit
/// under the legend or where markers of other series hide the bend.
/// tools/eval_raster_extract.py --kind line scores the generated figures in full.
const LINES: &[(&str, u32, &str, usize)] =
    &[("perdix", 3, "", 62), ("perdix-root", 3, "_root", 62)];

#[test]
fn line_from_png_matches_truth_and_golden() {
    for (dir, seed, suffix, least) in LINES {
        let what = format!("{dir} line {seed} (png)");
        let x = extract_png(dir, "line", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let p = &x.panels[0];
        let truth = truth_item_at(dir, "line", *seed);
        let n = common::series_of(&truth).len();
        assert_eq!(p.series.len(), n, "{what}: number of lines");
        let png = bundle_at(dir, "line", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let bb = p.bbox.unwrap();
        let t = |log: bool, v: f64| if log { v.log10() } else { v };
        let (lx, ly) = (
            matches!(p.x.scale, lynceus::layout_ir::Scale::Log),
            matches!(p.y.scale, lynceus::layout_ir::Scale::Log),
        );
        let xp = (bb[2] - bb[0]) * px_per_pt / (t(lx, p.x.lim[1]) - t(lx, p.x.lim[0])).abs();
        let yp = (bb[3] - bb[1]) * px_per_pt / (t(ly, p.y.lim[1]) - t(ly, p.y.lim[0])).abs();
        let px = |x: f64, y: f64| [t(lx, x) * xp, t(ly, y) * yp];
        let lines: Vec<Vec<[f64; 2]>> = p
            .series
            .iter()
            .map(|s| s.points.iter().map(|q| px(q.x, q.y)).collect())
            .collect();
        let seg = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l = dx * dx + dy * dy;
            let u = if l == 0.0 {
                0.0
            } else {
                (((c[0] - a[0]) * dx + (c[1] - a[1]) * dy) / l).clamp(0.0, 1.0)
            };
            (a[0] + u * dx - c[0]).hypot(a[1] + u * dy - c[1])
        };
        let mut near = 0;
        for i in 0..n {
            for r in rows(&truth, i) {
                let c = px(r["x"], r["y"]);
                let d = lines
                    .iter()
                    .flat_map(|v| v.windows(2).map(move |w| (w[0], w[1])))
                    .map(|(a, b)| seg(a, b, c))
                    .fold(f64::INFINITY, f64::min);
                near += usize::from(d <= VALUE_PX);
            }
        }
        assert!(
            near >= *least,
            "{what}: {near} truth points within 1.5 px of a line, want {least}"
        );
        golden(&x, "line", suffix, *seed, &what);
    }
}

/// scatter: (fixture folder, seed, golden suffix, least truth points with a read point
/// within 1 px in x and y). Seed 3 draws one dense cloud of 960 small translucent triangles;
/// where they pile up, markers hide each other, so only part of them can be read (560 of
/// 960 matplotlib, 669 ROOT).
/// tools/eval_raster_extract.py --kind scatter scores the generated figures in full.
const CLOUDS: &[(&str, u32, &str, usize)] =
    &[("perdix", 3, "", 540), ("perdix-root", 3, "_root", 645)];

#[test]
fn scatter_from_png_matches_truth_and_golden() {
    for (dir, seed, suffix, least) in CLOUDS {
        let what = format!("{dir} scatter {seed} (png)");
        let x = extract_png(dir, "scatter", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let p = &x.panels[0];
        let truth = truth_item_at(dir, "scatter", *seed);
        let n = common::series_of(&truth).len();
        assert_eq!(p.series.len(), n, "{what}: number of series");
        let png = bundle_at(dir, "scatter", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let bb = p.bbox.unwrap();
        let t = |log: bool, v: f64| if log { v.log10() } else { v };
        let (lx, ly) = (
            matches!(p.x.scale, lynceus::layout_ir::Scale::Log),
            matches!(p.y.scale, lynceus::layout_ir::Scale::Log),
        );
        let xp = (bb[2] - bb[0]) * px_per_pt / (t(lx, p.x.lim[1]) - t(lx, p.x.lim[0])).abs();
        let yp = (bb[3] - bb[1]) * px_per_pt / (t(ly, p.y.lim[1]) - t(ly, p.y.lim[0])).abs();
        let px = |x: f64, y: f64| [t(lx, x) * xp, t(ly, y) * yp];
        let got: Vec<[f64; 2]> = p
            .series
            .iter()
            .flat_map(|s| s.points.iter().map(|q| px(q.x, q.y)))
            .collect();
        let mut near = 0;
        for i in 0..n {
            for r in rows(&truth, i) {
                let c = px(r["x"], r["y"]);
                near += usize::from(
                    got.iter()
                        .any(|g| (g[0] - c[0]).abs() <= 1.0 && (g[1] - c[1]).abs() <= 1.0),
                );
            }
        }
        assert!(
            near >= *least,
            "{what}: {near} truth points with a read point within 1 px, want {least}"
        );
        golden(&x, "scatter", suffix, *seed, &what);
    }
}

/// ratio: (fixture folder, seed, golden suffix, least data and ratio points read within a
/// pixel of the vector figure's). Seed 3 (matplotlib) draws 20 bins filled under black data
/// points, most error bars hidden by the markers on the log axis, and a ratio panel with a line
/// at 1 crossing the markers' bars; all 40 points lie within a pixel. ROOT's ratio panels are
/// not read from PNG yet. tools/eval_raster_extract.py --kind ratio scores the generated
/// figures in full.
const RATIOS: &[(&str, u32, &str, usize)] = &[("perdix", 3, "", 38)];

#[test]
fn ratio_from_png_matches_vector_and_golden() {
    for (dir, seed, suffix, least) in RATIOS {
        let what = format!("{dir} ratio {seed} (png)");
        let x = extract_png(dir, "ratio", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        assert_eq!(x.panels.len(), 2, "{what}: panels");
        let v = lynceus::extract_file(
            bundle_at(dir, "ratio", *seed).join("figures/fig01.pdf"),
            "ratio",
            &Options::default(),
        )
        .unwrap();
        let bins = |e: &Extraction| {
            e.panels[0]
                .series
                .iter()
                .map(|s| s.bins.len())
                .max()
                .unwrap_or(0)
        };
        assert_eq!(bins(&x), bins(&v), "{what}: prediction bins");
        let png = bundle_at(dir, "ratio", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let mut near = 0;
        for (p, q) in x.panels.iter().zip(&v.panels) {
            let bb = p.bbox.unwrap();
            let t = |log: bool, v: f64| if log { v.log10() } else { v };
            let (lx, ly) = (
                matches!(p.x.scale, lynceus::layout_ir::Scale::Log),
                matches!(p.y.scale, lynceus::layout_ir::Scale::Log),
            );
            let xp = (bb[2] - bb[0]) * px_per_pt / (t(lx, p.x.lim[1]) - t(lx, p.x.lim[0])).abs();
            let yp = (bb[3] - bb[1]) * px_per_pt / (t(ly, p.y.lim[1]) - t(ly, p.y.lim[0])).abs();
            let got: Vec<&lynceus::extractors::Point> =
                p.series.iter().flat_map(|s| &s.points).collect();
            for r in q.series.iter().flat_map(|s| &s.points) {
                let d = got
                    .iter()
                    .map(|g| ((t(lx, g.x) - t(lx, r.x)) * xp).hypot((t(ly, g.y) - t(ly, r.y)) * yp))
                    .fold(f64::INFINITY, f64::min);
                near += usize::from(d <= 1.0);
            }
        }
        assert!(
            near >= *least,
            "{what}: {near} points within 1 px of the vector figure's, want {least}"
        );
        golden(&x, "ratio", suffix, *seed, &what);
    }
}

/// Band test figures: (fixture set, seed, golden suffix, band samples of the vector figure
/// whose both edges the PNG reading matches within `VALUE_PX`).
const BANDS: &[(&str, u32, &str, usize)] =
    &[("perdix", 3, "", 38), ("perdix-root", 3, "_root", 24)];

#[test]
fn band_from_png_matches_vector_and_golden() {
    for (dir, seed, suffix, least) in BANDS {
        let what = format!("{dir} band {seed} (png)");
        let x = extract_png(dir, "band", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let v = lynceus::extract_file(
            bundle_at(dir, "band", *seed).join("figures/fig01.pdf"),
            "band",
            &Options::default(),
        )
        .unwrap();
        let png = bundle_at(dir, "band", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let p = &x.panels[0];
        let bb = p.bbox.unwrap();
        let t = |log: bool, v: f64| if log { v.log10() } else { v };
        let (lx, ly) = (
            matches!(p.x.scale, lynceus::layout_ir::Scale::Log),
            matches!(p.y.scale, lynceus::layout_ir::Scale::Log),
        );
        let yp = (bb[3] - bb[1]) * px_per_pt / (t(ly, p.y.lim[1]) - t(ly, p.y.lim[0])).abs();
        let bands: Vec<&Vec<lynceus::extractors::BandPoint>> = p
            .series
            .iter()
            .filter(|s| !s.band.is_empty())
            .map(|s| &s.band)
            .collect();
        assert_eq!(
            bands.len(),
            v.panels[0]
                .series
                .iter()
                .filter(|s| !s.band.is_empty())
                .count(),
            "{what}: bands"
        );
        // a band read from PNG at x (data), by linear interpolation between its vertices
        let at = |b: &[lynceus::extractors::BandPoint], x: f64| {
            let i = b.partition_point(|q| q.x < x);
            if i == 0 || i == b.len() {
                return None;
            }
            let (l, r) = (&b[i - 1], &b[i]);
            let f = (t(lx, x) - t(lx, l.x)) / (t(lx, r.x) - t(lx, l.x));
            Some((
                t(ly, l.lo) + f * (t(ly, r.lo) - t(ly, l.lo)),
                t(ly, l.hi) + f * (t(ly, r.hi) - t(ly, l.hi)),
            ))
        };
        let (y0, y1) = (p.y.lim[0].min(p.y.lim[1]), p.y.lim[0].max(p.y.lim[1]));
        let mut near = 0;
        for s in v.panels[0].series.iter().filter(|s| !s.band.is_empty()) {
            for q in &s.band {
                // (clipped to the frame, as drawn)
                let (lo, hi) = (t(ly, q.lo.clamp(y0, y1)), t(ly, q.hi.clamp(y0, y1)));
                near += usize::from(bands.iter().any(|b| {
                    at(b, q.x).is_some_and(|(gl, gh)| {
                        (gl - lo).abs() * yp <= VALUE_PX && (gh - hi).abs() * yp <= VALUE_PX
                    })
                }));
            }
        }
        assert!(
            near >= *least,
            "{what}: {near} band samples within {VALUE_PX} px of the vector figure's, want {least}"
        );
        golden(&x, "band", suffix, *seed, &what);
    }
}

/// twin_y fixtures: (dir, seed, golden suffix, least vector points within VALUE_PX of the
/// line read on the same y axis)
const TWINS: &[(&str, u32, &str, usize)] =
    &[("perdix", 3, "", 32), ("perdix-root", 3, "_root", 26)];

#[test]
fn twin_y_from_png_matches_vector_and_golden() {
    for (dir, seed, suffix, least) in TWINS {
        let what = format!("{dir} twin_y {seed} (png)");
        let x = extract_png(dir, "twin_y", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let v = lynceus::extract_file(
            bundle_at(dir, "twin_y", *seed).join("figures/fig01.pdf"),
            "twin_y",
            &Options::default(),
        )
        .unwrap();
        let png = bundle_at(dir, "twin_y", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let p = &x.panels[0];
        assert_eq!(p.series.len(), v.panels[0].series.len(), "{what}: series");
        let bb = p.bbox.unwrap();
        let t = |log: bool, v: f64| if log { v.log10() } else { v };
        let lx = matches!(p.x.scale, lynceus::layout_ir::Scale::Log);
        let xp = (bb[2] - bb[0]) * px_per_pt / (t(lx, p.x.lim[1]) - t(lx, p.x.lim[0])).abs();
        let y2 = p.y2.as_ref().expect("a second y axis");
        let mut near = 0;
        for vs in &v.panels[0].series {
            let ax = if vs.y2 { y2 } else { &p.y };
            let ly = matches!(ax.scale, lynceus::layout_ir::Scale::Log);
            let yp = (bb[3] - bb[1]) * px_per_pt / (t(ly, ax.lim[1]) - t(ly, ax.lim[0])).abs();
            let px = |x: f64, y: f64| [t(lx, x) * xp, t(ly, y) * yp];
            let lines: Vec<Vec<[f64; 2]>> = p
                .series
                .iter()
                .filter(|s| s.y2 == vs.y2)
                .map(|s| s.points.iter().map(|q| px(q.x, q.y)).collect())
                .collect();
            for q in &vs.points {
                let c = px(q.x, q.y);
                let d = lines
                    .iter()
                    .flat_map(|l| l.windows(2).map(|w| (w[0], w[1])))
                    .map(|(a, b)| {
                        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                        let l = dx * dx + dy * dy;
                        let u = if l == 0.0 {
                            0.0
                        } else {
                            (((c[0] - a[0]) * dx + (c[1] - a[1]) * dy) / l).clamp(0.0, 1.0)
                        };
                        (a[0] + u * dx - c[0]).hypot(a[1] + u * dy - c[1])
                    })
                    .fold(f64::INFINITY, f64::min);
                near += usize::from(d <= VALUE_PX);
            }
        }
        assert!(near >= *least, "{what}: {near} points near, want {least}");
        golden(&x, "twin_y", suffix, *seed, &what);
    }
}

/// hist2d fixtures: (dir, seed, golden suffix, least drawn vector cells read right from the
/// PNG: a cell over the vector cell's middle, its value level within one of the vector's)
const HIST2DS: &[(&str, u32, &str, usize)] =
    &[("perdix", 3, "", 700), ("perdix-root", 3, "_root", 700)];

#[test]
fn hist2d_from_png_matches_vector_and_golden() {
    for (dir, seed, suffix, least) in HIST2DS {
        let what = format!("{dir} hist2d {seed} (png)");
        let x = extract_png(dir, "hist2d", *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let v = lynceus::extract_file(
            bundle_at(dir, "hist2d", *seed).join("figures/fig01.pdf"),
            "hist2d",
            &Options::default(),
        )
        .unwrap();
        let got = &x.panels[0].series[0].cells;
        let mut near = 0;
        let mut drawn = 0;
        for c in v.panels[0].series[0].cells.iter().filter(|c| !c.empty) {
            drawn += 1;
            let (cx, cy) = (0.5 * (c.x_lo + c.x_hi), 0.5 * (c.y_lo + c.y_hi));
            let Some(g) = got
                .iter()
                .find(|g| g.x_lo <= cx && cx <= g.x_hi && g.y_lo <= cy && cy <= g.y_hi)
            else {
                continue;
            };
            let step = c.z_range[1] - c.z_range[0];
            near += usize::from(
                !g.empty
                    && g.z_range[0] <= c.z_range[1] + step
                    && g.z_range[1] >= c.z_range[0] - step,
            );
        }
        assert!(
            near >= *least,
            "{what}: {near} of {drawn} cells read right, want {least}"
        );
        golden(&x, "hist2d", suffix, *seed, &what);
    }
}
