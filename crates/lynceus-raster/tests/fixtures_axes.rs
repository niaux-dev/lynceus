//! Axes of the committed test figures (PNG as the plotting library wrote it), read through the
//! raster front-end and the unchanged layout, against the truth saved with them (testing only).

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn check(set: &str, bundle: &str) {
    let dir = root().join(set).join(bundle);
    let spec: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("specs/fig01.json")).unwrap())
            .unwrap();
    let png = std::fs::read(dir.join("figures/fig01.png")).unwrap();
    let scene = lynceus_raster::read_png(&png, &Default::default(), String::new()).unwrap();
    let lay = lynceus_layout::layout(&scene);
    assert_eq!(lay.frames.len(), 1, "{set}/{bundle}: frames");
    for (key, side) in [("x", "bottom"), ("y", "left")] {
        let log = spec[key]["scale"] == "log";
        let want: Vec<f64> = spec[key]["lim"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let ax = lay.frames[0]
            .axes
            .iter()
            .find(|a| format!("{:?}", a.side).to_lowercase() == side)
            .unwrap_or_else(|| panic!("{set}/{bundle}: no {side} axis"));
        let cal = ax
            .calibration
            .as_ref()
            .unwrap_or_else(|| panic!("{set}/{bundle}: {side} not calibrated"));
        assert_eq!(
            cal.scale == lynceus_layout::Scale::Log,
            log,
            "{set}/{bundle}: {side} scale"
        );
        let got = ax.lim.unwrap();
        let t = |v: f64| if log { v.log10() } else { v };
        let span = (t(want[1]) - t(want[0])).abs();
        let err = (t(got[0]) - t(want[0]))
            .abs()
            .max((t(got[1]) - t(want[1])).abs())
            / span;
        assert!(
            err < 5e-3,
            "{set}/{bundle}: {side} lim {got:?} vs {want:?} (err {err:.1e})"
        );
    }
}

#[test]
fn line_and_hist1d_axes_from_png() {
    for set in ["perdix", "perdix-root"] {
        check(set, "plot_line_000003");
        check(set, "plot_hist1d_000003");
    }
    check("perdix-axes", "plot_hist1d_000200");
    check("perdix-axes-root", "plot_hist1d_000201");
}

#[test]
fn same_bytes_same_scene() {
    let png = std::fs::read(root().join("perdix/plot_line_000003/figures/fig01.png")).unwrap();
    let a = lynceus_raster::read_png(&png, &Default::default(), String::new()).unwrap();
    let b = lynceus_raster::read_png(&png, &Default::default(), String::new()).unwrap();
    assert_eq!(a.to_json(), b.to_json());
}

#[test]
fn not_a_png() {
    assert!(lynceus_raster::read_png(b"nope", &Default::default(), String::new()).is_err());
}
