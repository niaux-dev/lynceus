//! Extractions as Mneme items: stage `extracted`, the method, the source document and a valid
//! record; the same drawing gives the same id. Uses the committed test figures (Perdix fixtures).

use std::path::{Path, PathBuf};

use lynceus::{Confidentiality, ItemOptions, Options};

fn pdf(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../tests/fixtures/perdix/plot_{kind}_000003/figures/fig01.pdf"
    ))
}

fn opts() -> ItemOptions {
    ItemOptions {
        confidentiality: Confidentiality::parse("open").unwrap(),
        at: Some("2026-12-08T00:00:00Z".into()),
        title: None,
    }
}

fn item(kind: &str) -> lynceus::mneme::Item {
    lynceus::extract_item_file(pdf(kind), kind, &Options::default(), &opts()).unwrap()
}

#[test]
fn items_verify_and_carry_the_method() {
    for (kind, mark) in [("line", "line"), ("markers", "markers"), ("hist1d", "hist")] {
        let it = item(kind);
        it.verify().unwrap();
        let core = &it.record["core"];
        assert_eq!(core["stage"], "extracted", "{kind}");
        assert_eq!(core["method"]["name"], "direct", "{kind}");
        assert!(
            core["method"]["detail"]
                .as_str()
                .unwrap()
                .starts_with("lynceus extractor ")
        );
        assert_eq!(core["producer"]["tool"], "lynceus");
        let src = &core["sources"][0];
        assert_eq!(src["format"], "pdf");
        assert!(src["sha256"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(it.record["labels"]["confidentiality"]["level"], "open");
        let series = it.description["series"].as_array().unwrap();
        assert!(!series.is_empty());
        assert!(series.iter().all(|s| s["mark"] == mark), "{kind}");
    }
}

#[test]
fn same_drawing_same_id() {
    assert_eq!(item("markers").id(), item("markers").id());
    assert_ne!(item("markers").id(), item("line").id());
}

#[test]
fn restricted_needs_groups() {
    assert!(Confidentiality::parse("restricted").is_err());
    let c = Confidentiality::parse("restricted:atlas-tracking").unwrap();
    let o = ItemOptions {
        confidentiality: c,
        ..opts()
    };
    let it = lynceus::extract_item_file(pdf("line"), "line", &Options::default(), &o).unwrap();
    assert_eq!(
        it.record["labels"]["confidentiality"]["groups"][0],
        "atlas-tracking"
    );
}

/// Page position of value `v` on an axis placed by the locator (`along`, `scale`, `edges`)
/// in a frame `bbox`.
fn page_pos(axis: &serde_json::Value, bbox: &[f64], v: f64) -> f64 {
    let (lo, hi) = if axis["along"] == "x" {
        (bbox[0], bbox[2])
    } else {
        (bbox[1], bbox[3])
    };
    let e: Vec<f64> = axis["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect();
    let t = |x: f64| if axis["scale"] == "log" { x.log10() } else { x };
    lo + (hi - lo) * (t(v) - t(e[0])) / (t(e[1]) - t(e[0]))
}

#[test]
fn locator_places_each_panel_on_the_page() {
    for kind in [
        "line",
        "markers",
        "hist1d",
        "bar",
        "twin_y",
        "multipanel",
        "matrix",
        "ratio",
    ] {
        let it = item(kind);
        let loc = &it.record["core"]["sources"][0]["locator"];
        assert_eq!(loc["page"], 0, "{kind}");
        let size: Vec<f64> = serde_json::from_value(loc["page_size"].clone()).unwrap();
        let frames = loc["frames"].as_array().unwrap();
        let panels = it.description["panels"].as_array().unwrap();
        assert_eq!(frames.len(), panels.len(), "{kind}: one frame per panel");
        for (i, f) in frames.iter().enumerate() {
            assert_eq!(f["panel"], i, "{kind}");
            let b: Vec<f64> = serde_json::from_value(f["bbox"].clone()).unwrap();
            assert!(
                b[0] >= 0.0 && b[1] >= 0.0 && b[2] <= size[0] && b[3] <= size[1],
                "{kind}"
            );
            assert!(b[0] < b[2] && b[1] < b[3], "{kind}");
            assert_ne!(f["x"]["along"], f["y"]["along"], "{kind}: x and y cross");
            if panels[i].get("y2").is_some() {
                assert_eq!(
                    f["y2"]["along"], f["y"]["along"],
                    "{kind}: y2 parallel to y"
                );
            }
        }
    }
    // a pie has no axes, hence no frame
    let pie = item("pie");
    let loc = &pie.record["core"]["sources"][0]["locator"];
    assert_eq!(loc["frames"].as_array().unwrap().len(), 0);
}

#[test]
fn line_points_land_inside_their_frame() {
    // the extracted points, placed back on the page through the locator, lie in the frame
    // (the test line stays inside its axes)
    let it = item("line");
    let f = &it.record["core"]["sources"][0]["locator"]["frames"][0];
    let b: Vec<f64> = serde_json::from_value(f["bbox"].clone()).unwrap();
    let col = |n: &str| {
        it.data
            .columns
            .iter()
            .find(|c| c.name == n)
            .map(|c| match &c.data {
                lynceus::mneme::ColumnData::Float64(v) => v.clone(),
                _ => panic!("{n} is not float"),
            })
            .unwrap()
    };
    let (xs, ys) = (col("x"), col("y"));
    assert!(!xs.is_empty());
    for (x, y) in xs.iter().zip(&ys) {
        let (px, py) = (
            page_pos(&f["x"], &b, x.unwrap()),
            page_pos(&f["y"], &b, y.unwrap()),
        );
        assert!(
            px >= b[0] - 0.01 && px <= b[2] + 0.01,
            "x {px} outside {b:?}"
        );
        assert!(
            py >= b[1] - 0.01 && py <= b[3] + 0.01,
            "y {py} outside {b:?}"
        );
    }
}
