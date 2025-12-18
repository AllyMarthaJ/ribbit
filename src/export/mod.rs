mod ffmpeg;
mod font;
mod renderer;

use anyhow::{Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::path::{Path, PathBuf};

use crate::config::CommandConfig;
use crate::replay::{ui_grouped, ui_linear, GroupedApp, LinearApp};
use crate::types::Recording;

use ffmpeg::FfmpegEncoder;
use renderer::BufferRenderer;

/// Export configuration
pub struct ExportConfig {
    pub fps: u32,
    pub font_size: f32,
    pub font_path: Option<PathBuf>,
    pub linear: bool,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            fps: 60,
            font_size: 14.0,
            font_path: None,
            linear: false,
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

    // Check if we have a config for grouped view (unless linear mode is forced)
    let command_config = if config.linear {
        None
    } else {
        let command_name = recording
            .command
            .first()
            .map(|s| s.as_str())
            .unwrap_or("unknown");
        CommandConfig::load(command_name)
    };

    // Create renderer
    let renderer = BufferRenderer::new(cols, rows, config.font_size, config.font_path.as_deref())?;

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

    // Run export based on whether we have a grouped config
    if let Some(cfg) = command_config {
        export_grouped(&recording, cfg, &renderer, &mut encoder, frame_duration_ms, &pb)?;
    } else {
        export_linear(&recording, &renderer, &mut encoder, frame_duration_ms, &pb)?;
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

/// Export using linear view
fn export_linear(
    recording: &Recording,
    renderer: &BufferRenderer,
    encoder: &mut FfmpegEncoder,
    frame_duration_ms: u64,
    pb: &ProgressBar,
) -> Result<()> {
    let cols = recording.terminal_size.cols;
    let rows = recording.terminal_size.rows;

    // Create app state
    let mut app = LinearApp::new(recording.clone());

    // Create terminal with TestBackend for headless rendering
    let backend = TestBackend::new(cols, rows);
    let mut terminal = Terminal::new(backend)?;

    let mut position_ms: u64 = 0;

    while position_ms <= recording.duration_ms {
        // Seek to current position
        app.seek_to(position_ms);

        // Render frame to TestBackend
        terminal.draw(|f| ui_linear(f, &mut app))?;

        // Get the rendered buffer
        let buffer = terminal.backend().buffer();

        // Convert to image
        let frame = renderer.buffer_to_image(buffer);

        // Write to encoder
        encoder.write_frame(&frame)?;

        // Advance time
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

    // Create app state
    let mut app = GroupedApp::new(recording.clone(), config);

    // Create terminal with TestBackend for headless rendering
    let backend = TestBackend::new(cols, rows);
    let mut terminal = Terminal::new(backend)?;

    let mut position_ms: u64 = 0;

    while position_ms <= recording.duration_ms {
        // Seek to current position
        app.seek_to(position_ms);

        // Render frame to TestBackend
        terminal.draw(|f| ui_grouped(f, &mut app))?;

        // Get the rendered buffer
        let buffer = terminal.backend().buffer();

        // Convert to image
        let frame = renderer.buffer_to_image(buffer);

        // Write to encoder
        encoder.write_frame(&frame)?;

        // Advance time
        position_ms += frame_duration_ms;
        pb.inc(1);
    }

    Ok(())
}
