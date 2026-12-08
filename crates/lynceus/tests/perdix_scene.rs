//! Scene checks against the committed Perdix fixtures (tests/fixtures/perdix): every series
//! that Perdix drew must show up as primitives with the colour Perdix recorded, and every
//! legend and axis label as glyphs.

use std::path::{Path, PathBuf};

use lynceus::{Options, Primitive, Scene};
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle(kind: &str) -> PathBuf {
    root().join(format!("tests/fixtures/perdix/plot_{kind}_000003"))
}

fn load(kind: &str) -> (Scene, Value, Value) {
    let b = bundle(kind);
    let scene = lynceus::scene_file(b.join("figures/fig01.pdf"), &Options::default()).unwrap();
    let truth: Value =
        serde_json::from_str(&std::fs::read_to_string(b.join("truth.json")).unwrap()).unwrap();
    let spec: Value =
        serde_json::from_str(&std::fs::read_to_string(b.join("specs/fig01.json")).unwrap())
            .unwrap();
    (scene, truth, spec)
}

/// Number of data rows in a Perdix CSV.
fn csv_rows(kind: &str) -> usize {
    std::fs::read_to_string(bundle(kind).join("data/fig01.csv"))
        .unwrap()
        .lines()
        .count()
        - 1
}

fn series(truth: &Value) -> Vec<(String, String)> {
    truth["figure"]["style_choices"]["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap().to_string(),
                s["color"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn vertices(segs: &[lynceus::ir::Seg]) -> usize {
    segs.iter()
        .filter(|s| matches!(s, lynceus::ir::Seg::M(_) | lynceus::ir::Seg::L(_)))
        .count()
}

/// Stroked paths of colour `color`, as vertex counts.
fn strokes(scene: &Scene, color: &str) -> Vec<usize> {
    scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Path {
                segs,
                stroke: Some(s),
                fill: None,
                ..
            } if s.paint.color == color => Some(vertices(segs)),
            _ => None,
        })
        .collect()
}

/// Small filled paths (markers) of colour `color`.
fn markers(scene: &Scene, color: &str) -> usize {
    scene
        .primitives
        .iter()
        .filter(|p| match p {
            // closed shapes only: error-bar caps are zero-area two-point paths
            Primitive::Path {
                fill: Some(f),
                bbox,
                segs,
                ..
            } => {
                f.color == color
                    && bbox[2] - bbox[0] < 10.0
                    && bbox[3] - bbox[1] < 10.0
                    && segs.iter().any(|s| matches!(s, lynceus::ir::Seg::Z))
            }
            _ => false,
        })
        .count()
}

fn assert_labels(scene: &Scene, spec: &Value, names: &[String]) {
    let text = scene.text();
    for axis in ["x", "y"] {
        let label = spec[axis]["label"].as_str().unwrap();
        assert!(text.contains(label), "axis label {label:?} not in {text:?}");
    }
    for n in names {
        assert!(
            text.contains(n.as_str()),
            "legend name {n:?} not in {text:?}"
        );
    }
}

#[test]
fn every_fixture_reads() {
    for kind in ["line", "markers", "hist1d", "scatter"] {
        let (scene, _, _) = load(kind);
        assert_eq!(scene.schema, "lynceus/scene/1");
        assert_eq!(scene.source.format, "pdf");
        assert!(scene.source.sha256.starts_with("sha256:"));
        assert!(scene.size[0] > 100.0 && scene.size[1] > 100.0);
        // matplotlib clips the data to the axes: the first clip is the axes rectangle.
        assert!(
            scene.clips.first().is_some_and(|c| c.is_rect),
            "{kind}: no axes clip"
        );
    }
}

#[test]
fn line_series_are_polylines() {
    let (scene, truth, spec) = load("line");
    let n = csv_rows("line");
    let ser = series(&truth);
    for (name, color) in &ser {
        let s = strokes(&scene, color);
        assert_eq!(
            s.iter().filter(|v| **v == n).count(),
            1,
            "{name}: one {n}-point line, got {s:?}"
        );
    }
    assert_labels(
        &scene,
        &spec,
        &ser.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
    );
}

#[test]
fn markers_are_all_there() {
    let (scene, truth, spec) = load("markers");
    let n = csv_rows("markers");
    let ser = series(&truth);
    for (name, color) in &ser {
        let m = markers(&scene, color);
        assert!(
            m == n || m == n + 1,
            "{name}: {m} markers for {n} points (+1 in the legend)"
        );
    }
    assert_labels(
        &scene,
        &spec,
        &ser.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
    );
}

#[test]
fn scatter_points_are_all_there() {
    let (scene, truth, spec) = load("scatter");
    let data: Value = serde_json::from_str(
        &std::fs::read_to_string(bundle("scatter").join("data/fig01.json")).unwrap(),
    )
    .unwrap();
    let ser = series(&truth);
    for (name, color) in &ser {
        let n = data[format!("{name}:x")].as_array().unwrap().len();
        let m = markers(&scene, color);
        assert!(m == n || m == n + 1, "{name}: {m} markers for {n} points");
    }
    assert_labels(
        &scene,
        &spec,
        &ser.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
    );
}

#[test]
fn hist1d_step_is_one_stairs_path() {
    let (scene, truth, spec) = load("hist1d");
    let ch = &truth["figure"]["style_choices"];
    assert_eq!(ch["mode"], "step", "fixture is the step mode");
    let data: Value = serde_json::from_str(
        &std::fs::read_to_string(bundle("hist1d").join("data/fig01.json")).unwrap(),
    )
    .unwrap();
    let nbins = data["counts"].as_array().unwrap().len();
    let s = strokes(&scene, ch["color"].as_str().unwrap());
    assert!(
        s.iter().any(|v| (2 * nbins..=2 * nbins + 2).contains(v)),
        "no stairs path for {nbins} bins in {s:?}"
    );
    assert_labels(
        &scene,
        &spec,
        &[spec["series"][0]["name"].as_str().unwrap().to_string()],
    );
}

#[test]
fn scene_is_deterministic_and_matches_golden() {
    let golden = root().join("tests/golden/scene_line_000003.txt");
    let (s1, s2) = (load("line").0, load("line").0);
    assert_eq!(s1.to_json(), s2.to_json(), "two reads differ");
    let a = s1.to_text();
    if std::env::var_os("LYNCEUS_UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &a).unwrap();
    }
    let want =
        std::fs::read_to_string(&golden).expect("golden missing: run with LYNCEUS_UPDATE_GOLDEN=1");
    assert!(
        a == want,
        "scene differs from {}; if intended, rerun with LYNCEUS_UPDATE_GOLDEN=1",
        golden.display()
    );
}

#[test]
fn errors_have_codes() {
    let e = lynceus::scene(b"not a pdf", &Options::default()).unwrap_err();
    assert_eq!(e.code(), "unsupported_format");
    let pdf = std::fs::read(bundle("line").join("figures/fig01.pdf")).unwrap();
    let e = lynceus::scene(&pdf, &Options { page: 3 }).unwrap_err();
    assert_eq!(e.code(), "page_out_of_range");
}
