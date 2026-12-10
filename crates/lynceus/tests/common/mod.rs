//! Shared by the fixture tests: the committed Perdix bundles and their truth, a Mneme plot
//! item (`mneme/fig01.mneme.json`, or `.parquet` when large).

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lynceus::mneme::{self, ColumnData, Item};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A committed bundle: `dir` is the fixture folder (perdix, perdix-root).
pub fn bundle_in(dir: &str, kind: &str) -> PathBuf {
    bundle_at(dir, kind, 3)
}

/// A committed bundle of another seed (the log and variable-bin axes figures).
pub fn bundle_at(dir: &str, kind: &str, seed: u32) -> PathBuf {
    root().join(format!("tests/fixtures/{dir}/plot_{kind}_{seed:06}"))
}

/// The Mneme item file in `folder` (JSON or Parquet).
pub fn item_file(folder: &Path, stem: &str) -> Option<PathBuf> {
    ["json", "parquet"]
        .iter()
        .map(|s| folder.join(format!("{stem}.mneme.{s}")))
        .find(|p| p.is_file())
}

/// The truth of a bundle: Perdix's Mneme item of the figure, verified.
pub fn truth_item(dir: &str, kind: &str) -> Item {
    truth_item_at(dir, kind, 3)
}

/// The truth of a bundle of another seed.
pub fn truth_item_at(dir: &str, kind: &str, seed: u32) -> Item {
    let f = item_file(&bundle_at(dir, kind, seed).join("mneme"), "fig01").expect("truth item");
    mneme::read(f).expect("truth item verifies")
}

/// Series of an item: (name, mark, panel).
pub fn series_of(item: &Item) -> Vec<(String, String, usize)> {
    item.description["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap().to_string(),
                s["mark"].as_str().unwrap().to_string(),
                s["panel"].as_u64().unwrap_or(0) as usize,
            )
        })
        .collect()
}

/// The rows of series `i`, each as {column: value} with the numeric columns that are set.
pub fn rows(item: &Item, i: usize) -> Vec<BTreeMap<String, f64>> {
    let cols = &item.data.columns;
    let series = cols
        .iter()
        .find(|c| c.name == "series")
        .expect("series column");
    let ColumnData::Int64(sv) = &series.data else {
        panic!("series column is not int64")
    };
    (0..sv.len())
        .filter(|r| sv[*r] == Some(i as i64))
        .map(|r| {
            cols.iter()
                .filter(|c| c.name != "series")
                .filter_map(|c| match &c.data {
                    ColumnData::Float64(v) => v[r].map(|x| (c.name.clone(), x)),
                    ColumnData::Int64(v) => v[r].map(|x| (c.name.clone(), x as f64)),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

/// Rows of the series called `name`.
pub fn rows_named(item: &Item, name: &str) -> Vec<BTreeMap<String, f64>> {
    let i = series_of(item)
        .iter()
        .position(|s| s.0 == name)
        .unwrap_or_else(|| panic!("no series {name:?}"));
    rows(item, i)
}

/// The (label, y) rows of series `i`: the bars of a bar chart, by category.
pub fn labelled(item: &Item, i: usize) -> BTreeMap<String, f64> {
    let cols = &item.data.columns;
    let col = |n: &str| cols.iter().find(|c| c.name == n);
    let (Some(s), Some(l), Some(y)) = (col("series"), col("label"), col("y")) else {
        return BTreeMap::new();
    };
    let (ColumnData::Int64(s), ColumnData::Utf8(l), ColumnData::Float64(y)) =
        (&s.data, &l.data, &y.data)
    else {
        panic!("series, label, y columns of the wrong type")
    };
    (0..s.len())
        .filter(|r| s[*r] == Some(i as i64))
        .filter_map(|r| Some((l[r].clone()?, y[r]?)))
        .collect()
}
