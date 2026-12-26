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

const CHAR_CLASS_LUT_LIMIT: u32 = 0x30000;

#[inline]
fn is_ext_slow(c: char) -> bool {
    matches!(c as u32,
        0x200b
        | 0x200c
        | 0x200d
        | 0xfeff
        | 0x0300..=0x036f
        | 0x1ab0..=0x1aff
        | 0x1dc0..=0x1dff
        | 0x20d0..=0x20ff
        | 0x0483..=0x0489
        | 0x0610..=0x061a
        | 0x064b..=0x065f
        | 0x0670
        | 0x06d6..=0x06dc
        | 0x06df..=0x06e8
        | 0x06ea..=0x06ed
        | 0x0711
        | 0x0730..=0x074a
        | 0x07a6..=0x07b0
        | 0x0901..=0x0903
        | 0x093a..=0x094d
        | 0x0951..=0x0957
        | 0x0962..=0x0963
        | 0x0981..=0x0983
        | 0x09bc
        | 0x09be..=0x09c4
        | 0x09c7..=0x09c8
        | 0x09cb..=0x09cd
        | 0x09d7
        | 0x09e2..=0x09e3
        | 0x0a01..=0x0a03
        | 0x0a3c
        | 0x0a3e..=0x0a42
        | 0x0a47..=0x0a48
        | 0x0a4b..=0x0a4d
        | 0x0a70..=0x0a71
        | 0x0a81..=0x0a83
        | 0x0abc
        | 0x0abe..=0x0ac5
        | 0x0ac7..=0x0ac9
        | 0x0acb..=0x0acd
        | 0x0ae2..=0x0ae3
        | 0x0b01..=0x0b03
        | 0x0b3c
        | 0x0b3e..=0x0b43
        | 0x0b47..=0x0b48
        | 0x0b4b..=0x0b4d
        | 0x0b56..=0x0b57
        | 0x0b62..=0x0b63
        | 0x0b82
        | 0x0bbe..=0x0bc2
        | 0x0bc6..=0x0bc8
        | 0x0bca..=0x0bcd
        | 0x0bd7
        | 0x0c00..=0x0c03
        | 0x0c3e..=0x0c44
        | 0x0c46..=0x0c48
        | 0x0c4a..=0x0c4d
        | 0x0c55..=0x0c56
        | 0x0c62..=0x0c63
        | 0x0c81..=0x0c83
        | 0x0cbc
        | 0x0cbe..=0x0cc4
        | 0x0cc6..=0x0cc8
        | 0x0cca..=0x0ccd
        | 0x0cd5..=0x0cd6
        | 0x0ce2..=0x0ce3
        | 0x0d00..=0x0d03
        | 0x0d3b..=0x0d3c
        | 0x0d3e..=0x0d44
        | 0x0d46..=0x0d48
        | 0x0d4a..=0x0d4d
        | 0x0d57
        | 0x0d62..=0x0d63
        | 0x0d82..=0x0d83
        | 0x0dca
        | 0x0dcf..=0x0dd4
        | 0x0dd6
        | 0x0dd8..=0x0ddf
        | 0x0df2..=0x0df3
        | 0x0e31
        | 0x0e33..=0x0e3a
        | 0x0e47..=0x0e4e
        | 0x0eb1
        | 0x0eb3..=0x0eb9
        | 0x0ebb..=0x0ebc
        | 0x0ec8..=0x0ecd
        | 0x0f18..=0x0f19
        | 0x0f35
        | 0x0f37
        | 0x0f39
        | 0x0f3e..=0x0f3f
        | 0x0f71..=0x0f84
        | 0x0f86..=0x0f87
        | 0x0f8d..=0x0fbc
        | 0x0fc6
        | 0x102b..=0x103e
        | 0x1056..=0x1059
        | 0x105e..=0x1060
        | 0x1062..=0x1064
        | 0x1067..=0x106d
        | 0x1071..=0x1074
        | 0x1082..=0x108d
        | 0x108f
        | 0x109a..=0x109d
        | 0x302a..=0x302f
        | 0x3099..=0x309c
        | 0x1f3fb..=0x1f3ff
        | 0xe0020..=0xe007f
        | 0xfe00..=0xfe0f
        | 0xfe20..=0xfe2f
    )
}

#[inline]
fn char_width_class_slow(c: char) -> u8 {
    if is_ext_slow(c) {
        return 0;
    }
    if matches!(c as u32, 0x1f1e6..=0x1f1ff) {
        // Regional Indicator (flag emoji halves): width 1, but pauses
        // `write_str_fast` so Mode 2027 grapheme clustering can pair them.
        return 3;
    }
    match c.width() {
        Some(0) => 0,
        Some(2) => 2,
        _ => 1,
    }
}

