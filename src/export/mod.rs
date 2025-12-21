use anyhow::{Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::path::{Path, PathBuf};

use crate::config::CommandConfig;
use crate::replay::{ui_grouped, ui_linear, ui_plain, GroupedApp, LinearApp, PlainApp, SURFACE, TEXT};
use crate::ViewMode;
use ribbit_lib::export::{BufferRenderer, FfmpegEncoder};
use ribbit_lib::Recording;

/// Export configuration
pub struct ExportConfig {
    pub fps: u32,
    pub font_size: f32,
    pub font_path: Option<PathBuf>,
    pub view: Option<ViewMode>,
    pub follow: bool,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            fps: 60,
            font_size: 14.0,
            font_path: None,
            view: None,
            follow: false,
        }
    }
}

/// Main export entry point
pub fn run_export(recording_path: &Path, output_path: &Path, config: ExportConfig) -> Result<()> {
    // Check ffmpeg availability
    if !FfmpegEncoder::is_available() {
        anyhow::bail!(
            "ffmpeg not found in PATH. Please install ffmpeg to export videos.\n\
             On macOS: brew install ffmpeg\n\
             On Ubuntu: sudo apt install ffmpeg\n\
             On Windows: choco install ffmpeg"
        );
    }

    // Load recording
    let recording = Recording::load(&recording_path.to_path_buf())
        .with_context(|| format!("Failed to load recording from {}", recording_path.display()))?;

    // Determine terminal size for the buffer
    let cols = recording.terminal_size.cols;
    let rows = recording.terminal_size.rows;

    // Check if we have a config for grouped view
    let command_name = recording
        .command
        .first()
        .map(|s| s.as_str())
        .unwrap_or("unknown");
    let command_config = CommandConfig::load(command_name);

    // Determine view mode
    let view_mode = config.view.unwrap_or_else(|| {
        if command_config.is_some() {
            ViewMode::Grouped
        } else {
            ViewMode::Linear
        }
    });

    // Create renderer with theme colors
    let renderer = BufferRenderer::with_colors(
        cols,
        rows,
        config.font_size,
        config.font_path.as_deref(),
        TEXT,
        SURFACE,
    )?;

    // Create encoder
    let mut encoder = FfmpegEncoder::new(output_path, renderer.width, renderer.height, config.fps)?;

    // Calculate frame timing
    let frame_duration_ms = 1000 / config.fps as u64;
    let total_frames = (recording.duration_ms / frame_duration_ms) + 1;

    // Create progress bar
    let pb = ProgressBar::new(total_frames);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.cyan} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} frames ({eta})")
            .unwrap()
            .progress_chars("=>-"),
    );

    // Run export based on view mode
    match view_mode {
        ViewMode::Plain => {
            export_plain(&recording, &renderer, &mut encoder, frame_duration_ms, &pb)?;
        }
        ViewMode::Linear => {
            export_linear(&recording, &renderer, &mut encoder, frame_duration_ms, &pb, config.follow)?;
        }
        ViewMode::Grouped => {
            if let Some(cfg) = command_config {
                export_grouped(&recording, cfg, &renderer, &mut encoder, frame_duration_ms, &pb)?;
            } else {
                // Fall back to linear if no config
                export_linear(&recording, &renderer, &mut encoder, frame_duration_ms, &pb, config.follow)?;
            }
        }
    }

    // Finish encoding
    pb.finish_with_message("Encoding complete");
    encoder.finish()?;

    println!(
        "Video exported to: {} ({} frames)",
        output_path.display(),
        total_frames
    );

    Ok(())
}

/// Export using plain view (minimal UI)
fn export_plain(
    recording: &Recording,
    renderer: &BufferRenderer,
    encoder: &mut FfmpegEncoder,
    frame_duration_ms: u64,
    pb: &ProgressBar,
) -> Result<()> {
    let cols = recording.terminal_size.cols;
    let rows = recording.terminal_size.rows;

    let mut app = PlainApp::new(recording.clone());

    let backend = TestBackend::new(cols, rows);
    let mut terminal = Terminal::new(backend)?;

    let mut position_ms: u64 = 0;

    while position_ms <= recording.duration_ms {
        app.seek_to(position_ms);
        terminal.draw(|f| ui_plain(f, &mut app))?;

        let buffer = terminal.backend().buffer();
        let frame = renderer.buffer_to_image(buffer);
        encoder.write_frame(&frame)?;

        position_ms += frame_duration_ms;
        pb.inc(1);
    }

    Ok(())
}

/// Export using linear view
fn export_linear(
    recording: &Recording,
    renderer: &BufferRenderer,
    encoder: &mut FfmpegEncoder,
    frame_duration_ms: u64,
    pb: &ProgressBar,
    follow: bool,
) -> Result<()> {
    let cols = recording.terminal_size.cols;
    let rows = recording.terminal_size.rows;

    let mut app = LinearApp::new(recording.clone());
    app.follow_output = follow;

    let backend = TestBackend::new(cols, rows);
    let mut terminal = Terminal::new(backend)?;

    let mut position_ms: u64 = 0;

    while position_ms <= recording.duration_ms {
        app.seek_to(position_ms);
        terminal.draw(|f| ui_linear(f, &mut app))?;

        let buffer = terminal.backend().buffer();
        let frame = renderer.buffer_to_image(buffer);
        encoder.write_frame(&frame)?;

        position_ms += frame_duration_ms;
        pb.inc(1);
    }

    Ok(())
}

/// Export using grouped view
fn export_grouped(
    recording: &Recording,
    config: CommandConfig,
    renderer: &BufferRenderer,
    encoder: &mut FfmpegEncoder,
    frame_duration_ms: u64,
    pb: &ProgressBar,
) -> Result<()> {
    let cols = recording.terminal_size.cols;
    let rows = recording.terminal_size.rows;

    let mut app = GroupedApp::new(recording.clone(), config);

    let backend = TestBackend::new(cols, rows);
    let mut terminal = Terminal::new(backend)?;

    let mut position_ms: u64 = 0;

    while position_ms <= recording.duration_ms {
        app.seek_to(position_ms);
        terminal.draw(|f| ui_grouped(f, &mut app))?;

        let buffer = terminal.backend().buffer();
        let frame = renderer.buffer_to_image(buffer);
        encoder.write_frame(&frame)?;

        position_ms += frame_duration_ms;
        pb.inc(1);
    }

    Ok(())
}
