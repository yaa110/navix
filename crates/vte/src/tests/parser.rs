use core::str;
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
fn test_osc_utf8_containing_0x9c_does_not_terminate_string() {
    // `✦` (E2 9C A6), `✓` (E2 9C 93), `✨` (E2 9C A8), `Ü` (C3 9C) all contain
    // 0x9c as a UTF-8 continuation byte; none may prematurely terminate OSC.
    let state = ParserState::new();
    let mut handler = TestHandler::default();
    let payload = "0;✦ ✓ ✨ Ü title";
    let mut input = Vec::new();
    input.extend_from_slice(b"\x1b]");
    input.extend_from_slice(payload.as_bytes());
    input.push(0x07);
    let _ = parse(&state, &input, &mut handler);
    assert!(
        handler.printed.is_empty(),
        "OSC payload leaked onto screen: {:?}",
        handler.printed
    );
    assert_eq!(handler.osc.len(), 1);
    assert_eq!(handler.osc[0], payload.as_bytes());

    // Standalone 8-bit C1 ST (0x9c) outside UTF-8 must still terminate OSC.
    let mut handler2 = TestHandler::default();
    let _ = parse(&state, b"\x9d9;4;4;65\x9c", &mut handler2);
    assert!(handler2.printed.is_empty());
    assert_eq!(handler2.osc.len(), 1);
    assert_eq!(handler2.osc[0], b"9;4;4;65");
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

#[test]
fn test_simd_find_non_printable_all_offsets() {
    use crate::utils::find_non_printable;

    let special_bytes = [0x00u8, 0x0a, 0x0d, 0x1b, 0x1f, 0x7f, 0x80, 0xc3, 0xff];
    for len in 0..=130 {
        // Pure printable ASCII (0x20..=0x7e)
        let mut buf = vec![b'A'; len];
        assert_eq!(find_non_printable(&buf, 0), len, "all-printable len={len}");
        if len > 0 {
            buf[0] = 0x20;
            buf[len - 1] = 0x7e;
            assert_eq!(
                find_non_printable(&buf, 0),
                len,
                "boundary 0x20/0x7e len={len}"
            );
        }

        // Single non-printable byte placed at each offset
        for pos in [0, 1, 15, 16, 17, 31, 32, 63, 64, 65, len.saturating_sub(1)] {
            if pos >= len {
                continue;
            }
            for &b in &special_bytes {
                let mut v = vec![b'x'; len];
                v[pos] = b;
                assert_eq!(
                    find_non_printable(&v, 0),
                    pos,
                    "len={len} pos={pos} byte=0x{b:02x}"
                );
            }
        }
    }
}

#[test]
fn test_simd_find_control_or_del_all_offsets() {
    use crate::utils::find_control_or_del;

    let stop_bytes = [0x00u8, 0x0a, 0x1b, 0x1f, 0x7f];
    for len in 0..=130 {
        // Printable ASCII + high UTF-8 bytes (>= 0x80) must NOT stop
        let buf: Vec<u8> = (0..len)
            .map(|i| {
                if i % 2 == 0 {
                    0x80 + (i as u8 % 0x7f)
                } else {
                    b'z'
                }
            })
            .collect();
        assert_eq!(find_control_or_del(&buf, 0), len, "all-pass len={len}");

        for pos in [0, 1, 15, 16, 17, 31, 32, 63, 64, 65, len.saturating_sub(1)] {
            if pos >= len {
                continue;
            }
            for &b in &stop_bytes {
                let mut v = buf.clone();
                v[pos] = b;
                assert_eq!(
                    find_control_or_del(&v, 0),
                    pos,
                    "len={len} pos={pos} byte=0x{b:02x}"
                );
            }
        }
    }
}

type CsiEvent = (Vec<u16>, u32, Vec<u8>, bool, char);

#[derive(Default, PartialEq, Debug)]
struct FullRecordHandler {
    printed: Vec<char>,
    executed: Vec<u8>,
    csi: Vec<CsiEvent>,
}

impl Handler for FullRecordHandler {
    fn print(&mut self, c: char) {
        self.printed.push(c);
    }
    fn execute(&mut self, byte: u8) {
        self.executed.push(byte);
    }
    fn csi_dispatch(
        &mut self,
        params: &[u16],
        subparams: u32,
        intermediates: &[u8],
        ignore: bool,
        final_byte: char,
    ) {
        self.csi.push((
            params.to_vec(),
            subparams,
            intermediates.to_vec(),
            ignore,
            final_byte,
        ));
    }
    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _final_byte: char) {}
    fn osc_start(&mut self) {}
    fn osc_put(&mut self, _byte: u8) {}
    fn osc_end(&mut self) {}
    fn apc_start(&mut self) {}
    fn apc_put(&mut self, _byte: u8) {}
    fn apc_end(&mut self) {}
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
}

