//! Extraction checks against the committed Perdix fixtures (test figures with known data):
//! every series of the truth table must come back under its legend label, point by point.

use std::path::{Path, PathBuf};

use lynceus::{Extraction, Options};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle(kind: &str) -> PathBuf {
    root().join(format!("tests/fixtures/perdix/plot_{kind}_000003"))
}

fn extract(kind: &str) -> Extraction {
    lynceus::extract_file(
        bundle(kind).join("figures/fig01.pdf"),
        kind,
        &Options::default(),
    )
    .unwrap()
}

/// Truth table: header and rows of numbers (NaN for empty cells).
fn table(kind: &str) -> (Vec<String>, Vec<Vec<f64>>) {
    let text = std::fs::read_to_string(bundle(kind).join("data/fig01.csv")).unwrap();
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

#[test]
fn line_matches_truth() {
    let x = extract("line");
    let (head, rows) = table("line");
    assert_eq!(x.panels.len(), 1);
    let p = &x.panels[0];
    let names: Vec<&String> = head
        .iter()
        .filter(|h| *h != "x" && !h.contains(':'))
        .collect();
    assert_eq!(p.series.len(), names.len(), "one series per truth column");
    for (col, name) in head.iter().enumerate().filter(|(_, h)| names.contains(h)) {
        let s = p
            .series
            .iter()
            .find(|s| s.label.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no series labelled {name:?}"));
        let want: Vec<[f64; 2]> = rows
            .iter()
            .filter(|r| r[col].is_finite())
            .map(|r| [r[0], r[col]])
            .collect();
        assert_eq!(s.points.len(), want.len(), "{name}: point count");
        for (pt, w) in s.points.iter().zip(&want) {
            assert!(
                rel(pt.x, w[0], &p.x) < 1e-4,
                "{name}: x {} vs {}",
                pt.x,
                w[0]
            );
            assert!(
                rel(pt.y, w[1], &p.y) < 1e-4,
                "{name}: y {} vs {}",
                pt.y,
                w[1]
            );
        }
    }
}

#[test]
fn line_matches_golden() {
    let got = extract("line").to_text();
    let path = root().join("tests/golden/extract_line_000003.txt");
    if std::env::var_os("LYNCEUS_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &got).unwrap();
    }
    let want =
        std::fs::read_to_string(&path).expect("golden missing: run with LYNCEUS_UPDATE_GOLDEN=1");
    assert_eq!(
        got, want,
        "extraction text changed; rerun with LYNCEUS_UPDATE_GOLDEN=1 if intended"
    );
}

#[test]
fn unknown_kind_is_an_error() {
    let e = lynceus::extract_file(
        bundle("line").join("figures/fig01.pdf"),
        "nope",
        &Options::default(),
    )
    .unwrap_err();
    assert_eq!(e.code(), "unknown_kind");
}