#[inline]
fn char_width_lut() -> &'static [u8] {
    static LUT: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut v = vec![0u8; (CHAR_CLASS_LUT_LIMIT / 4) as usize];
        for u in 0x80..CHAR_CLASS_LUT_LIMIT {
            if let Some(c) = char::from_u32(u) {
                let cls = char_width_class_slow(c);
                v[(u >> 2) as usize] |= cls << ((u & 3) * 2);
            }
        }
        v.into_boxed_slice()
    })
}

/// Eagerly builds the 48 KiB Unicode width-class lookup table so the first
/// non-ASCII PTY stream does not pay one-time `OnceLock` initialization on a
/// worker thread.
pub fn prewarm_char_width_lut() {
    let _ = char_width_lut();
}

/// Unified O(1) 2-bit-per-codepoint lookup table (48 KiB for `0..0x30000`)
/// classifying a `char` as:
/// - `0`: zero-width / combining mark / extender / ZWSP / BOM
/// - `1`: narrow (1 cell)
/// - `2`: wide (2 cells)
/// - `3`: Regional Indicator (`0x1F1E6..=0x1F1FF`, 1 cell, pairs under Mode 2027)
#[inline]
pub fn char_width_class(ch: char) -> u8 {
    let cp = ch as u32;
    if cp < 0x80 {
        return 1;
    }
    if cp >= CHAR_CLASS_LUT_LIMIT {
        return char_width_class_slow(ch);
    }
    let lut = char_width_lut();
    (lut[(cp >> 2) as usize] >> ((cp & 3) * 2)) & 3
}

#[inline]
pub fn char_col_width(ch: char) -> usize {
    if char_width_class(ch) == 2 { 2 } else { 1 }
}

pub fn is_rtl_char(ch: char) -> bool {
    matches!(
        ch as u32,
        // Hebrew
        0x0590..=0x05FF
            // Arabic
            | 0x0600..=0x06FF
            // Syriac
            | 0x0700..=0x074F
            // Arabic Supplement
            | 0x0750..=0x077F
            // Thaana, NKo, Samaritan, Mandaic, Syriac Supplement, Arabic Extended-A
            | 0x0780..=0x08FF
            // Arabic Presentation Forms-A
            | 0xFB1D..=0xFDFF
            // Arabic Presentation Forms-B
            | 0xFE70..=0xFEFF
    )
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub flags: u16,
    pub extra_index: u16,
}

const _: () = assert!(std::mem::size_of::<Cell>() == 16);

/// Bytewise equality of two cell slices (single vectorized `memcmp`).
/// `Cell` is `#[repr(C)]` with no padding (asserted 16 bytes above), so every
/// byte is initialized and byte equality equals field equality.
#[inline]
pub fn cells_bytes_eq(a: &[Cell], b: &[Cell]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = std::mem::size_of_val(a);
    // SAFETY: `Cell` has no padding; both slices are valid for `n` bytes.
    unsafe {
        std::slice::from_raw_parts(a.as_ptr().cast::<u8>(), n)
            == std::slice::from_raw_parts(b.as_ptr().cast::<u8>(), n)
    }
}

pub const MAX_CELL_SUFFIX: usize = 15;
/// Upper bound on per-grid `extra_table` entries so continuous combining-mark
/// streams (e.g. `vtebench` `unicode`) never grow `extra_table` unboundedly.
pub const MAX_EXTRA_TABLE: usize = 2048;

#[derive(Clone, Copy, Debug, Default)]
pub struct CellExtra {
    pub underline_color: u32,
    pub hyperlink_id: u32,
    pub suffix: [char; MAX_CELL_SUFFIX],
    pub suffix_len: u8,
}

impl Cell {
    fn ensure_extra_index(extra_table: &mut Vec<CellExtra>, cell: &mut Cell) -> u16 {
        if cell.extra_index == 0 {
            if extra_table.len() < MAX_EXTRA_TABLE {
                extra_table.push(CellExtra::default());
                cell.extra_index = extra_table.len() as u16;
            } else {
                use std::sync::atomic::{AtomicUsize, Ordering};
                static NEXT_SLOT: AtomicUsize = AtomicUsize::new(0);
                let slot = NEXT_SLOT.fetch_add(1, Ordering::Relaxed) % MAX_EXTRA_TABLE;
                extra_table[slot] = CellExtra::default();
                cell.extra_index = (slot + 1) as u16;
            }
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

    pub fn extra<'a>(extra_table: &'a [CellExtra], cell: &Cell) -> Option<&'a CellExtra> {
        if cell.extra_index == 0 {
            None
        } else {
            extra_table.get(cell.extra_index as usize - 1)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_width_lut_matches_slow_path_across_all_codepoints() {
        prewarm_char_width_lut();
        for u in 0x80..CHAR_CLASS_LUT_LIMIT {
            if let Some(c) = char::from_u32(u) {
                assert_eq!(
                    char_width_class(c),
                    char_width_class_slow(c),
                    "mismatch for U+{u:04X}"
                );
            }
        }
    }
}
