//! Lynceus: deterministic extraction of the numbers behind plots.
//!
//! This facade is what an orchestrator links against: the Scene layer ([`scene`]), the
//! layout of a figure ([`layout`]: axes, ticks, calibration, legends) and the extractor
//! inventory ([`inventory`]) and the per-kind extractors ([`extract`]).

use std::path::Path;

use sha2::{Digest, Sha256};

pub use lynceus_extract::{self as extractors, ExtractError, Extraction};
pub use lynceus_layout::{self as layout_ir, Layout};
pub use lynceus_scene::{self as ir, Primitive, Scene};

mod inventory;
mod mneme_item;
pub use inventory::{Inventory, KindStatus, Status, inventory};
pub use mneme;
pub use mneme_item::{Confidentiality, ItemOptions, JSON_MAX_CELLS, file_suffix, to_item};

/// Version of this library, written into every output.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Options for reading a figure.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Page index (0-based) for multi-page inputs.
    pub page: usize,
}

/// Errors, each with a stable machine-readable [`Error::code`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("unsupported input format (expected a PDF or a PNG; SVG support is planned)")]
    UnsupportedFormat,
    #[error(transparent)]
    Pdf(#[from] lynceus_pdf::PdfError),
    #[error(transparent)]
    Raster(#[from] lynceus_raster::RasterError),
    #[error(transparent)]
    Extract(#[from] ExtractError),
    #[error("mneme: {0}")]
    Mneme(#[from] mneme::Error),
}

impl Error {
    /// Stable error code for JSON outputs and exit statuses.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Io { .. } => "io",
            Error::UnsupportedFormat => "unsupported_format",
            Error::Pdf(lynceus_pdf::PdfError::Load(_)) => "pdf_load",
            Error::Pdf(lynceus_pdf::PdfError::PageOutOfRange { .. }) => "page_out_of_range",
            Error::Raster(_) => "png_load",
            Error::Extract(e) => e.code(),
            Error::Mneme(_) => "mneme",
        }
    }
}

/// "sha256:<hex>" of some bytes.
pub fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// Read a figure into a [`Scene`]: a PDF page, or a PNG (see `lynceus-raster`). Text drawn
/// with a stroke font (CERNLIB HIGZ/PAW writes text as stroked lines) comes back as glyphs
/// (see `lynceus_layout::strokefont`).
pub fn scene(bytes: &[u8], opts: &Options) -> Result<Scene, Error> {
    if bytes.starts_with(b"%PDF") {
        // text drawn with a stroke font (PAW/HIGZ) becomes glyphs
        let scene = lynceus_pdf::read_pdf(bytes, opts.page, sha256(bytes))?;
        Ok(lynceus_layout::strokefont::recognise(&scene))
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let o = lynceus_raster::RasterOptions::default();
        Ok(lynceus_raster::read_png(bytes, &o, sha256(bytes))?)
    } else {
        Err(Error::UnsupportedFormat)
    }
}

/// [`scene`] for a file on disk.
pub fn scene_file(path: impl AsRef<Path>, opts: &Options) -> Result<Scene, Error> {
    let path = path.as_ref();
    let bytes = std::fs::read(path).map_err(|source| Error::Io {
        path: path.display().to_string(),
        source,
    })?;
    scene(&bytes, opts)
}

/// Layout of a figure: text runs, axes frames, calibrated axes and legends.
pub fn layout(bytes: &[u8], opts: &Options) -> Result<Layout, Error> {
    Ok(lynceus_layout::layout(&scene(bytes, opts)?))
}

/// [`layout`] for a file on disk.
pub fn layout_file(path: impl AsRef<Path>, opts: &Options) -> Result<Layout, Error> {
    Ok(lynceus_layout::layout(&scene_file(path, opts)?))
}

/// Extract the data of a plot of `kind` from file bytes.
pub fn extract(bytes: &[u8], kind: &str, opts: &Options) -> Result<Extraction, Error> {
    let scene = scene(bytes, opts)?;
    let layout = lynceus_layout::layout(&scene);
    Ok(lynceus_extract::extract(kind, &scene, &layout)?)
}

/// Extract the data of a plot of `kind` from a file.
pub fn extract_file(
    path: impl AsRef<Path>,
    kind: &str,
    opts: &Options,
) -> Result<Extraction, Error> {
    let scene = scene_file(path, opts)?;
    let layout = lynceus_layout::layout(&scene);
    Ok(lynceus_extract::extract(kind, &scene, &layout)?)
}

/// Extract the data of a plot of `kind` from a file as a Mneme plot item (stage `extracted`).
pub fn extract_item_file(
    path: impl AsRef<Path>,
    kind: &str,
    opts: &Options,
    item: &ItemOptions,
) -> Result<mneme::Item, Error> {
    Ok(to_item(&extract_file(path, kind, opts)?, item)?)
}
