extern crate alloc;
use alloc::{vec, vec::Vec};

use crate::{Handler, parse, parser::ParserState};

#[derive(Default)]
struct TestHandler {
    printed: Vec<char>,
    executed: Vec<u8>,
    csi: Vec<(Vec<u16>, Vec<u8>, char)>,
    osc: Vec<Vec<u8>>,
    esc: Vec<(Vec<u8>, char)>,
    apc: Vec<Vec<u8>>,
    dcs: Vec<Vec<u8>>,
    osc_active: bool,
    apc_active: bool,
    dcs_active: bool,
}

impl Handler for TestHandler {
    fn print(&mut self, c: char) {
        self.printed.push(c);
    }
    fn execute(&mut self, byte: u8) {
        self.executed.push(byte);
    }
    fn csi_dispatch(
        &mut self,
        params: &[u16],
        _subparams: u32,
        intermediates: &[u8],
        _ignore: bool,
        final_byte: char,
    ) {
        self.csi
            .push((params.to_vec(), intermediates.to_vec(), final_byte));
    }
    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, final_byte: char) {
        self.esc.push((intermediates.to_vec(), final_byte));
    }
    fn osc_start(&mut self) {
        self.osc_active = true;
        self.osc.push(Vec::new());
    }
    fn osc_put(&mut self, byte: u8) {
        if self.osc_active {
            self.osc.last_mut().unwrap().push(byte);
        }
    }
    fn osc_end(&mut self) {
        self.osc_active = false;
    }
    fn apc_start(&mut self) {
        self.apc_active = true;
        self.apc.push(Vec::new());
    }
    fn apc_put(&mut self, byte: u8) {
        if self.apc_active {
            self.apc.last_mut().unwrap().push(byte);
        }
    }
    fn apc_end(&mut self) {
        self.apc_active = false;
    }
    fn dcs_hook(
        &mut self,
        _params: &[u16],
        _subparams: u32,
        _intermediates: &[u8],
        _ignore: bool,
        _final_byte: char,
    ) {
        self.dcs_active = true;
        self.dcs.push(Vec::new());
    }
    fn dcs_put(&mut self, byte: u8) {
        if self.dcs_active {
            self.dcs.last_mut().unwrap().push(byte);
        }
    }
    fn dcs_unhook(&mut self) {
        self.dcs_active = false;
    }
}

#[test]
fn test_print() {
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    let _ = parse(&state, b"Hello", &mut handler);
    assert_eq!(handler.printed, vec!['H', 'e', 'l', 'l', 'o']);
}

#[test]
fn test_csi() {
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    let _ = parse(&state, b"\x1b[1;2m", &mut handler);
    assert_eq!(handler.csi.len(), 1);
    assert_eq!(handler.csi[0], (vec![1, 2], vec![], 'm'));
}

#[test]
fn test_osc() {
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    let _ = parse(&state, b"\x1b]0;title\x07", &mut handler);
    assert_eq!(handler.osc.len(), 1);
    assert_eq!(handler.osc[0], b"0;title".to_vec());
}

#[test]
fn test_esc() {
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    let _ = parse(&state, b"\x1b(B", &mut handler);
    assert_eq!(handler.esc.len(), 1);
    assert_eq!(handler.esc[0], (vec![b'('], 'B'));
}

#[test]
fn test_apc() {
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    let _ = parse(&state, b"\x1b_payload\x1b\\", &mut handler);
    assert_eq!(handler.apc.len(), 1);
    assert_eq!(handler.apc[0], b"payload".to_vec());
}

#[test]
fn test_control_chars() {
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    let _ = parse(&state, b"\r\n", &mut handler);
    assert_eq!(handler.executed, vec![0x0d, 0x0a]);
}

#[test]
fn test_utf8_followed_by_csi() {
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    // "سلام \x1b[31m"
    let _ = parse(&state, "سلام \x1b[31m".as_bytes(), &mut handler);
    // Should print "سلام " (s, l, a, m, space)
    assert_eq!(handler.printed, vec!['س', 'ل', 'ا', 'م', ' ']);
    // Should dispatch the CSI sequence [31] 'm'
    assert_eq!(handler.csi.len(), 1);
    assert_eq!(handler.csi[0], (vec![31], vec![], 'm'));
}
