use crate::term::charset::CharsetState;
use crate::term::grid::TerminalGrid;
use crate::term::keyboard::KeyboardEncoder;
use crate::term::vte::types::*;
use crate::term::vte::{apc, csi, dcs, esc, mode, osc, print, reset, response, sgr};
use navix_vte::{CursorShape, Handler, KittyKeyboard, ModifyOtherKeys};

pub struct TermHandler {
    pub grid: TerminalGrid,
    pub sgr: SgrState,
    pub saved: Vec<SavedState>,
    pub osc: OscState,
    pub last_char: char,
    pub origin_mode: bool,
    pub auto_wrap: bool,
    pub insert_mode: bool,
    pub send_receive_mode: bool,
    pub bracketed_paste_mode: bool,
    pub focus_tracking_mode: bool,
    pub mouse_tracking_mode: u8,
    pub mouse_encoding: u8,
    pub sgr_pixels_mode: bool,
    pub key_modifier_reporting: bool,
    pub cursor_key_mode: bool,
    pub keypad_mode: bool,
    pub newline_mode: bool,
    pub window_title: String,
    pub icon_name: String,
    pub window_manip_pending: Option<(u16, Vec<u16>)>,
    pub cursor_visible: bool,
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub pending_responses: Vec<PendingResponse>,
    pub color_palette: [ColorEntry; 16],
    pub current_hyperlink: Option<String>,
    pub shell_markers: Vec<(usize, String)>,
    pub kitty_keyboard: KittyKeyboard,
    pub modify_other_keys: ModifyOtherKeys,
    pub alt_sends_escape: bool,
    pub meta_sends_escape: bool,
    pub reverse_video: bool,
    pub blinking_cursor: bool,
    pub sync_output: bool,
    pub color_scheme_report: bool,
    pub inband_resize: bool,
    pub autorepeat: bool,
    pub decbkm: bool,
    pub left_right_margin_mode: bool,
    pub reverse_wraparound: bool,
    pub cursor_shape: CursorShape,
    pub saved_modes: Vec<SavedMode>,
    pub cursor_color: Option<(u8, u8, u8)>,
    pub highlight_bg: Option<(u8, u8, u8)>,
    pub highlight_fg: Option<(u8, u8, u8)>,
    pub mouse_shape: Option<String>,
    pub clipboard_data: String,
    pub charset: CharsetState,
    pub title_stack: Vec<String>,
    pub protect_mode: bool,
    pub decsace_extent: bool,
    pub is_dark_scheme: bool,
    pub apc_state: apc::ApcState,
    pub dcs_buf: Vec<u8>,
    pub dcs_intermediates: Vec<u8>,
}

impl Handler for TermHandler {
    fn print(&mut self, c: char) {
        print::dispatch_print(self, c);
    }
    fn print_bulk(&mut self, s: &str) {
        print::dispatch_print_bulk(self, s);
    }
    fn execute(&mut self, byte: u8) {
        print::dispatch_execute(self, byte);
    }
    fn csi_dispatch(&mut self, params: &[u16], ints: &[u8], fb: char) {
        csi::dispatch(self, params, ints, fb);
    }
    fn esc_dispatch(&mut self, ints: &[u8], fb: char) {
        esc::dispatch(self, ints, fb);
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
    fn dcs_hook(&mut self, p: &[u16], i: &[u8], f: char) {
        dcs::dispatch_hook(self, p, i, f);
    }
    fn dcs_put(&mut self, b: u8) {
        dcs::dispatch_put(self, b);
    }
    fn dcs_unhook(&mut self) {
        dcs::dispatch_unhook(self);
    }
    fn apc_start(&mut self) {
        apc::dispatch_start(self);
    }
    fn apc_put(&mut self, b: u8) {
        apc::dispatch_put(self, b);
    }
    fn apc_end(&mut self) {
        apc::dispatch_end(self);
    }
}

impl TermHandler {
    pub fn new(grid: TerminalGrid) -> Self {
        reset::new(grid)
    }
    pub fn apply_sgr(&mut self, p: &[u16]) {
        sgr::apply(self, p);
    }
    pub fn color_from_256(n: u16) -> u32 {
        sgr::color_from_256(n)
    }
    pub fn queue_response(&mut self, d: &[u8]) {
        response::queue(self, d);
    }
    pub fn queue_response_always(&mut self, d: &[u8]) {
        response::queue_always(self, d);
    }
    pub fn flush_responses(&mut self) -> Vec<Vec<u8>> {
        response::flush(self)
    }
    pub fn get_mode_state(&self, m: u16) -> bool {
        mode::get_state(self, m)
    }
    pub fn set_mode(&mut self, m: u16, s: bool) {
        mode::set(self, m, s);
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
}
