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
        /// Input figure (PDF).
        file: PathBuf,
        /// Page index (0-based).
        #[arg(long, default_value_t = 0)]
        page: usize,
        /// Indent the JSON.
        #[arg(long)]
        pretty: bool,
    },
    /// List the Perdix plot kinds and the state of their extractors.
    List {
        #[arg(long, value_enum, default_value_t = ListFormat::Text)]
        format: ListFormat,
        /// Same as --format markdown (as in `perdix list --markdown`).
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
enum SchemaKind {
    Scene,
}

fn fail(e: &lynceus::Error) -> ExitCode {
    let msg = serde_json::json!({"error": {"code": e.code(), "message": e.to_string()}});
    eprintln!("{msg}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Scene { file, page, pretty } => {
            match lynceus::scene_file(&file, &lynceus::Options { page }) {
                Ok(s) => println!(
                    "{}",
                    if pretty {
                        s.to_json_pretty()
                    } else {
                        s.to_json()
                    }
                ),
                Err(e) => return fail(&e),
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
        Cmd::Schema {
            which: SchemaKind::Scene,
        } => print!("{}", lynceus::Scene::json_schema()),
    }
    ExitCode::SUCCESS
}
