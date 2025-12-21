//! Video export functionality
//!
//! Provides building blocks for rendering terminal buffers to images and encoding video.

mod ffmpeg;
mod font;
mod renderer;

pub use ffmpeg::FfmpegEncoder;
pub use font::FontRenderer;
pub use renderer::{BufferRenderer, color_to_rgb};

use std::path::PathBuf;

/// Export configuration
#[derive(Debug, Clone)]
pub struct ExportConfig {
    pub fps: u32,
    pub font_size: f32,
    pub font_path: Option<PathBuf>,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            fps: 60,
            font_size: 14.0,
            font_path: None,
        }
    }
}
