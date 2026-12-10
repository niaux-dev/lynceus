//! Extraction checks against the committed Perdix fixtures (test figures with known data).
//! Both the truth and the goldens are Mneme plot items (JSON when small, Parquet when large):
//! the extraction, as a Mneme item, must give back every truth series under its legend
//! label, row by row, and must have the same content id as its golden item. Each check runs
//! on the figure drawn by matplotlib and on the same figure drawn by ROOT.

mod common;

use std::collections::BTreeMap;

use common::{bundle_at, item_file, labelled, root, rows, series_of, truth_item_at};
use lynceus::mneme::{self, Item};
use lynceus::{Confidentiality, Extraction, ItemOptions, Options};
use serde_json::Value;

/// Kinds with an extractor, and the extractor the fixture must be read by.
const KINDS: &[(&str, &str)] = &[
    ("line", "line/polyline"),
    ("markers", "markers/errorbar"),
    ("hist1d", "hist1d/stairs"),
    ("scatter", "scatter/markers"),
    ("hist_stacked", "hist_stacked/stairs"),
    ("band", "band/fill"),
    ("profile", "profile/errorbar"),
    ("ratio", "ratio/panels"),
    ("bar", "bar/rect"),
    ("twin_y", "twin_y/lines"),
    ("multipanel", "multipanel/lines"),
    ("hist2d", "hist2d/cells"),
    ("matrix", "matrix/text"),
    ("pie", "pie/wedges"),
    ("contour", "contour/lines"),
];

/// Kinds whose extractors are verified on ROOT-drawn figures too (all, eventually).
const ROOT_KINDS: &[&str] = &[
    "line",
    "markers",
    "hist1d",
    "scatter",
    "hist_stacked",
    "band",
    "profile",
    "ratio",
    "bar",
    "twin_y",
    "multipanel",
    "hist2d",
    "matrix",
    "pie",
    "contour",
];

/// Values count as right within this fraction of the axis span (log10 on log axes).
const TOL: f64 = 1e-4;

/// Renderers of the committed test figures for a kind: fixture folder and golden-file suffix.
fn styles(kind: &str) -> Vec<(&'static str, &'static str)> {
    let mut s = vec![("perdix", "")];
    if ROOT_KINDS.contains(&kind) {
        s.push(("perdix-root", "_root"));
    }
    s
}

/// Log and variable-bin axes figures, both renderers: (kind, seed, extractor).
const AXES_CASES: &[(&str, u32, &str)] = &[
    ("hist1d", 200, "hist1d/stairs"),
    ("hist1d", 201, "hist1d/stairs"),
    ("hist1d", 257, "hist1d/"),
    ("hist_stacked", 202, "hist_stacked/stairs"),
    ("ratio", 200, "ratio/panels"),
    ("hist2d", 245, "hist2d/cells"),
    ("profile", 204, "profile/errorbar"),
    ("markers", 201, "markers/errorbar"),
    ("scatter", 201, "scatter/markers"),
    ("band", 201, "band/fill"),
    ("twin_y", 201, "twin_y/lines"),
    ("multipanel", 201, "multipanel/lines"),
    ("contour", 201, "contour/lines"),
];

fn extract_in(dir: &str, kind: &str, seed: u32) -> Extraction {
    lynceus::extract_file(
        bundle_at(dir, kind, seed).join("figures/fig01.pdf"),
        kind,
        &Options::default(),
    )
    .unwrap()
}

/// The extraction as a Mneme item, with a fixed creation time (the id does not depend on it).
fn item_of(x: &Extraction) -> Item {
    lynceus::to_item(
        x,
        &ItemOptions {
            confidentiality: Confidentiality::open(),
            at: Some("2026-12-08T00:00:00Z".into()),
            title: None,
        },
    )
    .unwrap()
}

/// |got - want| relative to the span of an axis {scale, lim} (in log10 for log axes).
fn rel(got: f64, want: f64, axis: &Value) -> f64 {
    let log = axis["scale"] == "log";
    let t = |v: f64| if log { v.log10() } else { v };
    let lim = [
        axis["lim"][0].as_f64().unwrap(),
        axis["lim"][1].as_f64().unwrap(),
    ];
    if log && (got <= 0.0 || want <= 0.0) {
        // nothing drawn on a log axis reads 0
        return if got == want { 0.0 } else { 1.0 };
    }
    let e = (t(got) - t(want)).abs() / (t(lim[1]) - t(lim[0])).abs();
    if e.is_finite() { e } else { 1.0 }
}

