use crate::types::Recording;
use anyhow::{Context, Result};
use ansi_to_tui::IntoText;
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Gauge, Paragraph},
    Frame, Terminal,
};
use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::{Duration, Instant};

pub fn run(path: &Path) -> Result<()> {
    if !io::stdout().is_terminal() {
        anyhow::bail!("Replay requires an interactive terminal");
    }

    let recording = Recording::load(&path.to_path_buf())
        .with_context(|| format!("Failed to load recording from {}", path.display()))?;

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = run_app(&mut terminal, recording);

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    result
}

struct App {
    recording: Recording,
    /// Current playback position in milliseconds
    position_ms: u64,
    /// Playback speed multiplier (1.0 = normal)
    speed: f64,
    /// Whether playback is paused
    paused: bool,
    /// The accumulated output up to current position
    output_buffer: String,
    /// Index of the next event to process
    next_event_idx: usize,
    /// Last frame time for delta calculation
    last_frame: Instant,
    /// Show help overlay
    show_help: bool,
}

impl App {
    fn new(recording: Recording) -> Self {
        Self {
            recording,
            position_ms: 0,
            speed: 1.0,
            paused: true,
            output_buffer: String::new(),
            next_event_idx: 0,
            last_frame: Instant::now(),
            show_help: false,
        }
    }

    fn duration_ms(&self) -> u64 {
        self.recording.duration_ms
    }

    fn progress(&self) -> f64 {
        if self.duration_ms() == 0 {
            1.0
        } else {
            self.position_ms as f64 / self.duration_ms() as f64
        }
    }

    fn seek_to(&mut self, position_ms: u64) {
        let target = position_ms.min(self.duration_ms());

        if target < self.position_ms {
            // Seeking backwards - rebuild buffer from start
            self.output_buffer.clear();
            self.next_event_idx = 0;
            self.position_ms = 0;
        }

        // Process events up to target position
        while self.next_event_idx < self.recording.events.len() {
            let event = &self.recording.events[self.next_event_idx];
            if event.time_ms > target {
                break;
            }
            self.output_buffer.push_str(&event.data);
            self.next_event_idx += 1;
        }

        self.position_ms = target;
    }

    fn update(&mut self) {
        if self.paused {
            self.last_frame = Instant::now();
            return;
        }

        let now = Instant::now();
        let delta = now.duration_since(self.last_frame);
        self.last_frame = now;

        let advance_ms = (delta.as_millis() as f64 * self.speed) as u64;
        let new_position = (self.position_ms + advance_ms).min(self.duration_ms());

        // Process events up to new position
        while self.next_event_idx < self.recording.events.len() {
            let event = &self.recording.events[self.next_event_idx];
            if event.time_ms > new_position {
                break;
            }
            self.output_buffer.push_str(&event.data);
            self.next_event_idx += 1;
        }

        self.position_ms = new_position;

        // Auto-pause at end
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
        // Jump to the next event
        for event in &self.recording.events {
            if event.time_ms > self.position_ms {
                self.seek_to(event.time_ms);
                return;
            }
        }
        // No more events, go to end
        self.seek_to(self.duration_ms());
    }

    fn step_backward(&mut self) {
        // Jump to the previous event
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

fn run_app(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, recording: Recording) -> Result<()> {
    let mut app = App::new(recording);

    loop {
        app.update();

        terminal.draw(|f| ui(f, &app))?;

        // Poll for events with a short timeout
        if event::poll(Duration::from_millis(16))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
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
                }
            }
        }
    }
}

fn ui(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),
            Constraint::Length(3),
            Constraint::Length(1),
        ])
        .split(f.area());

    // Output area
    draw_output(f, chunks[0], app);

    // Progress bar
    draw_progress(f, chunks[1], app);

    // Status line
    draw_status(f, chunks[2], app);

    // Help overlay
    if app.show_help {
        draw_help(f);
    }
}

fn draw_output(f: &mut Frame, area: Rect, app: &App) {
    // Clean up the output buffer for display
    let cleaned = clean_for_display(&app.output_buffer);

    // Parse ANSI codes and convert to ratatui text with colors
    let text = cleaned.into_text().unwrap_or_default();

    // Get the last N lines that fit in the area
    let visible_height = area.height.saturating_sub(2) as usize;
    let total_lines = text.lines.len();
    let start = total_lines.saturating_sub(visible_height);

    let visible_lines: Vec<Line> = text.lines.into_iter().skip(start).collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {} ", app.recording.command.join(" ")));

    let paragraph = Paragraph::new(visible_lines).block(block);
    f.render_widget(paragraph, area);
}

