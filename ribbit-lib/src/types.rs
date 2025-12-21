use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recording {
    pub version: u32,
    pub command: Vec<String>,
    pub start_time: String,
    pub terminal_size: TerminalSize,
    pub events: Vec<OutputEvent>,
    #[serde(default)]
    pub input_events: Vec<InputEvent>,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputEvent {
    /// Milliseconds since recording start
    pub time_ms: u64,
    /// The output data (may contain ANSI escape sequences)
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputEvent {
    /// Milliseconds since recording start
    pub time_ms: u64,
    /// The input data (raw bytes from stdin)
    pub data: String,
}

impl Recording {
    pub fn new(command: Vec<String>, terminal_size: TerminalSize) -> Self {
        Self {
            version: 1,
            command,
            start_time: chrono::Local::now().to_rfc3339(),
            terminal_size,
            events: Vec::new(),
            input_events: Vec::new(),
            exit_code: None,
            duration_ms: 0,
        }
    }

    pub fn add_event(&mut self, time_ms: u64, data: String) {
        self.events.push(OutputEvent { time_ms, data });
    }

    pub fn add_input_event(&mut self, time_ms: u64, data: String) {
        self.input_events.push(InputEvent { time_ms, data });
    }

    pub fn save(&self, path: &PathBuf) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    pub fn load(path: &PathBuf) -> Result<Self> {
        let json = std::fs::read_to_string(path)?;
        let recording: Recording = serde_json::from_str(&json)?;
        Ok(recording)
    }
}

pub fn get_ribbit_dir() -> Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("Could not find home directory"))?;
    Ok(home.join(".ribbit"))
}

pub fn generate_recording_path(command: &[String]) -> Result<PathBuf> {
    let ribbit_dir = get_ribbit_dir()?;
    std::fs::create_dir_all(&ribbit_dir)?;

    let now = chrono::Local::now();
    let timestamp = now.format("%Y%m%d%H%M%S").to_string();

    // Get a short name from the command
    let cmd_name = command
        .first()
        .map(|s| {
            PathBuf::from(s)
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_else(|| s.clone())
        })
        .unwrap_or_else(|| "unknown".to_string());

    // Find a unique sequence number
    let mut seq = 1;
    loop {
        let filename = format!("{}-{:03}-{}.json", timestamp, seq, cmd_name);
        let path = ribbit_dir.join(&filename);
        if !path.exists() {
            return Ok(path);
        }
        seq += 1;
        if seq > 999 {
            anyhow::bail!("Too many recordings with the same timestamp");
        }
    }
}
