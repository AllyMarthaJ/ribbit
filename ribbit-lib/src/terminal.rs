use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::VecDeque;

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

/// Complete state for one screen buffer (main or alternate)
#[derive(Clone)]
struct ScreenBuffer {
    grid: Vec<Vec<Cell>>,
    cursor_row: usize,
    cursor_col: usize,
    saved_cursor: Option<(usize, usize)>,
    current_style: Style,
}

impl ScreenBuffer {
    fn new(width: usize, height: usize) -> Self {
        Self {
            grid: vec![vec![Cell::default(); width]; height],
            cursor_row: 0,
            cursor_col: 0,
            saved_cursor: None,
            current_style: Style::default(),
        }
    }

    fn reset(&mut self, width: usize, height: usize) {
        self.grid = vec![vec![Cell::default(); width]; height];
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.saved_cursor = None;
        self.current_style = Style::default();
    }
}

pub struct TerminalEmulator {
    width: usize,
    height: usize,

    // Dual screen buffers
    main_buffer: ScreenBuffer,
    alt_buffer: ScreenBuffer,
    using_alt_buffer: bool,

    // Scrollback history (main buffer only)
    scrollback: VecDeque<Vec<Cell>>,
    scrollback_limit: usize,

    // Parser state
    state: ParserState,
    params: Vec<u32>,
    current_param: u32,
    intermediates: Vec<char>,
    osc_string: String,
    private_mode: Option<char>,
}

