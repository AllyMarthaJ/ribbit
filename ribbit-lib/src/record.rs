use crate::types::{generate_recording_path, Recording, TerminalSize};
use anyhow::Result;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Recording result containing the path and exit code
pub struct RecordingResult {
    pub path: PathBuf,
    pub exit_code: i32,
}

pub fn run(args: &[String]) -> Result<RecordingResult> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let terminal_size = TerminalSize { cols, rows };

    let recording_path = generate_recording_path(args)?;
    let recording = Arc::new(Mutex::new(Recording::new(args.to_vec(), terminal_size)));

    // Set up the PTY
    let pty_system = native_pty_system();
    let pair = pty_system.openpty(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    })?;

    // Build the command
    let mut cmd = CommandBuilder::new(&args[0]);
    if args.len() > 1 {
        cmd.args(&args[1..]);
    }

    // Inherit current working directory
    if let Ok(cwd) = std::env::current_dir() {
        cmd.cwd(cwd);
    }

    // Inherit environment, ensuring TERM is set for color support
    for (key, value) in std::env::vars() {
        cmd.env(key, value);
    }
    // Ensure TERM is set if not present
    if std::env::var("TERM").is_err() {
        cmd.env("TERM", "xterm-256color");
    }

    // Spawn the child process
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);

    let master = pair.master;

    // Only enable raw mode if stdin is a terminal
    let is_tty = std::io::stdin().is_terminal();
    let raw_guard = if is_tty {
        Some(RawModeGuard::new()?)
    } else {
        None
    };

    // Clone the master for reading
    let mut master_reader = master.try_clone_reader()?;
    let master_writer = master.take_writer()?;

    // Flag to signal threads to stop
    let running = Arc::new(AtomicBool::new(true));

    // Start time for both threads
    let start_time = Instant::now();

    // Handle stdin in a separate thread (only if stdin is a terminal)
    let stdin_thread = if is_tty {
        let running = Arc::clone(&running);
        let stdin_recording = Arc::clone(&recording);
        let mut master_writer = master_writer;

        Some(std::thread::spawn(move || {
            let mut stdin = std::io::stdin();
            let mut buf = [0u8; 1024];

            while running.load(Ordering::Relaxed) {
                match stdin.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let elapsed = start_time.elapsed().as_millis() as u64;
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();

                        // Record the input
                        if let Ok(mut rec) = stdin_recording.lock() {
                            rec.add_input_event(elapsed, data);
                        }

                        if master_writer.write_all(&buf[..n]).is_err() {
                            break;
                        }
                        let _ = master_writer.flush();
                    }
                    Err(_) => break,
                }
            }
        }))
    } else {
        drop(master_writer);
        None
    };

    // Read output in a separate thread
    let reader_recording = Arc::clone(&recording);

    let reader_thread = std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        let mut buf = [0u8; 4096];
        let mut first_read = true;

        loop {
            match master_reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let elapsed = start_time.elapsed().as_millis() as u64;

                    // Filter out PTY initialization noise on first read
                    let output_bytes = if first_read {
                        first_read = false;
                        filter_pty_noise(&buf[..n])
                    } else {
                        buf[..n].to_vec()
                    };

                    if output_bytes.is_empty() {
                        continue;
                    }

                    let data = String::from_utf8_lossy(&output_bytes).to_string();

                    if let Ok(mut rec) = reader_recording.lock() {
                        rec.add_event(elapsed, data);
                    }

                    let _ = stdout.write_all(&output_bytes);
                    let _ = stdout.flush();
                }
                Err(_) => break,
            }
        }
    });

    // Wait for the child to exit
    let status = child.wait()?;

    // Signal stdin thread to stop
    running.store(false, Ordering::Relaxed);

    // Drop master to close PTY and unblock the reader
    drop(master);

    // Wait for reader thread
    let _ = reader_thread.join();

    // Don't wait for stdin thread - it might be blocked on read
    // Just let it terminate when the process exits
    drop(stdin_thread);

    // Disable raw mode before printing
    drop(raw_guard);

    // Finalize recording
    let exit_code = status.exit_code() as i32;
    {
        let mut rec = recording.lock().unwrap();
        rec.exit_code = Some(exit_code);
        rec.duration_ms = start_time.elapsed().as_millis() as u64;
        rec.save(&recording_path)?;
    }

    // Reset cursor to start of line and clear any garbage before printing
    eprint!("\r\x1b[K");
    eprintln!("[Recording saved to {}]", recording_path.display());

    Ok(RecordingResult {
        path: recording_path,
        exit_code,
    })
}

/// RAII guard for terminal raw mode
struct RawModeGuard;

impl RawModeGuard {
    fn new() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Filter out PTY initialization noise (control characters like ^D, stray CR/LF, backspaces)
fn filter_pty_noise(data: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(data.len());
    let mut i = 0;

    while i < data.len() {
        let b = data[i];

        // Skip literal "^D" sequence (caret + D)
        if b == b'^' && i + 1 < data.len() && data[i + 1] == b'D' {
            i += 2;
            continue;
        }

        match b {
            // Skip EOT (^D), backspace, and other control chars that aren't useful
            0x04 | 0x08 => {
                i += 1;
            }
            // Skip CR if it's at the start or followed by nothing useful
            0x0D => {
                // Keep CR if followed by LF (normal line ending) and there's content after
                if i + 1 < data.len() && data[i + 1] == 0x0A {
                    // Check if there's actual content after CR LF
                    let has_content = data[i + 2..].iter().any(|&c| c >= 0x20 || c == 0x1B);
                    if has_content {
                        result.push(b);
                    }
                }
                i += 1;
            }
            // Skip LF at start if no content follows
            0x0A if result.is_empty() => {
                let has_content = data[i + 1..].iter().any(|&c| c >= 0x20 || c == 0x1B);
                if has_content {
                    result.push(b);
                }
                i += 1;
            }
            _ => {
                result.push(b);
                i += 1;
            }
        }
    }

    // If result is only whitespace, return empty
    if result.iter().all(|&b| b == b'\r' || b == b'\n' || b == b' ' || b == b'\t') {
        return Vec::new();
    }

    result
}
