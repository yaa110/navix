#[derive(Clone, Default)]
pub struct SgrState {
    pub fg: u32,
    pub bg: u32,
    pub flags: u16,
    pub underline_color: u32,
    pub ideogram: u16,
    pub super_sub: u8,
}

#[derive(Clone)]
pub struct SavedState {
    pub col: usize,
    pub row: usize,
    pub sgr: SgrState,
    pub charset: crate::term::charset::CharsetState,
    pub origin_mode: bool,
    pub auto_wrap: bool,
    pub pending_wrap: bool,
}

#[derive(Default)]
pub struct OscState {
    pub buf: Vec<u8>,
    pub kind: u16,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ColorEntry {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

pub struct PendingResponse {
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct SavedMode {
    pub mode: u16,
    pub state: bool,
}

/// Kitty graphics protocol action (APC T).
///
/// TODO: The renderer should:
/// 1. Maintain a texture atlas for uploaded images
/// 2. For Transmit: decode base64 payload, create GPU texture
/// 3. For Display: calculate pixel position from (row, col) + cell metrics, place inline image
///    reference at that grid position
/// 4. For Delete: remove image from texture atlas
/// 5. For Query: respond with last displayed image ID via DCS
#[derive(Clone, Debug)]
pub enum KittyAction {
    /// Transmit data (action=100/'t').
    Transmit {
        image_id: u32,
        image_number: u32,
        placement_id: u32,
        format: u32,
        size: u32,
        movement: u32,
        data: Vec<u8>,
    },
    /// Display data (action=100/'t' with m=1).
    Display {
        image_id: u32,
        placement_id: u32,
        col: u32,
        row: u32,
        width: u32,
        height: u32,
    },
    /// Delete (action=100/'d').
    Delete {
        target: u32,
        image_id: u32,
        image_number: u32,
        placement_id: u32,
    },
    /// Query last displayed image (action=100/'j').
    Query,
}

/// Sixel graphics data (DCS q).
///
/// TODO: The renderer should:
/// 1. Decode sixel pixel data (RLE-compressed per-color rows)
/// 2. Convert to RGBA texture at (width × height)
/// 3. Render at cursor position, sized to fit character cells
/// 4. Support transparency (sixel supports transparent pixels)
/// 5. Images scroll with the grid when scrolling
#[derive(Clone, Debug)]
pub struct SixelData {
    pub width: u16,
    pub height: u16,
    pub pixel_data: Vec<u8>,
}

/// An inline image placed on the terminal grid.
/// TODO: Renderer should consume this to display images at the correct
/// grid position. Each image occupies a virtual cell with width/height
/// in character cells. The renderer needs to:
/// 1. Look up images by ID from the image store
/// 2. Calculate pixel position from grid (row, col) + cell metrics
/// 3. Render the image texture at that position
/// 4. Handle scrolling (images scroll with the grid)
#[derive(Clone, Debug)]
pub struct InlineImage {
    pub image_id: u32,
    pub placement_id: u32,
    pub col: usize,
    pub row: usize,
    pub width_cells: u32,
    pub height_cells: u32,
    pub width_pixels: u32,
    pub height_pixels: u32,
}

pub const MODE_APP_CURSOR: u64 = 1 << 0;
pub const MODE_INSERT: u64 = 1 << 1;
pub const MODE_REVERSE_VIDEO: u64 = 1 << 2;
pub const MODE_ORIGIN: u64 = 1 << 3;
pub const MODE_AUTO_WRAP: u64 = 1 << 4;
pub const MODE_AUTOREPEAT: u64 = 1 << 5;
pub const MODE_BLINKING_CURSOR: u64 = 1 << 6;
pub const MODE_NEWLINE: u64 = 1 << 7;
pub const MODE_CURSOR_VISIBLE: u64 = 1 << 8;
pub const MODE_REVERSE_WRAPAROUND: u64 = 1 << 9;
pub const MODE_APP_KEYPAD: u64 = 1 << 10;
pub const MODE_DECBKM: u64 = 1 << 11;
pub const MODE_LR_MARGIN: u64 = 1 << 12;
pub const MODE_FOCUS_TRACKING: u64 = 1 << 13;
pub const MODE_SGR_PIXELS: u64 = 1 << 14;
pub const MODE_ALT_SENDS_ESC: u64 = 1 << 15;
pub const MODE_BRACKETED_PASTE: u64 = 1 << 16;
pub const MODE_SYNC_OUTPUT: u64 = 1 << 17;
pub const MODE_COLOR_SCHEME_REPORT: u64 = 1 << 18;
pub const MODE_INBAND_RESIZE: u64 = 1 << 19;
pub const MODE_PROTECT: u64 = 1 << 20;
pub const MODE_DECSACE_EXTENT: u64 = 1 << 21;
pub const MODE_GRAPHEME_CLUSTER: u64 = 1 << 22;
pub const MODE_ORIGIN_SCROLL: u64 = 1 << 23;
pub const MODE_SEND_RECEIVE: u64 = 1 << 24;
pub const MODE_CURSOR_KEYS: u64 = 1 << 25;
pub const MODE_KEY_MODIFIER_REPORTING: u64 = 1 << 26;

pub const MODE_BIT_TABLE: &[(u16, u64)] = &[
    (1, MODE_APP_CURSOR),
    (4, MODE_INSERT),
    (5, MODE_REVERSE_VIDEO),
    (6, MODE_ORIGIN),
    (7, MODE_AUTO_WRAP),
    (8, MODE_AUTOREPEAT),
    (12, MODE_BLINKING_CURSOR),
    (20, MODE_NEWLINE),
    (25, MODE_CURSOR_VISIBLE),
    (45, MODE_REVERSE_WRAPAROUND),
    (66, MODE_APP_KEYPAD),
    (67, MODE_DECBKM),
    (69, MODE_LR_MARGIN),
    (1004, MODE_FOCUS_TRACKING),
    (1016, MODE_SGR_PIXELS),
    (1036, MODE_ALT_SENDS_ESC),
    (1039, MODE_ALT_SENDS_ESC),
    (1045, MODE_REVERSE_WRAPAROUND),
    (2004, MODE_BRACKETED_PASTE),
    (2026, MODE_SYNC_OUTPUT),
    (2031, MODE_COLOR_SCHEME_REPORT),
    (2048, MODE_INBAND_RESIZE),
    (2027, MODE_GRAPHEME_CLUSTER),
];
