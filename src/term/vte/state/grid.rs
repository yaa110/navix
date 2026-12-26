/// Per-screen mutable state shared by both the main (scrollback) screen
/// and the alternate screen.  Each screen has its own independent copy.
#[derive(Clone)]
pub struct GridState {
    pub cursor_col: usize,
    pub cursor_row: usize,
    pub saved_col: usize,
    pub saved_row: usize,
    pub scroll_region_top: usize,
    pub scroll_region_bottom: usize,
    pub margin_left: usize,
    pub margin_right: usize,
    pub use_margins: bool,
    pub protect_mode: bool,
    pub pending_wrap: bool,
    pub erase_bg: u32,
    pub insert_mode: bool,
    pub auto_wrap: bool,
    pub tab_stops: Box<[u64]>,
    pub tab_stops_len: usize,
}

impl GridState {
    pub fn new(cols: usize) -> Self {
        let tabs = cols.div_ceil(64).max(1);
        let mut tab_stops = vec![0u64; tabs].into_boxed_slice();
        for c in (8..cols).step_by(8) {
            tab_stops[c >> 6] |= 1 << (c & 63);
        }
        Self {
            cursor_col: 0,
            cursor_row: 0,
            saved_col: 0,
            saved_row: 0,
            scroll_region_top: 0,
            scroll_region_bottom: 0,
            margin_left: 0,
            margin_right: 0,
            use_margins: false,
            protect_mode: false,
            pending_wrap: false,
            erase_bg: 0,
            insert_mode: false,
            auto_wrap: true,
            tab_stops,
            tab_stops_len: cols,
        }
    }

    pub fn reset_tab_stops(&mut self, cols: usize) {
        let tabs = cols.div_ceil(64).max(1);
        let mut tab_stops = vec![0u64; tabs].into_boxed_slice();
        for c in (8..cols).step_by(8) {
            tab_stops[c >> 6] |= 1 << (c & 63);
        }
        self.tab_stops = tab_stops;
        self.tab_stops_len = cols;
    }

    pub fn resize_tab_stops(&mut self, old_cols: usize, new_cols: usize) {
        let new_tabs = new_cols.div_ceil(64).max(1);
        let mut new_stops = vec![0u64; new_tabs].into_boxed_slice();
        let keep = old_cols.min(new_cols);
        let keep_words = keep.div_ceil(64);
        let keep_bits = keep & 63;
        for w in 0..keep_words {
            if w < self.tab_stops.len() {
                let val = self.tab_stops[w];
                if w == keep_words - 1 && keep_bits != 0 {
                    new_stops[w] = val & ((1 << keep_bits) - 1);
                } else {
                    new_stops[w] = val;
                }
            }
        }
        for c in ((keep.max(8) + 7) & !7..new_cols).step_by(8) {
            new_stops[c >> 6] |= 1 << (c & 63);
        }
        self.tab_stops = new_stops;
        self.tab_stops_len = new_cols;
    }

    pub fn tab_next(&mut self, cols: usize) {
        let col = self.cursor_col;
        let limit = cols.min(self.tab_stops_len);
        for c in (col + 1)..limit {
            if (self.tab_stops[c >> 6] >> (c & 63)) & 1 != 0 {
                self.cursor_col = c;
                return;
            }
        }
        self.cursor_col = cols.saturating_sub(1);
    }

    pub fn tab_prev(&mut self) {
        let col = self.cursor_col.min(self.tab_stops_len);
        for c in (0..col).rev() {
            if (self.tab_stops[c >> 6] >> (c & 63)) & 1 != 0 {
                self.cursor_col = c;
                return;
            }
        }
        self.cursor_col = 0;
    }

    pub fn tab_clear(&mut self, mode: u16) {
        match mode {
            0 => {
                let c = self.cursor_col;
                if c < self.tab_stops_len {
                    self.tab_stops[c >> 6] &= !(1 << (c & 63));
                }
            },
            3 => {
                for ts in self.tab_stops.iter_mut() {
                    *ts = 0;
                }
            },
            _ => {},
        }
    }

    pub fn tab_set(&mut self) {
        let c = self.cursor_col;
        if c < self.tab_stops_len {
            self.tab_stops[c >> 6] |= 1 << (c & 63);
        }
    }

    pub fn save_cursor(&mut self) {
        self.saved_col = self.cursor_col;
        self.saved_row = self.cursor_row;
    }

    pub fn restore_cursor(&mut self) {
        self.cursor_col = self.saved_col;
        self.cursor_row = self.saved_row;
    }
}
