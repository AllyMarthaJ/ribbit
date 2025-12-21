use anyhow::Result;
use image::{Rgb, RgbImage};
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use std::path::Path;

use super::font::FontRenderer;

// Default terminal colors
const DEFAULT_FG: Color = Color::Rgb(248, 248, 242);  // Off-white
const DEFAULT_BG: Color = Color::Rgb(40, 42, 54);     // Dark purple-gray

pub struct BufferRenderer {
    font: FontRenderer,
    pub width: u32,
    pub height: u32,
    default_fg: (u8, u8, u8),
    default_bg: (u8, u8, u8),
}

impl BufferRenderer {
    pub fn new(cols: u16, rows: u16, font_size: f32, font_path: Option<&Path>) -> Result<Self> {
        Self::with_colors(cols, rows, font_size, font_path, DEFAULT_FG, DEFAULT_BG)
    }

    pub fn with_colors(
        cols: u16,
        rows: u16,
        font_size: f32,
        font_path: Option<&Path>,
        fg: Color,
        bg: Color,
    ) -> Result<Self> {
        let font = FontRenderer::new(font_size, font_path)?;

        // Ensure even dimensions for video encoding (libx264 yuv420p requires this)
        let width = {
            let w = cols as u32 * font.cell_width;
            if w % 2 == 1 { w + 1 } else { w }
        };
        let height = {
            let h = rows as u32 * font.cell_height;
            if h % 2 == 1 { h + 1 } else { h }
        };

        let default_fg = color_to_rgb(fg);
        let default_bg = color_to_rgb(bg);

        Ok(Self {
            font,
            width,
            height,
            default_fg,
            default_bg,
        })
    }

    /// Convert a Ratatui Buffer to an RGB image
    pub fn buffer_to_image(&self, buffer: &Buffer) -> RgbImage {
        let mut img = RgbImage::new(self.width, self.height);

        // Fill with default background
        for pixel in img.pixels_mut() {
            *pixel = Rgb([self.default_bg.0, self.default_bg.1, self.default_bg.2]);
        }

        let area = buffer.area;

        for y in 0..area.height {
            for x in 0..area.width {
                let cell = buffer.cell((x, y)).unwrap();

                let px = x as u32 * self.font.cell_width;
                let py = y as u32 * self.font.cell_height;

                let fg = color_to_rgb(cell.fg);
                let bg = color_to_rgb(cell.bg);

                // Get the character - use first char of symbol
                let ch = cell.symbol().chars().next().unwrap_or(' ');

                self.font
                    .render_char(&mut img, ch, px, py, fg, bg, cell.modifier);
            }
        }

        img
    }
}

/// Convert a Ratatui Color to RGB tuple
pub fn color_to_rgb(color: Color) -> (u8, u8, u8) {
    match color {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black => (0, 0, 0),
        Color::Red => (205, 49, 49),
        Color::Green => (13, 188, 121),
        Color::Yellow => (229, 229, 16),
        Color::Blue => (36, 114, 200),
        Color::Magenta => (188, 63, 188),
        Color::Cyan => (17, 168, 205),
        Color::Gray => (128, 128, 128),
        Color::DarkGray => (102, 102, 102),
        Color::LightRed => (241, 76, 76),
        Color::LightGreen => (35, 209, 139),
        Color::LightYellow => (245, 245, 67),
        Color::LightBlue => (59, 142, 234),
        Color::LightMagenta => (214, 112, 214),
        Color::LightCyan => (41, 184, 219),
        Color::White => (229, 229, 229),
        Color::Indexed(i) => indexed_color_to_rgb(i),
        Color::Reset => (248, 248, 242), // Default text color
    }
}

/// Convert 256-color index to RGB
fn indexed_color_to_rgb(index: u8) -> (u8, u8, u8) {
    match index {
        // Standard colors (0-7)
        0 => (0, 0, 0),       // Black
        1 => (128, 0, 0),     // Red
        2 => (0, 128, 0),     // Green
        3 => (128, 128, 0),   // Yellow
        4 => (0, 0, 128),     // Blue
        5 => (128, 0, 128),   // Magenta
        6 => (0, 128, 128),   // Cyan
        7 => (192, 192, 192), // White

        // High intensity colors (8-15)
        8 => (128, 128, 128),  // Bright Black (Gray)
        9 => (255, 0, 0),      // Bright Red
        10 => (0, 255, 0),     // Bright Green
        11 => (255, 255, 0),   // Bright Yellow
        12 => (0, 0, 255),     // Bright Blue
        13 => (255, 0, 255),   // Bright Magenta
        14 => (0, 255, 255),   // Bright Cyan
        15 => (255, 255, 255), // Bright White

        // 216 color cube (16-231)
        16..=231 => {
            let index = index - 16;
            let r = index / 36;
            let g = (index % 36) / 6;
            let b = index % 6;
            (
                if r > 0 { r * 40 + 55 } else { 0 },
                if g > 0 { g * 40 + 55 } else { 0 },
                if b > 0 { b * 40 + 55 } else { 0 },
            )
        }

        // Grayscale (232-255)
        232..=255 => {
            let gray = (index - 232) * 10 + 8;
            (gray, gray, gray)
        }
    }
}
