mod analyze;
mod config;
mod grouped;
mod record;
mod replay;
mod terminal;
mod types;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "ribbit")]
#[command(about = "Record and replay terminal output with precise timing")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Command to record (when no subcommand is given)
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

#[derive(Subcommand)]
enum Commands {
    /// Replay a recorded session
    Replay {
        /// Path to the recording file
        path: PathBuf,
    },
    /// List recent recordings
    List,
    /// Analyze a recording and generate grouping config
    Analyze {
        /// Path to the recording file
        recording: PathBuf,
        /// Output path (default: ~/.ribbit/config/{command}.yml)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Don't save, just print the generated config
        #[arg(long)]
        dry_run: bool,
    },
    /// Record a command, then analyze it to generate config
    Init {
        /// Command to record and analyze
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
        /// Output path (default: ~/.ribbit/config/{command}.yml)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Replay { path }) => {
            replay::run(&path)?;
        }
        Some(Commands::List) => {
            list_recordings()?;
        }
        Some(Commands::Analyze { recording, output, dry_run }) => {
            analyze::run_analyze(&recording, output.as_ref(), dry_run)?;
        }
        Some(Commands::Init { command, output }) => {
            analyze::run_init(&command, output.as_ref())?;
        }
        None => {
            if cli.args.is_empty() {
                eprintln!("Usage: ribbit -- <command> [args...]");
                eprintln!("       ribbit replay <recording-path>");
                eprintln!("       ribbit list");
                eprintln!("       ribbit analyze <recording-path>");
                eprintln!("       ribbit init -- <command> [args...]");
                std::process::exit(1);
            }
            let result = record::run(&cli.args)?;
            std::process::exit(result.exit_code);
        }
    }

    Ok(())
}

fn list_recordings() -> Result<()> {
    let ribbit_dir = types::get_ribbit_dir()?;

    if !ribbit_dir.exists() {
        println!("No recordings found.");
        return Ok(());
    }

    let mut entries: Vec<_> = std::fs::read_dir(&ribbit_dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map_or(false, |ext| ext == "json"))
        .collect();

    entries.sort_by_key(|e| std::cmp::Reverse(e.metadata().ok().and_then(|m| m.modified().ok())));

    if entries.is_empty() {
        println!("No recordings found.");
        return Ok(());
    }

    println!("Recent recordings:");
    for entry in entries.iter().take(20) {
        println!("  {}", entry.path().display());
    }

    Ok(())
}
