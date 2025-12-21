//! ribbit-lib - Terminal recording, emulation, and video export
//!
//! This library provides:
//! - Terminal emulation with ANSI escape sequence support
//! - PTY-based terminal session recording
//! - Video export via ffmpeg
//!
//! # Example
//!
//! ```no_run
//! use ribbit_lib::{Recording, TerminalEmulator};
//!
//! // Load a recording
//! let recording = Recording::load(&"session.json".into()).unwrap();
//!
//! // Create an emulator and replay events
//! let mut emu = TerminalEmulator::new(80, 24);
//! for event in &recording.events {
//!     emu.process(&event.data);
//! }
//!
//! // Render to ratatui Lines
//! let lines = emu.render();
//! ```

mod types;
mod terminal;
mod record;
pub mod export;

pub use types::{Recording, TerminalSize, OutputEvent, InputEvent, get_ribbit_dir, generate_recording_path};
pub use terminal::{TerminalEmulator, Cell};
pub use record::{run as record, RecordingResult};
