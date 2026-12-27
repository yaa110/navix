use std::{mem, slice, sync::OnceLock};

use super::width_tables::{
    EXTENDED_PICTOGRAPHIC_RANGES, SPACING_MARK_RANGES, VIRAMA_RANGES, VS15_RANGES, VS16_RANGES,
    WIDE_RANGES, ZERO_WIDTH_RANGES,
};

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
fn in_ranges(cp: u32, ranges: &[(u32, u32)]) -> bool {
    let idx = ranges.partition_point(|&(start, _)| start <= cp);
    idx > 0 && cp <= ranges[idx - 1].1
}

#[inline]
pub fn is_regional_indicator(c: char) -> bool {
    matches!(c as u32, 0x1f1e6..=0x1f1ff)
}

#[inline]
pub fn is_skin_tone(c: char) -> bool {
    matches!(c as u32, 0x1f3fb..=0x1f3ff)
}

#[inline]
pub fn is_spacing_mark(c: char) -> bool {
    in_ranges(c as u32, SPACING_MARK_RANGES)
}

#[inline]
pub fn is_virama(c: char) -> bool {
    in_ranges(c as u32, VIRAMA_RANGES)
}

#[inline]
pub fn vs15_narrows(c: char) -> bool {
    in_ranges(c as u32, VS15_RANGES)
}

#[inline]
pub fn vs16_widens(c: char) -> bool {
    in_ranges(c as u32, VS16_RANGES)
}

#[inline]
pub fn is_extended_pictographic(c: char) -> bool {
    in_ranges(c as u32, EXTENDED_PICTOGRAPHIC_RANGES)
}

#[inline]
fn char_width_class_slow(c: char) -> u8 {
    let cp = c as u32;
    // ASCII keeps the fast narrow path. UTF-8-encoded C1 controls do not
    // advance the cursor (matching xterm/Ghostty control handling).
    if cp < 0x80 {
        return 1;
    }
    if cp <= 0x9f {
        return 0;
    }
    // Skin tone modifiers attach to a preceding emoji but report width 2
    // when they appear standalone (handled by `char_col_width`).
    if is_skin_tone(c) {
        return 0;
    }
    if is_regional_indicator(c) {
        // Standalone RI width is 2; a following RI joins the same 2-cell
        // cluster instead of widening it further.
        return 3;
    }
    if in_ranges(cp, ZERO_WIDTH_RANGES) {
        return 0;
    }
    if in_ranges(cp, WIDE_RANGES) {
        return 2;
    }
    1
}

#[inline]
fn char_width_lut() -> &'static [u8] {
    static LUT: OnceLock<Box<[u8]>> = OnceLock::new();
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
/// - `0`: zero-width / combining mark / extender / spacing mark / skin tone
/// - `1`: narrow (1 cell)
/// - `2`: wide (2 cells)
/// - `3`: Regional Indicator (`0x1F1E6..=0x1F1FF`, 2 cells standalone, pairs under Mode 2027)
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
    let cls = char_width_class(ch);
    if cls == 2 || cls == 3 || is_skin_tone(ch) {
        2
    } else {
        1
    }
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

const _: () = assert!(mem::size_of::<Cell>() == 16);

/// Bytewise equality of two cell slices (single vectorized `memcmp`).
/// `Cell` is `#[repr(C)]` with no padding (asserted 16 bytes above), so every
/// byte is initialized and byte equality equals field equality.
#[inline]
pub fn cells_bytes_eq(a: &[Cell], b: &[Cell]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = mem::size_of_val(a);
    // SAFETY: `Cell` has no padding; both slices are valid for `n` bytes.
    unsafe {
        slice::from_raw_parts(a.as_ptr().cast::<u8>(), n)
            == slice::from_raw_parts(b.as_ptr().cast::<u8>(), n)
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
