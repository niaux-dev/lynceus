//! Data from raster input (PNG) against the committed Perdix fixtures: hist1d drawn as stairs
//! (step or filled), matplotlib and ROOT, read from the PNG the plotting library wrote. The
//! extraction must have the truth's bins, every value within a pixel and a half of the truth
//! (data units at the figure's resolution), every bin a reading uncertainty, and the content
//! id of its golden Mneme item (tests/golden/raster/extract_hist1d[_root]_<seed>.mneme.*).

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

/// A value is right within this many pixels of the truth.
const VALUE_PX: f64 = 1.5;

fn extract_png(dir: &str, seed: u32) -> Extraction {
    lynceus::extract_file(
        bundle_at(dir, "hist1d", seed).join("figures/fig01.png"),
        "hist1d",
        &Options::default(),
    )
    .unwrap()
}

#[test]
fn hist1d_from_png_matches_truth_and_golden() {
    for (dir, seed, suffix) in CASES {
        let what = format!("{dir} hist1d {seed} (png)");
        let x = extract_png(dir, *seed);
        assert_eq!(x.source.format, "png", "{what}");
        let p = &x.panels[0];
        let bins = &p.series[0].bins;
        let truth = truth_item_at(dir, "hist1d", *seed);
        let want = rows(&truth, 0);
        assert_eq!(bins.len(), want.len(), "{what}: number of bins");
        // pixels per data unit of y, from the frame height in points and the png resolution
        let png = bundle_at(dir, "hist1d", *seed).join("figures/fig01.png");
        let w_px = {
            let b = std::fs::read(&png).unwrap();
            u32::from_be_bytes([b[16], b[17], b[18], b[19]]) as f64
        };
        let px_per_pt = w_px / x.page_size[0];
        let bb = p.bbox.unwrap();
        let log = matches!(p.y.scale, lynceus::layout_ir::Scale::Log);
        let t = |v: f64| if log { v.log10() } else { v };
        let px = (bb[3] - bb[1]) * px_per_pt / (t(p.y.lim[1]) - t(p.y.lim[0])).abs();
        for (b, r) in bins.iter().zip(&want) {
            let y = r["y"];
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
        let stem = format!("extract_hist1d{suffix}_{seed:06}");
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
