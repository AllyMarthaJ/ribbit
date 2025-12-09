use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

#[derive(Clone, Copy)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            style: Style::default(),
        }
    }
}

pub struct TerminalEmulator {
    width: usize,
    height: usize,
    grid: Vec<Vec<Cell>>,
    cursor_row: usize,
    cursor_col: usize,
    saved_cursor: Option<(usize, usize)>,
    current_style: Style,
}

impl TerminalEmulator {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            grid: vec![vec![Cell::default(); width]; height],
            cursor_row: 0,
            cursor_col: 0,
            saved_cursor: None,
            current_style: Style::default(),
        }
    }

    pub fn reset(&mut self) {
        self.grid = vec![vec![Cell::default(); self.width]; self.height];
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.saved_cursor = None;
        self.current_style = Style::default();
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;
        self.grid.resize(height, vec![Cell::default(); width]);
        for row in &mut self.grid {
            row.resize(width, Cell::default());
        }
        self.cursor_row = self.cursor_row.min(height.saturating_sub(1));
        self.cursor_col = self.cursor_col.min(width.saturating_sub(1));
    }

    pub fn process(&mut self, input: &str) {
        let mut chars = input.chars().peekable();

        while let Some(c) = chars.next() {
            match c {
                '\x1b' => {
                    if chars.peek() == Some(&'[') {
                        chars.next(); // consume '['
                        self.process_csi(&mut chars);
                    } else if chars.peek() == Some(&'7') {
                        chars.next();
                        self.save_cursor();
                    } else if chars.peek() == Some(&'8') {
                        chars.next();
                        self.restore_cursor();
                    }
                }
                '\r' => {
                    self.cursor_col = 0;
                }
                '\n' => {
                    self.line_feed();
                }
                '\x08' => {
                    // Backspace
                    if self.cursor_col > 0 {
                        self.cursor_col -= 1;
                    }
                }
                '\t' => {
                    // Tab - move to next multiple of 8
                    let next_tab = (self.cursor_col / 8 + 1) * 8;
                    self.cursor_col = next_tab.min(self.width - 1);
                }
                c if !c.is_control() => {
                    self.put_char(c);
                }
                _ => {
                    // Ignore other control characters
                }
            }
        }
    }

    fn process_csi<I: Iterator<Item = char>>(&mut self, chars: &mut std::iter::Peekable<I>) {
        let mut params: Vec<u32> = Vec::new();
        let mut current_param = String::new();
        let mut private_mode = false;

        // Check for private mode indicator
        if chars.peek() == Some(&'?') {
            chars.next();
            private_mode = true;
        }

        // Parse parameters
        loop {
            match chars.peek() {
                Some(&c) if c.is_ascii_digit() => {
                    current_param.push(chars.next().unwrap());
                }
                Some(&';') => {
                    chars.next();
                    params.push(current_param.parse().unwrap_or(0));
                    current_param.clear();
                }
                Some(&c) if c.is_ascii_alphabetic() => {
                    if !current_param.is_empty() {
                        params.push(current_param.parse().unwrap_or(0));
                    }
                    let command = chars.next().unwrap();
                    self.execute_csi(command, &params, private_mode);
                    return;
                }
                _ => return, // Invalid sequence
            }
        }
    }

    fn execute_csi(&mut self, command: char, params: &[u32], _private_mode: bool) {
        match command {
            'A' => {
                // Cursor up
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.cursor_row = self.cursor_row.saturating_sub(n);
            }
            'B' => {
                // Cursor down
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.cursor_row = (self.cursor_row + n).min(self.height - 1);
            }
            'C' => {
                // Cursor forward
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.cursor_col = (self.cursor_col + n).min(self.width - 1);
            }
            'D' => {
                // Cursor back
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.cursor_col = self.cursor_col.saturating_sub(n);
            }
            'E' => {
                // Cursor next line
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.cursor_row = (self.cursor_row + n).min(self.height - 1);
                self.cursor_col = 0;
            }
            'F' => {
                // Cursor previous line
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.cursor_row = self.cursor_row.saturating_sub(n);
                self.cursor_col = 0;
            }
            'G' => {
                // Cursor horizontal absolute
                let col = params.first().copied().unwrap_or(1).max(1) as usize;
                self.cursor_col = (col - 1).min(self.width - 1);
            }
            'H' | 'f' => {
                // Cursor position
                let row = params.first().copied().unwrap_or(1).max(1) as usize;
                let col = params.get(1).copied().unwrap_or(1).max(1) as usize;
                self.cursor_row = (row - 1).min(self.height - 1);
                self.cursor_col = (col - 1).min(self.width - 1);
            }
            'J' => {
                // Erase in display
                let mode = params.first().copied().unwrap_or(0);
                match mode {
                    0 => self.clear_from_cursor_to_end_of_screen(),
                    1 => self.clear_from_start_of_screen_to_cursor(),
                    2 | 3 => self.clear_screen(),
                    _ => {}
                }
            }
            'K' => {
                // Erase in line
                let mode = params.first().copied().unwrap_or(0);
                match mode {
                    0 => self.clear_from_cursor_to_end_of_line(),
                    1 => self.clear_from_start_of_line_to_cursor(),
                    2 => self.clear_line(),
                    _ => {}
                }
            }
            'S' => {
                // Scroll up
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.scroll_up(n);
            }
            'T' => {
                // Scroll down
                let n = params.first().copied().unwrap_or(1).max(1) as usize;
                self.scroll_down(n);
            }
            'm' => {
                // SGR - Select Graphic Rendition
                if params.is_empty() {
                    self.current_style = Style::default();
                } else {
                    self.process_sgr(params);
                }
            }
            's' => {
                // Save cursor position
                self.save_cursor();
            }
            'u' => {
                // Restore cursor position
                self.restore_cursor();
            }
            _ => {
                // Unknown command, ignore
            }
        }
    }

    fn process_sgr(&mut self, params: &[u32]) {
        let mut i = 0;
        while i < params.len() {
            match params[i] {
                0 => self.current_style = Style::default(),
                1 => self.current_style = self.current_style.add_modifier(Modifier::BOLD),
                2 => self.current_style = self.current_style.add_modifier(Modifier::DIM),
                3 => self.current_style = self.current_style.add_modifier(Modifier::ITALIC),
                4 => self.current_style = self.current_style.add_modifier(Modifier::UNDERLINED),
                5 | 6 => self.current_style = self.current_style.add_modifier(Modifier::SLOW_BLINK),
                7 => self.current_style = self.current_style.add_modifier(Modifier::REVERSED),
                8 => self.current_style = self.current_style.add_modifier(Modifier::HIDDEN),
                9 => self.current_style = self.current_style.add_modifier(Modifier::CROSSED_OUT),
                22 => self.current_style = self.current_style.remove_modifier(Modifier::BOLD | Modifier::DIM),
                23 => self.current_style = self.current_style.remove_modifier(Modifier::ITALIC),
                24 => self.current_style = self.current_style.remove_modifier(Modifier::UNDERLINED),
                25 => self.current_style = self.current_style.remove_modifier(Modifier::SLOW_BLINK),
                27 => self.current_style = self.current_style.remove_modifier(Modifier::REVERSED),
                28 => self.current_style = self.current_style.remove_modifier(Modifier::HIDDEN),
                29 => self.current_style = self.current_style.remove_modifier(Modifier::CROSSED_OUT),
                // Foreground colors
                30 => self.current_style = self.current_style.fg(Color::Black),
                31 => self.current_style = self.current_style.fg(Color::Red),
                32 => self.current_style = self.current_style.fg(Color::Green),
                33 => self.current_style = self.current_style.fg(Color::Yellow),
                34 => self.current_style = self.current_style.fg(Color::Blue),
                35 => self.current_style = self.current_style.fg(Color::Magenta),
                36 => self.current_style = self.current_style.fg(Color::Cyan),
                37 => self.current_style = self.current_style.fg(Color::Gray),
                38 => {
                    // Extended foreground color
                    if i + 2 < params.len() && params[i + 1] == 5 {
                        // 256 color mode
                        self.current_style = self.current_style.fg(Color::Indexed(params[i + 2] as u8));
                        i += 2;
                    } else if i + 4 < params.len() && params[i + 1] == 2 {
                        // RGB mode
                        self.current_style = self.current_style.fg(Color::Rgb(
                            params[i + 2] as u8,
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                        ));
                        i += 4;
                    }
                }
                39 => self.current_style = self.current_style.fg(Color::Reset),
                // Background colors
                40 => self.current_style = self.current_style.bg(Color::Black),
                41 => self.current_style = self.current_style.bg(Color::Red),
                42 => self.current_style = self.current_style.bg(Color::Green),
                43 => self.current_style = self.current_style.bg(Color::Yellow),
                44 => self.current_style = self.current_style.bg(Color::Blue),
                45 => self.current_style = self.current_style.bg(Color::Magenta),
                46 => self.current_style = self.current_style.bg(Color::Cyan),
                47 => self.current_style = self.current_style.bg(Color::Gray),
                48 => {
                    // Extended background color
                    if i + 2 < params.len() && params[i + 1] == 5 {
                        self.current_style = self.current_style.bg(Color::Indexed(params[i + 2] as u8));
                        i += 2;
                    } else if i + 4 < params.len() && params[i + 1] == 2 {
                        self.current_style = self.current_style.bg(Color::Rgb(
                            params[i + 2] as u8,
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                        ));
                        i += 4;
                    }
                }
                49 => self.current_style = self.current_style.bg(Color::Reset),
                // Bright foreground colors
                90 => self.current_style = self.current_style.fg(Color::DarkGray),
                91 => self.current_style = self.current_style.fg(Color::LightRed),
                92 => self.current_style = self.current_style.fg(Color::LightGreen),
                93 => self.current_style = self.current_style.fg(Color::LightYellow),
                94 => self.current_style = self.current_style.fg(Color::LightBlue),
                95 => self.current_style = self.current_style.fg(Color::LightMagenta),
                96 => self.current_style = self.current_style.fg(Color::LightCyan),
                97 => self.current_style = self.current_style.fg(Color::White),
                // Bright background colors
                100 => self.current_style = self.current_style.bg(Color::DarkGray),
                101 => self.current_style = self.current_style.bg(Color::LightRed),
                102 => self.current_style = self.current_style.bg(Color::LightGreen),
                103 => self.current_style = self.current_style.bg(Color::LightYellow),
                104 => self.current_style = self.current_style.bg(Color::LightBlue),
                105 => self.current_style = self.current_style.bg(Color::LightMagenta),
                106 => self.current_style = self.current_style.bg(Color::LightCyan),
                107 => self.current_style = self.current_style.bg(Color::White),
                _ => {}
            }
            i += 1;
        }
    }

    fn put_char(&mut self, ch: char) {
        if self.cursor_col >= self.width {
            self.cursor_col = 0;
            self.line_feed();
        }

        self.grid[self.cursor_row][self.cursor_col] = Cell {
            ch,
            style: self.current_style,
        };
        self.cursor_col += 1;
    }

    fn line_feed(&mut self) {
        if self.cursor_row < self.height - 1 {
            self.cursor_row += 1;
        } else {
            self.scroll_up(1);
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n {
            self.grid.remove(0);
            self.grid.push(vec![Cell::default(); self.width]);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n {
            self.grid.pop();
            self.grid.insert(0, vec![Cell::default(); self.width]);
        }
    }

    fn save_cursor(&mut self) {
        self.saved_cursor = Some((self.cursor_row, self.cursor_col));
    }

    fn restore_cursor(&mut self) {
        if let Some((row, col)) = self.saved_cursor {
            self.cursor_row = row.min(self.height - 1);
            self.cursor_col = col.min(self.width - 1);
        }
    }

    fn clear_screen(&mut self) {
        for row in &mut self.grid {
            for cell in row {
                *cell = Cell::default();
            }
        }
    }

    fn clear_from_cursor_to_end_of_screen(&mut self) {
        self.clear_from_cursor_to_end_of_line();
        for row in self.cursor_row + 1..self.height {
            for cell in &mut self.grid[row] {
                *cell = Cell::default();
            }
        }
    }

    fn clear_from_start_of_screen_to_cursor(&mut self) {
        for row in 0..self.cursor_row {
            for cell in &mut self.grid[row] {
                *cell = Cell::default();
            }
        }
        self.clear_from_start_of_line_to_cursor();
    }

    fn clear_line(&mut self) {
        for cell in &mut self.grid[self.cursor_row] {
            *cell = Cell::default();
        }
    }

    fn clear_from_cursor_to_end_of_line(&mut self) {
        for col in self.cursor_col..self.width {
            self.grid[self.cursor_row][col] = Cell::default();
        }
    }

    fn clear_from_start_of_line_to_cursor(&mut self) {
        for col in 0..=self.cursor_col.min(self.width - 1) {
            self.grid[self.cursor_row][col] = Cell::default();
        }
    }

    /// Render the terminal grid to ratatui Lines
    pub fn render(&self) -> Vec<Line<'static>> {
        let mut lines = Vec::with_capacity(self.height);

        for row in &self.grid {
            let mut spans: Vec<Span<'static>> = Vec::new();
            let mut current_style = Style::default();
            let mut current_text = String::new();

            for cell in row {
                if cell.style != current_style {
                    if !current_text.is_empty() {
                        spans.push(Span::styled(current_text.clone(), current_style));
                        current_text.clear();
                    }
                    current_style = cell.style;
                }
                current_text.push(cell.ch);
            }

            if !current_text.is_empty() {
                spans.push(Span::styled(current_text, current_style));
            }

            lines.push(Line::from(spans));
        }

        // Trim trailing empty lines
        while lines.last().map(|l| l.spans.iter().all(|s| s.content.trim().is_empty())).unwrap_or(false) {
            lines.pop();
        }

        lines
    }
}