/// A row value, derived from the error columns where the extraction gives a bin as a point
/// with a horizontal error bar.
fn get(r: &BTreeMap<String, f64>, col: &str) -> Option<f64> {
    r.get(col).copied().or_else(|| match col {
        "x_lo" => Some(r.get("x")? - r.get("ex_lo")?),
        "x_hi" => Some(r.get("x")? + r.get("ex_hi")?),
        _ => None,
    })
}

type Row = BTreeMap<String, f64>;

/// Pair truth rows with extracted rows: by x (or the low bin edge), or for point clouds
/// without order, each truth row with the nearest free extracted row.
fn pair<'a>(
    want: &'a [Row],
    have: &'a [Row],
    unordered: bool,
    ax: &Value,
    ay: &Value,
) -> Vec<(&'a Row, &'a Row)> {
    let key = |r: &Row| get(r, "x").or(get(r, "x_lo")).unwrap_or(0.0);
    let mut h: Vec<&Row> = have.iter().collect();
    h.sort_by(|a, b| key(a).total_cmp(&key(b)));
    if !unordered {
        let mut w: Vec<&Row> = want.iter().collect();
        w.sort_by(|a, b| key(a).total_cmp(&key(b)));
        return w.into_iter().zip(h).collect();
    }
    let mut free = vec![true; h.len()];
    let d = |r: &Row, w: &Row| rel(r["x"], w["x"], ax).max(rel(r["y"], w["y"], ay));
    want.iter()
        .map(|w| {
            // candidates are sorted by x: look only near this x
            let lo = h.partition_point(|r| r["x"] < w["x"] - TOL * span(ax));
            let i = (lo..h.len())
                .take_while(|i| h[*i]["x"] <= w["x"] + TOL * span(ax))
                .filter(|i| free[*i])
                .min_by(|a, b| d(h[*a], w).total_cmp(&d(h[*b], w)))
                .unwrap_or_else(|| panic!("no point near ({}, {})", w["x"], w["y"]));
            free[i] = false;
            (w, h[i])
        })
        .collect()
}

/// Linear span of an axis.
fn span(axis: &Value) -> f64 {
    (axis["lim"][1].as_f64().unwrap() - axis["lim"][0].as_f64().unwrap()).abs()
}

