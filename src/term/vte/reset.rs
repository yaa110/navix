use crate::term::{
    AlternateScreen,
    charset::CharsetState,
    grid::TerminalGrid,
    keyboard::KeyboardEncoder,
    vte::{
        handler::TermHandler,
        state::*,
        types::{
            MODE_ALT_SENDS_ESC, MODE_APP_CURSOR, MODE_APP_KEYPAD, MODE_AUTO_WRAP,
            MODE_BRACKETED_PASTE, MODE_CURSOR_KEYS, MODE_CURSOR_VISIBLE, MODE_DECBKM,
            MODE_FOCUS_TRACKING, MODE_GRAPHEME_CLUSTER, MODE_PROTECT, MODE_SGR_PIXELS, SgrState,
        },
    },
};

pub fn new(grid: TerminalGrid) -> TermHandler {
    TermHandler {
        grid,
        sgr: SgrState::default(),
        saved: Vec::with_capacity(4),
        saved_alt: Vec::with_capacity(4),
        last_char: ' ',
        modes: MODE_AUTO_WRAP | MODE_CURSOR_VISIBLE | MODE_ALT_SENDS_ESC | MODE_GRAPHEME_CLUSTER,
        saved_modes: Vec::new(),
        charset: CharsetState::default(),
        cursor: CursorState::default(),
        keyboard: KeyboardState::default(),
        mouse: MouseState::default(),
        window: WindowState::default(),
        color: ColorState::default(),
        hyperlink: HyperlinkState {
            next_id: 1,
            ..Default::default()
        },
        clipboard: ClipboardState::default(),
        graphics: GraphicsState::default(),
        shell: ShellState::default(),
        parser: ParserState::default(),
        output: OutputState::default(),
    }
}

pub fn soft(h: &mut TermHandler) {
    h.sgr = SgrState::default();
    h.saved.clear();
    h.saved_alt.clear();
    h.modes = MODE_AUTO_WRAP | MODE_CURSOR_VISIBLE | MODE_ALT_SENDS_ESC | MODE_GRAPHEME_CLUSTER;
    h.mouse = MouseState::default();
    h.cursor = CursorState::default();
    h.keyboard = KeyboardState::default();
    h.grid.use_margins = false;
    h.grid.sync_output = false;
    h.grid.sync_output_since = None;
    h.grid
        .state
        .scrollback
        .sync_output
        .store(false, std::sync::atomic::Ordering::Release);
    h.shell.progress = None;
    h.grid.formatting.erase_bg = 0;
    h.grid.alt.state.erase_bg = 0;
    h.grid.auto_wrap = true;
    h.grid.alt.state.auto_wrap = true;
    h.grid.insert_mode = false;
    h.grid.alt.state.insert_mode = false;
    h.grid.cursor.pending_wrap = false;
    h.grid.alt.state.pending_wrap = false;
    h.grid.cursor.col = 0;
    h.grid.cursor.row = if h.grid.is_alt {
        0
    } else {
        let sb_len = h.grid.state.scrollback.len();
        sb_len.saturating_sub(h.grid.rows())
    };
    h.grid.cursor.saved_col = 0;
    h.grid.cursor.saved_row = 0;
    h.grid.scroll_region_top = 0;
    h.grid.scroll_region_bottom = h.grid.rows().saturating_sub(1);
    h.grid.margin_left = 0;
    h.grid.margin_right = h.grid.cols().saturating_sub(1);
    if h.grid.is_alt {
        h.grid.alt.state.cursor_col = 0;
        h.grid.alt.state.cursor_row = 0;
        h.grid.alt.state.scroll_region_top = 0;
        h.grid.alt.state.scroll_region_bottom = h.grid.alt.rows.saturating_sub(1);
        h.grid.alt.state.margin_left = 0;
        h.grid.alt.state.margin_right = h.grid.alt.cols.saturating_sub(1);
        h.grid.alt.state.use_margins = false;
    }
}

pub fn hard(h: &mut TermHandler) {
    soft(h);
    h.graphics.clear_all();
    h.shell.semantic_zones.clear();
    let cols = h.grid.cols();
    let rows = h.grid.rows();
    let ec = h.grid.erase_cell();
    h.grid.scrollback().clear_history();
    h.grid.reset_dirty_cache();
    h.grid.scrollback().push_blanks(rows.max(1), ec);
    h.grid
        .scrollback()
        .reader
        .store(0, std::sync::atomic::Ordering::Release);
    h.grid
        .scrollback()
        .alt_rows
        .store(rows, std::sync::atomic::Ordering::Release);
    h.grid
        .scrollback()
        .is_alt
        .store(false, std::sync::atomic::Ordering::Release);
    h.grid.scrollback().bump_epoch();
    h.grid.is_alt = false;
    h.grid.alt = AlternateScreen::new(cols, rows);
    h.grid.state.viewport_top = 0;
    h.grid.prompt_active = false;
    h.grid.prompt_seen = false;
    h.grid.clear_prompt_start();
    h.grid.prompt_pending_start = false;
    h.grid.saved_main_col = 0;
    h.grid.saved_main_row = 0;
    h.grid.cursor.col = 0;
    h.grid.cursor.row = 0;
    h.grid.cursor.pending_wrap = false;
    h.grid.tab_stops = (0..cols).map(|c| c % 8 == 0 && c != 0).collect();
    h.charset = CharsetState::default();
    h.window.title_stack.clear();
    h.saved_modes.clear();
    h.modes &= !MODE_PROTECT;
    h.clipboard = ClipboardState::default();
    h.shell = ShellState::default();
    h.grid.extra_table.clear();
    h.grid.extra_dirty = true;
    h.hyperlink = HyperlinkState {
        next_id: 1,
        ..Default::default()
    };
    h.color = ColorState::default();
    h.graphics = GraphicsState::default();
    h.output = OutputState::default();
    h.parser = ParserState::default();
}

impl Clone for TerminalGrid {
    fn clone(&self) -> Self {
        Self::new(
            self.cols(),
            self.rows(),
            self.cell_width,
            self.cell_height,
            0,
        )
    }
}

pub fn build_encoder(h: &TermHandler) -> KeyboardEncoder {
    KeyboardEncoder {
        kitty: h.keyboard.kitty_keyboard.clone(),
        modify_other_keys: h.keyboard.modify_other_keys,
        application_cursor: h.modes & (MODE_APP_CURSOR | MODE_CURSOR_KEYS) != 0,
        application_keypad: h.modes & MODE_APP_KEYPAD != 0,
        alt_sends_escape: h.modes & MODE_ALT_SENDS_ESC != 0,
        decbkm: h.modes & MODE_DECBKM != 0,
        mouse_tracking_mode: h.mouse.tracking_mode,
        mouse_encoding: h.mouse.encoding,
        sgr_pixels_mode: h.modes & MODE_SGR_PIXELS != 0,
        focus_tracking_mode: h.modes & MODE_FOCUS_TRACKING != 0,
        bracketed_paste_mode: h.modes & MODE_BRACKETED_PASTE != 0,
        ..KeyboardEncoder::default()
    }
}
