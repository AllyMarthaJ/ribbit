mod analyze;
mod config;
mod export;
mod grouped;
mod replay;

use anyhow::Result;
use ribbit_lib::get_ribbit_dir;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ViewMode {
    /// Raw terminal output with minimal UI
    Plain,
    /// Sequential output with progress bar
    Linear,
    /// Organized into collapsible groups (requires config)
    Grouped,
}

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
        /// View mode (plain, linear, grouped)
        #[arg(long, short, value_enum)]
        view: Option<ViewMode>,
        /// Follow output (auto-scroll to bottom, useful for log-style output)
        #[arg(long, short)]
        follow: bool,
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
    /// Export a recording as MP4 video
    Export {
        /// Path to the recording file
        recording: PathBuf,
        /// Output path (default: recording_name.mp4)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Frame rate (default: 60)
        #[arg(long, default_value = "60")]
        fps: u32,
        /// Font size in pixels (default: 14)
        #[arg(long, default_value = "14")]
        font_size: f32,
        /// Path to a custom TTF font file (default: embedded Iosevka)
        #[arg(long)]
        font: Option<PathBuf>,
        /// View mode (plain, linear, grouped)
        #[arg(long, short, value_enum)]
        view: Option<ViewMode>,
        /// Follow output (auto-scroll to bottom, useful for log-style output)
        #[arg(long, short = 'F')]
        follow: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Replay { path, view, follow }) => {
            replay::run(&path, view, follow)?;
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
        Some(Commands::Export {
            recording,
            output,
            fps,
            font_size,
            font,
            view,
            follow,
        }) => {
            let output_path = output.unwrap_or_else(|| recording.with_extension("mp4"));
            let config = export::ExportConfig { fps, font_size, font_path: font, view, follow };
            export::run_export(&recording, &output_path, config)?;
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
            let result = ribbit_lib::record(&cli.args)?;
            std::process::exit(result.exit_code);
        }
    }

    Ok(())
}

fn list_recordings() -> Result<()> {
    let ribbit_dir = get_ribbit_dir()?;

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
