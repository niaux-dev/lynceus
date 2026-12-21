//! Layout checks against the committed Perdix fixtures: the axes' scale, limits and titles
//! and the legend entries must match what Perdix recorded for the figure, for the figures drawn
//! by matplotlib (`perdix`) and by ROOT (`perdix-root`).

use std::path::{Path, PathBuf};

use lynceus::layout_ir::{Scale, Side};
use lynceus::{Layout, Options};
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle(dir: &str, kind: &str) -> PathBuf {
    root().join(format!("tests/fixtures/{dir}/plot_{kind}_000003"))
}

fn json(p: PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn load(kind: &str) -> (Layout, Value, Value) {
    load_in("perdix", kind)
}

fn load_in(dir: &str, kind: &str) -> (Layout, Value, Value) {
    let b = bundle(dir, kind);
    let l = lynceus::layout_file(b.join("figures/fig01.pdf"), &Options::default()).unwrap();
    (
        l,
        json(b.join("truth.json")),
        json(b.join("specs/fig01.json")),
    )
}

/// Relative error of a limit, measured against the axis span (in log10 for log axes).
fn lim_err(got: [f64; 2], want: &Value, scale: Scale) -> f64 {
    let w = [want[0].as_f64().unwrap(), want[1].as_f64().unwrap()];
    let t = |v: f64| if scale == Scale::Log { v.log10() } else { v };
    let span = (t(w[1]) - t(w[0])).abs();
    ((t(got[0]) - t(w[0])).abs()).max((t(got[1]) - t(w[1])).abs()) / span
}

/// Title without script markup (ROOT draws "V_bias" with a real subscript: "V_{bias}").
fn plain(t: Option<&str>) -> Option<String> {
    t.map(|t| t.replace(['{', '}'], ""))
}

fn check_axes(kind: &str) {
    check_axes_in("perdix", kind, 1e-6);
}

fn check_axes_in(dir: &str, kind: &str, tol: f64) {
    let (l, _, spec) = load_in(dir, kind);
    assert_eq!(l.frames.len(), 1, "{kind}: one axes frame");
    let f = &l.frames[0];
    for (side, key) in [(Side::Bottom, "x"), (Side::Left, "y")] {
        let ax = f
            .axes
            .iter()
            .find(|a| a.side == side)
            .unwrap_or_else(|| panic!("{kind}: no {key} axis"));
        let want = &spec[key];
        let cal = ax
            .calibration
            .as_ref()
            .unwrap_or_else(|| panic!("{kind} {key}: not calibrated"));
        let scale = if want["scale"] == "log" {
            Scale::Log
        } else {
            Scale::Linear
        };
        assert_eq!(cal.scale, scale, "{kind} {key}: scale");
        assert!(
            cal.residual_pt < 0.01,
            "{kind} {key}: residual {}",
            cal.residual_pt
        );
        let err = lim_err(ax.lim.unwrap(), &want["lim"], scale);
        assert!(
            err < tol,
            "{kind} {key}: limits {:?} vs {}, error {err}",
            ax.lim,
            want["lim"]
        );
        assert_eq!(
            plain(ax.title.as_deref()),
            plain(want["label"].as_str()),
            "{kind} {key}: title"
        );
    }
}

#[test]
fn axes_match_truth() {
    for kind in ["line", "markers", "hist1d", "scatter"] {
        check_axes(kind);
    }
}

/// ROOT draws without clip paths, with ticks inside the frame (on all sides), and writes
/// coordinates with fewer digits.
#[test]
fn axes_match_truth_root() {
    for kind in ["line", "markers", "hist1d"] {
        check_axes_in("perdix-root", kind, 1e-5);
    }
}

#[test]
fn legend_names_root() {
    for kind in ["line", "markers", "hist1d"] {
        let (l, truth, spec) = load_in("perdix-root", kind);
        if truth["figure"]["style_choices"]["legend"] == false {
            assert!(l.legends.is_empty(), "{kind}: no legend drawn");
            continue;
        }
        let want: Vec<String> = match truth["figure"]["style_choices"]["series"].as_array() {
            Some(series) => series
                .iter()
                .map(|s| s["name"].as_str().unwrap().to_string())
                .collect(),
            None => vec![spec["series"][0]["name"].as_str().unwrap().to_string()],
        };
        assert_eq!(l.legends.len(), 1, "{kind}: one legend");
        let names: Vec<String> = l.legends[0]
            .entries
            .iter()
            .map(|e| e.label.clone())
            .collect();
        assert_eq!(names, want, "{kind}: legend labels");
    }
}

#[test]
fn legend_names_and_colours() {
    for kind in ["line", "markers", "scatter"] {
        let (l, truth, _) = load(kind);
        let series = truth["figure"]["style_choices"]["series"]
            .as_array()
            .unwrap();
        assert_eq!(l.legends.len(), 1, "{kind}: one legend");
        let entries = &l.legends[0].entries;
        let names: Vec<&str> = entries.iter().map(|e| e.label.as_str()).collect();
        let want: Vec<&str> = series.iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert_eq!(names, want, "{kind}: legend labels");
        for (e, s) in entries.iter().zip(series) {
            let c = s["color"].as_str();
            let got = if kind == "line" {
                e.style.stroke.as_deref()
            } else {
                e.style.fill.as_deref()
            };
            assert_eq!(got, c, "{kind} {}: handle colour", e.label);
        }
    }
    // hist1d (step mode) has a one-entry legend with a line handle
    let (l, truth, spec) = load("hist1d");
    let e = &l.legends[0].entries[0];
    assert_eq!(e.label, spec["series"][0]["name"].as_str().unwrap());
    assert_eq!(
        e.style.stroke.as_deref(),
        truth["figure"]["style_choices"]["color"].as_str()
    );
}

#[test]
fn layout_matches_golden() {
    let mut a = String::new();
    for kind in ["line", "markers", "hist1d", "scatter"] {
        a += &format!("# {kind}\n{}", load(kind).0.to_text());
    }
    let golden = root().join("tests/golden/layout_000003.txt");
    if std::env::var_os("LYNCEUS_UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &a).unwrap();
    }
    let want =
        std::fs::read_to_string(&golden).expect("golden missing: run with LYNCEUS_UPDATE_GOLDEN=1");
    assert!(
        a == want,
        "layout differs from {}; if intended, rerun with LYNCEUS_UPDATE_GOLDEN=1",
        golden.display()
    );
}

/// PAW writes its text in the HIGZ software font, as stroked lines (no glyphs): the stroke
/// reader turns it back into text. Titles as PAW drew them (`labels_drawn`: '(GeV)' for
/// '[GeV]', 'percent' for '%'); PAW writes coordinates in steps of 0.25 pt.
fn drawn(truth: &Value, panel: Option<usize>) -> Value {
    let d = &truth["figure"]["style_choices"]["labels_drawn"];
    match panel {
        Some(i) => d[i].clone(),
        None => d.clone(),
    }
}

fn paw_axis(l: &Layout, frame: usize, side: Side, want: &Value, title: &Value, what: &str) {
    let ax = l.frames[frame]
        .axes
        .iter()
        .find(|a| a.side == side)
        .unwrap_or_else(|| panic!("{what}: no {side:?} axis"));
    let cal = ax
        .calibration
        .as_ref()
        .unwrap_or_else(|| panic!("{what} {side:?}: not calibrated"));
    let scale = if want["scale"] == "log" {
        Scale::Log
    } else {
        Scale::Linear
    };
    assert_eq!(cal.scale, scale, "{what} {side:?}: scale");
    let err = lim_err(ax.lim.unwrap(), &want["lim"], scale);
    assert!(
        err < 2.5e-3,
        "{what} {side:?}: limits {:?} vs {}, error {err}",
        ax.lim,
        want["lim"]
    );
    assert_eq!(
        plain(ax.title.as_deref()),
        plain(title.as_str()),
        "{what} {side:?}: title"
    );
}

#[test]
fn axes_match_truth_paw() {
    for kind in [
        "line",
        "markers",
        "hist1d",
        "scatter",
        "hist_stacked",
        "band",
        "profile",
        "hist2d",
        "contour",
        "twin_y",
    ] {
        let (l, truth, spec) = load_in("perdix-paw", kind);
        assert_eq!(l.frames.len(), 1, "{kind}: one axes frame");
        let d = drawn(&truth, None);
        paw_axis(&l, 0, Side::Bottom, &spec["x"], &d["x"], kind);
        paw_axis(&l, 0, Side::Left, &spec["y"], &d["y"], kind);
    }
}

#[test]
fn ratio_panels_paw() {
    let (l, truth, spec) = load_in("perdix-paw", "ratio");
    assert_eq!(l.frames.len(), 2, "ratio: two frames");
    let d = drawn(&truth, None);
    paw_axis(&l, 0, Side::Left, &spec["y"], &d["y"], "ratio top");
    paw_axis(&l, 1, Side::Bottom, &spec["x"], &d["x"], "ratio panel");
    let lower = l.frames[1]
        .axes
        .iter()
        .find(|a| a.side == Side::Left)
        .unwrap();
    assert_eq!(
        lower.title.as_deref(),
        d["ratio_y"].as_str(),
        "ratio panel y title"
    );
}

/// A divided picture (ZONE): PAW clips each zone to the whole page, which is no axes frame.
#[test]
fn multipanel_titles_paw() {
    let (l, truth, _) = load_in("perdix-paw", "multipanel");
    let n = truth["figure"]["style_choices"]["labels_drawn"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(l.frames.len(), n, "multipanel: one frame per panel");
    for (i, f) in l.frames.iter().enumerate() {
        let d = drawn(&truth, Some(i));
        let left = f.axes.iter().find(|a| a.side == Side::Left).unwrap();
        assert!(left.calibration.is_some(), "panel {i}: y calibrated");
        assert_eq!(left.title.as_deref(), d["y"].as_str(), "panel {i}: y title");
    }
}
