use navix_vte::{CursorShape, ModifyOtherKeys};
use rustc_hash::FxHashMap;

use crate::term::{
    charset::CharsetState,
    grid::{AlternateScreen, TerminalGrid},
    keyboard::KeyboardEncoder,
    vte::{
        apc,
        handler::TermHandler,
        types::{
            ColorEntry, MODE_ALT_SENDS_ESC, MODE_APP_CURSOR, MODE_APP_KEYPAD, MODE_AUTO_WRAP,
            MODE_BRACKETED_PASTE, MODE_CURSOR_KEYS, MODE_CURSOR_VISIBLE, MODE_DECBKM,
            MODE_FOCUS_TRACKING, MODE_PROTECT, MODE_SGR_PIXELS, OscState, SgrState,
        },
    },
};

pub fn new(grid: TerminalGrid) -> TermHandler {
    TermHandler {
        grid,
        sgr: SgrState::default(),
        saved: Vec::with_capacity(4),
        osc: OscState::default(),
        last_char: ' ',
        modes: MODE_AUTO_WRAP | MODE_CURSOR_VISIBLE | MODE_ALT_SENDS_ESC,
        mouse_tracking_mode: 0,
        mouse_encoding: 0,
        window_title: String::new(),
        icon_name: String::new(),
        window_manip_pending: None,
        pending_responses: Vec::new(),
        color_palette: default_palette(),
        current_hyperlink: None,
        current_hyperlink_id: 0,
        hyperlink_map: FxHashMap::default(),
        next_hyperlink_id: 1,
        shell_markers: Vec::new(),
        semantic_zones: Vec::new(),
        kitty_keyboard: navix_vte::KittyKeyboard::default(),
        modify_other_keys: ModifyOtherKeys::Off,
        cursor_shape: CursorShape::Default,
        saved_modes: Vec::new(),
        cursor_color: None,
        highlight_bg: None,
        highlight_fg: None,
        mouse_shape: None,
        clipboard_data: String::new(),
        clipboard_dirty: false,
        clipboard_selection: None,
        clipboard_selection_dirty: false,
        charset: CharsetState::default(),
        title_stack: Vec::new(),
        is_dark_scheme: false,
        apc_state: apc::ApcState::default(),
        dcs_buf: Vec::new(),
        dcs_intermediates: [0; 2],
        dcs_intermediates_len: 0,
        bell_pending: false,
        working_dir: None,
        notifications: Vec::new(),
        kitty_actions: Vec::new(),
        sixel_data: None,
    }
}

fn default_palette() -> [ColorEntry; 256] {
    let mut p = [ColorEntry::default(); 256];
    p[0] = ColorEntry { r: 0, g: 0, b: 0 };
    p[1] = ColorEntry { r: 187, g: 0, b: 0 };
    p[2] = ColorEntry { r: 0, g: 187, b: 0 };
    p[3] = ColorEntry {
        r: 187,
        g: 187,
        b: 0,
    };
    p[4] = ColorEntry { r: 0, g: 0, b: 187 };
    p[5] = ColorEntry {
        r: 187,
        g: 0,
        b: 187,
    };
    p[6] = ColorEntry {
        r: 0,
        g: 187,
        b: 187,
    };
    p[7] = ColorEntry {
        r: 187,
        g: 187,
        b: 187,
    };
    p[8] = ColorEntry {
        r: 85,
        g: 85,
        b: 85,
    };
    p[9] = ColorEntry {
        r: 255,
        g: 85,
        b: 85,
    };
    p[10] = ColorEntry {
        r: 85,
        g: 255,
        b: 85,
    };
    p[11] = ColorEntry {
        r: 255,
        g: 255,
        b: 85,
    };
    p[12] = ColorEntry {
        r: 85,
        g: 85,
        b: 255,
    };
    p[13] = ColorEntry {
        r: 255,
        g: 85,
        b: 255,
    };
    p[14] = ColorEntry {
        r: 85,
        g: 255,
        b: 255,
    };
    p[15] = ColorEntry {
        r: 255,
        g: 255,
        b: 255,
    };
    for i in 0..=5u8 {
        for j in 0..=5u8 {
            for k in 0..=5u8 {
                let idx = 16 + (i as usize) * 36 + (j as usize) * 6 + (k as usize);
                p[idx] = ColorEntry {
                    r: if i == 0 { 0 } else { i * 40 + 55 },
                    g: if j == 0 { 0 } else { j * 40 + 55 },
                    b: if k == 0 { 0 } else { k * 40 + 55 },
                };
            }
        }
    }
    for i in 232..=255u8 {
        let v = (i as usize - 232) * 10 + 8;
        p[i as usize] = ColorEntry {
            r: v as u8,
            g: v as u8,
            b: v as u8,
        };
    }
    p
}

