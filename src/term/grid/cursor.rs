#[derive(Default)]
pub struct CursorState {
    pub col: usize,
    pub row: usize,
    pub saved_col: usize,
    pub saved_row: usize,
    pub pending_wrap: bool,
}

impl CursorState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn move_to(&mut self, col: usize, row: usize) {
        self.col = col;
        self.row = row;
        self.pending_wrap = false;
    }

    pub fn move_by(&mut self, dcol: isize, drow: isize) {
        self.col = ((self.col as isize) + dcol).max(0) as usize;
        self.row = ((self.row as isize) + drow).max(0) as usize;
    }

    pub fn save(&mut self) {
        self.saved_col = self.col;
        self.saved_row = self.row;
    }

    pub fn restore(&mut self) {
        self.col = self.saved_col;
        self.row = self.saved_row;
    }

    pub fn clamp(&mut self, max_col: usize, max_row: usize) {
        self.col = self.col.min(max_col.saturating_sub(1));
        self.row = self.row.min(max_row.saturating_sub(1));
    }
}
