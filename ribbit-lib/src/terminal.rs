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

/// Parser state for handling escape sequences
#[derive(Debug, Clone, PartialEq)]
enum ParserState {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    DcsEntry,
    DcsParam,
    DcsIntermediate,
    DcsPassthrough,
    OscString,
    SosString,
}

pub struct TerminalEmulator {
    width: usize,
    height: usize,
    grid: Vec<Vec<Cell>>,
    cursor_row: usize,
    cursor_col: usize,
    saved_cursor: Option<(usize, usize)>,
    current_style: Style,
    // Parser state
    state: ParserState,
    params: Vec<u32>,
    current_param: u32,
    intermediates: Vec<char>,
    osc_string: String,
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
            state: ParserState::Ground,
            params: Vec::new(),
            current_param: 0,
            intermediates: Vec::new(),
            osc_string: String::new(),
        }
    }

    pub fn reset(&mut self) {
        self.grid = vec![vec![Cell::default(); self.width]; self.height];
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.saved_cursor = None;
        self.current_style = Style::default();
        self.state = ParserState::Ground;
        self.params.clear();
        self.current_param = 0;
        self.intermediates.clear();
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

    /// Process input through the state machine
    pub fn process(&mut self, input: &str) {
        for c in input.chars() {
            self.process_char(c);
        }
    }

    fn process_char(&mut self, c: char) {
        match self.state {
            ParserState::Ground => self.ground(c),
            ParserState::Escape => self.escape(c),
            ParserState::EscapeIntermediate => self.escape_intermediate(c),
            ParserState::CsiEntry => self.csi_entry(c),
            ParserState::CsiParam => self.csi_param(c),
            ParserState::CsiIntermediate => self.csi_intermediate(c),
            ParserState::DcsEntry => self.dcs_entry(c),
            ParserState::DcsParam => self.dcs_param(c),
            ParserState::DcsIntermediate => self.dcs_intermediate(c),
            ParserState::DcsPassthrough => self.dcs_passthrough(c),
            ParserState::OscString => self.osc_string(c),
            ParserState::SosString => self.sos_string(c),
        }
    }

    // =========================================================================
    // State handlers
    // =========================================================================

    fn ground(&mut self, c: char) {
        match c {
            // C0 control characters
            '\x00'..='\x1f' => self.execute_c0(c),
            // Printable characters
            ' '..='~' => self.print(c),
            // UTF-8 characters
            c if !c.is_control() => self.print(c),
            // Ignore other characters (DEL, C1 in 8-bit form, etc.)
            _ => {}
        }
    }

    fn escape(&mut self, c: char) {
        match c {
            // C0 controls are executed immediately
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => self.execute_c0(c),
            // Intermediate bytes (0x20-0x2F)
            ' '..='/' => {
                self.intermediates.push(c);
                self.state = ParserState::EscapeIntermediate;
            }
            // ESC [ -> CSI
            '[' => {
                self.clear_params();
                self.state = ParserState::CsiEntry;
            }
            // ESC ] -> OSC
            ']' => {
                self.osc_string.clear();
                self.state = ParserState::OscString;
            }
            // ESC P -> DCS
            'P' => {
                self.clear_params();
                self.state = ParserState::DcsEntry;
            }
            // ESC X (SOS), ESC ^ (PM), ESC _ (APC) -> string that ends with ST
            'X' | '^' | '_' => {
                self.state = ParserState::SosString;
            }
            // Final bytes (0x30-0x7E) - execute escape sequence
            '0'..='~' => {
                self.execute_esc(c);
                self.state = ParserState::Ground;
            }
            // ESC ESC - stay in escape state
            '\x1b' => {}
            // Anything else goes back to ground
            _ => self.state = ParserState::Ground,
        }
    }

    fn escape_intermediate(&mut self, c: char) {
        match c {
            // More intermediate bytes
            ' '..='/' => {
                self.intermediates.push(c);
            }
            // Final byte - execute and return to ground
            '0'..='~' => {
                self.execute_esc_intermediate(c);
                self.state = ParserState::Ground;
            }
            // ESC starts new escape sequence
            '\x1b' => {
                self.intermediates.clear();
                self.state = ParserState::Escape;
            }
            // Anything else cancels
            _ => {
                self.intermediates.clear();
                self.state = ParserState::Ground;
            }
        }
    }

    fn csi_entry(&mut self, c: char) {
        match c {
            // C0 controls executed immediately
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => self.execute_c0(c),
            // Parameter bytes (includes private markers ? > = < !)
            '0'..='?' => {
                self.collect_param(c);
                self.state = ParserState::CsiParam;
            }
            // Intermediate bytes
            ' '..='/' => {
                self.intermediates.push(c);
                self.state = ParserState::CsiIntermediate;
            }
            // Final byte - execute
            '@'..='~' => {
                self.execute_csi(c);
                self.state = ParserState::Ground;
            }
            // ESC starts new escape
            '\x1b' => {
                self.state = ParserState::Escape;
            }
            _ => self.state = ParserState::Ground,
        }
    }

    fn csi_param(&mut self, c: char) {
        match c {
            // C0 controls
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => self.execute_c0(c),
            // More parameters
            '0'..='?' => self.collect_param(c),
            // Intermediate bytes
            ' '..='/' => {
                self.intermediates.push(c);
                self.state = ParserState::CsiIntermediate;
            }
            // Final byte
            '@'..='~' => {
                self.execute_csi(c);
                self.state = ParserState::Ground;
            }
            '\x1b' => self.state = ParserState::Escape,
            _ => self.state = ParserState::Ground,
        }
    }

    fn csi_intermediate(&mut self, c: char) {
        match c {
            // C0 controls
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => self.execute_c0(c),
            // More intermediates
            ' '..='/' => self.intermediates.push(c),
            // Final byte
            '@'..='~' => {
                self.execute_csi(c);
                self.state = ParserState::Ground;
            }
            '\x1b' => self.state = ParserState::Escape,
            _ => self.state = ParserState::Ground,
        }
    }

    fn dcs_entry(&mut self, c: char) {
        match c {
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => {} // Ignore
            '0'..='?' => {
                self.collect_param(c);
                self.state = ParserState::DcsParam;
            }
            ' '..='/' => {
                self.intermediates.push(c);
                self.state = ParserState::DcsIntermediate;
            }
            '@'..='~' => self.state = ParserState::DcsPassthrough,
            '\x1b' => self.state = ParserState::Escape,
            _ => self.state = ParserState::Ground,
        }
    }

    fn dcs_param(&mut self, c: char) {
        match c {
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => {} // Ignore
            '0'..='?' => self.collect_param(c),
            ' '..='/' => {
                self.intermediates.push(c);
                self.state = ParserState::DcsIntermediate;
            }
            '@'..='~' => self.state = ParserState::DcsPassthrough,
            '\x1b' => self.state = ParserState::Escape,
            _ => self.state = ParserState::Ground,
        }
    }

    fn dcs_intermediate(&mut self, c: char) {
        match c {
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => {} // Ignore
            ' '..='/' => self.intermediates.push(c),
            '@'..='~' => self.state = ParserState::DcsPassthrough,
            '\x1b' => self.state = ParserState::Escape,
            _ => self.state = ParserState::Ground,
        }
    }

    fn dcs_passthrough(&mut self, c: char) {
        match c {
            // ST (String Terminator) via ESC \
            '\x1b' => self.state = ParserState::Escape,
            // C0 subset that's recognized
            '\x00'..='\x17' | '\x19' | '\x1c'..='\x1f' => {} // Ignore in passthrough
            // All other characters are part of the DCS string (ignored)
            _ => {}
        }
    }

    fn osc_string(&mut self, c: char) {
        match c {
            // BEL terminates OSC
            '\x07' => self.state = ParserState::Ground,
            // ESC might be start of ST
            '\x1b' => self.state = ParserState::Escape,
            // Collect string (we ignore OSC content)
            _ => {}
        }
    }

    fn sos_string(&mut self, c: char) {
        match c {
            // ESC might be start of ST
            '\x1b' => self.state = ParserState::Escape,
            // Everything else is part of the string
            _ => {}
        }
    }

    // =========================================================================
    // Actions
    // =========================================================================

    fn clear_params(&mut self) {
        self.params.clear();
        self.current_param = 0;
        self.intermediates.clear();
    }

    fn collect_param(&mut self, c: char) {
        match c {
            '0'..='9' => {
                self.current_param = self.current_param.saturating_mul(10)
                    .saturating_add(c as u32 - '0' as u32);
            }
            ';' | ':' => {
                self.params.push(self.current_param);
                self.current_param = 0;
            }
            // Private mode indicators and other parameter bytes - just note them
            '?' | '>' | '=' | '<' | '!' => {
                // We could track these, but for now we just skip them
                // They modify the meaning of the sequence
            }
            _ => {}
        }
    }

    fn print(&mut self, ch: char) {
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

    fn execute_c0(&mut self, c: char) {
        match c {
            '\x07' => {} // BEL - ignore
            '\x08' => {  // BS - Backspace
                self.cursor_col = self.cursor_col.saturating_sub(1);
            }
            '\x09' => {  // HT - Tab
                let next_tab = (self.cursor_col / 8 + 1) * 8;
                self.cursor_col = next_tab.min(self.width - 1);
            }
            '\x0a' | '\x0b' | '\x0c' => {  // LF, VT, FF - Line feed
                self.line_feed();
            }
            '\x0d' => {  // CR - Carriage return
                self.cursor_col = 0;
            }
            '\x1b' => {  // ESC - Start escape sequence
                self.intermediates.clear();
                self.state = ParserState::Escape;
            }
            _ => {} // Ignore other C0 controls
        }
    }

    fn execute_esc(&mut self, c: char) {
        match c {
            '7' => self.save_cursor(),
            '8' => self.restore_cursor(),
            'c' => self.reset(),
            'D' => self.line_feed(),       // IND - Index (line feed)
            'E' => {                        // NEL - Next line
                self.cursor_col = 0;
                self.line_feed();
            }
            'M' => self.reverse_index(),   // RI - Reverse index
            '=' => {}                       // DECKPAM - Application keypad
            '>' => {}                       // DECKPNM - Normal keypad
            'H' => {}                       // HTS - Set tab stop (ignored)
            'N' | 'O' => {}                 // SS2/SS3 - Single shifts (ignored)
            '\\' => {                       // ST - String terminator
                // Returns us to ground if we were in a string state
                self.state = ParserState::Ground;
            }
            _ => {}
        }
    }

    fn execute_esc_intermediate(&mut self, c: char) {
        // Handle sequences like ESC ( B, ESC ) 0, etc.
        // These are character set designations - we ignore them
        match (self.intermediates.first(), c) {
            (Some(&'('), _) => {} // G0 charset
            (Some(&')'), _) => {} // G1 charset
            (Some(&'*'), _) => {} // G2 charset
            (Some(&'+'), _) => {} // G3 charset
            (Some(&'#'), '8') => self.fill_screen_with_e(), // DECALN
            _ => {}
        }
        self.intermediates.clear();
    }

    fn execute_csi(&mut self, c: char) {
        // Finalize current parameter
        if self.current_param > 0 || !self.params.is_empty() {
            self.params.push(self.current_param);
        }
        self.current_param = 0;

        let p1 = self.params.first().copied().unwrap_or(0);
        let p2 = self.params.get(1).copied().unwrap_or(0);

        match c {
            // Cursor movement
            'A' => self.cursor_up(p1.max(1) as usize),
            'B' | 'e' => self.cursor_down(p1.max(1) as usize),
            'C' | 'a' => self.cursor_forward(p1.max(1) as usize),
            'D' => self.cursor_back(p1.max(1) as usize),
            'E' => {  // CNL - Cursor next line
                self.cursor_down(p1.max(1) as usize);
                self.cursor_col = 0;
            }
            'F' => {  // CPL - Cursor previous line
                self.cursor_up(p1.max(1) as usize);
                self.cursor_col = 0;
            }
            'G' | '`' => {  // CHA - Cursor horizontal absolute
                self.cursor_col = (p1.max(1) as usize - 1).min(self.width - 1);
            }
            'H' | 'f' => {  // CUP - Cursor position
                let row = p1.max(1) as usize;
                let col = p2.max(1) as usize;
                self.cursor_row = (row - 1).min(self.height - 1);
                self.cursor_col = (col - 1).min(self.width - 1);
            }
            'd' => {  // VPA - Vertical position absolute
                self.cursor_row = (p1.max(1) as usize - 1).min(self.height - 1);
            }

            // Erase operations
            'J' => {
                match p1 {
                    0 => self.clear_from_cursor_to_end_of_screen(),
                    1 => self.clear_from_start_of_screen_to_cursor(),
                    2 | 3 => self.clear_screen(),
                    _ => {}
                }
            }
            'K' => {
                match p1 {
                    0 => self.clear_from_cursor_to_end_of_line(),
                    1 => self.clear_from_start_of_line_to_cursor(),
                    2 => self.clear_line(),
                    _ => {}
                }
            }
            'X' => {  // ECH - Erase characters
                let n = p1.max(1) as usize;
                for i in 0..n {
                    let col = self.cursor_col + i;
                    if col < self.width {
                        self.grid[self.cursor_row][col] = Cell::default();
                    }
                }
            }

            // Line operations
            'L' => self.insert_lines(p1.max(1) as usize),
            'M' => self.delete_lines(p1.max(1) as usize),

            // Character operations
            '@' => self.insert_chars(p1.max(1) as usize),
            'P' => self.delete_chars(p1.max(1) as usize),

            // Scroll operations
            'S' => self.scroll_up(p1.max(1) as usize),
            'T' => self.scroll_down(p1.max(1) as usize),

            // Cursor save/restore
            's' => self.save_cursor(),
            'u' => self.restore_cursor(),

            // SGR - Select Graphic Rendition
            'm' => {
                if self.params.is_empty() {
                    self.current_style = Style::default();
                } else {
                    // Clone params to avoid borrow issues
                    let params = self.params.clone();
                    self.process_sgr(&params);
                }
            }

            // Scroll region (DECSTBM) - we note it but don't implement scroll regions
            'r' => {}

            // Mode set/reset (ignored)
            'h' | 'l' => {}

            // Device status reports (ignored)
            'n' => {}

            // Window manipulation (ignored)
            't' => {}

            // Soft reset
            'p' => {
                // DECSTR when intermediates contain '!'
                if self.intermediates.contains(&'!') {
                    self.soft_reset();
                }
            }

            // Everything else is ignored
            _ => {}
        }

        self.params.clear();
        self.intermediates.clear();
    }

    // =========================================================================
    // Cursor operations
    // =========================================================================

    fn cursor_up(&mut self, n: usize) {
        self.cursor_row = self.cursor_row.saturating_sub(n);
    }

    fn cursor_down(&mut self, n: usize) {
        self.cursor_row = (self.cursor_row + n).min(self.height - 1);
    }

    fn cursor_forward(&mut self, n: usize) {
        self.cursor_col = (self.cursor_col + n).min(self.width - 1);
    }

    fn cursor_back(&mut self, n: usize) {
        self.cursor_col = self.cursor_col.saturating_sub(n);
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

    // =========================================================================
    // Line operations
    // =========================================================================

    fn line_feed(&mut self) {
        if self.cursor_row < self.height - 1 {
            self.cursor_row += 1;
        } else {
            self.scroll_up(1);
        }
    }

    fn reverse_index(&mut self) {
        if self.cursor_row > 0 {
            self.cursor_row -= 1;
        } else {
            self.scroll_down(1);
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n.min(self.height) {
            self.grid.remove(0);
            self.grid.push(vec![Cell::default(); self.width]);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.height) {
            self.grid.pop();
            self.grid.insert(0, vec![Cell::default(); self.width]);
        }
    }

    fn insert_lines(&mut self, n: usize) {
        for _ in 0..n.min(self.height - self.cursor_row) {
            if self.cursor_row < self.height {
                self.grid.remove(self.height - 1);
                self.grid.insert(self.cursor_row, vec![Cell::default(); self.width]);
            }
        }
    }

    fn delete_lines(&mut self, n: usize) {
        for _ in 0..n.min(self.height - self.cursor_row) {
            if self.cursor_row < self.height {
                self.grid.remove(self.cursor_row);
                self.grid.push(vec![Cell::default(); self.width]);
            }
        }
    }

    // =========================================================================
    // Character operations
    // =========================================================================

    fn insert_chars(&mut self, n: usize) {
        let row = &mut self.grid[self.cursor_row];
        for _ in 0..n.min(self.width - self.cursor_col) {
            row.pop();
            row.insert(self.cursor_col, Cell::default());
        }
    }

    fn delete_chars(&mut self, n: usize) {
        let row = &mut self.grid[self.cursor_row];
        for _ in 0..n.min(self.width - self.cursor_col) {
            if self.cursor_col < row.len() {
                row.remove(self.cursor_col);
                row.push(Cell::default());
            }
        }
    }

    // =========================================================================
    // Clear operations
    // =========================================================================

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

    // =========================================================================
    // Other operations
    // =========================================================================

    fn soft_reset(&mut self) {
        self.current_style = Style::default();
        self.saved_cursor = None;
    }

    fn fill_screen_with_e(&mut self) {
        // DECALN - fill screen with 'E' for alignment test
        for row in &mut self.grid {
            for cell in row {
                cell.ch = 'E';
            }
        }
    }

    // =========================================================================
    // SGR (Select Graphic Rendition)
    // =========================================================================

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
                // Standard foreground colors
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
                    if let Some(color) = self.parse_extended_color(&params[i..]) {
                        self.current_style = self.current_style.fg(color);
                        // Skip the color parameters
                        if params.get(i + 1) == Some(&5) {
                            i += 2;
                        } else if params.get(i + 1) == Some(&2) {
                            i += 4;
                        }
                    }
                }
                39 => self.current_style = self.current_style.fg(Color::Reset),
                // Standard background colors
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
                    if let Some(color) = self.parse_extended_color(&params[i..]) {
                        self.current_style = self.current_style.bg(color);
                        if params.get(i + 1) == Some(&5) {
                            i += 2;
                        } else if params.get(i + 1) == Some(&2) {
                            i += 4;
                        }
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

    fn parse_extended_color(&self, params: &[u32]) -> Option<Color> {
        match params.get(1) {
            Some(&5) => {
                // 256 color mode: 38;5;n or 48;5;n
                params.get(2).map(|&n| Color::Indexed(n as u8))
            }
            Some(&2) => {
                // RGB mode: 38;2;r;g;b or 48;2;r;g;b
                let r = params.get(2).copied().unwrap_or(0) as u8;
                let g = params.get(3).copied().unwrap_or(0) as u8;
                let b = params.get(4).copied().unwrap_or(0) as u8;
                Some(Color::Rgb(r, g, b))
            }
            _ => None,
        }
    }

    // =========================================================================
    // Rendering
    // =========================================================================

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
