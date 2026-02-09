use crate::config::CommandConfig;
use crate::grouped::{Group, GroupedRecording};
use crate::ViewMode;
use ribbit_lib::{Recording, TerminalEmulator};
use anyhow::{Context, Result};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols,
    text::{Line, Span},
    widgets::{Block, Borders, Padding, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState},
    Frame, Terminal,
};
use std::collections::HashSet;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::{Duration, Instant};

// Color palette - public for export module
pub const ACCENT: Color = Color::Rgb(139, 233, 253);      // Cyan
pub const ACCENT_DIM: Color = Color::Rgb(98, 163, 178);   // Dimmed cyan
pub const SUCCESS: Color = Color::Rgb(80, 250, 123);      // Green
pub const WARNING: Color = Color::Rgb(255, 184, 108);     // Orange
pub const SURFACE: Color = Color::Rgb(40, 42, 54);        // Dark purple-gray
pub const SURFACE_BRIGHT: Color = Color::Rgb(68, 71, 90); // Lighter surface
pub const TEXT: Color = Color::Rgb(248, 248, 242);        // Off-white
pub const TEXT_DIM: Color = Color::Rgb(98, 114, 164);     // Muted purple-gray
pub const BORDER: Color = Color::Rgb(68, 71, 90);         // Border color
pub const HIGHLIGHT_BG: Color = Color::Rgb(55, 58, 75);   // Highlighted row background

// Spinner characters for loading animation
const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// Format raw input bytes into displayable keystroke representation
pub fn format_keystroke(data: &str) -> String {
    let bytes = data.as_bytes();

    if bytes.is_empty() {
        return String::new();
    }

    // Handle escape sequences
    if bytes[0] == 0x1b {
        if bytes.len() == 1 {
            return "Esc".to_string();
        }

        // Filter out terminal response sequences (not user input)
        // These are responses from the terminal to application queries
        match bytes.get(1) {
            // DCS responses: ESC P ... (terminal capability responses)
            Some(b'P') => return String::new(),
            // CSI responses that are terminal replies, not user input
            Some(b'[') if bytes.len() > 2 => {
                // Check if this looks like a terminal response
                // Responses often have format ESC [ <numbers> R (cursor position)
                // or ESC [ > ... (DA2 response) or ESC [ ? ... $ y (DECRPM)
                let third = bytes.get(2);
                match third {
                    // ESC [ > ... - DA2 response
                    Some(b'>') => return String::new(),
                    // ESC [ ? ... - DECRPM and other private responses
                    Some(b'?') if bytes.iter().any(|&b| b == b'$' || b == b'y') => {
                        return String::new();
                    }
                    // ESC [ <digits> ; <digits> R - cursor position report
                    Some(c) if c.is_ascii_digit() => {
                        if bytes.last() == Some(&b'R') {
                            return String::new();
                        }
                    }
                    _ => {}
                }
            }
            // OSC responses: ESC ] ... (color queries, etc.)
            Some(b']') => return String::new(),
            _ => {}
        }

        if bytes.len() >= 3 && bytes[1] == b'[' {
            // CSI sequences (arrow keys, etc.)
            return match bytes.get(2) {
                Some(b'A') => "↑".to_string(),
                Some(b'B') => "↓".to_string(),
                Some(b'C') => "→".to_string(),
                Some(b'D') => "←".to_string(),
                Some(b'H') => "Home".to_string(),
                Some(b'F') => "End".to_string(),
                Some(b'3') if bytes.get(3) == Some(&b'~') => "Del".to_string(),
                Some(b'5') if bytes.get(3) == Some(&b'~') => "PgUp".to_string(),
                Some(b'6') if bytes.get(3) == Some(&b'~') => "PgDn".to_string(),
                _ => String::new(), // Unknown CSI - likely terminal response, skip
            };
        }
        // Application mode arrow keys (ESC O A/B/C/D)
        if bytes.len() >= 3 && bytes[1] == b'O' {
            return match bytes.get(2) {
                Some(b'A') => "↑".to_string(),
                Some(b'B') => "↓".to_string(),
                Some(b'C') => "→".to_string(),
                Some(b'D') => "←".to_string(),
                Some(b'H') => "Home".to_string(),
                Some(b'F') => "End".to_string(),
                Some(b'P') => "F1".to_string(),
                Some(b'Q') => "F2".to_string(),
                Some(b'R') => "F3".to_string(),
                Some(b'S') => "F4".to_string(),
                _ => String::new(),
            };
        }
        if bytes.len() == 2 {
            // Alt + key
            let ch = bytes[1] as char;
            if ch.is_ascii_alphanumeric() {
                return format!("Alt+{}", ch);
            }
        }
        // Unknown escape sequence - probably terminal response, skip
        return String::new();
    }

    // Handle control characters
    if bytes.len() == 1 {
        let b = bytes[0];
        return match b {
            0x00 => "Ctrl+@".to_string(),
            b'\t' => "Tab".to_string(),        // 0x09
            b'\n' => "⏎".to_string(),          // 0x0A
            b'\r' => "⏎".to_string(),          // 0x0D
            0x01..=0x1a => format!("Ctrl+{}", (b'A' + b - 1) as char),
            0x1b => "Esc".to_string(),
            0x1c => "Ctrl+\\".to_string(),
            0x1d => "Ctrl+]".to_string(),
            0x1e => "Ctrl+^".to_string(),
            0x1f => "Ctrl+_".to_string(),
            0x7f => "Bksp".to_string(),
            b' ' => "␣".to_string(),
            _ if b.is_ascii_graphic() => (b as char).to_string(),
            _ => format!("0x{:02x}", b),
        };
    }

    // Multi-byte: show as typed characters
    let mut result = String::new();
    for ch in data.chars() {
        match ch {
            '\r' | '\n' => result.push_str("⏎"),
            '\t' => result.push_str("→|"),
            ' ' => result.push('␣'),
            c if c.is_control() => result.push_str(&format!("^{}", (c as u8 + 0x40) as char)),
            c => result.push(c),
        }
    }
    result
}

pub fn run(path: &Path, view_mode: Option<ViewMode>, follow: bool) -> Result<()> {
    if !io::stdout().is_terminal() {
        anyhow::bail!("Replay requires an interactive terminal");
    }

    let recording = Recording::load(&path.to_path_buf())
        .with_context(|| format!("Failed to load recording from {}", path.display()))?;

    // Check if we have a config for this command (for grouped mode)
    let command_name = recording.command.first().map(|s| s.as_str()).unwrap_or("unknown");
    let config = CommandConfig::load(command_name);

    // Determine initial view mode
    let initial_mode = match view_mode {
        Some(ViewMode::Grouped) if config.is_none() => {
            eprintln!("Warning: No config found for '{}', falling back to linear view.", command_name);
            eprintln!("Run 'ribbit analyze <recording>' to generate a config for grouped view.");
            ViewMode::Linear
        }
        Some(mode) => mode,
        None => {
            if config.is_some() {
                ViewMode::Grouped
            } else {
                ViewMode::Linear
            }
        }
    };

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = run_unified_app(&mut terminal, recording, config, initial_mode, follow);

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    result
}

// =============================================================================
// Linear (original) replay mode
// =============================================================================

pub struct LinearApp {
    pub recording: Recording,
    pub position_ms: u64,
    pub speed: f64,
    pub paused: bool,
    pub emulator: TerminalEmulator,
    pub next_event_idx: usize,
    pub last_frame: Instant,
    pub show_help: bool,
    pub show_keys: bool,
    pub follow_output: bool,
}

impl LinearApp {
    pub fn new(recording: Recording) -> Self {
        let width = recording.terminal_size.cols as usize;
        let height = recording.terminal_size.rows as usize;

        Self {
            recording,
            position_ms: 0,
            speed: 1.0,
            paused: true,
            emulator: TerminalEmulator::new(width, height),
            next_event_idx: 0,
            last_frame: Instant::now(),
            show_help: false,
            show_keys: true,
            follow_output: false,
        }
    }

