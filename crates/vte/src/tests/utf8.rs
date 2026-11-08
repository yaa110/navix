extern crate alloc;
use alloc::{vec, vec::Vec};

use crate::{Handler, parse, parser::ParserState};

#[derive(Default)]
struct Utf8Handler {
    printed: Vec<char>,
}

impl Handler for Utf8Handler {
    fn print(&mut self, c: char) {
        self.printed.push(c);
    }
    fn execute(&mut self, _byte: u8) {}
    fn csi_dispatch(
        &mut self,
        _params: &[u16],
        _subparams: u32,
        _intermediates: &[u8],
        _ignore: bool,
        _final_byte: char,
    ) {
    }
    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _final_byte: char) {}
    fn osc_start(&mut self) {}
    fn osc_put(&mut self, _byte: u8) {}
    fn osc_end(&mut self) {}
    fn dcs_hook(
        &mut self,
        _params: &[u16],
        _subparams: u32,
        _intermediates: &[u8],
        _ignore: bool,
        _final_byte: char,
    ) {
    }
    fn dcs_put(&mut self, _byte: u8) {}
    fn dcs_unhook(&mut self) {}
    fn apc_start(&mut self) {}
    fn apc_put(&mut self, _byte: u8) {}
    fn apc_end(&mut self) {}
}

#[test]
fn test_utf8_2byte() {
    let state = ParserState::new();
    let mut handler = Utf8Handler::default();
    let _ = parse(&state, b"\xC2\xA2", &mut handler);
    assert_eq!(handler.printed, vec!['¢']);
}

#[test]
fn test_utf8_3byte() {
    let state = ParserState::new();
    let mut handler = Utf8Handler::default();
    let _ = parse(&state, b"\xE2\x82\xAC", &mut handler);
    assert_eq!(handler.printed, vec!['€']);
}

#[test]
fn test_utf8_4byte() {
    let state = ParserState::new();
    let mut handler = Utf8Handler::default();
    let _ = parse(&state, b"\xF0\x9F\x9A\x80", &mut handler);
    assert_eq!(handler.printed, vec!['🚀']);
}

#[test]
fn test_utf8_split() {
    let mut state = ParserState::new();
    let mut handler = Utf8Handler::default();
    state = parse(&state, b"\xE2\x82", &mut handler);
    assert_eq!(handler.printed.len(), 0);
    let _ = parse(&state, b"\xAC", &mut handler);
    assert_eq!(handler.printed, vec!['€']);
}

#[test]
fn test_invalid_utf8() {
    let mut state = ParserState::new();
    let mut handler = Utf8Handler::default();
    state = parse(&state, b"\x80", &mut handler);
    assert_eq!(handler.printed.len(), 0);
    let _ = parse(&state, b"A", &mut handler);
    assert_eq!(handler.printed, vec!['A']);
}
