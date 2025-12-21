use anyhow::{Context, Result};
use image::RgbImage;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::thread;

pub struct FfmpegEncoder {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    frame_count: u64,
    stderr_rx: Option<mpsc::Receiver<String>>,
    expected_width: u32,
    expected_height: u32,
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

        // Capture stderr in background thread so we can report errors
        let stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel();
        if let Some(stderr) = stderr {
            thread::spawn(move || {
                let reader = BufReader::new(stderr);
                let mut lines = Vec::new();
                for line in reader.lines().map_while(Result::ok) {
                    lines.push(line);
                }
                let _ = tx.send(lines.join("\n"));
            });
        }

        Ok(Self {
            child: Some(child),
            stdin: Some(stdin),
            frame_count: 0,
            stderr_rx: Some(rx),
            expected_width: width,
            expected_height: height,
        })
    }

    /// Write a raw RGB frame to the encoder
    pub fn write_frame(&mut self, frame: &RgbImage) -> Result<()> {
        // Validate frame dimensions
        if frame.width() != self.expected_width || frame.height() != self.expected_height {
            anyhow::bail!(
                "Frame dimensions {}x{} don't match expected {}x{}",
                frame.width(),
                frame.height(),
                self.expected_width,
                self.expected_height
            );
        }

        if let Some(ref mut stdin) = self.stdin {
            if let Err(e) = stdin.write_all(frame.as_raw()) {
                // Try to get ffmpeg's error output
                let stderr_msg = self
                    .stderr_rx
                    .as_ref()
                    .and_then(|rx| rx.try_recv().ok())
                    .unwrap_or_default();

                if stderr_msg.is_empty() {
                    return Err(e).context("Failed to write frame to ffmpeg");
                } else {
                    anyhow::bail!("ffmpeg error: {}\n\nWrite error: {}", stderr_msg, e);
                }
            }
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