    /// Get recent input events (within last N ms) for keystroke overlay
    pub fn recent_inputs(&self, window_ms: u64) -> Vec<&ribbit_lib::InputEvent> {
        let start = self.position_ms.saturating_sub(window_ms);
        self.recording
            .input_events
            .iter()
            .filter(|e| e.time_ms >= start && e.time_ms <= self.position_ms)
            .collect()
    }

    pub fn duration_ms(&self) -> u64 {
        self.recording.duration_ms
    }

    pub fn progress(&self) -> f64 {
        if self.duration_ms() == 0 {
            1.0
        } else {
            self.position_ms as f64 / self.duration_ms() as f64
        }
    }

    pub fn seek_to(&mut self, position_ms: u64) {
        let target = position_ms.min(self.duration_ms());

        if target < self.position_ms {
            self.emulator.reset();
            self.next_event_idx = 0;
            self.position_ms = 0;
        }

        while self.next_event_idx < self.recording.events.len() {
            let event = &self.recording.events[self.next_event_idx];
            if event.time_ms > target {
                break;
            }
            self.emulator.process(&event.data);
            self.next_event_idx += 1;
        }

        self.position_ms = target;
    }

    pub fn update(&mut self) {
        if self.paused {
            self.last_frame = Instant::now();
            return;
        }

        let now = Instant::now();
        let delta = now.duration_since(self.last_frame);
        self.last_frame = now;

        let advance_ms = (delta.as_millis() as f64 * self.speed) as u64;
        let new_position = (self.position_ms + advance_ms).min(self.duration_ms());

        while self.next_event_idx < self.recording.events.len() {
            let event = &self.recording.events[self.next_event_idx];
            if event.time_ms > new_position {
                break;
            }
            self.emulator.process(&event.data);
            self.next_event_idx += 1;
        }

        self.position_ms = new_position;

        if self.position_ms >= self.duration_ms() {
            self.paused = true;
        }
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.last_frame = Instant::now();
    }

    fn speed_up(&mut self) {
        self.speed = (self.speed * 2.0).min(16.0);
    }

    fn speed_down(&mut self) {
        self.speed = (self.speed / 2.0).max(0.125);
    }

    fn skip_forward(&mut self) {
        self.seek_to(self.position_ms.saturating_add(5000));
    }

    fn skip_backward(&mut self) {
        self.seek_to(self.position_ms.saturating_sub(5000));
    }

    fn step_forward(&mut self) {
        for event in &self.recording.events {
            if event.time_ms > self.position_ms {
                self.seek_to(event.time_ms);
                return;
            }
        }
        self.seek_to(self.duration_ms());
    }

    fn step_backward(&mut self) {
        let mut prev_time = 0;
        for event in &self.recording.events {
            if event.time_ms >= self.position_ms {
                break;
            }
            prev_time = event.time_ms;
        }
        self.seek_to(prev_time);
    }

    fn restart(&mut self) {
        self.seek_to(0);
    }

    fn go_to_end(&mut self) {
        self.seek_to(self.duration_ms());
    }

    fn scrub(&mut self, percent: f64) {
        let target = (self.duration_ms() as f64 * percent.clamp(0.0, 1.0)) as u64;
        self.seek_to(target);
    }
}

// =============================================================================
// Plain replay mode - minimal UI, just terminal output
// =============================================================================

pub struct PlainApp {
    pub recording: Recording,
    pub position_ms: u64,
    pub speed: f64,
    pub paused: bool,
    pub emulator: TerminalEmulator,
    pub next_event_idx: usize,
    pub last_frame: Instant,
    pub show_help: bool,
}

impl PlainApp {
    pub fn new(recording: Recording) -> Self {
        let width = recording.terminal_size.cols as usize;
        let height = recording.terminal_size.rows as usize;

        Self {
            recording,
            position_ms: 0,
            speed: 1.0,
            paused: true,
            emulator: TerminalEmulator::new(width, height),
            next_event_idx: 0,
            last_frame: Instant::now(),
            show_help: false,
        }
    }

    pub fn duration_ms(&self) -> u64 {
        self.recording.duration_ms
    }

    pub fn progress(&self) -> f64 {
        if self.duration_ms() == 0 {
            1.0
        } else {
            self.position_ms as f64 / self.duration_ms() as f64
        }
    }

    pub fn seek_to(&mut self, position_ms: u64) {
        let target = position_ms.min(self.duration_ms());

        if target < self.position_ms {
            self.emulator.reset();
            self.next_event_idx = 0;
            self.position_ms = 0;
        }

        while self.next_event_idx < self.recording.events.len() {
            let event = &self.recording.events[self.next_event_idx];
            if event.time_ms > target {
                break;
            }
            self.emulator.process(&event.data);
            self.next_event_idx += 1;
        }

        self.position_ms = target;
    }

    pub fn update(&mut self) {
        if self.paused {
            self.last_frame = Instant::now();
            return;
        }

        let now = Instant::now();
        let delta = now.duration_since(self.last_frame);
        self.last_frame = now;

        let advance_ms = (delta.as_millis() as f64 * self.speed) as u64;
        let new_position = (self.position_ms + advance_ms).min(self.duration_ms());

        self.seek_to(new_position);

        if self.position_ms >= self.duration_ms() {
            self.paused = true;
        }
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.last_frame = Instant::now();
    }

    fn speed_up(&mut self) {
        self.speed = (self.speed * 2.0).min(16.0);
    }

    fn speed_down(&mut self) {
        self.speed = (self.speed / 2.0).max(0.125);
    }

    fn skip_forward(&mut self) {
        self.seek_to(self.position_ms.saturating_add(5000));
    }

    fn skip_backward(&mut self) {
        self.seek_to(self.position_ms.saturating_sub(5000));
    }

    fn step_forward(&mut self) {
        if self.next_event_idx < self.recording.events.len() {
            let event = &self.recording.events[self.next_event_idx];
            self.seek_to(event.time_ms);
        }
    }

    fn step_backward(&mut self) {
        if self.next_event_idx > 1 {
            let event = &self.recording.events[self.next_event_idx - 2];
            self.seek_to(event.time_ms);
        } else {
            self.seek_to(0);
        }
    }

    fn restart(&mut self) {
        self.seek_to(0);
    }

    fn go_to_end(&mut self) {
        self.seek_to(self.duration_ms());
    }

    fn scrub(&mut self, percent: f64) {
        let target = (self.duration_ms() as f64 * percent.clamp(0.0, 1.0)) as u64;
        self.seek_to(target);
    }
}

// =============================================================================
// Unified App Runner - supports view switching
// =============================================================================

