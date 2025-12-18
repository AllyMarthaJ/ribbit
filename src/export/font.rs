use anyhow::Result;
use fontdue::{Font, FontSettings};
use image::{Rgb, RgbImage};
use ratatui::style::Modifier;
use std::path::Path;

// Embed JetBrains Mono as default font
const JETBRAINS_MONO: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");

pub struct FontRenderer {
    font: Font,
    font_bold: Option<Font>,
    pub font_size: f32,
    pub cell_width: u32,
    pub cell_height: u32,
}

impl FontRenderer {
    pub fn new(font_size: f32, font_path: Option<&Path>) -> Result<Self> {
        let font = if let Some(path) = font_path {
            let font_data = std::fs::read(path)
                .map_err(|e| anyhow::anyhow!("Failed to read font file {}: {}", path.display(), e))?;
            Font::from_bytes(font_data, FontSettings::default())
                .map_err(|e| anyhow::anyhow!("Failed to load font from {}: {}", path.display(), e))?
        } else {
            Font::from_bytes(JETBRAINS_MONO, FontSettings::default())
                .map_err(|e| anyhow::anyhow!("Failed to load embedded font: {}", e))?
        };

        // Try to load bold variant (optional)
        let font_bold = None; // Could load bold variant if bundled

        // Calculate cell dimensions based on font metrics
        // Rasterize a reference character to get dimensions
        let (metrics, _) = font.rasterize('M', font_size);
        let cell_width = metrics.advance_width.ceil() as u32;
        let cell_height = (font_size * 1.4) as u32; // Line height ~1.4x font size

        Ok(Self {
            font,
            font_bold,
            font_size,
            cell_width,
            cell_height,
        })
    }

    /// Render a single character to an image at the specified position
    pub fn render_char(
        &self,
        img: &mut RgbImage,
        ch: char,
        x: u32,
        y: u32,
        fg: (u8, u8, u8),
        bg: (u8, u8, u8),
        modifiers: Modifier,
    ) {
        // Fill background
        for dy in 0..self.cell_height {
            for dx in 0..self.cell_width {
                let px = x + dx;
                let py = y + dy;
                if px < img.width() && py < img.height() {
                    img.put_pixel(px, py, Rgb([bg.0, bg.1, bg.2]));
                }
            }
        }

        // Skip rendering for space characters
        if ch == ' ' || ch == '\0' {
            return;
        }

        // Select font based on modifiers
        let font = if modifiers.contains(Modifier::BOLD) {
            self.font_bold.as_ref().unwrap_or(&self.font)
        } else {
            &self.font
        };

        // Rasterize the character
        let (metrics, bitmap) = font.rasterize(ch, self.font_size);

        // Calculate baseline offset
        let baseline_y = (self.cell_height as f32 * 0.8) as i32;
        let glyph_y = baseline_y - metrics.height as i32 - metrics.ymin;

        // Render the glyph
        for (i, &coverage) in bitmap.iter().enumerate() {
            let gx = (i % metrics.width) as i32;
            let gy = (i / metrics.width) as i32;

            let px = x as i32 + gx + metrics.xmin;
            let py = y as i32 + gy + glyph_y;

            if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                let alpha = coverage as f32 / 255.0;

                // Blend foreground with background based on coverage
                let r = (fg.0 as f32 * alpha + bg.0 as f32 * (1.0 - alpha)) as u8;
                let g = (fg.1 as f32 * alpha + bg.1 as f32 * (1.0 - alpha)) as u8;
                let b = (fg.2 as f32 * alpha + bg.2 as f32 * (1.0 - alpha)) as u8;

                img.put_pixel(px as u32, py as u32, Rgb([r, g, b]));
            }
        }

        // Apply underline if needed
        if modifiers.contains(Modifier::UNDERLINED) {
            let underline_y = y + self.cell_height - 2;
            if underline_y < img.height() {
                for dx in 0..self.cell_width {
                    let px = x + dx;
                    if px < img.width() {
                        img.put_pixel(px, underline_y, Rgb([fg.0, fg.1, fg.2]));
                    }
                }
            }
        }

        // Apply strikethrough if needed
        if modifiers.contains(Modifier::CROSSED_OUT) {
            let strike_y = y + self.cell_height / 2;
            if strike_y < img.height() {
                for dx in 0..self.cell_width {
                    let px = x + dx;
                    if px < img.width() {
                        img.put_pixel(px, strike_y, Rgb([fg.0, fg.1, fg.2]));
                    }
                }
            }
        }
    }

    /// Render a string at position
    pub fn render_text(
        &self,
        img: &mut RgbImage,
        text: &str,
        x: u32,
        y: u32,
        fg: (u8, u8, u8),
        bg: (u8, u8, u8),
        modifiers: Modifier,
    ) {
        let mut curr_x = x;
        for ch in text.chars() {
            self.render_char(img, ch, curr_x, y, fg, bg, modifiers);
            curr_x += self.cell_width;
        }
    }
}
