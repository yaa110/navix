use crate::term::charset::CharsetState;
use crate::term::grid::{AlternateScreen, TerminalGrid};
use crate::term::keyboard::KeyboardEncoder;

use crate::term::vte::apc;
use crate::term::vte::handler::TermHandler;
use crate::term::vte::types::{ColorEntry, OscState, SgrState};
use navix_vte::{CursorShape, ModifyOtherKeys};

pub fn new(grid: TerminalGrid) -> TermHandler {
    TermHandler {
        grid,
        sgr: SgrState::default(),
        saved: Vec::with_capacity(4),
        osc: OscState::default(),
        last_char: ' ',
        cursor_visible: true,
        application_keypad: false,
        application_cursor: false,
        origin_mode: false,
        auto_wrap: true,
        insert_mode: false,
        send_receive_mode: false,
        bracketed_paste_mode: false,
        focus_tracking_mode: false,
        mouse_tracking_mode: 0,
        mouse_encoding: 0,
        sgr_pixels_mode: false,
        key_modifier_reporting: false,
        cursor_key_mode: false,
        keypad_mode: false,
        newline_mode: false,
        window_title: String::new(),
        icon_name: String::new(),
        window_manip_pending: None,
        pending_responses: Vec::new(),
        color_palette: [ColorEntry::default(); 16],
        current_hyperlink: None,
        shell_markers: Vec::new(),
        kitty_keyboard: navix_vte::KittyKeyboard::default(),
        modify_other_keys: ModifyOtherKeys::Off,
        alt_sends_escape: true,
        meta_sends_escape: false,
        reverse_video: false,
        blinking_cursor: false,
        sync_output: false,
        color_scheme_report: false,
        inband_resize: false,
        autorepeat: false,
        decbkm: false,
        left_right_margin_mode: false,
        reverse_wraparound: false,
        cursor_shape: CursorShape::Default,
        saved_modes: Vec::new(),
        cursor_color: None,
        highlight_bg: None,
        highlight_fg: None,
        mouse_shape: None,
        clipboard_data: String::new(),
        charset: CharsetState::default(),
        title_stack: Vec::new(),
        protect_mode: false,
        decsace_extent: false,
        is_dark_scheme: false,
        apc_state: apc::ApcState::default(),
        dcs_buf: Vec::new(),
        dcs_intermediates: Vec::new(),
    }
}

pub fn soft(h: &mut TermHandler) {
    h.sgr = SgrState::default();
    h.saved.clear();
    h.cursor_visible = true;
    h.application_cursor = false;
    h.application_keypad = false;
    h.origin_mode = false;
    h.auto_wrap = true;
    h.insert_mode = false;
    h.send_receive_mode = false;
    h.bracketed_paste_mode = false;
    h.focus_tracking_mode = false;
    h.mouse_tracking_mode = 0;
    h.mouse_encoding = 0;
    h.sgr_pixels_mode = false;
    h.key_modifier_reporting = false;
    h.cursor_key_mode = false;
    h.keypad_mode = false;
    h.newline_mode = false;
    h.reverse_video = false;
    h.blinking_cursor = false;
    h.sync_output = false;
    h.color_scheme_report = false;
    h.inband_resize = false;
    h.autorepeat = false;
    h.decbkm = false;
    h.left_right_margin_mode = false;
    h.reverse_wraparound = false;
    h.cursor_shape = CursorShape::Default;
    h.modify_other_keys = ModifyOtherKeys::Off;
    h.alt_sends_escape = true;
    h.meta_sends_escape = false;
    h.grid.use_margins = false;
    h.grid.sync_output = false;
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
    h.protect_mode = false;
    h.clipboard_data.clear();
    h.shell_markers.clear();
    h.current_hyperlink = None;
    h.cursor_color = None;
    h.highlight_bg = None;
    h.highlight_fg = None;
    h.mouse_shape = None;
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
        application_cursor: h.application_cursor,
        application_keypad: h.application_keypad,
        cursor_key_mode: h.cursor_key_mode,
        alt_sends_escape: h.alt_sends_escape,
        decbkm: h.decbkm,
        mouse_tracking_mode: h.mouse_tracking_mode,
        sgr_pixels_mode: h.sgr_pixels_mode,
        focus_tracking_mode: h.focus_tracking_mode,
        bracketed_paste_mode: h.bracketed_paste_mode,
    }
}