pub fn soft(h: &mut TermHandler) {
    h.sgr = SgrState::default();
    h.saved.clear();
    h.modes = MODE_AUTO_WRAP | MODE_CURSOR_VISIBLE | MODE_ALT_SENDS_ESC;
    h.mouse_tracking_mode = 0;
    h.mouse_encoding = 0;
    h.cursor_shape = CursorShape::Default;
    h.modify_other_keys = ModifyOtherKeys::Off;
    h.grid.use_margins = false;
    h.grid.sync_output = false;
    h.grid.erase_bg = 0;
    h.grid.alt.erase_bg = 0;
    h.grid.auto_wrap = true;
    h.grid.alt.auto_wrap = true;
    h.grid.cursor_col = 0;
    h.grid.cursor_row = 0;
    h.grid.saved_col = 0;
    h.grid.saved_row = 0;
    h.grid.scroll_region_top = 0;
    h.grid.scroll_region_bottom = h.grid.rows.saturating_sub(1);
    h.grid.margin_left = 0;
    h.grid.margin_right = h.grid.cols.saturating_sub(1);
    if h.grid.is_alt {
        h.grid.alt.margin_left = 0;
        h.grid.alt.margin_right = h.grid.alt.cols.saturating_sub(1);
        h.grid.alt.use_margins = false;
    }
}

pub fn hard(h: &mut TermHandler) {
    soft(h);
    h.grid.scrollback.clear_history();
    h.grid.is_alt = false;
    h.grid.alt = AlternateScreen::new(h.grid.cols, h.grid.rows);
    h.grid.enter_alt();
    h.grid.exit_alt();
    h.grid.cursor_col = 0;
    h.grid.cursor_row = 0;
    h.charset = CharsetState::default();
    h.title_stack.clear();
    h.saved_modes.clear();
    h.kitty_keyboard = navix_vte::KittyKeyboard::default();
    h.modes &= !MODE_PROTECT;
    h.clipboard_data.clear();
    h.clipboard_dirty = false;
    h.clipboard_selection = None;
    h.clipboard_selection_dirty = false;
    h.shell_markers.clear();
    h.semantic_zones.clear();
    h.current_hyperlink = None;
    h.current_hyperlink_id = 0;
    h.hyperlink_map.clear();
    h.cursor_color = None;
    h.highlight_bg = None;
    h.highlight_fg = None;
    h.mouse_shape = None;
    h.color_palette = default_palette();
    h.working_dir = None;
    h.notifications.clear();
    h.kitty_actions.clear();
    h.sixel_data = None;
    h.bell_pending = false;
    h.dcs_buf.clear();
    h.dcs_intermediates = [0; 2];
    h.dcs_intermediates_len = 0;
}

impl Clone for TerminalGrid {
    fn clone(&self) -> Self {
        Self::new(self.cols, self.rows, self.cell_width, self.cell_height, 0)
    }
}

pub fn build_encoder(h: &TermHandler) -> KeyboardEncoder {
    KeyboardEncoder {
        kitty: h.kitty_keyboard.clone(),
        modify_other_keys: h.modify_other_keys,
        application_cursor: h.modes & (MODE_APP_CURSOR | MODE_CURSOR_KEYS) != 0,
        application_keypad: h.modes & MODE_APP_KEYPAD != 0,
        alt_sends_escape: h.modes & MODE_ALT_SENDS_ESC != 0,
        decbkm: h.modes & MODE_DECBKM != 0,
        mouse_tracking_mode: h.mouse_tracking_mode,
        sgr_pixels_mode: h.modes & MODE_SGR_PIXELS != 0,
        focus_tracking_mode: h.modes & MODE_FOCUS_TRACKING != 0,
        bracketed_paste_mode: h.modes & MODE_BRACKETED_PASTE != 0,
        ..KeyboardEncoder::default()
    }
}