fn draw_progress(f: &mut Frame, area: Rect, app: &App) {
    let progress = app.progress();

    let label = format!(
        "{} / {}",
        format_duration(app.position_ms),
        format_duration(app.duration_ms())
    );

    let gauge = Gauge::default()
        .block(Block::default().borders(Borders::ALL).title(" Progress "))
        .gauge_style(Style::default().fg(Color::Green))
        .ratio(progress)
        .label(label);

    f.render_widget(gauge, area);
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let status = if app.paused { "PAUSED" } else { "PLAYING" };
    let speed = format!("{:.2}x", app.speed);

    let status_line = Line::from(vec![
        Span::styled(
            format!(" {} ", status),
            Style::default()
                .fg(if app.paused { Color::Yellow } else { Color::Green })
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" | "),
        Span::styled(speed, Style::default().fg(Color::Cyan)),
        Span::raw(" | "),
        Span::styled(
            "Space:play  +/-:speed  ←→:5s  ,.:frame  0/$:start/end  ?:help  q:quit",
            Style::default().fg(Color::DarkGray),
        ),
    ]);

    let paragraph = Paragraph::new(status_line);
    f.render_widget(paragraph, area);
}

fn draw_help(f: &mut Frame) {
    let area = centered_rect(60, 70, f.area());

    let help_text = vec![
        Line::from(Span::styled("Keyboard Controls", Style::default().add_modifier(Modifier::BOLD))),
        Line::from(""),
        Line::from("  Space      Play/Pause"),
        Line::from("  +/=        Speed up (2x)"),
        Line::from("  -/_        Slow down (0.5x)"),
        Line::from("  →/l        Skip forward 5s"),
        Line::from("  ←/h        Skip backward 5s"),
        Line::from("  .          Next event"),
        Line::from("  ,          Previous event"),
        Line::from("  0/Home     Go to start"),
        Line::from("  $/End      Go to end"),
        Line::from("  1-9        Jump to 10%-90%"),
        Line::from("  ?          Toggle help"),
        Line::from("  q/Esc      Quit"),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Help ")
        .style(Style::default().bg(Color::Black));

    let paragraph = Paragraph::new(help_text).block(block);

    // Clear the area first
    f.render_widget(ratatui::widgets::Clear, area);
    f.render_widget(paragraph, area);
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

/// Clean up output for display, handling control characters and ANSI sequences
/// This properly handles carriage returns and clear-line sequences (like progress bars)
fn clean_for_display(s: &str) -> String {
    let mut lines: Vec<String> = vec![String::new()];
    let mut pending_cr = false; // Track if we need to clear on next printable char

    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.peek() == Some(&'[') {
                    chars.next(); // consume '['

                    // Collect the CSI sequence parameters and command
                    let mut params = String::new();
                    while let Some(&next) = chars.peek() {
                        if next.is_ascii_alphabetic() {
                            chars.next();
                            // Check if this is a clear line sequence
                            if next == 'K' {
                                // ESC[K, ESC[0K = clear to end of line
                                // ESC[1K = clear to start of line
                                // ESC[2K = clear entire line
                                let param = params.parse::<u8>().unwrap_or(0);
                                if param == 0 || param == 2 {
                                    lines.last_mut().unwrap().clear();
                                    pending_cr = false;
                                }
                            } else {
                                // Keep other ANSI sequences (colors, etc)
                                // If there's a pending CR, clear first
                                if pending_cr {
                                    lines.last_mut().unwrap().clear();
                                    pending_cr = false;
                                }
                                let line = lines.last_mut().unwrap();
                                line.push('\x1b');
                                line.push('[');
                                line.push_str(&params);
                                line.push(next);
                            }
                            break;
                        } else {
                            params.push(chars.next().unwrap());
                        }
                    }
                }
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    // CR+LF - normal line ending
                    chars.next();
                    lines.push(String::new());
                    pending_cr = false;
                } else {
                    // Lone CR - mark that next content should overwrite
                    pending_cr = true;
                }
            }
            '\n' => {
                lines.push(String::new());
                pending_cr = false;
            }
            '\x08' => {
                let line = lines.last_mut().unwrap();
                if !line.is_empty() {
                    line.pop();
                }
            }
            _ if c.is_control() && c != '\t' => {
                continue;
            }
            _ => {
                // Printable character - clear line if CR was pending
                if pending_cr {
                    lines.last_mut().unwrap().clear();
                    pending_cr = false;
                }
                lines.last_mut().unwrap().push(c);
            }
        }
    }

    lines.join("\n")
}
