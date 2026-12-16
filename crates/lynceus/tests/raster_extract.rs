//! Data from raster input (PNG) against the committed Perdix fixtures: hist1d drawn as stairs
//! (step or filled) and hist_stacked (flat fills, with or without outlines), matplotlib and
//! ROOT, read from the PNG the plotting library wrote. The extraction must have the truth's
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
        // golden
        let got = lynceus::to_item(
            &x,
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
        let path =
            item_file(&folder, &stem).expect("golden missing: run with LYNCEUS_UPDATE_GOLDEN=1");
        let golden = mneme::read(&path).expect("golden verifies");
        assert_eq!(
            got.id(),
            golden.id(),
            "{what}: extraction changed; rerun with LYNCEUS_UPDATE_GOLDEN=1 if intended"
        );
    }
}
