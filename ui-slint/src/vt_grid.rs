//! Pure-Rust, zero-dependency VT100 / xterm / ANSI terminal cell grid (`U5`, `UB-13`, `Apache-2.0`).
//!
//! Designed specifically for `ui-slint` (`winit` desktop & `linuxkms` Raspberry Pi kiosks):
//! - Streaming UTF-8 decoder (never mangles multi-byte box-drawing glyphs across WS frames)
//! - Primary screen + bounded scrollback ring + `?1049h`/`?1049l` Alternate Screen Buffer
//!   so real TUI apps (`htop`, `hadron top`, `less`, `nano`, `cargo` progress bars) render natively
//! - Full SGR attributes: bold, dim, inverse video, Cyber-Aurum 16-color ANSI palette,
//!   xterm 256-color (`38;5;N` / `48;5;N`), and 24-bit TrueColor (`38;2;R;G;B` / `48;2;R;G;B`)
//! - DEC Special Graphics box-drawing charset (`ESC ( 0`), scroll margins (`CSI r`),
//!   in-place `\r` carriage returns, and xterm keystroke encoder (`DECCKM` app-cursor aware).

use std::collections::VecDeque;

const MAX_SCROLLBACK_LINES: usize = crate::limits::VT_SCROLLBACK_CAP;
const MAX_CSI_PARAMS: usize = 24;
const MAX_OSC_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum VtColor {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VtCell {
    pub(crate) ch: char,
    pub(crate) fg: VtColor,
    pub(crate) bg: VtColor,
    pub(crate) bold: bool,
    pub(crate) dim: bool,
    pub(crate) inverse: bool,
}

impl Default for VtCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: VtColor::Default,
            bg: VtColor::Default,
            bold: false,
            dim: false,
            inverse: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pen {
    fg: VtColor,
    bg: VtColor,
    bold: bool,
    dim: bool,
    inverse: bool,
}

impl Pen {
    fn blank_cell(self) -> VtCell {
        VtCell {
            ch: ' ',
            fg: VtColor::Default,
            bg: self.bg,
            bold: false,
            dim: false,
            inverse: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct SavedCursor {
    row: usize,
    col: usize,
    pen: Pen,
    dec_graphics: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VtSpanData {
    pub(crate) text: String,
    pub(crate) fg: (u8, u8, u8),
    pub(crate) bg: (u8, u8, u8),
    pub(crate) has_bg: bool,
    pub(crate) bold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseState {
    Ground,
    Escape,
    EscIntermediate(u8),
    CsiEntry,
    OscString,
    OscEsc,
}

pub(crate) struct VtGrid {
    rows: usize,
    cols: usize,
    cells: Vec<Vec<VtCell>>,
    alt_cells: Option<Vec<Vec<VtCell>>>,
    scrollback: VecDeque<Vec<VtCell>>,
    row: usize,
    col: usize,
    wrap_next: bool,
    pen: Pen,
    saved_primary: SavedCursor,
    saved_alt: SavedCursor,
    scroll_top: usize,
    scroll_bottom: usize,
    autowrap: bool,
    cursor_visible: bool,
    pub(crate) app_cursor: bool,
    pub(crate) bracketed_paste: bool,
    in_alt_screen: bool,
    g0_dec_graphics: bool,
    g1_dec_graphics: bool,
    use_g1: bool,
    pub(crate) title: String,
    // Streaming parser state
    utf8_buf: [u8; 4],
    utf8_len: usize,
    utf8_need: usize,
    state: ParseState,
    csi_private: u8,
    csi_params: Vec<u16>,
    csi_cur: Option<u16>,
    osc_buf: Vec<u8>,
    last_printed: char,
}

impl VtGrid {
    pub(crate) fn new(rows: usize, cols: usize) -> Self {
        let r = rows.clamp(4, 120);
        let c = cols.clamp(20, 240);
        let default_saved = SavedCursor {
            row: 0,
            col: 0,
            pen: Pen::default(),
            dec_graphics: false,
        };
        Self {
            rows: r,
            cols: c,
            cells: vec![vec![VtCell::default(); c]; r],
            alt_cells: None,
            scrollback: VecDeque::new(),
            row: 0,
            col: 0,
            wrap_next: false,
            pen: Pen::default(),
            saved_primary: default_saved,
            saved_alt: default_saved,
            scroll_top: 0,
            scroll_bottom: r - 1,
            autowrap: true,
            cursor_visible: true,
            app_cursor: false,
            bracketed_paste: false,
            in_alt_screen: false,
            g0_dec_graphics: false,
            g1_dec_graphics: false,
            use_g1: false,
            title: String::new(),
            utf8_buf: [0; 4],
            utf8_len: 0,
            utf8_need: 0,
            state: ParseState::Ground,
            csi_private: 0,
            csi_params: Vec::with_capacity(8),
            csi_cur: None,
            osc_buf: Vec::new(),
            last_printed: ' ',
        }
    }

    pub(crate) fn dims(&self) -> (usize, usize) {
        (self.rows, self.cols)
    }

    pub(crate) fn is_alt_screen(&self) -> bool {
        self.in_alt_screen
    }

    pub(crate) fn clear_all(&mut self) {
        for line in &mut self.cells {
            line.fill(VtCell::default());
        }
        self.scrollback.clear();
        self.row = 0;
        self.col = 0;
        self.wrap_next = false;
    }

    pub(crate) fn resize(&mut self, new_rows: usize, new_cols: usize) {
        let nr = new_rows.clamp(4, 120);
        let nc = new_cols.clamp(20, 240);
        if nr == self.rows && nc == self.cols {
            return;
        }
        let resize_buf = |buf: &mut Vec<Vec<VtCell>>, old_r: usize, cur_row: &mut usize| {
            for line in buf.iter_mut() {
                line.resize(nc, VtCell::default());
            }
            if nr < old_r {
                let drop_top = (old_r - nr).min(*cur_row);
                if drop_top > 0 {
                    buf.drain(..drop_top);
                    *cur_row = cur_row.saturating_sub(drop_top);
                }
                buf.truncate(nr);
            } else if nr > old_r {
                buf.resize(nr, vec![VtCell::default(); nc]);
            }
        };
        resize_buf(&mut self.cells, self.rows, &mut self.row);
        if let Some(ref mut primary) = self.alt_cells {
            let mut pr_row = self.saved_primary.row;
            resize_buf(primary, self.rows, &mut pr_row);
            self.saved_primary.row = pr_row.min(nr - 1);
        }
        self.rows = nr;
        self.cols = nc;
        self.row = self.row.min(nr - 1);
        self.col = self.col.min(nc - 1);
        self.wrap_next = false;
        self.scroll_top = 0;
        self.scroll_bottom = nr - 1;
    }

    /// Feed raw PTY bytes through the UTF-8 + VT/ANSI state machine.
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.state == ParseState::OscString {
                self.feed_osc_byte(b);
                continue;
            }
            if self.state == ParseState::OscEsc {
                if b == b'\\' {
                    self.finish_osc();
                }
                self.state = ParseState::Ground;
                continue;
            }

            // Control bytes (`< 0x20` or `0x7F`) execute immediately even mid-CSI!
            if b < 0x20 || b == 0x7f {
                self.utf8_len = 0;
                self.utf8_need = 0;
                self.handle_c0(b);
                continue;
            }

            if self.state != ParseState::Ground {
                self.handle_escape_byte(b);
                continue;
            }

            // Ground UTF-8 decoding
            if self.utf8_need == 0 {
                if b < 0x80 {
                    self.put_char(b as char);
                } else if (0xC2..=0xDF).contains(&b) {
                    self.utf8_buf[0] = b;
                    self.utf8_len = 1;
                    self.utf8_need = 2;
                } else if (0xE0..=0xEF).contains(&b) {
                    self.utf8_buf[0] = b;
                    self.utf8_len = 1;
                    self.utf8_need = 3;
                } else if (0xF0..=0xF4).contains(&b) {
                    self.utf8_buf[0] = b;
                    self.utf8_len = 1;
                    self.utf8_need = 4;
                } else {
                    self.put_char('\u{FFFD}');
                }
            } else if (b & 0xC0) == 0x80 {
                self.utf8_buf[self.utf8_len] = b;
                self.utf8_len += 1;
                if self.utf8_len == self.utf8_need {
                    let ch = std::str::from_utf8(&self.utf8_buf[..self.utf8_len])
                        .ok()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('\u{FFFD}');
                    self.utf8_len = 0;
                    self.utf8_need = 0;
                    self.put_char(ch);
                }
            } else {
                self.utf8_len = 0;
                self.utf8_need = 0;
                if b < 0x80 {
                    self.put_char(b as char);
                }
            }
        }
    }

    fn handle_c0(&mut self, b: u8) {
        match b {
            0x1b => {
                self.state = ParseState::Escape;
            }
            b'\r' => {
                self.col = 0;
                self.wrap_next = false;
            }
            b'\n' | 0x0b | 0x0c => {
                self.linefeed();
            }
            0x08 => {
                // Backspace
                self.col = self.col.saturating_sub(1);
                self.wrap_next = false;
            }
            b'\t' => {
                let next_tab = ((self.col / 8) + 1) * 8;
                self.col = next_tab.min(self.cols.saturating_sub(1));
                self.wrap_next = false;
            }
            0x0e => {
                self.use_g1 = true;
            }
            0x0f => {
                self.use_g1 = false;
            }
            _ => {}
        }
    }

    fn handle_escape_byte(&mut self, b: u8) {
        match self.state {
            ParseState::Escape => match b {
                b'[' => {
                    self.csi_private = 0;
                    self.csi_params.clear();
                    self.csi_cur = None;
                    self.state = ParseState::CsiEntry;
                }
                b']' => {
                    self.osc_buf.clear();
                    self.state = ParseState::OscString;
                }
                b'(' | b')' | b'*' | b'+' | b'#' => {
                    self.state = ParseState::EscIntermediate(b);
                }
                b'7' => {
                    self.save_cursor();
                    self.state = ParseState::Ground;
                }
                b'8' => {
                    self.restore_cursor();
                    self.state = ParseState::Ground;
                }
                b'D' => {
                    self.linefeed();
                    self.state = ParseState::Ground;
                }
                b'E' => {
                    self.col = 0;
                    self.wrap_next = false;
                    self.linefeed();
                    self.state = ParseState::Ground;
                }
                b'M' => {
                    self.reverse_index();
                    self.state = ParseState::Ground;
                }
                b'c' => {
                    let (r, c) = (self.rows, self.cols);
                    *self = Self::new(r, c);
                }
                _ => {
                    self.state = ParseState::Ground;
                }
            },
            ParseState::EscIntermediate(prefix) => {
                if prefix == b'(' {
                    self.g0_dec_graphics = b == b'0';
                } else if prefix == b')' {
                    self.g1_dec_graphics = b == b'0';
                }
                self.state = ParseState::Ground;
            }
            ParseState::CsiEntry => {
                if b.is_ascii_digit() {
                    let cur = self.csi_cur.unwrap_or(0);
                    self.csi_cur = Some(cur.saturating_mul(10).saturating_add((b - b'0') as u16));
                } else if b == b';' || b == b':' {
                    if self.csi_params.len() < MAX_CSI_PARAMS {
                        self.csi_params.push(self.csi_cur.unwrap_or(0));
                    }
                    self.csi_cur = None;
                } else if matches!(b, b'?' | b'>' | b'=' | b'!')
                    && self.csi_params.is_empty()
                    && self.csi_cur.is_none()
                {
                    self.csi_private = b;
                } else if (0x20..=0x2F).contains(&b) {
                    // Intermediate CSI byte — consume
                } else if (0x40..=0x7E).contains(&b) {
                    if let Some(v) = self.csi_cur.take() {
                        if self.csi_params.len() < MAX_CSI_PARAMS {
                            self.csi_params.push(v);
                        }
                    } else if !self.csi_params.is_empty() && self.csi_params.len() < MAX_CSI_PARAMS
                    {
                        self.csi_params.push(0);
                    }
                    self.dispatch_csi(b);
                    self.state = ParseState::Ground;
                } else {
                    self.state = ParseState::Ground;
                }
            }
            ParseState::Ground | ParseState::OscString | ParseState::OscEsc => {
                self.state = ParseState::Ground;
            }
        }
    }

    fn feed_osc_byte(&mut self, b: u8) {
        match b {
            0x07 => {
                self.finish_osc();
                self.state = ParseState::Ground;
            }
            0x1b => {
                self.state = ParseState::OscEsc;
            }
            _ => {
                if self.osc_buf.len() < MAX_OSC_BYTES {
                    self.osc_buf.push(b);
                }
            }
        }
    }

    fn finish_osc(&mut self) {
        if let Ok(s) = std::str::from_utf8(&self.osc_buf) {
            if let Some((code, rest)) = s.split_once(';') {
                if matches!(code, "0" | "1" | "2") {
                    self.title = rest.trim().chars().take(80).collect();
                }
            }
        }
        self.osc_buf.clear();
    }

    fn param(&self, idx: usize, default: usize) -> usize {
        self.csi_params
            .get(idx)
            .copied()
            .map(|v| if v == 0 { default } else { v as usize })
            .unwrap_or(default)
    }

    fn param_raw(&self, idx: usize, default: usize) -> usize {
        self.csi_params
            .get(idx)
            .copied()
            .map(|v| v as usize)
            .unwrap_or(default)
    }

    fn dispatch_csi(&mut self, final_byte: u8) {
        if self.csi_private == b'?' {
            let set = final_byte == b'h';
            if set || final_byte == b'l' {
                let params = self.csi_params.clone();
                for p in params {
                    self.set_dec_private_mode(p, set);
                }
            }
            return;
        }
        if self.csi_private != 0 {
            return;
        }

        match final_byte {
            b'A' => {
                let n = self.param(0, 1);
                let floor = if self.row >= self.scroll_top {
                    self.scroll_top
                } else {
                    0
                };
                self.row = self.row.saturating_sub(n).max(floor);
                self.wrap_next = false;
            }
            b'B' => {
                let n = self.param(0, 1);
                let ceil = if self.row <= self.scroll_bottom {
                    self.scroll_bottom
                } else {
                    self.rows - 1
                };
                self.row = (self.row + n).min(ceil);
                self.wrap_next = false;
            }
            b'C' => {
                let n = self.param(0, 1);
                self.col = (self.col + n).min(self.cols - 1);
                self.wrap_next = false;
            }
            b'D' => {
                let n = self.param(0, 1);
                self.col = self.col.saturating_sub(n);
                self.wrap_next = false;
            }
            b'E' => {
                let n = self.param(0, 1);
                self.row = (self.row + n).min(self.rows - 1);
                self.col = 0;
                self.wrap_next = false;
            }
            b'F' => {
                let n = self.param(0, 1);
                self.row = self.row.saturating_sub(n);
                self.col = 0;
                self.wrap_next = false;
            }
            b'G' | b'`' => {
                let c = self.param(0, 1);
                self.col = c.saturating_sub(1).min(self.cols - 1);
                self.wrap_next = false;
            }
            b'H' | b'f' => {
                let r = self.param(0, 1);
                let c = self.param(1, 1);
                self.row = r.saturating_sub(1).min(self.rows - 1);
                self.col = c.saturating_sub(1).min(self.cols - 1);
                self.wrap_next = false;
            }
            b'd' => {
                let r = self.param(0, 1);
                self.row = r.saturating_sub(1).min(self.rows - 1);
                self.wrap_next = false;
            }
            b'J' => {
                let mode = self.param_raw(0, 0);
                let blank = self.pen.blank_cell();
                match mode {
                    0 => {
                        for c in self.col..self.cols {
                            self.cells[self.row][c] = blank;
                        }
                        for r in (self.row + 1)..self.rows {
                            self.cells[r].fill(blank);
                        }
                    }
                    1 => {
                        for r in 0..self.row {
                            self.cells[r].fill(blank);
                        }
                        for c in 0..=self.col.min(self.cols - 1) {
                            self.cells[self.row][c] = blank;
                        }
                    }
                    2 | 3 => {
                        for r in 0..self.rows {
                            self.cells[r].fill(blank);
                        }
                        if mode == 3 {
                            self.scrollback.clear();
                        }
                    }
                    _ => {}
                }
            }
            b'K' => {
                let mode = self.param_raw(0, 0);
                let blank = self.pen.blank_cell();
                match mode {
                    0 => {
                        for c in self.col..self.cols {
                            self.cells[self.row][c] = blank;
                        }
                    }
                    1 => {
                        for c in 0..=self.col.min(self.cols - 1) {
                            self.cells[self.row][c] = blank;
                        }
                    }
                    2 => {
                        self.cells[self.row].fill(blank);
                    }
                    _ => {}
                }
            }
            b'X' => {
                let n = self.param(0, 1);
                let blank = self.pen.blank_cell();
                let end = (self.col + n).min(self.cols);
                for c in self.col..end {
                    self.cells[self.row][c] = blank;
                }
            }
            b'L' => {
                if self.row >= self.scroll_top && self.row <= self.scroll_bottom {
                    let n = self.param(0, 1).min(self.scroll_bottom - self.row + 1);
                    let blank = self.pen.blank_cell();
                    for _ in 0..n {
                        self.cells.remove(self.scroll_bottom);
                        self.cells.insert(self.row, vec![blank; self.cols]);
                    }
                }
            }
            b'M' => {
                if self.row >= self.scroll_top && self.row <= self.scroll_bottom {
                    let n = self.param(0, 1).min(self.scroll_bottom - self.row + 1);
                    let blank = self.pen.blank_cell();
                    for _ in 0..n {
                        self.cells.remove(self.row);
                        self.cells
                            .insert(self.scroll_bottom, vec![blank; self.cols]);
                    }
                }
            }
            b'@' => {
                let n = self.param(0, 1).min(self.cols - self.col);
                let blank = self.pen.blank_cell();
                let line = &mut self.cells[self.row];
                for _ in 0..n {
                    line.pop();
                    line.insert(self.col, blank);
                }
            }
            b'P' => {
                let n = self.param(0, 1).min(self.cols - self.col);
                let blank = self.pen.blank_cell();
                let line = &mut self.cells[self.row];
                for _ in 0..n {
                    line.remove(self.col);
                    line.push(blank);
                }
            }
            b'S' => {
                let n = self.param(0, 1);
                for _ in 0..n {
                    self.scroll_up_region(false);
                }
            }
            b'T' => {
                let n = self.param(0, 1);
                for _ in 0..n {
                    self.scroll_down_region();
                }
            }
            b'b' => {
                let n = self.param(0, 1).min(self.cols * 2);
                let ch = self.last_printed;
                for _ in 0..n {
                    self.put_char(ch);
                }
            }
            b'r' => {
                let top = self.param(0, 1).saturating_sub(1);
                let bot = self
                    .param(1, self.rows)
                    .saturating_sub(1)
                    .min(self.rows - 1);
                if top < bot {
                    self.scroll_top = top;
                    self.scroll_bottom = bot;
                } else {
                    self.scroll_top = 0;
                    self.scroll_bottom = self.rows - 1;
                }
                self.row = 0;
                self.col = 0;
                self.wrap_next = false;
            }
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            b'm' => self.apply_sgr(),
            _ => {}
        }
    }

    fn set_dec_private_mode(&mut self, mode: u16, set: bool) {
        match mode {
            1 => self.app_cursor = set,
            7 => self.autowrap = set,
            25 => self.cursor_visible = set,
            2004 => self.bracketed_paste = set,
            47 | 1047 | 1049 => {
                if set && !self.in_alt_screen {
                    self.saved_primary = SavedCursor {
                        row: self.row,
                        col: self.col,
                        pen: self.pen,
                        dec_graphics: self.g0_dec_graphics,
                    };
                    let alt = vec![vec![VtCell::default(); self.cols]; self.rows];
                    let primary = std::mem::replace(&mut self.cells, alt);
                    self.alt_cells = Some(primary);
                    self.in_alt_screen = true;
                    self.row = 0;
                    self.col = 0;
                    self.wrap_next = false;
                    self.scroll_top = 0;
                    self.scroll_bottom = self.rows - 1;
                } else if !set && self.in_alt_screen {
                    if let Some(primary) = self.alt_cells.take() {
                        self.cells = primary;
                    }
                    self.in_alt_screen = false;
                    self.row = self.saved_primary.row.min(self.rows - 1);
                    self.col = self.saved_primary.col.min(self.cols - 1);
                    self.pen = self.saved_primary.pen;
                    self.g0_dec_graphics = self.saved_primary.dec_graphics;
                    self.wrap_next = false;
                    self.scroll_top = 0;
                    self.scroll_bottom = self.rows - 1;
                }
            }
            _ => {}
        }
    }

    fn save_cursor(&mut self) {
        let cur = SavedCursor {
            row: self.row,
            col: self.col,
            pen: self.pen,
            dec_graphics: self.g0_dec_graphics,
        };
        if self.in_alt_screen {
            self.saved_alt = cur;
        } else {
            self.saved_primary = cur;
        }
    }

    fn restore_cursor(&mut self) {
        let cur = if self.in_alt_screen {
            self.saved_alt
        } else {
            self.saved_primary
        };
        self.row = cur.row.min(self.rows - 1);
        self.col = cur.col.min(self.cols - 1);
        self.pen = cur.pen;
        self.g0_dec_graphics = cur.dec_graphics;
        self.wrap_next = false;
    }

    fn apply_sgr(&mut self) {
        if self.csi_params.is_empty() {
            self.pen = Pen::default();
            return;
        }
        let mut i = 0;
        while i < self.csi_params.len() {
            let p = self.csi_params[i];
            match p {
                0 => self.pen = Pen::default(),
                1 => self.pen.bold = true,
                2 => self.pen.dim = true,
                7 => self.pen.inverse = true,
                21 | 22 => {
                    self.pen.bold = false;
                    self.pen.dim = false;
                }
                27 => self.pen.inverse = false,
                30..=37 => self.pen.fg = VtColor::Indexed((p - 30) as u8),
                39 => self.pen.fg = VtColor::Default,
                40..=47 => self.pen.bg = VtColor::Indexed((p - 40) as u8),
                49 => self.pen.bg = VtColor::Default,
                90..=97 => self.pen.fg = VtColor::Indexed((p - 90 + 8) as u8),
                100..=107 => self.pen.bg = VtColor::Indexed((p - 100 + 8) as u8),
                38 | 48 => {
                    let is_fg = p == 38;
                    let mode = self.csi_params.get(i + 1).copied().unwrap_or(0);
                    if mode == 5 {
                        if let Some(&idx) = self.csi_params.get(i + 2) {
                            let col = VtColor::Indexed(idx.min(255) as u8);
                            if is_fg {
                                self.pen.fg = col;
                            } else {
                                self.pen.bg = col;
                            }
                        }
                        i += 2;
                    } else if mode == 2 {
                        let r = self.csi_params.get(i + 2).copied().unwrap_or(0).min(255) as u8;
                        let g = self.csi_params.get(i + 3).copied().unwrap_or(0).min(255) as u8;
                        let b = self.csi_params.get(i + 4).copied().unwrap_or(0).min(255) as u8;
                        let col = VtColor::Rgb(r, g, b);
                        if is_fg {
                            self.pen.fg = col;
                        } else {
                            self.pen.bg = col;
                        }
                        i += 4;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn put_char(&mut self, raw_ch: char) {
        let dec = if self.use_g1 {
            self.g1_dec_graphics
        } else {
            self.g0_dec_graphics
        };
        let ch = if dec {
            map_dec_graphics(raw_ch)
        } else {
            raw_ch
        };
        self.last_printed = ch;

        if self.wrap_next && self.autowrap {
            self.col = 0;
            self.wrap_next = false;
            self.linefeed();
        }

        if self.row < self.rows && self.col < self.cols {
            self.cells[self.row][self.col] = VtCell {
                ch,
                fg: self.pen.fg,
                bg: self.pen.bg,
                bold: self.pen.bold,
                dim: self.pen.dim,
                inverse: self.pen.inverse,
            };
        }

        if self.col + 1 < self.cols {
            self.col += 1;
        } else if self.autowrap {
            self.wrap_next = true;
        }
    }

    fn linefeed(&mut self) {
        self.wrap_next = false;
        if self.row == self.scroll_bottom {
            let record_scrollback = !self.in_alt_screen && self.scroll_top == 0;
            self.scroll_up_region(record_scrollback);
        } else if self.row + 1 < self.rows {
            self.row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.wrap_next = false;
        if self.row == self.scroll_top {
            self.scroll_down_region();
        } else {
            self.row = self.row.saturating_sub(1);
        }
    }

    fn scroll_up_region(&mut self, to_scrollback: bool) {
        let top = self.scroll_top.min(self.rows - 1);
        let bot = self.scroll_bottom.min(self.rows - 1);
        if top > bot {
            return;
        }
        let evicted = self.cells.remove(top);
        if to_scrollback {
            if self.scrollback.len() >= MAX_SCROLLBACK_LINES {
                self.scrollback.pop_front();
            }
            self.scrollback.push_back(evicted);
        }
        self.cells
            .insert(bot, vec![self.pen.blank_cell(); self.cols]);
    }

    fn scroll_down_region(&mut self) {
        let top = self.scroll_top.min(self.rows - 1);
        let bot = self.scroll_bottom.min(self.rows - 1);
        if top > bot {
            return;
        }
        self.cells.remove(bot);
        self.cells
            .insert(top, vec![self.pen.blank_cell(); self.cols]);
    }

    /// Build horizontal run-length `VtSpanData` rows for fast Slint rendering.
    /// When on primary screen, includes up to `max_history` scrollback lines above the active viewport.
    pub(crate) fn render_rows(
        &self,
        default_fg: (u8, u8, u8),
        default_bg: (u8, u8, u8),
        cursor_accent: (u8, u8, u8),
        max_history: usize,
    ) -> Vec<Vec<VtSpanData>> {
        let mut out = Vec::new();
        if !self.in_alt_screen && max_history > 0 && !self.scrollback.is_empty() {
            let skip = self.scrollback.len().saturating_sub(max_history);
            for line in self.scrollback.iter().skip(skip) {
                out.push(Self::build_row_spans(
                    line,
                    None,
                    default_fg,
                    default_bg,
                    cursor_accent,
                ));
            }
        }
        for (r_ix, line) in self.cells.iter().enumerate() {
            let cursor_col = (self.cursor_visible && r_ix == self.row).then_some(self.col);
            out.push(Self::build_row_spans(
                line,
                cursor_col,
                default_fg,
                default_bg,
                cursor_accent,
            ));
        }
        out
    }

    fn build_row_spans(
        line: &[VtCell],
        cursor_col: Option<usize>,
        default_fg: (u8, u8, u8),
        default_bg: (u8, u8, u8),
        cursor_accent: (u8, u8, u8),
    ) -> Vec<VtSpanData> {
        // Trim trailing default-bg blank cells (except up to cursor_col) so plain
        // lines remain 1 tiny span instead of padding 80 spaces unnecessarily.
        let mut effective_len = line.len();
        let min_keep = cursor_col.map(|c| c + 1).unwrap_or(0);
        while effective_len > min_keep {
            let cell = line[effective_len - 1];
            if cell.ch == ' ' && cell.bg == VtColor::Default && !cell.inverse {
                effective_len -= 1;
            } else {
                break;
            }
        }
        if effective_len == 0 {
            return Vec::new();
        }

        let mut spans: Vec<VtSpanData> = Vec::new();
        for (c_ix, cell) in line[..effective_len].iter().enumerate() {
            let is_cursor = cursor_col == Some(c_ix);
            let mut fg = resolve_vt_color(cell.fg, default_fg, cell.bold);
            let (mut bg, mut has_bg) = match cell.bg {
                VtColor::Default => (default_bg, false),
                other => (resolve_vt_color(other, default_bg, false), true),
            };
            if cell.dim && !is_cursor {
                fg = (
                    ((fg.0 as u16 * 2) / 3) as u8,
                    ((fg.1 as u16 * 2) / 3) as u8,
                    ((fg.2 as u16 * 2) / 3) as u8,
                );
            }
            if cell.inverse {
                std::mem::swap(&mut fg, &mut bg);
                has_bg = true;
            }
            if is_cursor {
                fg = default_bg;
                bg = cursor_accent;
                has_bg = true;
            }

            if let Some(last) = spans.last_mut() {
                if last.fg == fg
                    && last.bg == bg
                    && last.has_bg == has_bg
                    && last.bold == (cell.bold || is_cursor)
                {
                    last.text.push(cell.ch);
                    continue;
                }
            }
            let mut text = String::with_capacity(16);
            text.push(cell.ch);
            spans.push(VtSpanData {
                text,
                fg,
                bg,
                has_bg,
                bold: cell.bold || is_cursor,
            });
        }
        spans
    }

    /// Export scrollback + visible viewport as clean plain text for `⧉ COPY`.
    pub(crate) fn plain_text(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        if !self.in_alt_screen {
            for row in &self.scrollback {
                let s: String = row.iter().map(|c| c.ch).collect();
                lines.push(s.trim_end().to_string());
            }
        }
        for row in &self.cells {
            let s: String = row.iter().map(|c| c.ch).collect();
            lines.push(s.trim_end().to_string());
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }
}

fn map_dec_graphics(ch: char) -> char {
    match ch {
        '`' => '◆',
        'a' => '▒',
        'f' => '°',
        'g' => '±',
        'j' => '┘',
        'k' => '┐',
        'l' => '┌',
        'm' => '└',
        'n' => '┼',
        'o' | 'p' | 'q' | 'r' | 's' => '─',
        't' => '├',
        'u' => '┤',
        'v' => '┴',
        'w' => '┬',
        'x' => '│',
        'y' => '≤',
        'z' => '≥',
        '{' => 'π',
        '|' => '≠',
        '}' => '£',
        '~' => '·',
        other => other,
    }
}

/// Cyber-Aurum tuned ANSI 16 + xterm 256-color RGB lookup.
pub(crate) fn resolve_vt_color(
    col: VtColor,
    fallback: (u8, u8, u8),
    bold_bright: bool,
) -> (u8, u8, u8) {
    match col {
        VtColor::Default => fallback,
        VtColor::Rgb(r, g, b) => (r, g, b),
        VtColor::Indexed(mut idx) => {
            if bold_bright && idx < 8 {
                idx += 8;
            }
            match idx {
                0 => (18, 22, 32),     // black
                1 => (239, 68, 68),    // red
                2 => (34, 197, 94),    // green
                3 => (245, 158, 11),   // amber/gold
                4 => (59, 130, 246),   // blue
                5 => (168, 85, 247),   // magenta
                6 => (6, 182, 212),    // cyan
                7 => (203, 213, 225),  // light slate
                8 => (100, 116, 139),  // bright black / dim
                9 => (248, 113, 113),  // bright red
                10 => (74, 222, 128),  // bright phosphor green
                11 => (251, 191, 36),  // bright aurum gold
                12 => (96, 165, 250),  // bright blue
                13 => (192, 132, 252), // bright purple
                14 => (34, 211, 238),  // bright cyan
                15 => (248, 250, 252), // bright white
                16..=231 => {
                    let c = idx - 16;
                    let r_i = c / 36;
                    let g_i = (c % 36) / 6;
                    let b_i = c % 6;
                    let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                    (step(r_i), step(g_i), step(b_i))
                }
                232..=255 => {
                    let gray = 8 + (idx - 232) * 10;
                    (gray, gray, gray)
                }
            }
        }
    }
}

/// Encode a Slint `FocusScope` `KeyEvent` (`text`, `ctrl`, `alt`) into raw PTY stdin bytes.
pub(crate) fn encode_slint_key(text: &str, ctrl: bool, alt: bool, app_cursor: bool) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut chars = text.chars();
    let first = chars.next().unwrap();
    let single_char = chars.next().is_none();

    let mut out = Vec::new();
    if single_char {
        match first {
            '\n' | '\r' => out.push(b'\r'),
            '\u{0008}' | '\u{007f}' => out.push(0x7f), // Backspace -> DEL (xterm standard)
            '\t' => out.push(b'\t'),
            '\u{001b}' => out.push(0x1b),
            // Slint special keys sit in Unicode Private Use Area (U+F700..U+F7FF)
            '\u{F700}' => out.extend_from_slice(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }), // UpArrow
            '\u{F701}' => out.extend_from_slice(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }), // DownArrow
            '\u{F702}' => out.extend_from_slice(if app_cursor { b"\x1bOD" } else { b"\x1b[D" }), // LeftArrow
            '\u{F703}' => out.extend_from_slice(if app_cursor { b"\x1bOC" } else { b"\x1b[C" }), // RightArrow
            '\u{F729}' => out.extend_from_slice(if app_cursor { b"\x1bOH" } else { b"\x1b[H" }), // Home
            '\u{F72B}' => out.extend_from_slice(if app_cursor { b"\x1bOF" } else { b"\x1b[F" }), // End
            '\u{F72C}' => out.extend_from_slice(b"\x1b[5~"), // PageUp
            '\u{F72D}' => out.extend_from_slice(b"\x1b[6~"), // PageDown
            '\u{F727}' => out.extend_from_slice(b"\x1b[2~"), // Insert
            '\u{F728}' => out.extend_from_slice(b"\x1b[3~"), // Delete
            '\u{F704}' => out.extend_from_slice(b"\x1bOP"),  // F1
            '\u{F705}' => out.extend_from_slice(b"\x1bOQ"),  // F2
            '\u{F706}' => out.extend_from_slice(b"\x1bOR"),  // F3
            '\u{F707}' => out.extend_from_slice(b"\x1bOS"),  // F4
            c if (c as u32) >= 0xF700 && (c as u32) <= 0xF8FF => {
                // Modifier-only key press (Shift, Control, Alt, Meta) — emit nothing.
                return Vec::new();
            }
            c if ctrl => {
                let lower = c.to_ascii_lowercase();
                if lower.is_ascii_lowercase() {
                    out.push((lower as u8) - b'a' + 1);
                } else if c == '[' || c == ' ' {
                    out.push(if c == ' ' { 0x00 } else { 0x1b });
                } else if c == '\\' {
                    out.push(0x1c);
                } else if c == ']' {
                    out.push(0x1d);
                } else if (c as u32) < 0x20 {
                    out.push(c as u8);
                }
            }
            c if (c as u32) >= 0x20 => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
            c => {
                out.push(c as u8);
            }
        }
    } else {
        out.extend_from_slice(text.as_bytes());
    }

    if alt && !out.is_empty() && out[0] != 0x1b {
        let mut prefixed = Vec::with_capacity(out.len() + 1);
        prefixed.push(0x1b);
        prefixed.extend_from_slice(&out);
        return prefixed;
    }
    out
}
