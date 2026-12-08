//! Python bindings: `lynceus._lynceus`. Functions return JSON strings; the Python package
//! (`python/lynceus`) turns them into dicts, so Python sees exactly the CLI's JSON.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

fn to_py(e: lynceus::Error) -> PyErr {
    PyValueError::new_err(format!("[{}] {}", e.code(), e))
}

/// Scene of a figure file as JSON (schema lynceus/scene/1).
#[pyfunction]
#[pyo3(signature = (path, page=0))]
fn scene_json(path: &str, page: usize) -> PyResult<String> {
    lynceus::scene_file(path, &lynceus::Options { page })
        .map(|s| s.to_json())
        .map_err(to_py)
}

/// Scene of in-memory figure bytes as JSON.
#[pyfunction]
#[pyo3(signature = (data, page=0))]
fn scene_json_bytes(data: &[u8], page: usize) -> PyResult<String> {
    lynceus::scene(data, &lynceus::Options { page })
        .map(|s| s.to_json())
        .map_err(to_py)
}

/// Scene of a figure file as the line-oriented text dump (one line per primitive).
#[pyfunction]
#[pyo3(signature = (path, page=0))]
fn scene_text(path: &str, page: usize) -> PyResult<String> {
    lynceus::scene_file(path, &lynceus::Options { page })
        .map(|s| s.to_text())
        .map_err(to_py)
}

/// Layout of a figure file as JSON (schema lynceus/layout/1).
#[pyfunction]
#[pyo3(signature = (path, page=0))]
fn layout_json(path: &str, page: usize) -> PyResult<String> {
    lynceus::layout_file(path, &lynceus::Options { page })
        .map(|l| l.to_json())
        .map_err(to_py)
}

/// Data of a plot of `kind` as JSON (schema lynceus/extraction/1).
#[pyfunction]
#[pyo3(signature = (path, kind, page=0))]
fn extract_json(path: &str, kind: &str, page: usize) -> PyResult<String> {
    lynceus::extract_file(path, kind, &lynceus::Options { page })
        .map(|x| x.to_json())
        .map_err(to_py)
}

/// Data of a plot of `kind` as the line-oriented text dump.
#[pyfunction]
#[pyo3(signature = (path, kind, page=0))]
fn extract_text(path: &str, kind: &str, page: usize) -> PyResult<String> {
    lynceus::extract_file(path, kind, &lynceus::Options { page })
        .map(|x| x.to_text())
        .map_err(to_py)
}

/// Data of a plot of `kind` as a Mneme plot item (stage extracted), in Mneme's JSON file
/// format; also written to `out` (.mneme.json or .mneme.parquet) if given.
#[pyfunction]
#[pyo3(signature = (path, kind, confidentiality, page=0, out=None, at=None))]
fn extract_item_json(
    path: &str,
    kind: &str,
    confidentiality: &str,
    page: usize,
    out: Option<&str>,
    at: Option<String>,
) -> PyResult<String> {
    let conf = lynceus::Confidentiality::parse(confidentiality).map_err(PyValueError::new_err)?;
    let opts = lynceus::ItemOptions {
        confidentiality: conf,
        at,
        title: None,
    };
    let item =
        lynceus::extract_item_file(path, kind, &lynceus::Options { page }, &opts).map_err(to_py)?;
    if let Some(out) = out {
        lynceus::mneme::write(&item, out).map_err(|e| to_py(e.into()))?;
    }
    lynceus::mneme::item::to_json(&item).map_err(|e| to_py(e.into()))
}

/// Layout of a figure file as the short text summary.
#[pyfunction]
#[pyo3(signature = (path, page=0))]
fn layout_text(path: &str, page: usize) -> PyResult<String> {
    lynceus::layout_file(path, &lynceus::Options { page })
        .map(|l| l.to_text())
        .map_err(to_py)
}

/// Extractor inventory as JSON.
#[pyfunction]
fn inventory_json() -> String {
    serde_json::to_string(&lynceus::inventory()).expect("inventory serialises")
}

#[pymodule]
fn _lynceus(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", lynceus::VERSION)?;
    m.add_function(wrap_pyfunction!(scene_json, m)?)?;
    m.add_function(wrap_pyfunction!(scene_json_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(scene_text, m)?)?;
    m.add_function(wrap_pyfunction!(layout_json, m)?)?;
    m.add_function(wrap_pyfunction!(layout_text, m)?)?;
    m.add_function(wrap_pyfunction!(extract_json, m)?)?;
    m.add_function(wrap_pyfunction!(extract_text, m)?)?;
    m.add_function(wrap_pyfunction!(extract_item_json, m)?)?;
    m.add_function(wrap_pyfunction!(inventory_json, m)?)?;
    Ok(())
}