fn run_unified_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    recording: Recording,
    config: Option<CommandConfig>,
    initial_mode: ViewMode,
    follow: bool,
) -> Result<()> {
    let has_config = config.is_some();
    let mut current_mode = initial_mode;

    // Create all app states
    let mut plain_app = PlainApp::new(recording.clone());
    let mut linear_app = LinearApp::new(recording.clone());
    linear_app.follow_output = follow;
    let mut grouped_app = config.map(|c| GroupedApp::new(recording.clone(), c));

    loop {
        // Update current app
        match current_mode {
            ViewMode::Plain => plain_app.update(),
            ViewMode::Linear => linear_app.update(),
            ViewMode::Grouped => {
                if let Some(ref mut app) = grouped_app {
                    app.update();
                }
            }
        }

        // Draw current view
        terminal.draw(|f| match current_mode {
            ViewMode::Plain => ui_plain(f, &mut plain_app),
            ViewMode::Linear => ui_linear(f, &mut linear_app),
            ViewMode::Grouped => {
                if let Some(ref mut app) = grouped_app {
                    ui_grouped(f, app);
                }
            }
        })?;

        let poll_ms = match current_mode {
            ViewMode::Plain | ViewMode::Linear => 16,
            ViewMode::Grouped => 50,
        };

        if event::poll(Duration::from_millis(poll_ms))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    // Tab to cycle views
                    if key.code == KeyCode::Tab {
                        // Capture state from current (outgoing) mode
                        let (pos, speed, paused, show_keys) = match current_mode {
                            ViewMode::Plain => (plain_app.position_ms, plain_app.speed, plain_app.paused, true),
                            ViewMode::Linear => (linear_app.position_ms, linear_app.speed, linear_app.paused, linear_app.show_keys),
                            ViewMode::Grouped => {
                                let ga = grouped_app.as_ref();
                                (ga.map(|a| a.position_ms).unwrap_or(0), ga.map(|a| a.speed).unwrap_or(1.0), ga.map(|a| a.paused).unwrap_or(true), ga.map(|a| a.show_keys).unwrap_or(true))
                            }
                        };

                        current_mode = match current_mode {
                            ViewMode::Plain => ViewMode::Linear,
                            ViewMode::Linear => {
                                if has_config { ViewMode::Grouped } else { ViewMode::Plain }
                            }
                            ViewMode::Grouped => ViewMode::Plain,
                        };

                        // Sync state to all apps
                        plain_app.seek_to(pos);
                        plain_app.speed = speed;
                        plain_app.paused = paused;
                        plain_app.last_frame = Instant::now();

                        linear_app.seek_to(pos);
                        linear_app.speed = speed;
                        linear_app.paused = paused;
                        linear_app.show_keys = show_keys;
                        linear_app.last_frame = Instant::now();

                        if let Some(ref mut app) = grouped_app {
                            app.seek_to(pos);
                            app.speed = speed;
                            app.paused = paused;
                            app.show_keys = show_keys;
                            app.last_frame = Instant::now();
                        }
                        continue;
                    }

                    // Handle input based on current mode
                    match current_mode {
                        ViewMode::Plain => {
                            if handle_plain_input(&mut plain_app, key.code) {
                                return Ok(());
                            }
                        }
                        ViewMode::Linear => {
                            if handle_linear_input(&mut linear_app, key.code) {
                                return Ok(());
                            }
                        }
                        ViewMode::Grouped => {
                            if let Some(ref mut app) = grouped_app {
                                if handle_grouped_input(app, key.code) {
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn handle_plain_input(app: &mut PlainApp, code: KeyCode) -> bool {
    match code {
        KeyCode::Char('q') | KeyCode::Esc => return true,
        KeyCode::Char(' ') => app.toggle_pause(),
        KeyCode::Char('+') | KeyCode::Char('=') => app.speed_up(),
        KeyCode::Char('-') | KeyCode::Char('_') => app.speed_down(),
        KeyCode::Right | KeyCode::Char('l') => app.skip_forward(),
        KeyCode::Left | KeyCode::Char('h') => app.skip_backward(),
        KeyCode::Char('.') => app.step_forward(),
        KeyCode::Char(',') => app.step_backward(),
        KeyCode::Home | KeyCode::Char('0') => app.restart(),
        KeyCode::End | KeyCode::Char('$') => app.go_to_end(),
        KeyCode::Char('?') => app.show_help = !app.show_help,
        KeyCode::Char('1') => app.scrub(0.1),
        KeyCode::Char('2') => app.scrub(0.2),
        KeyCode::Char('3') => app.scrub(0.3),
        KeyCode::Char('4') => app.scrub(0.4),
        KeyCode::Char('5') => app.scrub(0.5),
        KeyCode::Char('6') => app.scrub(0.6),
        KeyCode::Char('7') => app.scrub(0.7),
        KeyCode::Char('8') => app.scrub(0.8),
        KeyCode::Char('9') => app.scrub(0.9),
        _ => {}
    }
    false
}

fn handle_linear_input(app: &mut LinearApp, code: KeyCode) -> bool {
    match code {
        KeyCode::Char('q') | KeyCode::Esc => return true,
        KeyCode::Char(' ') => app.toggle_pause(),
        KeyCode::Char('+') | KeyCode::Char('=') => app.speed_up(),
        KeyCode::Char('-') | KeyCode::Char('_') => app.speed_down(),
        KeyCode::Right | KeyCode::Char('l') => app.skip_forward(),
        KeyCode::Left | KeyCode::Char('h') => app.skip_backward(),
        KeyCode::Char('.') => app.step_forward(),
        KeyCode::Char(',') => app.step_backward(),
        KeyCode::Home | KeyCode::Char('0') => app.restart(),
        KeyCode::End | KeyCode::Char('$') => app.go_to_end(),
        KeyCode::Char('?') => app.show_help = !app.show_help,
        KeyCode::Char('k') => app.show_keys = !app.show_keys,
        KeyCode::Char('f') => app.follow_output = !app.follow_output,
        KeyCode::Char('1') => app.scrub(0.1),
        KeyCode::Char('2') => app.scrub(0.2),
        KeyCode::Char('3') => app.scrub(0.3),
        KeyCode::Char('4') => app.scrub(0.4),
        KeyCode::Char('5') => app.scrub(0.5),
        KeyCode::Char('6') => app.scrub(0.6),
        KeyCode::Char('7') => app.scrub(0.7),
        KeyCode::Char('8') => app.scrub(0.8),
        KeyCode::Char('9') => app.scrub(0.9),
        _ => {}
    }
    false
}

// =============================================================================
// Grouped replay mode
// =============================================================================

pub struct GroupedApp {
    pub grouped: GroupedRecording,
    pub position_ms: u64,
    pub speed: f64,
    pub paused: bool,
    pub last_frame: Instant,
    pub show_help: bool,
    pub selected_group: usize,
    /// Selected line within group (None = group header selected)
    pub selected_line: Option<usize>,
    pub scroll_offset: usize,
    pub spinner_frame: usize,
    // For toggling between views
    pub show_raw: bool,
    pub emulator: TerminalEmulator,
    pub next_event_idx: usize,
    // Search/filter
    pub search_mode: bool,
    pub search_query: String,
    pub filter_active: bool,
    // Tag filtering
    pub tag_filter: Option<HashSet<String>>,
    pub show_tag_menu: bool,
    pub available_tags: Vec<String>,
    pub tag_menu_selected: usize,
    // Input visualization
    pub show_keys: bool,
}

impl GroupedApp {
    pub fn new(recording: Recording, config: CommandConfig) -> Self {
        let width = recording.terminal_size.cols as usize;
        let height = recording.terminal_size.rows as usize;
        let grouped = GroupedRecording::from_recording(recording, &config);

        // Collect all unique tags from groups
        let mut tag_set = HashSet::new();
        for group in &grouped.groups {
            for tag in &group.tags {
                tag_set.insert(tag.clone());
            }
        }
        let mut available_tags: Vec<String> = tag_set.into_iter().collect();
        available_tags.sort();

        Self {
            grouped,
            position_ms: 0,
            speed: 1.0,
            paused: true,
            last_frame: Instant::now(),
            show_help: false,
            selected_group: 0,
            selected_line: None,
            scroll_offset: 0,
            spinner_frame: 0,
            show_raw: false,
            emulator: TerminalEmulator::new(width, height),
            next_event_idx: 0,
            search_mode: false,
            search_query: String::new(),
            filter_active: false,
            tag_filter: None,
            show_tag_menu: false,
            available_tags,
            tag_menu_selected: 0,
            show_keys: true,
        }
    }

    /// Get recent input events (within last N ms) for keystroke overlay
    pub fn recent_inputs(&self, window_ms: u64) -> Vec<&ribbit_lib::InputEvent> {
        let start = self.position_ms.saturating_sub(window_ms);
        self.grouped
            .recording
            .input_events
            .iter()
            .filter(|e| e.time_ms >= start && e.time_ms <= self.position_ms)
            .collect()
    }

    fn matches_filter(&self, group: &Group) -> bool {
        // Check tag filter first
        if let Some(ref tag_filter) = self.tag_filter {
            let has_matching_tag = group.tags.iter().any(|t| tag_filter.contains(t));
            if !has_matching_tag {
                return false;
            }
        }

        // Check text search filter
        if !self.filter_active || self.search_query.is_empty() {
            return true;
        }
        let query = self.search_query.to_lowercase();
        // Check summary
        if group.summary.to_lowercase().contains(&query) {
            return true;
        }
        // Check group name
        if group.name.to_lowercase().contains(&query) {
            return true;
        }
        // Check content lines
        for line in &group.lines {
            if line.to_lowercase().contains(&query) {
                return true;
            }
        }
        false
    }

    fn toggle_tag_filter(&mut self, tag: &str) {
        let tag_filter = self.tag_filter.get_or_insert_with(HashSet::new);
        if tag_filter.contains(tag) {
            tag_filter.remove(tag);
            if tag_filter.is_empty() {
                self.tag_filter = None;
            }
        } else {
            tag_filter.insert(tag.to_string());
        }
    }

    fn toggle_errors_only(&mut self) {
        // Quick toggle for groups with "error" tag
        if self.tag_filter.as_ref().map_or(false, |f| f.contains("error") && f.len() == 1) {
            self.tag_filter = None;
        } else {
            let mut filter = HashSet::new();
            filter.insert("error".to_string());
            self.tag_filter = Some(filter);
        }
    }

    fn clear_tag_filter(&mut self) {
        self.tag_filter = None;
    }

    fn visible_groups(&self) -> Vec<(usize, &Group)> {
        self.grouped.groups.iter()
            .enumerate()
            .filter(|(_, g)| g.start_ms <= self.position_ms && self.matches_filter(g))
            .collect()
    }

    fn next_match(&mut self) {
        let visible: Vec<_> = self.visible_groups();
        if visible.is_empty() {
            return;
        }

        // Find next group after current selection
        for (idx, _) in &visible {
            if *idx > self.selected_group {
                self.selected_group = *idx;
                return;
            }
        }
        // Wrap around to first
        if let Some((idx, _)) = visible.first() {
            self.selected_group = *idx;
        }
    }

    fn prev_match(&mut self) {
        let visible: Vec<_> = self.visible_groups();
        if visible.is_empty() {
            return;
        }

        // Find previous group before current selection
        for (idx, _) in visible.iter().rev() {
            if *idx < self.selected_group {
                self.selected_group = *idx;
                return;
            }
        }
        // Wrap around to last
        if let Some((idx, _)) = visible.last() {
            self.selected_group = *idx;
        }
    }

    pub fn duration_ms(&self) -> u64 {
        self.grouped.recording.duration_ms
    }

    pub fn progress(&self) -> f64 {
        if self.duration_ms() == 0 {
            1.0
        } else {
            self.position_ms as f64 / self.duration_ms() as f64
        }
    }

    pub fn update(&mut self) {
        // Update spinner
        if !self.paused {
            self.spinner_frame = (self.spinner_frame + 1) % SPINNER.len();
        }

        if self.paused {
            self.last_frame = Instant::now();
            return;
        }

        let now = Instant::now();
        let delta = now.duration_since(self.last_frame);
        self.last_frame = now;

        let advance_ms = (delta.as_millis() as f64 * self.speed) as u64;
        let new_position = (self.position_ms + advance_ms).min(self.duration_ms());

        // Process emulator events up to new position
        while self.next_event_idx < self.grouped.recording.events.len() {
            let event = &self.grouped.recording.events[self.next_event_idx];
            if event.time_ms > new_position {
                break;
            }
            self.emulator.process(&event.data);
            self.next_event_idx += 1;
        }

        self.position_ms = new_position;

        // Update selected group to current playing group
        for (i, group) in self.grouped.groups.iter().enumerate() {
            if group.is_active(self.position_ms) {
                self.selected_group = i;
                break;
            }
        }

        if self.position_ms >= self.duration_ms() {
            self.paused = true;
        }
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.last_frame = Instant::now();
    }

    fn speed_up(&mut self) {
        self.speed = (self.speed * 2.0).min(16.0);
    }

    fn speed_down(&mut self) {
        self.speed = (self.speed / 2.0).max(0.125);
    }

    fn skip_forward(&mut self) {
        self.seek_to(self.position_ms.saturating_add(5000));
    }

    fn skip_backward(&mut self) {
        self.seek_to(self.position_ms.saturating_sub(5000));
    }

    pub fn seek_to(&mut self, position_ms: u64) {
        let target = position_ms.min(self.duration_ms());

        // Handle emulator seeking
        if target < self.position_ms {
            // Seeking backwards - reset and replay
            self.emulator.reset();
            self.next_event_idx = 0;
        }

        // Process events up to target
        while self.next_event_idx < self.grouped.recording.events.len() {
            let event = &self.grouped.recording.events[self.next_event_idx];
            if event.time_ms > target {
                break;
            }
            self.emulator.process(&event.data);
            self.next_event_idx += 1;
        }

        self.position_ms = target;

        // Update selected group to visible groups only
        self.selected_group = 0;
        for (i, group) in self.grouped.groups.iter().enumerate() {
            if group.start_ms <= self.position_ms {
                if group.is_active(self.position_ms) {
                    self.selected_group = i;
                    break;
                }
                self.selected_group = i;
            }
        }
    }

    fn toggle_view(&mut self) {
        self.show_raw = !self.show_raw;
        self.scroll_offset = 0;
    }

    fn restart(&mut self) {
        self.position_ms = 0;
        self.selected_group = 0;
        self.emulator.reset();
        self.next_event_idx = 0;
    }

    fn go_to_end(&mut self) {
        self.position_ms = self.duration_ms();
        if !self.grouped.groups.is_empty() {
            self.selected_group = self.grouped.groups.len() - 1;
        }
    }

    fn scrub(&mut self, percent: f64) {
        let target = (self.duration_ms() as f64 * percent.clamp(0.0, 1.0)) as u64;
        self.seek_to(target);
    }

    fn select_next(&mut self) {
        if let Some(group) = self.grouped.groups.get(self.selected_group) {
            // If we're on the header of an expanded group with lines, go to first line
            if self.selected_line.is_none() && !group.collapsed && !group.display_lines.is_empty() {
                self.selected_line = Some(0);
                return;
            }

            // If we're on a line, try to go to next line
            if let Some(line_idx) = self.selected_line {
                if line_idx + 1 < group.display_lines.len() {
                    self.selected_line = Some(line_idx + 1);
                    return;
                }
            }
        }

        // Move to next group
        self.selected_line = None;
        for (idx, group) in self.grouped.groups.iter().enumerate() {
            if idx > self.selected_group
                && group.start_ms <= self.position_ms
                && self.matches_filter(group)
            {
                self.selected_group = idx;
                return;
            }
        }
    }

    fn select_prev(&mut self) {
        // If we're on a line, go to previous line or header
        if let Some(line_idx) = self.selected_line {
            if line_idx > 0 {
                self.selected_line = Some(line_idx - 1);
                return;
            } else {
                // Go back to header
                self.selected_line = None;
                return;
            }
        }

        // Find previous visible group
        for (idx, group) in self.grouped.groups.iter().enumerate().rev() {
            if idx < self.selected_group
                && group.start_ms <= self.position_ms
                && self.matches_filter(group)
            {
                self.selected_group = idx;
                // If the previous group is expanded, go to its last line
                if !group.collapsed && !group.display_lines.is_empty() {
                    self.selected_line = Some(group.display_lines.len() - 1);
                } else {
                    self.selected_line = None;
                }
                return;
            }
        }
    }

    fn toggle_collapse(&mut self) {
        if let Some(group) = self.grouped.groups.get_mut(self.selected_group) {
            group.collapsed = !group.collapsed;
            // Reset selected line when collapsing
            if group.collapsed {
                self.selected_line = None;
            }
        }
    }

    fn expand_all(&mut self) {
        for group in &mut self.grouped.groups {
            group.collapsed = false;
        }
    }

    fn collapse_all(&mut self) {
        for group in &mut self.grouped.groups {
            group.collapsed = true;
        }
    }

}

/// Returns true if should quit
fn handle_grouped_input(app: &mut GroupedApp, code: KeyCode) -> bool {
    // Handle search mode input
    if app.search_mode {
        match code {
            KeyCode::Esc => {
                app.search_mode = false;
                app.search_query.clear();
                app.filter_active = false;
            }
            KeyCode::Enter => {
                app.search_mode = false;
                app.filter_active = !app.search_query.is_empty();
                if app.filter_active {
                    let visible = app.visible_groups();
                    if let Some((idx, _)) = visible.first() {
                        app.selected_group = *idx;
                    }
                }
            }
            KeyCode::Backspace => {
                app.search_query.pop();
            }
            KeyCode::Char(c) => {
                app.search_query.push(c);
            }
            _ => {}
        }
        return false;
    }

    // Handle tag menu mode
    if app.show_tag_menu {
        match code {
            KeyCode::Esc | KeyCode::Char('t') => {
                app.show_tag_menu = false;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if !app.available_tags.is_empty() {
                    app.tag_menu_selected = (app.tag_menu_selected + 1) % app.available_tags.len();
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if !app.available_tags.is_empty() {
                    app.tag_menu_selected = app.tag_menu_selected.checked_sub(1)
                        .unwrap_or(app.available_tags.len() - 1);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(tag) = app.available_tags.get(app.tag_menu_selected).cloned() {
                    app.toggle_tag_filter(&tag);
                }
            }
            KeyCode::Char('c') => {
                app.clear_tag_filter();
            }
            _ => {}
        }
        return false;
    }

    // Normal mode
    match code {
        KeyCode::Char('q') => return true,
        KeyCode::Esc => {
            if app.filter_active {
                app.filter_active = false;
                app.search_query.clear();
            } else if app.tag_filter.is_some() {
                app.tag_filter = None;
            } else {
                return true;
            }
        }
        KeyCode::Char('/') => {
            app.search_mode = true;
            app.search_query.clear();
        }
        KeyCode::Char('n') => app.next_match(),
        KeyCode::Char('N') => app.prev_match(),
        KeyCode::Char('t') => {
            if !app.available_tags.is_empty() {
                app.show_tag_menu = true;
                app.tag_menu_selected = 0;
            }
        }
        KeyCode::Char('T') => app.toggle_errors_only(),
        KeyCode::Char(' ') => app.toggle_pause(),
        KeyCode::Char('+') | KeyCode::Char('=') => app.speed_up(),
        KeyCode::Char('-') | KeyCode::Char('_') => app.speed_down(),
        KeyCode::Right | KeyCode::Char('l') => app.skip_forward(),
        KeyCode::Left | KeyCode::Char('h') => app.skip_backward(),
        KeyCode::Down | KeyCode::Char('j') => app.select_next(),
        KeyCode::Up | KeyCode::Char('k') => app.select_prev(),
        KeyCode::Enter => app.toggle_collapse(),
        KeyCode::Char('a') => app.expand_all(),
        KeyCode::Char('A') => app.collapse_all(),
        KeyCode::Char('v') => app.toggle_view(),
        KeyCode::Char('K') => app.show_keys = !app.show_keys,
        KeyCode::Home | KeyCode::Char('0') => app.restart(),
        KeyCode::End | KeyCode::Char('$') => app.go_to_end(),
        KeyCode::Char('?') => app.show_help = !app.show_help,
        KeyCode::Char('1') => app.scrub(0.1),
        KeyCode::Char('2') => app.scrub(0.2),
        KeyCode::Char('3') => app.scrub(0.3),
        KeyCode::Char('4') => app.scrub(0.4),
        KeyCode::Char('5') => app.scrub(0.5),
        KeyCode::Char('6') => app.scrub(0.6),
        KeyCode::Char('7') => app.scrub(0.7),
        KeyCode::Char('8') => app.scrub(0.8),
        KeyCode::Char('9') => app.scrub(0.9),
        _ => {}
    }
    false
}

// =============================================================================
// UI Drawing - Plain Mode (minimal, no chrome)
// =============================================================================

pub fn ui_plain(f: &mut Frame, app: &mut PlainApp) {
    let bg = Block::default().style(Style::default().bg(SURFACE));
    f.render_widget(bg, f.area());

    // Just render the terminal output, filling the whole area
    let lines = app.emulator.render();

    let inner_bg = Block::default()
        .style(Style::default().bg(Color::Rgb(30, 31, 41)));

    let paragraph = Paragraph::new(lines).block(inner_bg);
    f.render_widget(paragraph, f.area());

    // Show minimal status in bottom-right corner
    let status = format!(
        " {} {} {}x ",
        if app.paused { "⏸" } else { "▶" },
        format_speed(app.speed),
        format_duration(app.position_ms),
    );
    let status_width = status.len() as u16;
    let status_area = Rect {
        x: f.area().width.saturating_sub(status_width + 1),
        y: f.area().height.saturating_sub(1),
        width: status_width,
        height: 1,
    };
    let status_widget = Paragraph::new(status)
        .style(Style::default().fg(TEXT_DIM).bg(SURFACE_BRIGHT));
    f.render_widget(status_widget, status_area);

    if app.show_help {
        draw_help_plain(f);
    }
}

fn draw_help_plain(f: &mut Frame) {
    let help_text = vec![
        Line::from(vec![
            Span::styled("Plain View", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("Tab", Style::default().fg(ACCENT)),
            Span::raw("      Switch view"),
        ]),
        Line::from(vec![
            Span::styled("Space", Style::default().fg(ACCENT)),
            Span::raw("    Play/pause"),
        ]),
        Line::from(vec![
            Span::styled("+/-", Style::default().fg(ACCENT)),
            Span::raw("      Speed up/down"),
        ]),
        Line::from(vec![
            Span::styled("h/l", Style::default().fg(ACCENT)),
            Span::raw("      Skip ±5s"),
        ]),
        Line::from(vec![
            Span::styled(",/.", Style::default().fg(ACCENT)),
            Span::raw("      Step frame"),
        ]),
        Line::from(vec![
            Span::styled("0/$", Style::default().fg(ACCENT)),
            Span::raw("      Start/end"),
        ]),
        Line::from(vec![
            Span::styled("1-9", Style::default().fg(ACCENT)),
            Span::raw("      Jump to %"),
        ]),
        Line::from(vec![
            Span::styled("q", Style::default().fg(ACCENT)),
            Span::raw("        Quit"),
        ]),
    ];

    let help_width = 28;
    let help_height = help_text.len() as u16 + 2;
    let area = centered_rect(help_width, help_height, f.area());

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT))
        .border_set(symbols::border::ROUNDED)
        .style(Style::default().bg(SURFACE));

    let paragraph = Paragraph::new(help_text)
        .block(block)
        .alignment(Alignment::Left);

    f.render_widget(paragraph, area);
}

// =============================================================================
// UI Drawing - Linear Mode
// =============================================================================

pub fn ui_linear(f: &mut Frame, app: &mut LinearApp) {
    let bg = Block::default().style(Style::default().bg(SURFACE));
    f.render_widget(bg, f.area());

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(4),
            Constraint::Length(1),
        ])
        .split(f.area());

    draw_header_linear(f, chunks[0], app);
    draw_output_linear(f, chunks[1], app);
    draw_progress_common(f, chunks[2], app.position_ms, app.duration_ms(), app.progress());
    draw_status_linear(f, chunks[3], app);

    // Keystroke overlay
    if app.show_keys {
        let inputs = app.recent_inputs(1500);
        draw_keystroke_overlay(f, chunks[1], &inputs, app.position_ms);
    }

    if app.show_help {
        draw_help_linear(f);
    }
}

fn draw_header_linear(f: &mut Frame, area: Rect, app: &LinearApp) {
    draw_header_common(f, area, &app.recording);
}

fn draw_output_linear(f: &mut Frame, area: Rect, app: &LinearApp) {
    let lines = app.emulator.render();
    let total_lines = lines.len();
    let visible_height = area.height.saturating_sub(2) as usize;

    // Follow mode: scroll to bottom (for log-style output)
    // Non-follow mode: show from top (for fullscreen apps like vim)
    let scroll_offset = if app.follow_output {
        total_lines.saturating_sub(visible_height)
    } else {
        0
    };

    let visible_lines: Vec<Line> = lines
        .into_iter()
        .skip(scroll_offset)
        .take(visible_height)
        .collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(BORDER))
        .border_set(symbols::border::ROUNDED)
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(Color::Rgb(30, 31, 41)));

    let paragraph = Paragraph::new(visible_lines).block(block);
    f.render_widget(paragraph, area);

    if total_lines > visible_height {
        draw_scrollbar(f, area, total_lines, scroll_offset, visible_height);
    }
}

fn draw_status_linear(f: &mut Frame, area: Rect, app: &LinearApp) {
    let (status_text, status_color) = if app.paused {
        ("PAUSED", WARNING)
    } else {
        ("PLAYING", SUCCESS)
    };

    let speed_text = format_speed(app.speed);
    let divider = Span::styled(" | ", Style::default().fg(SURFACE_BRIGHT));

    let status_line = Line::from(vec![
        Span::styled(
            format!(" {} ", status_text),
            Style::default().fg(SURFACE).bg(status_color).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(speed_text, Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        divider.clone(),
        Span::styled("Space", Style::default().fg(TEXT)),
        Span::styled(" play", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("+/-", Style::default().fg(TEXT)),
        Span::styled(" speed", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("h/l", Style::default().fg(TEXT)),
        Span::styled(" seek", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled(",/.", Style::default().fg(TEXT)),
        Span::styled(" frame", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("?", Style::default().fg(TEXT)),
        Span::styled(" help", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("q", Style::default().fg(TEXT)),
        Span::styled(" quit", Style::default().fg(TEXT_DIM)),
    ]);

    let paragraph = Paragraph::new(status_line);
    f.render_widget(paragraph, area);
}

// =============================================================================
// UI Drawing - Grouped Mode
// =============================================================================

pub fn ui_grouped(f: &mut Frame, app: &mut GroupedApp) {
    let bg = Block::default().style(Style::default().bg(SURFACE));
    f.render_widget(bg, f.area());

    // Adjust layout based on search mode
    let constraints = if app.search_mode || app.filter_active {
        vec![
            Constraint::Length(1),  // Header
            Constraint::Length(1),  // Search bar
            Constraint::Min(5),     // Output
            Constraint::Length(4),  // Progress
            Constraint::Length(1),  // Status
        ]
    } else {
        vec![
            Constraint::Length(1),  // Header
            Constraint::Min(5),     // Output
            Constraint::Length(4),  // Progress
            Constraint::Length(1),  // Status
        ]
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints(constraints)
        .split(f.area());

    let (header_area, search_area, output_area, progress_area, status_area) =
        if app.search_mode || app.filter_active {
            (chunks[0], Some(chunks[1]), chunks[2], chunks[3], chunks[4])
        } else {
            (chunks[0], None, chunks[1], chunks[2], chunks[3])
        };

    draw_header_grouped(f, header_area, app);

    if let Some(area) = search_area {
        draw_search_bar(f, area, app);
    }

    if app.show_raw {
        draw_output_raw(f, output_area, app);
    } else {
        draw_groups(f, output_area, app);
    }

    draw_progress_common(f, progress_area, app.position_ms, app.duration_ms(), app.progress());
    draw_status_grouped(f, status_area, app);

    // Keystroke overlay
    if app.show_keys {
        let inputs = app.recent_inputs(1500);
        draw_keystroke_overlay(f, output_area, &inputs, app.position_ms);
    }

    if app.show_help {
        draw_help_grouped(f);
    }

    if app.show_tag_menu {
        draw_tag_menu(f, app);
    }
}

fn draw_header_grouped(f: &mut Frame, area: Rect, app: &GroupedApp) {
    draw_header_common(f, area, &app.grouped.recording);
}

fn draw_search_bar(f: &mut Frame, area: Rect, app: &GroupedApp) {
    let match_count = app.visible_groups().len();
    let total_count = app.grouped.groups.iter()
        .filter(|g| g.start_ms <= app.position_ms)
        .count();

    let cursor = if app.search_mode { "_" } else { "" };

    let search_line = if app.search_mode {
        Line::from(vec![
            Span::styled("/", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(&app.search_query, Style::default().fg(TEXT)),
            Span::styled(cursor, Style::default().fg(ACCENT).add_modifier(Modifier::SLOW_BLINK)),
        ])
    } else {
        Line::from(vec![
            Span::styled("/", Style::default().fg(TEXT_DIM)),
            Span::styled(&app.search_query, Style::default().fg(TEXT)),
            Span::styled(" ", Style::default()),
            Span::styled(
                format!("[{}/{}]", match_count, total_count),
                Style::default().fg(if match_count > 0 { SUCCESS } else { WARNING }),
            ),
            Span::styled(" ", Style::default()),
            Span::styled("n/N", Style::default().fg(TEXT_DIM)),
            Span::styled(" next/prev  ", Style::default().fg(SURFACE_BRIGHT)),
            Span::styled("Esc", Style::default().fg(TEXT_DIM)),
            Span::styled(" clear", Style::default().fg(SURFACE_BRIGHT)),
        ])
    };

    let paragraph = Paragraph::new(search_line);
    f.render_widget(paragraph, area);
}

fn draw_output_raw(f: &mut Frame, area: Rect, app: &mut GroupedApp) {
    let lines = app.emulator.render();
    let total_lines = lines.len();
    let visible_height = area.height.saturating_sub(2) as usize;

    // Auto-scroll to bottom
    app.scroll_offset = total_lines.saturating_sub(visible_height);

    let visible_lines: Vec<Line> = lines
        .into_iter()
        .skip(app.scroll_offset)
        .take(visible_height)
        .collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(BORDER))
        .border_set(symbols::border::ROUNDED)
        .padding(Padding::horizontal(1))
        .title(Span::styled(" Raw ", Style::default().fg(TEXT_DIM)))
        .style(Style::default().bg(Color::Rgb(30, 31, 41)));

    let paragraph = Paragraph::new(visible_lines).block(block);
    f.render_widget(paragraph, area);

    if total_lines > visible_height {
        draw_scrollbar(f, area, total_lines, app.scroll_offset, visible_height);
    }
}

/// Helper to recursively render nested groups
fn render_children(children: &[crate::grouped::Group], lines: &mut Vec<Line>, parent_color: Color, is_past: bool, depth: usize) {
    let indent = "  ".repeat(depth * 2);

    for child in children {
        // Child header
        let collapse_icon = if child.collapsed { "▶" } else { "▼" };

        let child_header = Line::from(vec![
            Span::styled(indent.clone(), Style::default()),
            Span::styled(
                symbols::line::VERTICAL,
                Style::default().fg(parent_color),
            ),
            Span::styled(" ", Style::default()),
            Span::styled(
                format!("{} ", collapse_icon),
                Style::default().fg(child.color),
            ),
            Span::styled(
                child.summary.clone(),
                Style::default().fg(if is_past { TEXT_DIM } else { TEXT }),
            ),
        ]);
        lines.push(child_header);

        // Child content (if expanded)
        if !child.collapsed {
            if !child.children.is_empty() {
                // Recursively render nested children
                render_children(&child.children, lines, child.color, is_past, depth + 1);
            } else {
                // Render display lines
                let child_indent = "  ".repeat((depth + 1) * 2);
                for content_line in &child.display_lines {
                    let line = Line::from(vec![
                        Span::styled(child_indent.clone(), Style::default()),
                        Span::styled(
                            symbols::line::VERTICAL,
                            Style::default().fg(child.color),
                        ),
                        Span::styled(" ", Style::default()),
                        Span::styled(
                            content_line.clone(),
                            Style::default().fg(if is_past { TEXT_DIM } else { TEXT }),
                        ),
                    ]);
                    lines.push(line);
                }
            }
        }
    }
}

fn draw_groups(f: &mut Frame, area: Rect, app: &mut GroupedApp) {
    let mut lines: Vec<Line> = Vec::new();
    let visible_height = area.height.saturating_sub(2) as usize;

    // Only show groups that have started and match filter
    for (idx, group) in app.grouped.groups.iter().enumerate() {
        // Skip groups that haven't started yet or don't match filter
        if group.start_ms > app.position_ms || !app.matches_filter(group) {
            continue;
        }

        let is_selected = idx == app.selected_group;
        let is_current = group.is_active(app.position_ms);
        let is_past = group.is_past(app.position_ms);

        // Group header
        let collapse_icon = if group.collapsed { "▶" } else { "▼" };

        let spinner_char = if is_current && !app.paused {
            format!("{} ", SPINNER[app.spinner_frame])
        } else {
            String::from("  ")
        };

        let time_str = format_duration_short(group.start_ms);

        let mut header_spans = vec![
            Span::styled(
                spinner_char,
                Style::default().fg(if is_current { ACCENT } else { SURFACE }),
            ),
            Span::styled(
                format!("{} ", collapse_icon),
                Style::default().fg(group.color),
            ),
            Span::styled(
                group.summary.clone(),
                Style::default()
                    .fg(if is_past { TEXT_DIM } else { TEXT })
                    .add_modifier(if is_current { Modifier::BOLD } else { Modifier::empty() }),
            ),
        ];

        // Calculate padding for right-aligned time
        let content_width: usize = 2 + 2 + group.summary.len();
        let available = area.width.saturating_sub(6) as usize;
        let padding = available.saturating_sub(content_width + time_str.len());

        header_spans.push(Span::raw(" ".repeat(padding)));
        header_spans.push(Span::styled(time_str, Style::default().fg(TEXT_DIM)));

        // Highlight header only if selected and not on a specific line
        let header_style = if is_selected && app.selected_line.is_none() {
            Style::default().bg(HIGHLIGHT_BG)
        } else {
            Style::default()
        };

        let mut header_line = Line::from(header_spans);
        header_line.style = header_style;
        lines.push(header_line);

        // Group content (if expanded)
        if !group.collapsed {
            // Show children if they exist, otherwise show raw lines
            if !group.children.is_empty() {
                render_children(&group.children, &mut lines, group.color, is_past, 1);
            } else {
                for (line_idx, content_line) in group.display_lines.iter().enumerate() {
                    let is_line_selected = is_selected && app.selected_line == Some(line_idx);

                    let mut line = Line::from(vec![
                        Span::styled("    ", Style::default()),
                        Span::styled(
                            symbols::line::VERTICAL,
                            Style::default().fg(group.color),
                        ),
                        Span::styled(" ", Style::default()),
                        Span::styled(
                            content_line.clone(),
                            Style::default().fg(if is_past { TEXT_DIM } else { TEXT }),
                        ),
                    ]);

                    if is_line_selected {
                        line.style = Style::default().bg(HIGHLIGHT_BG);
                    }

                    lines.push(line);
                }
            }
        }
    }

    let total_lines = lines.len();

    // Auto-scroll to keep selected item visible
    let mut selected_row = 0;
    let mut line_count = 0;
    for (idx, group) in app.grouped.groups.iter().enumerate() {
        // Skip groups that haven't started yet or don't match filter
        if group.start_ms > app.position_ms || !app.matches_filter(group) {
            continue;
        }
        if idx == app.selected_group {
            selected_row = line_count;
            // Add offset for selected line within group
            if let Some(line_idx) = app.selected_line {
                selected_row += 1 + line_idx; // +1 for header
            }
            break;
        }
        line_count += 1;
        if !group.collapsed {
            line_count += group.display_lines.len();
        }
    }

    if selected_row >= app.scroll_offset + visible_height {
        app.scroll_offset = selected_row.saturating_sub(visible_height) + 1;
    } else if selected_row < app.scroll_offset {
        app.scroll_offset = selected_row;
    }

    let visible_lines: Vec<Line> = lines
        .into_iter()
        .skip(app.scroll_offset)
        .take(visible_height)
        .collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(BORDER))
        .border_set(symbols::border::ROUNDED)
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(Color::Rgb(30, 31, 41)));

    let paragraph = Paragraph::new(visible_lines).block(block);
    f.render_widget(paragraph, area);

    if total_lines > visible_height {
        draw_scrollbar(f, area, total_lines, app.scroll_offset, visible_height);
    }
}

fn draw_status_grouped(f: &mut Frame, area: Rect, app: &GroupedApp) {
    let (status_text, status_color) = if app.paused {
        ("PAUSED", WARNING)
    } else {
        ("PLAYING", SUCCESS)
    };

    let view_text = if app.show_raw { "RAW" } else { "GROUPED" };
    let speed_text = format_speed(app.speed);
    let divider = Span::styled(" | ", Style::default().fg(SURFACE_BRIGHT));

    let mut spans = vec![
        Span::styled(
            format!(" {} ", status_text),
            Style::default().fg(SURFACE).bg(status_color).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            format!(" {} ", view_text),
            Style::default().fg(SURFACE).bg(ACCENT_DIM).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(speed_text, Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
    ];

    // Show active tag filter
    if let Some(ref tags) = app.tag_filter {
        let tag_list: Vec<_> = tags.iter().collect();
        let tag_str = tag_list.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
        spans.push(divider.clone());
        spans.push(Span::styled(
            format!(" [{}] ", tag_str),
            Style::default().fg(SURFACE).bg(Color::Rgb(189, 147, 249)).add_modifier(Modifier::BOLD),
        ));
    }

    spans.extend(vec![
        divider.clone(),
        Span::styled("t", Style::default().fg(TEXT)),
        Span::styled(" tags", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("/", Style::default().fg(TEXT)),
        Span::styled(" search", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("j/k", Style::default().fg(TEXT)),
        Span::styled(" nav", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("?", Style::default().fg(TEXT)),
        Span::styled(" help", Style::default().fg(TEXT_DIM)),
        divider.clone(),
        Span::styled("q", Style::default().fg(TEXT)),
        Span::styled(" quit", Style::default().fg(TEXT_DIM)),
    ]);

    let status_line = Line::from(spans);

    let paragraph = Paragraph::new(status_line);
    f.render_widget(paragraph, area);
}

// =============================================================================
// Shared UI Components
// =============================================================================

/// Draw keystroke overlay in the bottom-right corner of an area
fn draw_keystroke_overlay(f: &mut Frame, area: Rect, inputs: &[&ribbit_lib::InputEvent], position_ms: u64) {
    if inputs.is_empty() {
        return;
    }

    // Format recent keystrokes with fade effect based on age
    let mut spans: Vec<Span> = Vec::new();
    let window_ms = 1500u64; // Same as the caller uses

    for input in inputs.iter().rev().take(8) {
        let formatted = format_keystroke(&input.data);
        if formatted.is_empty() {
            continue;
        }

        // Calculate fade: recent = bright, older = dim
        let age_ms = position_ms.saturating_sub(input.time_ms);
        let fade = 1.0 - (age_ms as f32 / window_ms as f32).min(1.0);

        // Interpolate between TEXT and TEXT_DIM based on fade
        let color = if fade > 0.6 {
            TEXT
        } else if fade > 0.3 {
            ACCENT_DIM
        } else {
            TEXT_DIM
        };

        if !spans.is_empty() {
            spans.push(Span::styled(" ", Style::default().fg(SURFACE_BRIGHT)));
        }
        spans.push(Span::styled(formatted, Style::default().fg(color)));
    }

    if spans.is_empty() {
        return;
    }

    // Calculate total width
    let total_width: usize = spans.iter().map(|s| s.content.len()).sum();
    let overlay_width = (total_width + 4).min(area.width as usize);

    // Position in bottom-right corner, inside the border
    let overlay_area = Rect {
        x: area.x + area.width.saturating_sub(overlay_width as u16 + 2),
        y: area.y + area.height.saturating_sub(2),
        width: overlay_width as u16,
        height: 1,
    };

    let keystroke_line = Line::from(spans);
    let paragraph = Paragraph::new(keystroke_line)
        .style(Style::default().bg(SURFACE_BRIGHT))
        .alignment(Alignment::Right);

    f.render_widget(paragraph, overlay_area);
}

fn draw_header_common(f: &mut Frame, area: Rect, recording: &Recording) {
    let command = recording.command.join(" ");
    let exit_code = recording.exit_code.map_or_else(
        || String::from("running"),
        |code| if code == 0 { String::from("ok") } else { format!("exit {}", code) }
    );

    let exit_style = match recording.exit_code {
        Some(0) => Style::default().fg(SUCCESS),
        Some(_) => Style::default().fg(Color::Rgb(255, 85, 85)),
        None => Style::default().fg(WARNING),
    };

    let header = Line::from(vec![
        Span::styled("ribbit", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(" | ", Style::default().fg(TEXT_DIM)),
        Span::styled(command, Style::default().fg(TEXT)),
        Span::styled(" | ", Style::default().fg(TEXT_DIM)),
        Span::styled(exit_code, exit_style),
    ]);

    let paragraph = Paragraph::new(header);
    f.render_widget(paragraph, area);
}

fn draw_progress_common(f: &mut Frame, area: Rect, position_ms: u64, duration_ms: u64, progress: f64) {
    let bar_width = area.width.saturating_sub(4) as usize;
    let filled = ((bar_width as f64) * progress) as usize;

    let current = format_duration(position_ms);
    let total = format_duration(duration_ms);

    let filled_bar: String = (0..filled).map(|_| symbols::block::FULL).collect();
    let empty_bar: String = (filled..bar_width).map(|_| symbols::line::HORIZONTAL).collect();

    let progress_line = Line::from(vec![
        Span::styled(filled_bar, Style::default().fg(ACCENT)),
        Span::styled(empty_bar, Style::default().fg(SURFACE_BRIGHT)),
    ]);

    let time_str = format!("{} / {}", current, total);
    let time_line = Line::from(vec![
        Span::styled(time_str, Style::default().fg(TEXT_DIM)),
    ]);

    let block = Block::default()
        .borders(Borders::TOP | Borders::BOTTOM)
        .border_style(Style::default().fg(BORDER))
        .border_set(symbols::border::Set {
            top_left: symbols::line::ROUNDED.horizontal,
            top_right: symbols::line::ROUNDED.horizontal,
            bottom_left: symbols::line::ROUNDED.horizontal,
            bottom_right: symbols::line::ROUNDED.horizontal,
            ..symbols::border::ROUNDED
        });

    let content = vec![progress_line, time_line];
    let paragraph = Paragraph::new(content)
        .block(block)
        .alignment(Alignment::Center);

    f.render_widget(paragraph, area);
}

fn draw_scrollbar(f: &mut Frame, area: Rect, total_lines: usize, scroll_offset: usize, visible_height: usize) {
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some(symbols::line::VERTICAL))
        .track_style(Style::default().fg(SURFACE_BRIGHT))
        .thumb_symbol(symbols::block::FULL)
        .thumb_style(Style::default().fg(ACCENT_DIM));

    let mut scrollbar_state = ScrollbarState::new(total_lines)
        .position(scroll_offset)
        .viewport_content_length(visible_height);

    let scrollbar_area = Rect {
        x: area.x + area.width - 2,
        y: area.y + 1,
        width: 1,
        height: area.height.saturating_sub(2),
    };

    f.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
}

fn draw_tag_menu(f: &mut Frame, app: &GroupedApp) {
    let area = centered_rect(40, 50, f.area());

    let mut lines: Vec<Line> = Vec::new();

    lines.push(Line::from(Span::styled(
        "Filter by Tags",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(""));

    if app.available_tags.is_empty() {
        lines.push(Line::from(Span::styled(
            "No tags defined in config",
            Style::default().fg(TEXT_DIM),
        )));
    } else {
        for (idx, tag) in app.available_tags.iter().enumerate() {
            let is_selected = idx == app.tag_menu_selected;
            let is_active = app.tag_filter.as_ref().map_or(false, |f| f.contains(tag));

            let checkbox = if is_active { "[x]" } else { "[ ]" };
            let prefix = if is_selected { ">" } else { " " };

            let line_style = if is_selected {
                Style::default().bg(HIGHLIGHT_BG)
            } else {
                Style::default()
            };

            let mut line = Line::from(vec![
                Span::styled(prefix, Style::default().fg(ACCENT)),
                Span::styled(" ", Style::default()),
                Span::styled(
                    checkbox,
                    Style::default().fg(if is_active { SUCCESS } else { TEXT_DIM }),
                ),
                Span::styled(" ", Style::default()),
                Span::styled(tag, Style::default().fg(TEXT)),
            ]);
            line.style = line_style;
            lines.push(line);
        }
    }

    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("Enter", Style::default().fg(TEXT)),
        Span::styled(" toggle  ", Style::default().fg(TEXT_DIM)),
        Span::styled("c", Style::default().fg(TEXT)),
        Span::styled(" clear  ", Style::default().fg(TEXT_DIM)),
        Span::styled("Esc", Style::default().fg(TEXT)),
        Span::styled(" close", Style::default().fg(TEXT_DIM)),
    ]));

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT_DIM))
        .border_set(symbols::border::ROUNDED)
        .title(Span::styled(
            " Tags ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
        .title_alignment(Alignment::Center)
        .style(Style::default().bg(SURFACE))
        .padding(Padding::new(2, 2, 1, 1));

    let paragraph = Paragraph::new(lines).block(block);

    f.render_widget(ratatui::widgets::Clear, area);
    f.render_widget(paragraph, area);
}

fn draw_help_linear(f: &mut Frame) {
    let area = centered_rect(50, 60, f.area());

    let help_sections = vec![
        Line::from(Span::styled(
            "Keyboard Controls",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        help_line("Space", "Play / Pause"),
        help_line("+  -", "Speed up / Slow down"),
        Line::from(""),
        help_line("h  l", "Skip 5 seconds"),
        help_line(",  .", "Previous / Next frame"),
        Line::from(""),
        help_line("0", "Go to start"),
        help_line("$", "Go to end"),
        help_line("1-9", "Jump to 10% - 90%"),
        Line::from(""),
        help_line("?", "Toggle this help"),
        help_line("q", "Quit"),
    ];

    draw_help_popup(f, area, help_sections);
}

fn draw_help_grouped(f: &mut Frame) {
    let area = centered_rect(50, 80, f.area());

    let help_sections = vec![
        Line::from(Span::styled(
            "Keyboard Controls",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        help_line("v", "Toggle raw / grouped view"),
        help_line("j  k", "Navigate groups"),
        help_line("Enter", "Expand / Collapse group"),
        help_line("a", "Expand all groups"),
        help_line("A", "Collapse all groups"),
        Line::from(""),
        help_line("/", "Search / filter groups"),
        help_line("n", "Next match"),
        help_line("N", "Previous match"),
        help_line("t", "Open tag filter menu"),
        help_line("T", "Toggle errors only"),
        help_line("Esc", "Clear filter"),
        Line::from(""),
        help_line("Space", "Play / Pause"),
        help_line("+  -", "Speed up / Slow down"),
        help_line("h  l", "Skip 5 seconds"),
        Line::from(""),
        help_line("0", "Go to start"),
        help_line("$", "Go to end"),
        help_line("1-9", "Jump to 10% - 90%"),
        Line::from(""),
        help_line("?", "Toggle this help"),
        help_line("q", "Quit"),
    ];

    draw_help_popup(f, area, help_sections);
}

fn draw_help_popup(f: &mut Frame, area: Rect, content: Vec<Line>) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT_DIM))
        .border_set(symbols::border::ROUNDED)
        .title(Span::styled(
            " Help ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
        .title_alignment(Alignment::Center)
        .style(Style::default().bg(SURFACE))
        .padding(Padding::new(2, 2, 1, 1));

    let paragraph = Paragraph::new(content).block(block);

    f.render_widget(ratatui::widgets::Clear, area);
    f.render_widget(paragraph, area);
}

fn help_line<'a>(key: &'a str, desc: &'a str) -> Line<'a> {
    Line::from(vec![
        Span::styled(
            format!("{:>6}", key),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled("   ", Style::default()),
        Span::styled(desc, Style::default().fg(TEXT)),
    ])
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn format_duration(ms: u64) -> String {
    let total_seconds = ms / 1000;
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    let millis = (ms % 1000) / 10;
    format!("{:02}:{:02}.{:02}", minutes, seconds, millis)
}

fn format_duration_short(ms: u64) -> String {
    let total_seconds = ms / 1000;
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    let tenths = (ms % 1000) / 100;
    format!("{}:{:02}.{}", minutes, seconds, tenths)
}

fn format_speed(speed: f64) -> String {
    if speed == 1.0 {
        String::from("1x")
    } else if speed >= 1.0 {
        format!("{}x", speed as u32)
    } else {
        format!("{:.2}x", speed)
    }
}