/// Every truth series comes back, row by row, within TOL. With `partial`, the extraction
/// flagged error bars as not fully drawn (cut at the frame, or hidden by the marker): an
/// error may then be missing or shorter than the truth, never longer. Returns the largest
/// error.
fn compare(truth: &Item, got: &Item, kind: &str, what: &str, partial: bool) -> f64 {
    let ts = series_of(truth);
    let gs = series_of(got);
    let stacked = truth.description["extra"]["stacked"] == true;
    let panels = got.description["panels"].as_array().unwrap();
    let mut worst: f64 = 0.0;
    let mut below: BTreeMap<i64, (f64, f64)> = BTreeMap::new(); // stacked: running sums per bin
    let same_mark = |s: &[(String, String, usize)], mark: &str, panel: usize| {
        s.iter().filter(|g| g.1 == mark && g.2 == panel).count()
    };
    for (ti, (name, mark, tp)) in ts.iter().enumerate() {
        if mark == "contour" {
            // the sampled function is not drawn: its level lines are
            worst = worst.max(check_contour(truth, ti, got, &gs, &panels[0], what));
            continue;
        }
        let gi = gs
            .iter()
            .position(|g| &g.0 == name && &g.1 == mark && g.2 == *tp)
            .or_else(|| gs.iter().position(|g| &g.0 == name && &g.1 == mark))
            .or_else(|| {
                // an unlabelled series (no legend), the only one of its kind in its panel
                // on both sides
                (same_mark(&ts, mark, *tp) == 1 && same_mark(&gs, mark, *tp) == 1)
                    .then(|| gs.iter().position(|g| &g.1 == mark && g.2 == *tp))
                    .flatten()
            })
            .or_else(|| {
                // unlabelled series of a panel with two y axes: the only one of its kind on
                // its axis
                let on = |item: &Item, i: usize| {
                    item.description["series"][i]["y_axis"]
                        .as_str()
                        .unwrap_or("y")
                        .to_string()
                };
                let ty = on(truth, ti);
                let hits: Vec<usize> = (0..gs.len())
                    .filter(|g| gs[*g].1 == *mark && gs[*g].2 == *tp && on(got, *g) == ty)
                    .collect();
                let twins = ts
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| t.1 == *mark && t.2 == *tp && on(truth, *i) == ty)
                    .count();
                let twin = (0..ts.len()).any(|i| on(truth, i) == "y2");
                (twin && hits.len() == 1 && twins == 1).then(|| hits[0])
            })
            .or_else(|| {
                // a series without its own legend entry (a band's central curve) carries the
                // label of the entry it belongs to, which starts with its name
                let hits: Vec<usize> = (0..gs.len())
                    .filter(|g| gs[*g].1 == *mark && gs[*g].0.starts_with(name.as_str()))
                    .collect();
                (hits.len() == 1).then(|| hits[0])
            })
            .unwrap_or_else(|| panic!("{what}: no {mark} series {name:?} in {gs:?}"));
        let p = &panels[gs[gi].2];
        if mark == "wedge" {
            // a pie shows shares: each label's share of the whole, within TOL
            let (want, have) = (labelled(truth, ti), labelled(got, gi));
            assert_eq!(
                want.keys().collect::<Vec<_>>(),
                have.keys().collect::<Vec<_>>(),
                "{what} {name}: wedge labels"
            );
            let total: f64 = want.values().sum();
            for (l, w) in &want {
                let e = (have[l] - w / total).abs();
                assert!(e < TOL, "{what} {name} {l}: {} vs {}", have[l], w / total);
                worst = worst.max(e);
            }
            continue;
        }
        if mark == "bar" {
            // bars by category: the same categories, each value within TOL of the value axis
            let (want, have) = (labelled(truth, ti), labelled(got, gi));
            assert_eq!(
                want.keys().collect::<Vec<_>>(),
                have.keys().collect::<Vec<_>>(),
                "{what} {name}: categories"
            );
            for (c, w) in &want {
                let e = rel(have[c], *w, &p["y"]);
                assert!(e < TOL, "{what} {name} {c}: {} vs {w}", have[c]);
                worst = worst.max(e);
            }
            continue;
        }
        if mark == "cells" {
            // the same grid; z is checked against its colour level in check_cells, or, for
            // printed values (matrix), here
            let key = |r: &Row| (r["x_lo"], r["y_lo"]);
            let mut want = rows(truth, ti);
            let mut have = rows(got, gi);
            assert_eq!(have.len(), want.len(), "{what} {name}: cell count");
            want.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
            have.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
            for (w, h) in want.iter().zip(&have) {
                for (col, axis) in [("x_lo", "x"), ("x_hi", "x"), ("y_lo", "y"), ("y_hi", "y")] {
                    let e = if p[axis]["scale"] == "category" {
                        (h[col] - w[col]).abs()
                    } else {
                        rel(h[col], w[col], &p[axis])
                    };
                    assert!(e < TOL, "{what} {name}: {col} {} vs {}", h[col], w[col]);
                    worst = worst.max(e);
                }
                if kind == "matrix" {
                    let r = &truth.description["extra"]["z_range"];
                    let span = (r[1].as_f64().unwrap() - r[0].as_f64().unwrap()).abs();
                    let e = (h["z"] - w["z"]).abs() / span;
                    assert!(e < TOL, "{what} {name}: z {} vs {}", h["z"], w["z"]);
                    worst = worst.max(e);
                }
            }
            continue;
        }
        let y_axis = got.description["series"][gi]["y_axis"]
            .as_str()
            .unwrap_or("y");
        let (ax, ay) = (&p["x"], &p[y_axis]);
        let want = rows(truth, ti);
        let have = rows(got, gi);
        assert_eq!(have.len(), want.len(), "{what} {name}: row count");
        for (w, h) in pair(&want, &have, kind == "scatter", ax, ay) {
            for (col, wv) in w {
                let (axis, v, gv) = match col.as_str() {
                    "x" | "x_lo" | "x_hi" => (ax, *wv, get(h, col)),
                    "y" | "y_lo" | "y_hi" => (ay, *wv, get(h, col)),
                    "ex_lo" => (ax, w["x"] - wv, get(h, "ex_lo").map(|e| h["x"] - e)),
                    "ex_hi" => (ax, w["x"] + wv, get(h, "ex_hi").map(|e| h["x"] + e)),
                    "ey_lo" => (ay, w["y"] - wv, get(h, "ey_lo").map(|e| h["y"] - e)),
                    "ey_hi" => (ay, w["y"] + wv, get(h, "ey_hi").map(|e| h["y"] + e)),
                    _ => continue,
                };
                // a bin edge read from an x error bar is an error bar end too
                let is_err = col.starts_with('e')
                    || (matches!(col.as_str(), "x_lo" | "x_hi") && !h.contains_key(col));
                let Some(gv) = gv.or_else(|| (partial && is_err).then_some(f64::NAN)) else {
                    panic!("{what} {name}: no {col}")
                };
                if gv.is_nan() {
                    continue; // not drawn (flagged)
                }
                if partial && is_err {
                    // drawn part: from the value towards the true end, not beyond it
                    let (c, t) = if col.starts_with("ex") || col.starts_with("x_") {
                        (w["x"], v)
                    } else {
                        (w["y"], v)
                    };
                    let e = (rel(gv, c, axis) - rel(t, c, axis)).max(0.0);
                    assert!(e < TOL, "{what} {name}: {col} longer than the truth");
                    continue;
                }
                let (v, gv) = if stacked && col == "y" {
                    // stacked components as drawn: cumulative sums
                    let k = (w["x_lo"] * 1e9).round() as i64;
                    let b = below.entry(k).or_insert((0.0, 0.0));
                    b.0 += v;
                    b.1 += gv;
                    *b
                } else {
                    (v, gv)
                };
                let e = rel(gv, v, axis);
                assert!(e < TOL, "{what} {name}: {col} {gv} vs {v} (error {e:.1e})");
                worst = worst.max(e);
            }
        }
    }
    worst
}

