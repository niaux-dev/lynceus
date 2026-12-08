//! Extraction checks against the committed Perdix fixtures (test figures with known data):
//! every series of the truth table must come back under its legend label, point by point.
//! Each check runs on the figure drawn by matplotlib and on the same figure drawn by ROOT.

use std::path::{Path, PathBuf};

use lynceus::{Extraction, Options};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Kinds whose extractors are verified on ROOT-drawn figures too (all, eventually).
const ROOT_KINDS: &[&str] = &["line", "markers", "hist1d", "scatter", "hist_stacked"];

/// Renderers of the committed test figures for a kind: fixture folder and golden-file suffix.
fn styles(kind: &str) -> Vec<(&'static str, &'static str)> {
    let mut s = vec![("perdix", "")];
    if ROOT_KINDS.contains(&kind) {
        s.push(("perdix-root", "_root"));
    }
    s
}

fn bundle_in(dir: &str, kind: &str) -> PathBuf {
    root().join(format!("tests/fixtures/{dir}/plot_{kind}_000003"))
}

fn extract_in(dir: &str, kind: &str) -> Extraction {
    lynceus::extract_file(
        bundle_in(dir, kind).join("figures/fig01.pdf"),
        kind,
        &Options::default(),
    )
    .unwrap()
}

/// Truth table: header and rows of numbers (NaN for empty cells).
fn table(dir: &str, kind: &str) -> (Vec<String>, Vec<Vec<f64>>) {
    let text = std::fs::read_to_string(bundle_in(dir, kind).join("data/fig01.csv")).unwrap();
    let mut lines = text.lines();
    let head: Vec<String> = lines.next().unwrap().split(',').map(String::from).collect();
    let rows = lines
        .map(|l| {
            l.split(',')
                .map(|v| v.parse().unwrap_or(f64::NAN))
                .collect()
        })
        .collect();
    (head, rows)
}

/// |got - want| relative to the span of the axis limits (in log10 for log axes).
fn rel(got: f64, want: f64, a: &lynceus::extractors::AxisInfo) -> f64 {
    let t = |v: f64| match a.scale {
        lynceus::layout_ir::Scale::Log => v.log10(),
        lynceus::layout_ir::Scale::Linear => v,
    };
    (t(got) - t(want)).abs() / (t(a.lim[1]) - t(a.lim[0])).abs()
}

/// Every truth series comes back under its legend label, point by point, with error bars.
fn check_truth(kind: &str) {
    for (dir, _) in styles(kind) {
        check_truth_in(dir, kind);
    }
}

fn check_truth_in(dir: &str, kind: &str) {
    let x = extract_in(dir, kind);
    let (head, rows) = table(dir, kind);
    assert_eq!(x.panels.len(), 1);
    let p = &x.panels[0];
    let col = |h: &str| head.iter().position(|c| c == h);
    let names: Vec<&String> = head
        .iter()
        .filter(|h| *h != "x" && *h != "xerr" && !h.contains(':'))
        .collect();
    assert_eq!(
        p.series.len(),
        names.len(),
        "{kind}: one series per truth column"
    );
    for name in names {
        let c = col(name).unwrap();
        let s = p
            .series
            .iter()
            .find(|s| s.label.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{kind}: no series labelled {name:?}"));
        let rows: Vec<&Vec<f64>> = rows.iter().filter(|r| r[c].is_finite()).collect();
        assert_eq!(s.points.len(), rows.len(), "{kind} {name}: point count");
        for (pt, r) in s.points.iter().zip(&rows) {
            assert!(
                rel(pt.x, r[0], &p.x) < 1e-4,
                "{name}: x {} vs {}",
                pt.x,
                r[0]
            );
            assert!(
                rel(pt.y, r[c], &p.y) < 1e-4,
                "{name}: y {} vs {}",
                pt.y,
                r[c]
            );
            if let Some(ce) = col(&format!("{name}:yerr")) {
                let [lo, hi] = pt.yerr.unwrap_or_else(|| panic!("{name}: no y error bar"));
                assert!(
                    rel(pt.y - lo, r[c] - r[ce], &p.y) < 1e-4,
                    "{name}: yerr low"
                );
                assert!(
                    rel(pt.y + hi, r[c] + r[ce], &p.y) < 1e-4,
                    "{name}: yerr high"
                );
            }
            if let Some(ce) = col("xerr") {
                let [lo, hi] = pt.xerr.unwrap_or_else(|| panic!("{name}: no x error bar"));
                assert!(
                    rel(pt.x - lo, r[0] - r[ce], &p.x) < 1e-4,
                    "{name}: xerr low"
                );
                assert!(
                    rel(pt.x + hi, r[0] + r[ce], &p.x) < 1e-4,
                    "{name}: xerr high"
                );
            }
        }
    }
}

fn check_golden(kind: &str) {
    for (dir, suffix) in styles(kind) {
        check_golden_in(dir, suffix, kind);
    }
}

fn check_golden_in(dir: &str, suffix: &str, kind: &str) {
    let got = extract_in(dir, kind).to_text();
    let path = root().join(format!("tests/golden/extract_{kind}{suffix}_000003.txt"));
    if std::env::var_os("LYNCEUS_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &got).unwrap();
    }
    let want =
        std::fs::read_to_string(&path).expect("golden missing: run with LYNCEUS_UPDATE_GOLDEN=1");
    assert_eq!(
        got, want,
        "{kind}: extraction text changed; rerun with LYNCEUS_UPDATE_GOLDEN=1 if intended"
    );
}

#[test]
fn line_matches_truth() {
    check_truth("line");
}

#[test]
fn line_matches_golden() {
    check_golden("line");
}

#[test]
fn markers_match_truth() {
    check_truth("markers");
}

#[test]
fn markers_match_golden() {
    check_golden("markers");
}

#[test]
fn hist1d_matches_truth() {
    for (dir, _) in styles("hist1d") {
        hist1d_matches_truth_in(dir);
    }
}

fn hist1d_matches_truth_in(dir: &str) {
    let x = extract_in(dir, "hist1d");
    assert_eq!(x.extractor, "hist1d/stairs");
    let truth: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(bundle_in(dir, "hist1d").join("data/fig01.json")).unwrap(),
    )
    .unwrap();
    let edges: Vec<f64> = serde_json::from_value(truth["edges"].clone()).unwrap();
    let counts: Vec<f64> = serde_json::from_value(truth["counts"].clone()).unwrap();
    let p = &x.panels[0];
    assert_eq!(p.series.len(), 1);
    let bins = &p.series[0].bins;
    assert_eq!(bins.len(), counts.len(), "bin count");
    for (i, b) in bins.iter().enumerate() {
        assert!(rel(b.lo, edges[i], &p.x) < 1e-4, "bin {i} low edge");
        assert!(rel(b.hi, edges[i + 1], &p.x) < 1e-4, "bin {i} high edge");
        assert_eq!(b.value.round(), counts[i], "bin {i} content {}", b.value);
    }
}

