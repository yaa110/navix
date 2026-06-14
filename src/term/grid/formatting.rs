use crate::term::scrollback::Cell;

pub struct FormattingState {
    pub fg: u32,
    pub bg: u32,
    pub flags: u16,
    pub erase_bg: u32,
}

impl FormattingState {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Default for FormattingState {
    fn default() -> Self {
        Self {
            fg: 7, // white
            bg: 0, // black
            flags: 0,
            erase_bg: 0,
        }
    }
}

impl FormattingState {
    pub fn reset(&mut self) {
        self.fg = 7;
        self.bg = 0;
        self.flags = 0;
    }

    pub fn set_fg(&mut self, color: u32) {
        self.fg = color;
    }

    pub fn set_bg(&mut self, color: u32) {
        self.bg = color;
    }

    pub fn set_flags(&mut self, flags: u16) {
        self.flags = flags;
    }

    pub fn set_bold(&mut self, bold: bool) {
        if bold {
            self.flags |= 1 << 0;
        } else {
            self.flags &= !(1 << 0);
        }
    }

    pub fn erase_cell(&self) -> Cell {
        Cell {
            ch: ' ',
            fg: 0,
            bg: self.erase_bg,
            flags: 0,
            extra_index: 0,
        }
    }
}
