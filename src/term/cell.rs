use unicode_width::UnicodeWidthChar;

pub const FLAG_BOLD: u16 = 0x0001;
pub const FLAG_DIM: u16 = 0x0002;
pub const FLAG_ITALIC: u16 = 0x0004;
pub const FLAG_UNDERLINE: u16 = 0x0008;
pub const FLAG_BLINK: u16 = 0x0010;
pub const FLAG_RAPID_BLINK: u16 = 0x0020;
pub const FLAG_INVERSE: u16 = 0x0040;
pub const FLAG_HIDDEN: u16 = 0x0080;
pub const FLAG_STRIKETHROUGH: u16 = 0x0100;
pub const FLAG_DOUBLE_UNDERLINE: u16 = 0x0200;
pub const FLAG_CURLY_UNDERLINE: u16 = 0x0400;
pub const FLAG_DOTTED_UNDERLINE: u16 = 0x0800;
pub const FLAG_DASHED_UNDERLINE: u16 = 0x1000;
pub const FLAG_FRAMED: u16 = 0x2000;
pub const FLAG_ENCIRCLED: u16 = 0x4000;
pub const FLAG_OVERLINED: u16 = 0x8000;

/// Sentinel placed in the second column of a CJK/wide-character cell.
pub const WIDE_CONT: char = '\u{FFFF}';

const COLOR_PALETTE_OFFSET: u32 = 1;

pub fn encode_palette(index: u8) -> u32 {
    (index as u32).wrapping_add(COLOR_PALETTE_OFFSET)
}

pub fn encode_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | 0xff
}

pub fn color_is_default(c: u32) -> bool {
    c == 0
}

pub fn color_is_palette(c: u32) -> bool {
    c > 0 && c <= 16
}

pub fn color_palette_index(c: u32) -> u8 {
    (c - COLOR_PALETTE_OFFSET) as u8
}

/// Returns the number of columns a character occupies in a terminal.
pub fn char_col_width(ch: char) -> usize {
    match ch.width() {
        Some(2) => 2,
        _ => 1,
    }
}

/// Returns true for Arabic, Persian and related RTL Unicode blocks.
pub fn is_rtl_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
    )
}

/// A single character cell in the terminal grid.
///
/// Heavy / infrequently-needed data (underline colour, hyperlink id,
/// grapheme-cluster suffix) is stored out-of-line via [`CellExtra`]
/// and indexed with `extra_index`.  0 means “no extra data”.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub flags: u16,
    pub extra_index: u16,
}

/// Out-of-line heavy / rare per-cell data.
#[derive(Clone, Copy, Debug, Default)]
pub struct CellExtra {
    pub underline_color: u32,
    pub hyperlink_id: u32,
    pub suffix: [char; 3],
    pub suffix_len: u8,
}

impl Cell {
    /// Ensure the cell has an entry in the extra table, returning its index.
    fn ensure_extra_index(extra_table: &mut Vec<CellExtra>, cell: &mut Cell) -> u16 {
        if cell.extra_index == 0 {
            extra_table.push(CellExtra::default());
            cell.extra_index = extra_table.len() as u16;
        }
        cell.extra_index
    }

    pub fn extra_mut<'a>(
        extra_table: &'a mut Vec<CellExtra>,
        cell: &mut Cell,
    ) -> &'a mut CellExtra {
        let idx = Self::ensure_extra_index(extra_table, cell);
        &mut extra_table[idx as usize - 1]
    }

    /// Returns `Some(CellExtra)` if the cell has extra data.
    pub fn extra<'a>(extra_table: &'a [CellExtra], cell: &Cell) -> Option<&'a CellExtra> {
        if cell.extra_index == 0 {
            None
        } else {
            Some(&extra_table[cell.extra_index as usize - 1])
        }
    }
}

impl Default for Cell {
    fn default() -> Self {
        Self::BLANK
    }
}

impl Cell {
    pub const BLANK: Cell = Cell {
        ch: ' ',
        fg: 0,
        bg: 0,
        flags: 0,
        extra_index: 0,
    };

    pub fn is_blank(&self) -> bool {
        self.ch == ' ' && self.flags == 0 && self.fg == 0 && self.bg == 0 && self.extra_index == 0
    }
}
