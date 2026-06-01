use navix_vte::{CursorShape, Handler, KittyKeyboard, ModifyOtherKeys};
use rustc_hash::FxHashMap;

use crate::term::{
    cell::encode_rgb,
    charset::CharsetState,
    grid::TerminalGrid,
    keyboard::KeyboardEncoder,
    vte::{apc, csi, dcs, esc, mode, osc, print, reset, response, sgr, types::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticZone {
    PromptStart,
    CommandStart,
    CommandExecuted,
    CommandFinished,
}

pub struct TermHandler {
    pub grid: TerminalGrid,
    pub sgr: SgrState,
    pub saved: Vec<SavedState>,
    pub osc: OscState,
    pub last_char: char,
    pub modes: u64,
    pub mouse_tracking_mode: u8,
    pub mouse_encoding: u8,
    pub window_title: String,
    pub icon_name: String,
    pub window_manip_pending: Option<(u16, Vec<u16>)>,
    pub pending_responses: Vec<PendingResponse>,
    pub color_palette: [ColorEntry; 256],
    pub current_hyperlink: Option<String>,
    pub current_hyperlink_id: u32,
    pub hyperlink_map: FxHashMap<String, u32>,
    pub next_hyperlink_id: u32,
    pub shell_markers: Vec<(usize, String)>,
    pub semantic_zones: Vec<(usize, SemanticZone)>,
    pub kitty_keyboard: KittyKeyboard,
    pub modify_other_keys: ModifyOtherKeys,
    pub cursor_shape: CursorShape,
    pub saved_modes: Vec<SavedMode>,
    pub cursor_color: Option<(u8, u8, u8)>,
    pub highlight_bg: Option<(u8, u8, u8)>,
    pub highlight_fg: Option<(u8, u8, u8)>,
    pub mouse_shape: Option<String>,
    pub clipboard_data: String,
    pub clipboard_dirty: bool,
    pub clipboard_selection: Option<String>,
    pub clipboard_selection_dirty: bool,
    pub charset: CharsetState,
    pub title_stack: Vec<String>,
    pub is_dark_scheme: bool,
    pub apc_state: apc::ApcState,
    pub dcs_buf: Vec<u8>,
    pub dcs_intermediates: [u8; 2],
    pub dcs_intermediates_len: usize,
    pub bell_pending: bool,
    pub working_dir: Option<String>,
    pub notifications: Vec<(String, String)>,
    /// Parsed Kitty graphics protocol actions for the renderer to consume.
    /// TODO: Renderer should iterate this after each poll cycle and process
    /// Transmit/Display/Delete/Query actions to manage image textures.
    pub kitty_actions: Vec<KittyAction>,
    /// Parsed Sixel graphics data for the renderer to consume.
    /// TODO: Renderer should decode sixel pixel data into a texture and
    /// render it at the current cursor position.
    pub sixel_data: Option<SixelData>,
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
    fn csi_dispatch(
        &mut self,
        params: &[u16],
        subparams: u32,
        intermediates: &[u8],
        final_byte: char,
    ) {
        self.grid.clear_pending_wrap();
        csi::dispatch(self, params, subparams, intermediates, final_byte);
    }
    fn esc_dispatch(&mut self, intermediates: &[u8], final_byte: char) {
        self.grid.clear_pending_wrap();
        esc::dispatch(self, intermediates, final_byte);
    }
    fn osc_start(&mut self) {
        self.grid.clear_pending_wrap();
        osc::dispatch_start(self);
    }
    fn osc_put(&mut self, byte: u8) {
        osc::dispatch_put(self, byte);
    }
    fn osc_end(&mut self) {
        osc::dispatch_end(self);
    }
    fn dcs_hook(&mut self, params: &[u16], subparams: u32, intermediates: &[u8], final_byte: char) {
        self.grid.clear_pending_wrap();
        dcs::dispatch_hook(self, params, subparams, intermediates, final_byte);
    }
    fn dcs_put(&mut self, byte: u8) {
        dcs::dispatch_put(self, byte);
    }
    fn dcs_unhook(&mut self) {
        dcs::dispatch_unhook(self);
    }
    fn apc_start(&mut self) {
        self.grid.clear_pending_wrap();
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
        let entry = &self.color_palette[index as usize];
        encode_rgb(entry.r, entry.g, entry.b)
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
}