impl TerminalEmulator {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            main_buffer: ScreenBuffer::new(width, height),
            alt_buffer: ScreenBuffer::new(width, height),
            using_alt_buffer: false,
            scrollback: VecDeque::new(),
            scrollback_limit: 10_000,
            state: ParserState::Ground,
            params: Vec::new(),
            current_param: 0,
            intermediates: Vec::new(),
            osc_string: String::new(),
            private_mode: None,
        }
    }

    pub fn reset(&mut self) {
        self.main_buffer.reset(self.width, self.height);
        self.alt_buffer.reset(self.width, self.height);
        self.using_alt_buffer = false;
        self.scrollback.clear();
        self.state = ParserState::Ground;
        self.params.clear();
        self.current_param = 0;
        self.intermediates.clear();
        self.private_mode = None;
    }

    // Buffer accessors
    fn current_buffer(&self) -> &ScreenBuffer {
        if self.using_alt_buffer {
            &self.alt_buffer
        } else {
            &self.main_buffer
        }
    }

    fn current_buffer_mut(&mut self) -> &mut ScreenBuffer {
        if self.using_alt_buffer {
            &mut self.alt_buffer
        } else {
            &mut self.main_buffer
        }
    }

    // Alternate screen buffer switching
    fn enter_alternate_screen(&mut self) {
        if self.using_alt_buffer {
            return; // Already in alternate screen
        }
        // Clear alternate buffer for fresh use
        self.alt_buffer.reset(self.width, self.height);
        self.using_alt_buffer = true;
    }

    fn leave_alternate_screen(&mut self) {
        if !self.using_alt_buffer {
            return; // Already in main screen
        }
        // Switch back - main buffer state is preserved
        self.using_alt_buffer = false;
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        self.width = width;
        self.height = height;

        // Resize both buffers
        for buffer in [&mut self.main_buffer, &mut self.alt_buffer] {
            buffer.grid.resize(height, vec![Cell::default(); width]);
            for row in &mut buffer.grid {
                row.resize(width, Cell::default());
            }
            buffer.cursor_row = buffer.cursor_row.min(height.saturating_sub(1));
            buffer.cursor_col = buffer.cursor_col.min(width.saturating_sub(1));
        }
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
        self.private_mode = None;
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
            // Private mode indicators - track them for mode commands
            '?' | '>' | '=' | '<' | '!' => {
                self.private_mode = Some(c);
            }
            _ => {}
        }
    }

    fn print(&mut self, ch: char) {
        // Check for wrap-around
        if self.current_buffer().cursor_col >= self.width {
            self.current_buffer_mut().cursor_col = 0;
            self.line_feed();
        }

        let buf = self.current_buffer_mut();
        let row = buf.cursor_row;
        let col = buf.cursor_col;
        buf.grid[row][col] = Cell {
            ch,
            style: buf.current_style,
        };
        buf.cursor_col += 1;
    }

    fn execute_c0(&mut self, c: char) {
        match c {
            '\x07' => {} // BEL - ignore
            '\x08' => {  // BS - Backspace
                let buf = self.current_buffer_mut();
                buf.cursor_col = buf.cursor_col.saturating_sub(1);
            }
            '\x09' => {  // HT - Tab
                let width = self.width;
                let buf = self.current_buffer_mut();
                let next_tab = (buf.cursor_col / 8 + 1) * 8;
                buf.cursor_col = next_tab.min(width - 1);
            }
            '\x0a' | '\x0b' | '\x0c' => {  // LF, VT, FF - Line feed
                self.line_feed();
            }
            '\x0d' => {  // CR - Carriage return
                self.current_buffer_mut().cursor_col = 0;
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
                self.current_buffer_mut().cursor_col = 0;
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
                self.current_buffer_mut().cursor_col = 0;
            }
            'F' => {  // CPL - Cursor previous line
                self.cursor_up(p1.max(1) as usize);
                self.current_buffer_mut().cursor_col = 0;
            }
            'G' | '`' => {  // CHA - Cursor horizontal absolute
                self.current_buffer_mut().cursor_col = (p1.max(1) as usize - 1).min(self.width - 1);
            }
            'H' | 'f' => {  // CUP - Cursor position
                let row = p1.max(1) as usize;
                let col = p2.max(1) as usize;
                let height = self.height;
                let width = self.width;
                let buf = self.current_buffer_mut();
                buf.cursor_row = (row - 1).min(height - 1);
                buf.cursor_col = (col - 1).min(width - 1);
            }
            'd' => {  // VPA - Vertical position absolute
                self.current_buffer_mut().cursor_row = (p1.max(1) as usize - 1).min(self.height - 1);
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
                let width = self.width;
                let buf = self.current_buffer_mut();
                let row = buf.cursor_row;
                let start_col = buf.cursor_col;
                for i in 0..n {
                    let col = start_col + i;
                    if col < width {
                        buf.grid[row][col] = Cell::default();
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
                    self.current_buffer_mut().current_style = Style::default();
                } else {
                    // Clone params to avoid borrow issues
                    let params = self.params.clone();
                    self.process_sgr(&params);
                }
            }

            // Scroll region (DECSTBM) - we note it but don't implement scroll regions
            'r' => {}

            // Mode set/reset
            'h' | 'l' => {
                let is_set = c == 'h';
                if self.private_mode == Some('?') {
                    // DEC private modes
                    let params = self.params.clone();
                    for param in params {
                        match param {
                            // Alternate screen buffer variants
                            47 | 1047 | 1049 => {
                                if is_set {
                                    self.enter_alternate_screen();
                                } else {
                                    self.leave_alternate_screen();
                                }
                            }
                            // Other private modes (cursor visibility, mouse, etc.) - ignored for now
                            _ => {}
                        }
                    }
                }
            }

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
        let buf = self.current_buffer_mut();
        buf.cursor_row = buf.cursor_row.saturating_sub(n);
    }

    fn cursor_down(&mut self, n: usize) {
        let height = self.height;
        let buf = self.current_buffer_mut();
        buf.cursor_row = (buf.cursor_row + n).min(height - 1);
    }

    fn cursor_forward(&mut self, n: usize) {
        let width = self.width;
        let buf = self.current_buffer_mut();
        buf.cursor_col = (buf.cursor_col + n).min(width - 1);
    }

    fn cursor_back(&mut self, n: usize) {
        let buf = self.current_buffer_mut();
        buf.cursor_col = buf.cursor_col.saturating_sub(n);
    }

    fn save_cursor(&mut self) {
        let buf = self.current_buffer_mut();
        buf.saved_cursor = Some((buf.cursor_row, buf.cursor_col));
    }

    fn restore_cursor(&mut self) {
        let height = self.height;
        let width = self.width;
        let buf = self.current_buffer_mut();
        if let Some((row, col)) = buf.saved_cursor {
            buf.cursor_row = row.min(height - 1);
            buf.cursor_col = col.min(width - 1);
        }
    }

    // =========================================================================
    // Line operations
    // =========================================================================

    fn line_feed(&mut self) {
        let height = self.height;
        if self.current_buffer().cursor_row < height - 1 {
            self.current_buffer_mut().cursor_row += 1;
        } else {
            self.scroll_up(1);
        }
    }

    fn reverse_index(&mut self) {
        if self.current_buffer().cursor_row > 0 {
            self.current_buffer_mut().cursor_row -= 1;
        } else {
            self.scroll_down(1);
        }
    }

    fn scroll_up(&mut self, n: usize) {
        let width = self.width;
        let height = self.height;
        let is_main = !self.using_alt_buffer;

        for _ in 0..n.min(height) {
            let buf = self.current_buffer_mut();
            let removed_line = buf.grid.remove(0);
            buf.grid.push(vec![Cell::default(); width]);

            // Preserve scrollback only for main buffer
            if is_main {
                self.scrollback.push_back(removed_line);
                while self.scrollback.len() > self.scrollback_limit {
                    self.scrollback.pop_front();
                }
            }
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let width = self.width;
        let height = self.height;

        for _ in 0..n.min(height) {
            let buf = self.current_buffer_mut();
            buf.grid.pop();
            buf.grid.insert(0, vec![Cell::default(); width]);
        }
    }

    fn insert_lines(&mut self, n: usize) {
        let width = self.width;
        let height = self.height;
        let cursor_row = self.current_buffer().cursor_row;

        for _ in 0..n.min(height - cursor_row) {
            let buf = self.current_buffer_mut();
            if buf.cursor_row < height {
                buf.grid.remove(height - 1);
                buf.grid.insert(buf.cursor_row, vec![Cell::default(); width]);
            }
        }
    }

    fn delete_lines(&mut self, n: usize) {
        let width = self.width;
        let height = self.height;
        let cursor_row = self.current_buffer().cursor_row;

        for _ in 0..n.min(height - cursor_row) {
            let buf = self.current_buffer_mut();
            if buf.cursor_row < height {
                buf.grid.remove(buf.cursor_row);
                buf.grid.push(vec![Cell::default(); width]);
            }
        }
    }

    // =========================================================================
    // Character operations
    // =========================================================================

    fn insert_chars(&mut self, n: usize) {
        let width = self.width;
        let buf = self.current_buffer_mut();
        let cursor_row = buf.cursor_row;
        let cursor_col = buf.cursor_col;
        let row = &mut buf.grid[cursor_row];
        for _ in 0..n.min(width - cursor_col) {
            row.pop();
            row.insert(cursor_col, Cell::default());
        }
    }

    fn delete_chars(&mut self, n: usize) {
        let width = self.width;
        let buf = self.current_buffer_mut();
        let cursor_row = buf.cursor_row;
        let cursor_col = buf.cursor_col;
        let row = &mut buf.grid[cursor_row];
        for _ in 0..n.min(width - cursor_col) {
            if cursor_col < row.len() {
                row.remove(cursor_col);
                row.push(Cell::default());
            }
        }
    }

    // =========================================================================
    // Clear operations
    // =========================================================================

    fn clear_screen(&mut self) {
        let buf = self.current_buffer_mut();
        for row in &mut buf.grid {
            for cell in row {
                *cell = Cell::default();
            }
        }
    }

    fn clear_from_cursor_to_end_of_screen(&mut self) {
        self.clear_from_cursor_to_end_of_line();
        let height = self.height;
        let cursor_row = self.current_buffer().cursor_row;
        let buf = self.current_buffer_mut();
        for row in cursor_row + 1..height {
            for cell in &mut buf.grid[row] {
                *cell = Cell::default();
            }
        }
    }

    fn clear_from_start_of_screen_to_cursor(&mut self) {
        let cursor_row = self.current_buffer().cursor_row;
        {
            let buf = self.current_buffer_mut();
            for row in 0..cursor_row {
                for cell in &mut buf.grid[row] {
                    *cell = Cell::default();
                }
            }
        }
        self.clear_from_start_of_line_to_cursor();
    }

    fn clear_line(&mut self) {
        let buf = self.current_buffer_mut();
        let cursor_row = buf.cursor_row;
        for cell in &mut buf.grid[cursor_row] {
            *cell = Cell::default();
        }
    }

    fn clear_from_cursor_to_end_of_line(&mut self) {
        let width = self.width;
        let buf = self.current_buffer_mut();
        let cursor_row = buf.cursor_row;
        let cursor_col = buf.cursor_col;
        for col in cursor_col..width {
            buf.grid[cursor_row][col] = Cell::default();
        }
    }

    fn clear_from_start_of_line_to_cursor(&mut self) {
        let width = self.width;
        let buf = self.current_buffer_mut();
        let cursor_row = buf.cursor_row;
        let cursor_col = buf.cursor_col;
        for col in 0..=cursor_col.min(width - 1) {
            buf.grid[cursor_row][col] = Cell::default();
        }
    }

    // =========================================================================
    // Other operations
    // =========================================================================

    fn soft_reset(&mut self) {
        let buf = self.current_buffer_mut();
        buf.current_style = Style::default();
        buf.saved_cursor = None;
    }

    fn fill_screen_with_e(&mut self) {
        // DECALN - fill screen with 'E' for alignment test
        let buf = self.current_buffer_mut();
        for row in &mut buf.grid {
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
            let buf = self.current_buffer_mut();
            match params[i] {
                0 => buf.current_style = Style::default(),
                1 => buf.current_style = buf.current_style.add_modifier(Modifier::BOLD),
                2 => buf.current_style = buf.current_style.add_modifier(Modifier::DIM),
                3 => buf.current_style = buf.current_style.add_modifier(Modifier::ITALIC),
                4 => buf.current_style = buf.current_style.add_modifier(Modifier::UNDERLINED),
                5 | 6 => buf.current_style = buf.current_style.add_modifier(Modifier::SLOW_BLINK),
                7 => buf.current_style = buf.current_style.add_modifier(Modifier::REVERSED),
                8 => buf.current_style = buf.current_style.add_modifier(Modifier::HIDDEN),
                9 => buf.current_style = buf.current_style.add_modifier(Modifier::CROSSED_OUT),
                22 => buf.current_style = buf.current_style.remove_modifier(Modifier::BOLD | Modifier::DIM),
                23 => buf.current_style = buf.current_style.remove_modifier(Modifier::ITALIC),
                24 => buf.current_style = buf.current_style.remove_modifier(Modifier::UNDERLINED),
                25 => buf.current_style = buf.current_style.remove_modifier(Modifier::SLOW_BLINK),
                27 => buf.current_style = buf.current_style.remove_modifier(Modifier::REVERSED),
                28 => buf.current_style = buf.current_style.remove_modifier(Modifier::HIDDEN),
                29 => buf.current_style = buf.current_style.remove_modifier(Modifier::CROSSED_OUT),
                // Standard foreground colors
                30 => buf.current_style = buf.current_style.fg(Color::Black),
                31 => buf.current_style = buf.current_style.fg(Color::Red),
                32 => buf.current_style = buf.current_style.fg(Color::Green),
                33 => buf.current_style = buf.current_style.fg(Color::Yellow),
                34 => buf.current_style = buf.current_style.fg(Color::Blue),
                35 => buf.current_style = buf.current_style.fg(Color::Magenta),
                36 => buf.current_style = buf.current_style.fg(Color::Cyan),
                37 => buf.current_style = buf.current_style.fg(Color::Gray),
                38 => {
                    // Extended foreground color
                    if let Some(color) = Self::parse_extended_color(&params[i..]) {
                        buf.current_style = buf.current_style.fg(color);
                        // Skip the color parameters
                        if params.get(i + 1) == Some(&5) {
                            i += 2;
                        } else if params.get(i + 1) == Some(&2) {
                            i += 4;
                        }
                    }
                }
                39 => buf.current_style = buf.current_style.fg(Color::Reset),
                // Standard background colors
                40 => buf.current_style = buf.current_style.bg(Color::Black),
                41 => buf.current_style = buf.current_style.bg(Color::Red),
                42 => buf.current_style = buf.current_style.bg(Color::Green),
                43 => buf.current_style = buf.current_style.bg(Color::Yellow),
                44 => buf.current_style = buf.current_style.bg(Color::Blue),
                45 => buf.current_style = buf.current_style.bg(Color::Magenta),
                46 => buf.current_style = buf.current_style.bg(Color::Cyan),
                47 => buf.current_style = buf.current_style.bg(Color::Gray),
                48 => {
                    // Extended background color
                    if let Some(color) = Self::parse_extended_color(&params[i..]) {
                        buf.current_style = buf.current_style.bg(color);
                        if params.get(i + 1) == Some(&5) {
                            i += 2;
                        } else if params.get(i + 1) == Some(&2) {
                            i += 4;
                        }
                    }
                }
                49 => buf.current_style = buf.current_style.bg(Color::Reset),
                // Bright foreground colors
                90 => buf.current_style = buf.current_style.fg(Color::DarkGray),
                91 => buf.current_style = buf.current_style.fg(Color::LightRed),
                92 => buf.current_style = buf.current_style.fg(Color::LightGreen),
                93 => buf.current_style = buf.current_style.fg(Color::LightYellow),
                94 => buf.current_style = buf.current_style.fg(Color::LightBlue),
                95 => buf.current_style = buf.current_style.fg(Color::LightMagenta),
                96 => buf.current_style = buf.current_style.fg(Color::LightCyan),
                97 => buf.current_style = buf.current_style.fg(Color::White),
                // Bright background colors
                100 => buf.current_style = buf.current_style.bg(Color::DarkGray),
                101 => buf.current_style = buf.current_style.bg(Color::LightRed),
                102 => buf.current_style = buf.current_style.bg(Color::LightGreen),
                103 => buf.current_style = buf.current_style.bg(Color::LightYellow),
                104 => buf.current_style = buf.current_style.bg(Color::LightBlue),
                105 => buf.current_style = buf.current_style.bg(Color::LightMagenta),
                106 => buf.current_style = buf.current_style.bg(Color::LightCyan),
                107 => buf.current_style = buf.current_style.bg(Color::White),
                _ => {}
            }
            i += 1;
        }
    }

    fn parse_extended_color(params: &[u32]) -> Option<Color> {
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
        let buffer = self.current_buffer();
        let mut lines = Vec::with_capacity(self.height);

        for row in &buffer.grid {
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

    /// Get the scrollback buffer length
    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }

    /// Check if currently using alternate screen
    pub fn is_alternate_screen(&self) -> bool {
        self.using_alt_buffer
    }
}
