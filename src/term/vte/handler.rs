use navix_vte::Handler;

use crate::term::{
    charset::CharsetState,
    grid::TerminalGrid,
    keyboard::KeyboardEncoder,
    scrollback,
    vte::{apc, csi, dcs, esc, mode, osc, print, reset, response, sgr, state::*, types::*},
};

pub struct TermHandler {
    pub grid: TerminalGrid,
    pub sgr: SgrState,
    pub saved: Vec<SavedState>,
    pub saved_alt: Vec<SavedState>,
    pub last_char: char,
    pub modes: u64,
    pub saved_modes: Vec<SavedMode>,
    pub charset: CharsetState,
    pub cursor: CursorState,
    pub keyboard: KeyboardState,
    pub mouse: MouseState,
    pub window: WindowState,
    pub color: ColorState,
    pub hyperlink: HyperlinkState,
    pub clipboard: ClipboardState,
    pub graphics: GraphicsState,
    pub shell: ShellState,
    pub parser: ParserState,
    pub output: OutputState,
}

impl Handler for TermHandler {
    fn print(&mut self, c: char) {
        print::dispatch_print(self, c);
    }
    fn print_bulk(&mut self, s: &str) {
        print::dispatch_print_bulk(self, s);
    }
    fn print_ascii_bulk(&mut self, bytes: &[u8]) {
        print::dispatch_print_ascii_bulk(self, bytes);
    }
    fn execute(&mut self, byte: u8) {
        print::dispatch_execute(self, byte);
    }
    fn execute_newlines(&mut self, count: usize) {
        self.grid.clear_pending_wrap();
        self.grid.newlines(count);
        if self.modes & MODE_NEWLINE != 0 {
            self.grid.carriage_return();
        }
    }
    fn csi_dispatch(
        &mut self,
        params: &[u16],
        subparams: u32,
        intermediates: &[u8],
        ignore: bool,
        final_byte: char,
    ) {
        // SGR (m), REP (b), mode toggles (h/l), queries (n/c/q/p/t),
        // Kitty keyboard stack ops (u with intermediates), cursor save (s),
        // and private mode save/restore (?s/?r) must not clear pending_wrap
        // so styled, hyperlinked, or synchronized output at the right margin
        // wraps properly.
        let preserves_pending_wrap = matches!(
            final_byte,
            'm' | 'b' | 'h' | 'l' | 'n' | 'c' | 'q' | 't' | 'W' | 'g'
        ) || (final_byte == 'u' && !intermediates.is_empty())
            || (final_byte == 'p' && intermediates.contains(&b'$'))
            || (final_byte == 's'
                && (!intermediates.is_empty() || self.modes & MODE_LR_MARGIN == 0))
            || (final_byte == 'r' && !intermediates.is_empty());
        if !preserves_pending_wrap {
            self.grid.clear_pending_wrap();
        }
        csi::dispatch(self, params, subparams, intermediates, ignore, final_byte);
    }
    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, final_byte: char) {
        let is_charset = intermediates
            .first()
            .is_some_and(|b| matches!(b, b'(' | b')' | b'*' | b'+'));
        // ST (`ESC \`, terminating OSC/DCS/APC such as OSC 8 hyperlinks) and
        // DECSC (`ESC 7`, which saves pending_wrap) must not clear pending_wrap.
        let preserves_pending_wrap =
            is_charset || (intermediates.is_empty() && matches!(final_byte, '\\' | '7'));
        if !preserves_pending_wrap {
            self.grid.clear_pending_wrap();
        }
        esc::dispatch(self, intermediates, ignore, final_byte);
    }
    fn osc_start(&mut self) {
        osc::dispatch_start(self);
    }
    fn osc_put(&mut self, byte: u8) {
        osc::dispatch_put(self, byte);
    }
    fn osc_end(&mut self) {
        osc::dispatch_end(self);
    }
    fn dcs_hook(
        &mut self,
        params: &[u16],
        subparams: u32,
        intermediates: &[u8],
        ignore: bool,
        final_byte: char,
    ) {
        dcs::dispatch_hook(self, params, subparams, intermediates, ignore, final_byte);
    }
    fn dcs_put(&mut self, byte: u8) {
        dcs::dispatch_put(self, byte);
    }
    fn dcs_unhook(&mut self) {
        dcs::dispatch_unhook(self);
    }
    fn apc_start(&mut self) {
        apc::dispatch_start(self);
    }
    fn apc_put(&mut self, byte: u8) {
        apc::dispatch_put(self, byte);
    }
    fn apc_end(&mut self) {
        apc::dispatch_end(self);
    }
}

impl TermHandler {
    pub fn new(grid: TerminalGrid) -> Self {
        reset::new(grid)
    }

    pub fn apply_sgr(&mut self, params: &[u16], subparams: u32) {
        sgr::apply(self, params, subparams);
        self.grid.set_erase_bg(self.sgr.bg);
    }

    pub fn color_from_256(n: u16) -> u32 {
        sgr::color_from_256(n)
    }

    pub fn color_from_palette(&self, index: u8) -> u32 {
        let entry = &self.color.palette[index as usize];
        scrollback::encode_rgb(entry.r, entry.g, entry.b)
    }

    pub fn queue_response(&mut self, data: &[u8]) {
        response::queue(self, data);
    }

    pub fn queue_response_always(&mut self, data: &[u8]) {
        response::queue_always(self, data);
    }

    pub fn flush_responses(&mut self) -> Vec<Vec<u8>> {
        response::flush(self)
    }

    pub fn get_mode_state(&self, mode: u16) -> bool {
        mode::get_state(self, mode)
    }

    pub fn set_mode(&mut self, mode: u16, state: bool) {
        mode::set(self, mode, state);
    }

    pub fn soft_reset(&mut self) {
        reset::soft(self);
    }

    pub fn build_encoder(&self) -> KeyboardEncoder {
        reset::build_encoder(self)
    }

    pub fn decode_base64(input: &str) -> String {
        csi::base64_decode(input)
    }

    pub fn cell_height(&self) -> f32 {
        self.grid.cell_height
    }

    pub fn cell_width(&self) -> f32 {
        self.grid.cell_width
    }

    pub fn respond_xtgettcap(&mut self, params: &[u16]) {
        response::respond_xtgettcap(self, params);
    }

    pub fn respond_decrqss(&mut self, kind: u16) {
        response::respond_decrqss(self, kind);
    }

    pub fn build_keyboard_encoder(&self) -> KeyboardEncoder {
        KeyboardEncoder {
            kitty: self.keyboard.kitty_keyboard.clone(),
            modify_other_keys: self.keyboard.modify_other_keys,
            application_cursor: self.modes & (MODE_APP_CURSOR | MODE_CURSOR_KEYS) != 0,
            application_keypad: self.modes & MODE_APP_KEYPAD != 0,
            alt_sends_escape: self.modes & MODE_ALT_SENDS_ESC != 0,
            decbkm: self.modes & MODE_DECBKM != 0,
            mouse_tracking_mode: self.mouse.tracking_mode,
            mouse_encoding: self.mouse.encoding,
            sgr_pixels_mode: self.modes & MODE_SGR_PIXELS != 0,
            focus_tracking_mode: self.modes & MODE_FOCUS_TRACKING != 0,
            bracketed_paste_mode: self.modes & MODE_BRACKETED_PASTE != 0,
            ..KeyboardEncoder::default()
        }
    }
}