#[test]
fn test_fast_csi_matches_byte_by_byte_state_machine() {
    let cases: &[&[u8]] = &[
        b"\x1b[m",
        b"\x1b[0m",
        b"\x1b[1;38;2;255;90;90mHello\x1b[0m\r\n",
        b"\x1b[4:3m\x1b[58:2::255:90:90mCurly\x1b[59m\x1b[24m",
        b"\x1b[?1049h\x1b[?2004l\x1b[>4;2m\x1b[=1u",
        b"\x1b[H\x1b[2J\x1b[;5H\x1b[10;H",
        b"\x1b[2 q\x1b[1$p",
        b"\x1b[99999m",
        b"\x1b[1;2;3;4;5;6;7;8;9;10;11;12;13;14;15;16;17;18m",
        b"prefix\x1b[31mred\x1b[1;4mbold\t\x08\r\n",
    ];

    for &input in cases {
        // Bulk parse (hits fast CSI + SIMD ASCII)
        let mut bulk_handler = FullRecordHandler::default();
        let state = ParserState::new();
        let _ = parse(&state, input, &mut bulk_handler);

        // Byte-by-byte streaming (forces full VT state machine)
        let mut byte_handler = FullRecordHandler::default();
        let mut state = ParserState::new();
        for &b in input {
            state = parse(&state, &[b], &mut byte_handler);
        }

        assert_eq!(
            bulk_handler,
            byte_handler,
            "mismatch for input {:?}",
            str::from_utf8(input)
        );
    }
}

#[test]
#[ignore]
fn bench_vte_throughput() {
    extern crate std;
    use std::time::Instant;

    struct CountingHandler {
        bytes: usize,
        csis: usize,
        execs: usize,
    }
    impl Handler for CountingHandler {
        #[inline(always)]
        fn print(&mut self, _c: char) {
            self.bytes += 1;
        }
        #[inline(always)]
        fn print_ascii_bulk(&mut self, slice: &[u8]) {
            self.bytes += slice.len();
        }
        #[inline(always)]
        fn execute(&mut self, _byte: u8) {
            self.execs += 1;
        }
        #[inline(always)]
        fn csi_dispatch(
            &mut self,
            _params: &[u16],
            _subparams: u32,
            _intermediates: &[u8],
            _ignore: bool,
            _final_byte: char,
        ) {
            self.csis += 1;
        }
        fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _final_byte: char) {}
        fn osc_start(&mut self) {}
        fn osc_put(&mut self, _byte: u8) {}
        fn osc_end(&mut self) {}
        fn apc_start(&mut self) {}
        fn apc_put(&mut self, _byte: u8) {}
        fn apc_end(&mut self) {}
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
    }

    // 1. Pure printable ASCII (100 MB)
    let line =
        b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!@#$%^&*()_+-=[]{}\r\n";
    let mut ascii_buf = Vec::with_capacity(100 * 1024 * 1024);
    while ascii_buf.len() < 100 * 1024 * 1024 {
        ascii_buf.extend_from_slice(line);
    }

    let mut h = CountingHandler {
        bytes: 0,
        csis: 0,
        execs: 0,
    };
    let mut state = ParserState::new();
    let t0 = Instant::now();
    for chunk in ascii_buf.chunks(65536) {
        state = parse(&state, chunk, &mut h);
    }
    let dt = t0.elapsed().as_secs_f64();
    let gbps = (ascii_buf.len() as f64 / (1024.0 * 1024.0 * 1024.0)) / dt;
    std::println!(
        "ASCII+CRLF: {:.2} GB/s ({:.1} ms, bytes={}, execs={})",
        gbps,
        dt * 1000.0,
        h.bytes,
        h.execs
    );

    // 2. SGR-heavy TrueColor output (100 MB)
    let sgr_line = b"\x1b[38;2;255;128;64m\x1b[48;2;20;24;32mHello colored world!\x1b[0m \x1b[1;32mOK\x1b[0m\r\n";
    let mut sgr_buf = Vec::with_capacity(100 * 1024 * 1024);
    while sgr_buf.len() < 100 * 1024 * 1024 {
        sgr_buf.extend_from_slice(sgr_line);
    }

    let mut h2 = CountingHandler {
        bytes: 0,
        csis: 0,
        execs: 0,
    };
    let mut state2 = ParserState::new();
    let t1 = Instant::now();
    for chunk in sgr_buf.chunks(65536) {
        state2 = parse(&state2, chunk, &mut h2);
    }
    let dt2 = t1.elapsed().as_secs_f64();
    let gbps2 = (sgr_buf.len() as f64 / (1024.0 * 1024.0 * 1024.0)) / dt2;
    std::println!(
        "SGR-heavy:  {:.2} GB/s ({:.1} ms, bytes={}, csis={})",
        gbps2,
        dt2 * 1000.0,
        h2.bytes,
        h2.csis
    );

    // 3. UTF-8 heavy (100 MB)
    let utf8_line = "日本語テスト 中文测试 🚀✨🧪🛡️\r\n".as_bytes();
    let mut utf8_buf = Vec::with_capacity(100 * 1024 * 1024);
    while utf8_buf.len() < 100 * 1024 * 1024 {
        utf8_buf.extend_from_slice(utf8_line);
    }

    let mut h3 = CountingHandler {
        bytes: 0,
        csis: 0,
        execs: 0,
    };
    let mut state3 = ParserState::new();
    let t2 = Instant::now();
    for chunk in utf8_buf.chunks(65536) {
        state3 = parse(&state3, chunk, &mut h3);
    }
    let dt3 = t2.elapsed().as_secs_f64();
    let gbps3 = (utf8_buf.len() as f64 / (1024.0 * 1024.0 * 1024.0)) / dt3;
    std::println!(
        "UTF-8:      {:.2} GB/s ({:.1} ms, chars={})",
        gbps3,
        dt3 * 1000.0,
        h3.bytes
    );
}
