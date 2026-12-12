//! `lynceus`: command-line access to Lynceus. Results go to stdout as JSON; errors go to
//! stderr as JSON `{"error": {"code", "message"}}` with a non-zero exit status.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(
    name = "lynceus",
    version,
    about = "Deterministic extraction of the numbers behind plots"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Dump the vector primitives of a figure (schema lynceus/scene/1).
    Scene {
        /// Input figure (PDF, or PNG: axes only so far).
        file: PathBuf,
        /// Page index (0-based).
        #[arg(long, default_value_t = 0)]
        page: usize,
        /// Output: compact JSON, indented JSON, or one line per primitive.
        #[arg(long, value_enum, default_value_t = SceneFormat::Json)]
        format: SceneFormat,
    },
    /// Axes frames, ticks, axis calibration and legends of a figure (schema lynceus/layout/1).
    Layout {
        /// Input figure (PDF, or PNG: axes only so far).
        file: PathBuf,
        /// Page index (0-based).
        #[arg(long, default_value_t = 0)]
        page: usize,
        /// Output: compact JSON, indented JSON, or a short text summary.
        #[arg(long, value_enum, default_value_t = SceneFormat::Json)]
        format: SceneFormat,
    },
    /// Read the data of a plot of a given kind (schema lynceus/extraction/1).
    Extract {
        /// Input figure (PDF).
        file: PathBuf,
        /// Plot kind, e.g. line (see `lynceus list`).
        #[arg(long)]
        kind: String,
        /// Page index (0-based).
        #[arg(long, default_value_t = 0)]
        page: usize,
        /// Output: compact JSON, indented JSON, one line per series and point, or a Mneme
        /// plot item (stage extracted; needs --confidentiality).
        #[arg(long, value_enum, default_value_t = ExtractFormat::Json)]
        format: ExtractFormat,
        /// Who may see the Mneme item: open, internal:<groups> or restricted:<groups>
        /// (groups comma-separated). Required for --format mneme and --out.
        #[arg(long)]
        confidentiality: Option<String>,
        /// Write the Mneme item to this file (.mneme.json or .mneme.parquet).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// List the plot kinds and the state of their extractors.
    List {
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
        /// Same as --format markdown.
        #[arg(long)]
        markdown: bool,
    },
    /// Print the JSON Schema of an output type.
    Schema {
        #[arg(value_enum)]
        which: SchemaKind,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ListFormat {
    Text,
    Markdown,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum SceneFormat {
    Json,
    Pretty,
    Text,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum ExtractFormat {
    Json,
    Pretty,
    Text,
    Mneme,
}

#[derive(Clone, Copy, ValueEnum)]
enum SchemaKind {
    Scene,
    Layout,
    Extraction,
}

fn fail(e: &lynceus::Error) -> ExitCode {
    let msg = serde_json::json!({"error": {"code": e.code(), "message": e.to_string()}});
    eprintln!("{msg}");
    ExitCode::from(2)
}

fn fail_msg(code: &str, message: &str) -> ExitCode {
    let msg = serde_json::json!({"error": {"code": code, "message": message}});
    eprintln!("{msg}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Scene { file, page, format } => {
            match lynceus::scene_file(&file, &lynceus::Options { page }) {
                Ok(s) => match format {
                    SceneFormat::Json => println!("{}", s.to_json()),
                    SceneFormat::Pretty => println!("{}", s.to_json_pretty()),
                    SceneFormat::Text => print!("{}", s.to_text()),
                },
                Err(e) => return fail(&e),
            }
        }
        Cmd::Layout { file, page, format } => {
            match lynceus::layout_file(&file, &lynceus::Options { page }) {
                Ok(l) => match format {
                    SceneFormat::Json => println!("{}", l.to_json()),
                    SceneFormat::Pretty => println!("{}", l.to_json_pretty()),
                    SceneFormat::Text => print!("{}", l.to_text()),
                },
                Err(e) => return fail(&e),
            }
        }
        Cmd::Extract {
            file,
            kind,
            page,
            format,
            confidentiality,
            out,
        } => {
            let x = match lynceus::extract_file(&file, &kind, &lynceus::Options { page }) {
                Ok(x) => x,
                Err(e) => return fail(&e),
            };
            if format == ExtractFormat::Mneme || out.is_some() {
                let conf = match confidentiality
                    .as_deref()
                    .ok_or_else(|| {
                        "a Mneme item needs --confidentiality (open, internal:<groups> or \
                         restricted:<groups>)"
                            .to_string()
                    })
                    .and_then(lynceus::Confidentiality::parse)
                {
                    Ok(c) => c,
                    Err(m) => return fail_msg("usage", &m),
                };
                let opts = lynceus::ItemOptions {
                    confidentiality: conf,
                    at: None,
                    title: None,
                };
                let item = match lynceus::to_item(&x, &opts) {
                    Ok(i) => i,
                    Err(e) => return fail(&e.into()),
                };
                if let Some(path) = out
                    && let Err(e) = lynceus::mneme::write(&item, &path)
                {
                    return fail(&e.into());
                }
                if format == ExtractFormat::Mneme {
                    match lynceus::mneme::item::to_json(&item) {
                        Ok(j) => print!("{j}"),
                        Err(e) => return fail(&e.into()),
                    }
                    return ExitCode::SUCCESS;
                }
            }
            match format {
                ExtractFormat::Json => println!("{}", x.to_json()),
                ExtractFormat::Pretty => println!("{}", x.to_json_pretty()),
                ExtractFormat::Text => print!("{}", x.to_text()),
                ExtractFormat::Mneme => {}
            }
        }
        Cmd::List { format, markdown } => {
            let inv = lynceus::inventory();
            let format = if markdown {
                ListFormat::Markdown
            } else {
                format
            };
            match format {
                ListFormat::Markdown => print!("{}", inv.to_markdown()),
                ListFormat::Json => println!("{}", serde_json::to_string_pretty(&inv).unwrap()),
                ListFormat::Text => {
                    for k in &inv.plots {
                        println!(
                            "{:<14} vector: {:<9} raster: {:<9} {}",
                            k.kind,
                            format!("{:?}", k.vector).to_lowercase(),
                            format!("{:?}", k.raster).to_lowercase(),
                            k.milestone.unwrap_or("")
                        );
                    }
                }
            }
        }
        Cmd::Schema { which } => match which {
            SchemaKind::Scene => print!("{}", lynceus::Scene::json_schema()),
            SchemaKind::Layout => print!("{}", lynceus::Layout::json_schema()),
            SchemaKind::Extraction => print!("{}", lynceus::Extraction::json_schema()),
        },
    }
    ExitCode::SUCCESS
}