/// Contour lines: every level of the truth has lines (Mneme "line" series named after the
/// level), and every vertex of them lies where the truth's z, linear between neighbouring
/// grid points, crosses the level on a grid line (as contouring draws it), within TOL of
/// the axis span; the ends of a line may also be where an inline label cuts it. Returns the
/// largest error.
fn check_contour(
    truth: &Item,
    ti: usize,
    got: &Item,
    gs: &[(String, String, usize)],
    panel: &Value,
    what: &str,
) -> f64 {
    let extra = &truth.description["extra"];
    let levels: Vec<f64> = extra["levels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let names: Vec<String> = extra["level_names"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let grid = rows(truth, ti);
    let uniq = |c: &str| {
        let mut v: Vec<f64> = grid.iter().map(|r| r[c]).collect();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    let (xs, ys) = (uniq("x"), uniq("y"));
    let z: BTreeMap<(usize, usize), f64> = grid
        .iter()
        .map(|r| {
            let i = xs.partition_point(|v| *v < r["x"]);
            let j = ys.partition_point(|v| *v < r["y"]);
            ((i, j), r["z"])
        })
        .collect();
    let (ax, ay) = (&panel["x"], &panel["y"]);
    // where z crosses `level` on grid line `fixed` (x = xs[fixed] if `x_line`, else
    // y = ys[fixed]), between the grid points along it either side of `v`
    let crossing = |level: f64, along: &[f64], fixed: usize, v: f64, x_line: bool| {
        let lo = along.partition_point(|a| *a <= v).clamp(1, along.len() - 1) - 1;
        let zz = |m: usize| {
            if x_line {
                z[&(fixed, m)]
            } else {
                z[&(m, fixed)]
            }
        };
        let (z0, z1) = (zz(lo), zz(lo + 1));
        if (z1 - z0).abs() < 1e-300 {
            return f64::INFINITY;
        }
        along[lo] + (level - z0) / (z1 - z0) * (along[lo + 1] - along[lo])
    };
    let mut worst: f64 = 0.0;
    for (level, name) in levels.iter().zip(&names) {
        let lines: Vec<usize> = (0..gs.len())
            .filter(|g| gs[*g].0 == *name && gs[*g].1 == "line")
            .collect();
        assert!(!lines.is_empty(), "{what}: no lines of level {name:?}");
        for g in lines {
            let line = rows(got, g);
            let n = line.len();
            for (k, r) in line.iter().enumerate() {
                let (x, y) = (r["x"], r["y"]);
                // on a vertical grid line (x = xs[i]) or a horizontal one (y = ys[j])
                let i = xs.partition_point(|v| *v < x - TOL * span(ax));
                let j = ys.partition_point(|v| *v < y - TOL * span(ay));
                let mut e = f64::INFINITY;
                if i < xs.len() && rel(x, xs[i], ax) < TOL {
                    e = e.min(rel(y, crossing(*level, &ys, i, y, true), ay));
                }
                if j < ys.len() && rel(y, ys[j], ay) < TOL {
                    e = e.min(rel(x, crossing(*level, &xs, j, x, false), ax));
                }
                let at_end = |q: &Row| rel(x, q["x"], ax) < TOL && rel(y, q["y"], ay) < TOL;
                if e.is_infinite()
                    && (k == 0 || k + 1 == n || at_end(&line[0]) || at_end(&line[n - 1]))
                {
                    // the end of a line cut where an inline label hides it: on no grid line
                    continue;
                }
                assert!(
                    e < TOL,
                    "{what} {name}: vertex ({x}, {y}) off the level (error {e:.1e})"
                );
                worst = worst.max(e);
            }
        }
    }
    worst
}

fn check_truth(kind: &str) {
    let want = KINDS.iter().find(|k| k.0 == kind).unwrap().1;
    for (dir, _) in styles(kind) {
        check_truth_of(dir, kind, 3, want);
    }
}

/// The extraction of one committed figure gives back its truth; `want` is the extractor, or
/// the start of its name where renderers draw the figure differently (points or stairs).
fn check_truth_of(dir: &str, kind: &str, seed: u32, want: &str) {
    let x = extract_in(dir, kind, seed);
    let what = format!("{dir} {kind} {seed}");
    assert!(
        x.extractor.starts_with(want),
        "{what}: extractor {}",
        x.extractor
    );
    let partial = x
        .panels
        .iter()
        .flat_map(|p| &p.series)
        .any(|s| s.points.iter().any(|p| p.err_partial));
    let truth = truth_item_at(dir, kind, seed);
    compare(&truth, &item_of(&x), kind, &what, partial);
    if kind == "hist2d" {
        check_cells(&truth, &x, &what);
    }
}

/// Values read from colours: each truth z lies in the colour level read for its cell, and
/// undrawn cells are empty in the truth (0, or below the colour scale).
fn check_cells(truth: &Item, x: &Extraction, what: &str) {
    let Some(ti) = series_of(truth).iter().position(|s| s.1 == "cells") else {
        return;
    };
    let p = &x.panels[0];
    let z = p.z.as_ref().expect("a colour axis");
    let key = |a: f64, b: f64| ((a * 1e6).round() as i64, (b * 1e6).round() as i64);
    let want: BTreeMap<_, f64> = rows(truth, ti)
        .iter()
        .map(|r| (key(r["x_lo"], r["y_lo"]), r["z"]))
        .collect();
    let mut have: Vec<_> = p.series.iter().flat_map(|s| &s.cells).collect();
    have.sort_by(|a, b| (a.x_lo, a.y_lo).partial_cmp(&(b.x_lo, b.y_lo)).unwrap());
    let mut want: Vec<_> = want.into_iter().collect();
    want.sort_by_key(|a| a.0);
    assert_eq!(have.len(), want.len(), "{what}: cells");
    let floor = z.lim[0].min(z.lim[1]);
    for (c, (_, w)) in have.iter().zip(&want) {
        if c.empty {
            assert!(
                *w <= 0.0 || *w < floor,
                "{what}: cell {c:?} empty, truth {w}"
            );
        } else {
            // inside the level, up to TOL of the colour axis span (the level's ends are read
            // from the page like any axis value)
            let log = matches!(z.scale, lynceus::layout_ir::Scale::Log);
            let t = |v: f64| if log { v.log10() } else { v };
            let tol = TOL * (t(z.lim[1]) - t(z.lim[0])).abs();
            assert!(
                *w > 0.0 || !log,
                "{what}: cell {c:?} drawn on a log scale, truth {w}"
            );
            assert!(
                t(c.z_range[0]) - tol <= t(*w) && t(*w) <= t(c.z_range[1]) + tol,
                "{what}: cell {c:?} truth {w}"
            );
        }
    }
}

/// The extraction as a Mneme item has the content id of its golden item
/// (tests/golden/extract_<kind>[_root]_000003.mneme.json, or .parquet when large).
fn check_golden(kind: &str) {
    for (dir, suffix) in styles(kind) {
        check_golden_of(dir, kind, 3, &format!("extract_{kind}{suffix}_000003"));
    }
}

fn check_golden_of(dir: &str, kind: &str, seed: u32, stem: &str) {
    let got = item_of(&extract_in(dir, kind, seed));
    let folder = root().join("tests/golden");
    if std::env::var_os("LYNCEUS_UPDATE_GOLDEN").is_some() {
        if let Some(old) = item_file(&folder, stem) {
            std::fs::remove_file(old).unwrap();
        }
        let path = folder.join(format!("{stem}{}", lynceus::file_suffix(&got)));
        mneme::write(&got, path).unwrap();
    }
    let path = item_file(&folder, stem).expect("golden missing: run with LYNCEUS_UPDATE_GOLDEN=1");
    assert!(
        path.to_string_lossy().ends_with(lynceus::file_suffix(&got)),
        "{stem}: JSON up to {} cells, Parquet above",
        lynceus::JSON_MAX_CELLS
    );
    let golden = mneme::read(&path).expect("golden verifies");
    assert_eq!(
        got.id(),
        golden.id(),
        "{dir} {kind} {seed}: extraction changed; rerun with LYNCEUS_UPDATE_GOLDEN=1 if intended"
    );
}

/// Log and variable-bin axes (tests/fixtures/perdix-axes[-root]): every figure gives back its
/// truth and its golden (tests/golden/axes/extract_<kind>[_root]_<seed>.mneme.*).
#[test]
fn log_and_variable_axes_match_truth_and_golden() {
    for (dir, suffix) in [("perdix-axes", ""), ("perdix-axes-root", "_root")] {
        for (kind, seed, want) in AXES_CASES {
            check_truth_of(dir, kind, *seed, want);
            check_golden_of(
                dir,
                kind,
                *seed,
                &format!("axes/extract_{kind}{suffix}_{seed:06}"),
            );
        }
    }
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
    check_truth("hist1d");
}

#[test]
fn hist1d_matches_golden() {
    check_golden("hist1d");
}

#[test]
fn scatter_matches_truth() {
    check_truth("scatter");
}

#[test]
fn scatter_matches_golden() {
    check_golden("scatter");
}

#[test]
fn hist_stacked_matches_truth() {
    check_truth("hist_stacked");
}

#[test]
fn hist_stacked_matches_golden() {
    check_golden("hist_stacked");
}

#[test]
fn band_matches_truth() {
    check_truth("band");
}

#[test]
fn band_matches_golden() {
    check_golden("band");
}

#[test]
fn profile_matches_truth() {
    check_truth("profile");
}

#[test]
fn profile_matches_golden() {
    check_golden("profile");
}

#[test]
fn ratio_matches_truth() {
    check_truth("ratio");
}

#[test]
fn ratio_matches_golden() {
    check_golden("ratio");
}

#[test]
fn bar_matches_truth() {
    check_truth("bar");
}

#[test]
fn bar_matches_golden() {
    check_golden("bar");
}

#[test]
fn twin_y_matches_truth() {
    check_truth("twin_y");
}

#[test]
fn twin_y_matches_golden() {
    check_golden("twin_y");
}

#[test]
fn multipanel_matches_truth() {
    check_truth("multipanel");
}

#[test]
fn multipanel_matches_golden() {
    check_golden("multipanel");
}

#[test]
fn hist2d_matches_truth() {
    check_truth("hist2d");
}

#[test]
fn hist2d_matches_golden() {
    check_golden("hist2d");
}

#[test]
fn matrix_matches_truth() {
    check_truth("matrix");
}

#[test]
fn matrix_matches_golden() {
    check_golden("matrix");
}

#[test]
fn pie_matches_truth() {
    check_truth("pie");
}

#[test]
fn pie_matches_golden() {
    check_golden("pie");
}

#[test]
fn contour_matches_truth() {
    check_truth("contour");
}

#[test]
fn contour_matches_golden() {
    check_golden("contour");
}

#[test]
fn every_extractor_kind_is_checked() {
    for e in lynceus::extractors::extractors() {
        assert!(
            KINDS.iter().any(|k| k.0 == e.kind()),
            "{}: add its kind to KINDS, with fixtures, truth and golden checks",
            e.kind()
        );
    }
}

#[test]
fn unknown_kind_is_an_error() {
    let e = lynceus::extract_file(
        bundle_at("perdix", "line", 3).join("figures/fig01.pdf"),
        "nope",
        &Options::default(),
    )
    .unwrap_err();
    assert_eq!(e.code(), "unknown_kind");
}