#[test]
fn hist1d_matches_golden() {
    check_golden("hist1d");
}

/// Truth JSON of a bundle.
fn truth_json(dir: &str, kind: &str) -> serde_json::Value {
    serde_json::from_str(
        &std::fs::read_to_string(bundle_in(dir, kind).join("data/fig01.json")).unwrap(),
    )
    .unwrap()
}

#[test]
fn scatter_matches_truth() {
    for (dir, _) in styles("scatter") {
        let x = extract_in(dir, "scatter");
        assert_eq!(x.extractor, "scatter/markers");
        let truth = truth_json(dir, "scatter");
        let p = &x.panels[0];
        let groups = truth.as_object().unwrap();
        assert_eq!(
            p.series.len() * 2,
            groups.len(),
            "{dir}: one series per group"
        );
        for s in &p.series {
            let name = s.label.as_deref().expect("labelled from the legend");
            let xs: Vec<f64> = serde_json::from_value(truth[format!("{name}:x")].clone()).unwrap();
            let ys: Vec<f64> = serde_json::from_value(truth[format!("{name}:y")].clone()).unwrap();
            assert_eq!(s.points.len(), xs.len(), "{dir} {name}: point count");
            // the points have no order: every truth point has its own extracted point nearby
            let mut free = vec![true; s.points.len()];
            for (tx, ty) in xs.iter().zip(&ys) {
                let i = s
                    .points
                    .iter()
                    .enumerate()
                    .filter(|(i, q)| {
                        free[*i] && rel(q.x, *tx, &p.x) < 1e-4 && rel(q.y, *ty, &p.y) < 1e-4
                    })
                    .map(|(i, _)| i)
                    .next()
                    .unwrap_or_else(|| panic!("{dir} {name}: no point at ({tx}, {ty})"));
                free[i] = false;
            }
        }
    }
}

#[test]
fn scatter_matches_golden() {
    check_golden("scatter");
}

#[test]
fn hist_stacked_matches_truth() {
    for (dir, _) in styles("hist_stacked") {
        let x = extract_in(dir, "hist_stacked");
        assert_eq!(x.extractor, "hist_stacked/stairs");
        let truth = truth_json(dir, "hist_stacked");
        let edges: Vec<f64> = serde_json::from_value(truth["edges"].clone()).unwrap();
        let comps = truth["components"].as_object().unwrap();
        let p = &x.panels[0];
        // bottom of the stack first, each component with its own counts
        let labels: Vec<&str> = p
            .series
            .iter()
            .map(|s| s.label.as_deref().unwrap())
            .collect();
        let names: Vec<&str> = comps.keys().map(String::as_str).collect();
        let mut sorted_names = names.clone();
        sorted_names.sort_unstable();
        let mut sorted_labels = labels.clone();
        sorted_labels.sort_unstable();
        assert_eq!(sorted_labels, sorted_names, "{dir}: components");
        let mut order: Vec<usize> = comps
            .keys()
            .map(|n| labels.iter().position(|l| l == n).unwrap())
            .collect();
        let stack_order = order.clone();
        order.sort_unstable();
        assert_eq!(order, stack_order, "{dir}: stacking order");
        for s in &p.series {
            let name = s.label.as_deref().unwrap();
            let counts: Vec<f64> = serde_json::from_value(comps[name].clone()).unwrap();
            assert_eq!(s.bins.len(), counts.len(), "{dir} {name}: bin count");
            for (i, b) in s.bins.iter().enumerate() {
                assert!(
                    rel(b.lo, edges[i], &p.x) < 1e-4,
                    "{dir} {name}: bin {i} edge"
                );
                assert_eq!(
                    b.value.round(),
                    counts[i],
                    "{dir} {name}: bin {i} {}",
                    b.value
                );
            }
        }
    }
}

#[test]
fn hist_stacked_matches_golden() {
    check_golden("hist_stacked");
}

#[test]
fn unknown_kind_is_an_error() {
    let e = lynceus::extract_file(
        bundle_in("perdix", "line").join("figures/fig01.pdf"),
        "nope",
        &Options::default(),
    )
    .unwrap_err();
    assert_eq!(e.code(), "unknown_kind");
}
