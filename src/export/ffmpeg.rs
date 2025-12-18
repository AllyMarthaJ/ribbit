use anyhow::{Context, Result};
use image::RgbImage;
use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};

pub struct FfmpegEncoder {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    frame_count: u64,
}

impl FfmpegEncoder {
    /// Check if ffmpeg is available in PATH
    pub fn is_available() -> bool {
        which::which("ffmpeg").is_ok()
    }

    /// Spawn ffmpeg process for raw RGB input
    pub fn new(output_path: &Path, width: u32, height: u32, fps: u32) -> Result<Self> {
        let mut child = Command::new("ffmpeg")
            .args([
                "-y",                                        // Overwrite output
                "-f", "rawvideo",                            // Input format
                "-pixel_format", "rgb24",                    // RGB format
                "-video_size", &format!("{}x{}", width, height),
                "-framerate", &fps.to_string(),
                "-i", "-",                                   // Read from stdin
                "-c:v", "libx264",                           // H.264 codec
                "-preset", "medium",                         // Encoding speed/quality tradeoff
                "-crf", "23",                                // Quality (lower = better, 18-28 typical)
                "-pix_fmt", "yuv420p",                       // Output pixel format for compatibility
            ])
            .arg(output_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("Failed to spawn ffmpeg. Is ffmpeg installed?")?;

        let stdin = child
            .stdin
            .take()
            .context("Failed to capture ffmpeg stdin")?;

        Ok(Self {
            child: Some(child),
            stdin: Some(stdin),
            frame_count: 0,
        })
    }

    /// Write a raw RGB frame to the encoder
    pub fn write_frame(&mut self, frame: &RgbImage) -> Result<()> {
        if let Some(ref mut stdin) = self.stdin {
            stdin
                .write_all(frame.as_raw())
                .context("Failed to write frame to ffmpeg")?;
            self.frame_count += 1;
        }
        Ok(())
    }

    /// Get the number of frames written
    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// Finish encoding and wait for ffmpeg to complete
    pub fn finish(mut self) -> Result<()> {
        // Close stdin to signal EOF to ffmpeg
        drop(self.stdin.take());

        if let Some(child) = self.child.take() {
            let output = child
                .wait_with_output()
                .context("Failed to wait for ffmpeg")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("ffmpeg failed with status {}: {}", output.status, stderr);
            }
        }

        Ok(())
    }
}

impl Drop for FfmpegEncoder {
    fn drop(&mut self) {
        // Ensure ffmpeg is killed if dropped without finishing
        if let Some(ref mut child) = self.child {
            let _ = child.kill();
        }
    }
}
