use crate::terminal::TerminalEmulator;
use crate::types::Recording;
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
use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::{Duration, Instant};

// Color palette
const ACCENT: Color = Color::Rgb(139, 233, 253);      // Cyan
const ACCENT_DIM: Color = Color::Rgb(98, 163, 178);   // Dimmed cyan
const SUCCESS: Color = Color::Rgb(80, 250, 123);      // Green
const WARNING: Color = Color::Rgb(255, 184, 108);     // Orange
const SURFACE: Color = Color::Rgb(40, 42, 54);        // Dark purple-gray
const SURFACE_BRIGHT: Color = Color::Rgb(68, 71, 90); // Lighter surface
const TEXT: Color = Color::Rgb(248, 248, 242);        // Off-white
const TEXT_DIM: Color = Color::Rgb(98, 114, 164);     // Muted purple-gray
const BORDER: Color = Color::Rgb(68, 71, 90);         // Border color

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
    position_ms: u64,
    speed: f64,
    paused: bool,
    emulator: TerminalEmulator,
    next_event_idx: usize,
    last_frame: Instant,
    show_help: bool,
    scroll_offset: usize,
}

impl App {
    fn new(recording: Recording) -> Self {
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
            scroll_offset: 0,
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

fn run_app(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, recording: Recording) -> Result<()> {
    let mut app = App::new(recording);

    loop {
        app.update();

        terminal.draw(|f| ui(f, &mut app))?;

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

fn ui(f: &mut Frame, app: &mut App) {
    // Main background
    let bg = Block::default().style(Style::default().bg(SURFACE));
    f.render_widget(bg, f.area());

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(1),  // Header
            Constraint::Min(5),     // Output
            Constraint::Length(3),  // Progress
            Constraint::Length(1),  // Status
        ])
        .split(f.area());

    draw_header(f, chunks[0], app);
    draw_output(f, chunks[1], app);
    draw_progress(f, chunks[2], app);
    draw_status(f, chunks[3], app);

    if app.show_help {
        draw_help(f);
    }
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let command = app.recording.command.join(" ");
    let exit_code = app.recording.exit_code.map_or_else(
        || String::from("running"),
        |code| if code == 0 { String::from("ok") } else { format!("exit {}", code) }
    );

    let exit_style = match app.recording.exit_code {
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

fn draw_output(f: &mut Frame, area: Rect, app: &mut App) {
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
        .style(Style::default().bg(Color::Rgb(30, 31, 41)));

    let paragraph = Paragraph::new(visible_lines).block(block);
    f.render_widget(paragraph, area);

    // Scrollbar
    if total_lines > visible_height {
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some(symbols::line::VERTICAL))
            .track_style(Style::default().fg(SURFACE_BRIGHT))
            .thumb_symbol(symbols::block::FULL)
            .thumb_style(Style::default().fg(ACCENT_DIM));

        let mut scrollbar_state = ScrollbarState::new(total_lines)
            .position(app.scroll_offset)
            .viewport_content_length(visible_height);

        let scrollbar_area = Rect {
            x: area.x + area.width - 2,
            y: area.y + 1,
            width: 1,
            height: area.height.saturating_sub(2),
        };

        f.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
    }
}

fn draw_progress(f: &mut Frame, area: Rect, app: &App) {
    let progress = app.progress();
    let bar_width = area.width.saturating_sub(4) as usize;
    let filled = ((bar_width as f64) * progress) as usize;

    // Time display
    let current = format_duration(app.position_ms);
    let total = format_duration(app.duration_ms());

    // Build the progress bar as two separate strings
    let filled_bar: String = (0..filled)
        .map(|_| symbols::block::FULL)
        .collect();

    let empty_bar: String = (filled..bar_width)
        .map(|_| symbols::line::HORIZONTAL)
        .collect();

    // Progress bar line
    let progress_line = Line::from(vec![
        Span::styled(filled_bar, Style::default().fg(ACCENT)),
        Span::styled(empty_bar, Style::default().fg(SURFACE_BRIGHT)),
    ]);

    // Time line centered below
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

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let (status_text, status_color) = if app.paused {
        ("PAUSED", WARNING)
    } else {
        ("PLAYING", SUCCESS)
    };

    let speed_text = if app.speed == 1.0 {
        String::from("1x")
    } else if app.speed >= 1.0 {
        format!("{}x", app.speed as u32)
    } else {
        format!("{:.2}x", app.speed)
    };

    let divider = Span::styled(" | ", Style::default().fg(SURFACE_BRIGHT));

    let status_line = Line::from(vec![
        Span::styled(
            format!(" {} ", status_text),
            Style::default()
                .fg(SURFACE)
                .bg(status_color)
                .add_modifier(Modifier::BOLD),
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

fn draw_help(f: &mut Frame) {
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

    let paragraph = Paragraph::new(help_sections).block(block);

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
