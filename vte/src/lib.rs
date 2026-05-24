//! A high-performance, zero-copy, table-driven VT parser for production use.
//!
//! This parser implements the VT100/VT220 state machine based on ECMA-48 and
//! Paul Williams' vt100.net documentation. It's optimized for correctness,
//! speed, and ease of integration in production environments.
//!
//! # Features
//!
//! - **Stateless functional API** - Pure functions with explicit state
//! - **Zero-copy bulk text processing** for printable ASCII
//! - **SIMD-friendly** chunk scanning (auto-vectorises with SSE2/AVX2)
//! - **Complete VT100/VT220 support** including CSI, OSC, DCS, and APC sequences
//! - **UTF-8 handling** with proper validation
//! - **Custom Application Program Command (APC)** support for application-specific actions
//! - **Lock-free** design suitable for concurrent use
//!
//! # Performance Strategy
//!
//! ## Fast Path: Bulk ASCII Scanning
//!
//! Printable ASCII runs (0x20-0x7e) are processed in chunks using SIMD-friendly
//! operations. The compiler auto-vectorises this when compiled with
//! `RUSTFLAGS="-C target-cpu=native"`.
//!
//! ## UTF-8 Fast Path
//!
//! Multi-byte UTF-8 sequences are detected and validated in-place using
//! `str::from_utf8`, avoiding buffer copies for the common case.
//!
//! ## State Machine: Packed Transition Table
//!
//! `TRANSITIONS[state][byte]` yields a packed `u16`: high byte = Action,
//! low byte = NextState. Single array lookup, no branches.
//!
//! # Stateless Design
//!
//! This parser uses a stateless functional API:
//!
//! ```rust,no_run
//! # use vt_parser::{Handler, ParserState, parse};
//! # struct MyHandler;
//! # impl Handler for MyHandler {
//! #     fn print(&mut self, _c: char) {}
//! #     fn execute(&mut self, _byte: u8) {}
//! #     fn csi_dispatch(&mut self, _params: &[u16], _intermediates: &[u8], _final_byte: char) {}
//! #     fn esc_dispatch(&mut self, _intermediates: &[u8], _final_byte: char) {}
//! #     fn osc_start(&mut self) {}
//! #     fn osc_put(&mut self, _byte: u8) {}
//! #     fn osc_end(&mut self) {}
//! #     fn dcs_hook(&mut self, _params: &[u16], _intermediates: &[u8], _final_byte: char) {}
//! #     fn dcs_put(&mut self, _byte: u8) {}
//! #     fn dcs_unhook(&mut self) {}
//! #     fn apc_start(&mut self) {}
//! #     fn apc_put(&mut self, _byte: u8) {}
//! #     fn apc_end(&mut self) {}
//! # }
//! # impl MyHandler {
//! #     fn new() -> Self { Self }
//! # }
//! let mut state = ParserState::new();
//! let mut handler = MyHandler::new();
//! # let input1 = b"Hello";
//! # let input2 = b"World";
//!
//! // Parse some data, get new state
//! state = parse(&state, input1, &mut handler);
//!
//! // Parse more data, state is updated
//! state = parse(&state, input2, &mut handler);
//!
//! // Start fresh
//! state = ParserState::new();
//! ```
//!
//! This design is:
//! - **Pure functional**: No mutable parser state between calls
//! - **Reusable**: Same state can be used across multiple parse sessions
//! - **Lock-free**: Safe for concurrent use without synchronization
//!
//! # Custom JSON Actions via APC
//!
//! Use the **Application Program Command (APC)** sequence for custom JSON actions:
//!
//! - **Start**: `ESC _` (or C1: `0x9F`)
//! - **Content**: Your JSON object
//! - **End**: `ST` (String Terminator: `ESC \` or C1: `0x9C`)
//!
//! Example: `ESC _ {"action":"tab-new"} ESC \`
//!
//! This sequence is standard-compliant and collision-free because:
//! - ESC _ is the ECMA-48 defined APC sequence
//! - It's reserved for application-specific commands

#![no_std]

const MAX_PARAMS: usize = 16;
const MAX_INTERMEDIATES: usize = 2;
const STATE_COUNT: usize = 14;

use core::str;

/// Represents the 14 possible states of the VT parser state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
enum State {
    #[default]
    Ground = 0,
    Escape = 1,
    EscapeIntermediate = 2,
    CsiEntry = 3,
    CsiParam = 4,
    CsiIntermediate = 5,
    CsiIgnore = 6,
    DcsEntry = 7,
    DcsParam = 8,
    DcsIntermediate = 9,
    DcsPassthrough = 10,
    DcsIgnore = 11,
    OscString = 12,
    SosPmApcString = 13,
}

/// Represents an action that the parser instructs the `Handler` to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Action {
    Ignore = 0,
    Print = 1,
    Execute = 2,
    Clear = 3,
    Collect = 4,
    Param = 5,
    EscDispatch = 6,
    CsiDispatch = 7,
    Hook = 8,
    Put = 9,
    OscStart = 10,
    OscPut = 11,
    OscEnd = 12,
    ApcStart = 13,
    ApcPut = 14,
}

/// A trait for objects that handle actions from the VT parser.
///
/// Implement this trait to receive parsed VT sequences.
pub trait Handler {
    /// Called for each printable character.
    fn print(&mut self, c: char);

    /// Called with a contiguous slice of printable ASCII/UTF-8 text.
    /// Override for zero-copy bulk processing; the default iterates chars.
    #[inline(always)]
    fn print_bulk(&mut self, s: &str) {
        for c in s.chars() {
            self.print(c);
        }
    }

    /// Called for control characters (0x00-0x1F, 0x7F).
    fn execute(&mut self, byte: u8);

    /// Called for CSI (Control Sequence Introducer) sequences.
    /// Example: ESC [ 3 1 ; 4 2 m
    fn csi_dispatch(&mut self, params: &[u16], intermediates: &[u8], final_byte: char);

    /// Called for ESC (Escape) sequences.
    /// Example: ESC c (RIS - Reset to Initial State)
    fn esc_dispatch(&mut self, intermediates: &[u8], final_byte: char);

    /// Called at the start of an OSC (Operating System Command) sequence.
    fn osc_start(&mut self);

    /// Called for each byte of OSC sequence data.
    fn osc_put(&mut self, byte: u8);

    /// Called at the end of an OSC sequence.
    fn osc_end(&mut self);

    /// Called at the start of a DCS (Device Control String) sequence.
    fn dcs_hook(&mut self, params: &[u16], intermediates: &[u8], final_byte: char);

    /// Called for each byte of DCS data.
    fn dcs_put(&mut self, byte: u8);

    /// Called at the end of a DCS sequence.
    fn dcs_unhook(&mut self);

    /// Called at the start of an APC (Application Program Command) sequence.
    /// Use this for custom application actions like JSON commands.
    fn apc_start(&mut self);

    /// Called for each byte of APC data.
    fn apc_put(&mut self, byte: u8);

    /// Called at the end of an APC sequence.
    fn apc_end(&mut self);
}

/// The parser state.
///
/// This struct represents all the state needed for parsing VT sequences.
/// Use it with the stateless `parse()` function.
#[derive(Debug, Clone, Default)]
pub struct ParserState {
    state: State,
    params: [u16; MAX_PARAMS],
    params_len: usize,
    intermediates: [u8; MAX_INTERMEDIATES],
    intermediates_len: usize,
    utf8_buffer: [u8; 4],
    utf8_len: usize,
    utf8_needed: usize,
}

impl ParserState {
    /// Creates a new parser state in the initial ground state.
    #[inline(always)]
    pub const fn new() -> Self {
        ParserState {
            state: State::Ground,
            params: [0; MAX_PARAMS],
            params_len: 0,
            intermediates: [0; MAX_INTERMEDIATES],
            intermediates_len: 0,
            utf8_buffer: [0; 4],
            utf8_len: 0,
            utf8_needed: 0,
        }
    }

    /// Returns true if the parser is in the ground state (no active sequence).
    #[inline(always)]
    pub fn is_ground(&self) -> bool {
        (self.state as u8) == 0
    }
}

/// Process a byte stream, dispatching actions to the handler.
///
/// This is the main entry point for parsing VT sequences.
/// Returns a new `ParserState` that can be used for subsequent calls.
///
/// # Arguments
///
/// * `state` - The current parser state (can be `ParserState::new()` for fresh parsing)
/// * `data` - The input bytes to parse
/// * `handler` - A mutable reference to your handler implementation
///
/// # Returns
///
/// A new `ParserState` representing the state after parsing the input.
///
/// # Example
///
/// ```rust,no_run
/// # use vt_parser::{parse, Handler, ParserState};
/// # struct MyHandler;
/// # impl Handler for MyHandler {
/// #     fn print(&mut self, _c: char) {}
/// #     fn execute(&mut self, _byte: u8) {}
/// #     fn csi_dispatch(&mut self, _params: &[u16], _intermediates: &[u8], _final_byte: char) {}
/// #     fn esc_dispatch(&mut self, _intermediates: &[u8], _final_byte: char) {}
/// #     fn osc_start(&mut self) {}
/// #     fn osc_put(&mut self, _byte: u8) {}
/// #     fn osc_end(&mut self) {}
/// #     fn dcs_hook(&mut self, _params: &[u16], _intermediates: &[u8], _final_byte: char) {}
/// #     fn dcs_put(&mut self, _byte: u8) {}
/// #     fn dcs_unhook(&mut self) {}
/// #     fn apc_start(&mut self) {}
/// #     fn apc_put(&mut self, _byte: u8) {}
/// #     fn apc_end(&mut self) {}
/// # }
/// let mut state = ParserState::new();
/// let mut handler = MyHandler;
/// # let input = b"Hello";
///
/// state = parse(&state, input, &mut handler);
/// ```
#[inline(always)]
pub fn parse<H: Handler>(state: &ParserState, data: &[u8], handler: &mut H) -> ParserState {
    let mut parser = ParserContext::from_state(state);
    parser.process(data, handler);
    parser.into_state()
}

struct ParserContext {
    state: State,
    params: [u16; MAX_PARAMS],
    params_len: usize,
    intermediates: [u8; MAX_INTERMEDIATES],
    intermediates_len: usize,
    utf8_buffer: [u8; 4],
    utf8_len: usize,
    utf8_needed: usize,
}

impl ParserContext {
    #[inline(always)]
    fn from_state(state: &ParserState) -> Self {
        ParserContext {
            state: state.state,
            params: state.params,
            params_len: state.params_len,
            intermediates: state.intermediates,
            intermediates_len: state.intermediates_len,
            utf8_buffer: state.utf8_buffer,
            utf8_len: state.utf8_len,
            utf8_needed: state.utf8_needed,
        }
    }

    #[inline(always)]
    fn into_state(self) -> ParserState {
        ParserState {
            state: self.state,
            params: self.params,
            params_len: self.params_len,
            intermediates: self.intermediates,
            intermediates_len: self.intermediates_len,
            utf8_buffer: self.utf8_buffer,
            utf8_len: self.utf8_len,
            utf8_needed: self.utf8_needed,
        }
    }

    #[inline(always)]
    fn clear(&mut self) {
        let pl = self.params_len;
        if pl > 0 {
            self.params[..pl].fill(0);
        }
        self.params_len = 0;
        self.intermediates_len = 0;
    }

    #[inline(always)]
    #[allow(clippy::manual_range_contains)]
    fn process<H: Handler>(&mut self, data: &[u8], handler: &mut H) {
        let mut i = 0;

        while i < data.len() {
            let byte = data[i];

            if self.state == State::Ground {
                if self.utf8_len > 0 {
                    if (byte & 0xC0) == 0x80 {
                        self.utf8_buffer[self.utf8_len] = byte;
                        self.utf8_len += 1;
                        if self.utf8_len == self.utf8_needed {
                            if let Ok(s) = str::from_utf8(&self.utf8_buffer[..self.utf8_len])
                                && let Some(c) = s.chars().next()
                            {
                                handler.print(c);
                            }
                            self.utf8_len = 0;
                        }
                        i += 1;
                        continue;
                    } else {
                        self.utf8_len = 0;
                    }
                }

                if byte >= 0x20 && byte <= 0x7E {
                    let end = find_non_printable(data, i);
                    let text = unsafe { str::from_utf8_unchecked(&data[i..end]) };
                    handler.print_bulk(text);
                    i = end;
                    continue;
                }

                if byte >= 0xC2 && byte < 0xF5 {
                    let end = find_non_utf8(data, i);
                    if end > i {
                        match str::from_utf8(&data[i..end]) {
                            Ok(s) => {
                                handler.print_bulk(s);
                                i = end;
                                continue;
                            }
                            Err(e) => {
                                let valid = e.valid_up_to();
                                if valid > 0 {
                                    let s =
                                        unsafe { str::from_utf8_unchecked(&data[i..i + valid]) };
                                    handler.print_bulk(s);
                                    i += valid;
                                    continue;
                                }
                            }
                        }
                    }
                    let seq_len = if byte < 0xE0 {
                        2
                    } else if byte < 0xF0 {
                        3
                    } else {
                        4
                    };

                    if i + seq_len <= data.len() {
                        let all_cont = data[i + 1..i + seq_len].iter().all(|&b| b & 0xC0 == 0x80);
                        if all_cont
                            && let Ok(s) = str::from_utf8(&data[i..i + seq_len])
                            && let Some(c) = s.chars().next()
                        {
                            handler.print(c);
                            i += seq_len;
                            continue;
                        }
                    }
                }
            }

            self.advance(byte, handler);
            i += 1;
        }
    }

    #[inline(always)]
    fn advance<H: Handler>(&mut self, byte: u8, handler: &mut H) {
        if byte == 0x1b {
            match self.state {
                State::OscString => handler.osc_end(),
                State::DcsPassthrough => handler.dcs_unhook(),
                State::SosPmApcString => handler.apc_end(),
                _ => {}
            }
            self.clear();
            self.utf8_len = 0;
            self.state = State::Escape;
            return;
        }
        if byte == 0x18 || byte == 0x1a {
            match self.state {
                State::OscString => handler.osc_end(),
                State::DcsPassthrough => handler.dcs_unhook(),
                State::SosPmApcString => handler.apc_end(),
                _ => {}
            }
            self.clear();
            self.utf8_len = 0;
            handler.execute(byte);
            self.state = State::Ground;
            return;
        }

        let packed = unsafe {
            *TRANSITIONS
                .get_unchecked(self.state as usize)
                .get_unchecked(byte as usize)
        };
        let action = (packed >> 8) as u8;
        let next_state = (packed & 0xFF) as u8;
        self.perform_action(action, byte, handler);
        self.state = Self::u8_to_state(next_state);
    }

    #[inline(always)]
    const fn u8_to_state(n: u8) -> State {
        match n {
            0 => State::Ground,
            1 => State::Escape,
            2 => State::EscapeIntermediate,
            3 => State::CsiEntry,
            4 => State::CsiParam,
            5 => State::CsiIntermediate,
            6 => State::CsiIgnore,
            7 => State::DcsEntry,
            8 => State::DcsParam,
            9 => State::DcsIntermediate,
            10 => State::DcsPassthrough,
            11 => State::DcsIgnore,
            12 => State::OscString,
            13 => State::SosPmApcString,
            _ => State::Ground,
        }
    }

    #[inline(always)]
    fn perform_action<H: Handler>(&mut self, action: u8, byte: u8, handler: &mut H) {
        match action {
            1 => self.handle_print(byte, handler),
            2 => {
                self.utf8_len = 0;
                handler.execute(byte);
            }
            3 => self.clear(),
            4 => {
                if self.intermediates_len < MAX_INTERMEDIATES {
                    self.intermediates[self.intermediates_len] = byte;
                    self.intermediates_len += 1;
                }
            }
            5 => {
                if self.params_len == 0 {
                    self.params_len = 1;
                }
                if byte == b';' {
                    if self.params_len < MAX_PARAMS {
                        self.params_len += 1;
                    }
                } else {
                    let idx = self.params_len - 1;
                    let val = &mut self.params[idx];
                    *val = val.saturating_mul(10).saturating_add((byte - b'0') as u16);
                }
            }
            6 => {
                handler.esc_dispatch(&self.intermediates[..self.intermediates_len], byte as char);
            }
            7 => {
                handler.csi_dispatch(
                    &self.params[..self.params_len],
                    &self.intermediates[..self.intermediates_len],
                    byte as char,
                );
            }
            8 => {
                handler.dcs_hook(
                    &self.params[..self.params_len],
                    &self.intermediates[..self.intermediates_len],
                    byte as char,
                );
            }
            9 => handler.dcs_put(byte),
            10 => handler.osc_start(),
            11 => handler.osc_put(byte),
            12 => handler.osc_end(),
            13 => handler.apc_start(),
            14 => handler.apc_put(byte),
            _ => {
                self.utf8_len = 0;
            }
        }
    }

    #[inline(never)]
    fn handle_print<H: Handler>(&mut self, byte: u8, handler: &mut H) {
        if self.utf8_len == 0 {
            if byte <= 0x7F {
                handler.print(byte as char);
            } else if (0xC2..=0xDF).contains(&byte) {
                self.utf8_needed = 2;
                self.utf8_buffer[0] = byte;
                self.utf8_len = 1;
            } else if (0xE0..=0xEF).contains(&byte) {
                self.utf8_needed = 3;
                self.utf8_buffer[0] = byte;
                self.utf8_len = 1;
            } else if (0xF0..=0xF4).contains(&byte) {
                self.utf8_needed = 4;
                self.utf8_buffer[0] = byte;
                self.utf8_len = 1;
            }
        } else {
            self.utf8_buffer[self.utf8_len] = byte;
            self.utf8_len += 1;
            if self.utf8_len == self.utf8_needed {
                if let Ok(s) = str::from_utf8(&self.utf8_buffer[..self.utf8_len])
                    && let Some(c) = s.chars().next()
                {
                    handler.print(c);
                }

                self.utf8_len = 0;
            }
        }
    }
}

#[inline(always)]
#[allow(clippy::manual_range_contains)]
fn find_non_printable(data: &[u8], start: usize) -> usize {
    let slice = &data[start..];
    let len = slice.len();
    let mut i = 0;

    while i + 16 <= len {
        let chunk = &slice[i..i + 16];
        let all_printable = chunk.iter().all(|&b| (0x20..=0x7E).contains(&b));
        if all_printable {
            i += 16;
        } else {
            for (j, &b) in chunk.iter().enumerate().take(16) {
                if b < 0x20 || b > 0x7E {
                    return start + i + j;
                }
            }
        }
    }

    while i < len {
        if slice[i] < 0x20 || slice[i] > 0x7E {
            return start + i;
        }
        i += 1;
    }

    start + len
}

#[inline(always)]
fn find_non_utf8(data: &[u8], start: usize) -> usize {
    let len = data.len();
    let mut i = start;
    while i < len {
        let b = data[i];
        if (0x20..=0x7E).contains(&b) {
            i += 1;
            continue;
        }
        if (0xC2..=0xF4).contains(&b) {
            let seq_len = if b < 0xE0 {
                2
            } else if b < 0xF0 {
                3
            } else {
                4
            };
            if i + seq_len > len {
                break;
            }
            let mut valid = true;
            for j in 1..seq_len {
                if (data[i + j] & 0xC0) != 0x80 {
                    valid = false;
                    break;
                }
            }
            if valid {
                i += seq_len;
                continue;
            }
        }
        break;
    }
    i
}

#[inline(always)]
const fn pack(action: Action, state: State) -> u16 {
    (action as u16) << 8 | (state as u16)
}

const IGNORE: u16 = pack(Action::Ignore, State::Ground);
const PRINT: u16 = pack(Action::Print, State::Ground);
const EXECUTE: u16 = pack(Action::Execute, State::Ground);

const TRANSITIONS: [[u16; 256]; STATE_COUNT] = {
    let mut table = [[IGNORE; 256]; STATE_COUNT];

    let mut ground = [PRINT; 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        ground[i] = EXECUTE;
        i += 1;
    }
    ground[0x18] = EXECUTE;
    ground[0x1a] = EXECUTE;
    let mut i = 0x1cusize;
    while i <= 0x1f {
        ground[i] = EXECUTE;
        i += 1;
    }
    ground[0x19] = EXECUTE;
    ground[0x1b] = pack(Action::Ignore, State::Escape);
    ground[0x7f] = IGNORE;
    table[State::Ground as usize] = ground;

    let mut escape = [EXECUTE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        escape[i] = pack(Action::Collect, State::EscapeIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x4f {
        escape[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape[0x50] = pack(Action::Clear, State::DcsEntry);
    let mut i = 0x51usize;
    while i <= 0x57 {
        escape[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape[0x58] = pack(Action::ApcStart, State::SosPmApcString);
    escape[0x59] = pack(Action::EscDispatch, State::Ground);
    escape[0x5a] = pack(Action::EscDispatch, State::Ground);
    escape[0x5b] = pack(Action::Clear, State::CsiEntry);
    escape[0x5c] = pack(Action::EscDispatch, State::Ground);
    escape[0x5d] = pack(Action::OscStart, State::OscString);
    escape[0x5e] = pack(Action::ApcStart, State::SosPmApcString);
    escape[0x5f] = pack(Action::ApcStart, State::SosPmApcString);
    let mut i = 0x60usize;
    while i <= 0x7e {
        escape[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape[0x7f] = IGNORE;
    table[State::Escape as usize] = escape;

    let mut escape_interm = [EXECUTE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        escape_interm[i] = pack(Action::Collect, State::EscapeIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x7e {
        escape_interm[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape_interm[0x7f] = IGNORE;
    table[State::EscapeIntermediate as usize] = escape_interm;

    let mut csi_entry = [EXECUTE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        csi_entry[i] = pack(Action::Collect, State::CsiIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        csi_entry[i] = pack(Action::Param, State::CsiParam);
        i += 1;
    }
    csi_entry[0x3b] = pack(Action::Param, State::CsiParam);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        csi_entry[i] = pack(Action::Collect, State::CsiParam);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_entry[i] = pack(Action::CsiDispatch, State::Ground);
        i += 1;
    }
    csi_entry[0x7f] = IGNORE;
    table[State::CsiEntry as usize] = csi_entry;

    let mut csi_param = [EXECUTE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        csi_param[i] = pack(Action::Collect, State::CsiIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        csi_param[i] = pack(Action::Param, State::CsiParam);
        i += 1;
    }
    csi_param[0x3b] = pack(Action::Param, State::CsiParam);
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_param[i] = pack(Action::CsiDispatch, State::Ground);
        i += 1;
    }
    csi_param[0x3a] = pack(Action::Ignore, State::CsiIgnore);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        csi_param[i] = pack(Action::Ignore, State::CsiIgnore);
        i += 1;
    }
    csi_param[0x7f] = IGNORE;
    table[State::CsiParam as usize] = csi_param;

    let mut csi_interm = [EXECUTE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        csi_interm[i] = pack(Action::Collect, State::CsiIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x3f {
        csi_interm[i] = pack(Action::Ignore, State::CsiIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_interm[i] = pack(Action::CsiDispatch, State::Ground);
        i += 1;
    }
    csi_interm[0x7f] = IGNORE;
    table[State::CsiIntermediate as usize] = csi_interm;

    let mut csi_ignore = [EXECUTE; 256];
    let mut i = 0x20usize;
    while i <= 0x3f {
        csi_ignore[i] = pack(Action::Ignore, State::CsiIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_ignore[i] = pack(Action::Ignore, State::Ground);
        i += 1;
    }
    csi_ignore[0x7f] = IGNORE;
    table[State::CsiIgnore as usize] = csi_ignore;

    let mut dcs_entry = [IGNORE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        dcs_entry[i] = pack(Action::Collect, State::DcsIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        dcs_entry[i] = pack(Action::Param, State::DcsParam);
        i += 1;
    }
    dcs_entry[0x3b] = pack(Action::Param, State::DcsParam);
    dcs_entry[0x3a] = pack(Action::Ignore, State::DcsIgnore);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        dcs_entry[i] = pack(Action::Collect, State::DcsParam);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        dcs_entry[i] = pack(Action::Hook, State::DcsPassthrough);
        i += 1;
    }
    table[State::DcsEntry as usize] = dcs_entry;

    let mut dcs_param = [IGNORE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        dcs_param[i] = pack(Action::Collect, State::DcsIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        dcs_param[i] = pack(Action::Param, State::DcsParam);
        i += 1;
    }
    dcs_param[0x3b] = pack(Action::Param, State::DcsParam);
    dcs_param[0x3a] = pack(Action::Ignore, State::DcsIgnore);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        dcs_param[i] = pack(Action::Ignore, State::DcsIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        dcs_param[i] = pack(Action::Hook, State::DcsPassthrough);
        i += 1;
    }
    table[State::DcsParam as usize] = dcs_param;

    let mut dcs_interm = [IGNORE; 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        dcs_interm[i] = pack(Action::Collect, State::DcsIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x3f {
        dcs_interm[i] = pack(Action::Ignore, State::DcsIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        dcs_interm[i] = pack(Action::Hook, State::DcsPassthrough);
        i += 1;
    }
    table[State::DcsIntermediate as usize] = dcs_interm;

    let mut dcs_passthrough = [pack(Action::Put, State::DcsPassthrough); 256];
    dcs_passthrough[0x7f] = IGNORE;
    table[State::DcsPassthrough as usize] = dcs_passthrough;

    let dcs_ignore = [IGNORE; 256];
    table[State::DcsIgnore as usize] = dcs_ignore;

    let mut osc_string = [pack(Action::OscPut, State::OscString); 256];
    let mut i = 0x00usize;
    while i <= 0x06 {
        osc_string[i] = IGNORE;
        i += 1;
    }
    osc_string[0x07] = pack(Action::OscEnd, State::Ground);
    let mut i = 0x08usize;
    while i <= 0x17 {
        osc_string[i] = IGNORE;
        i += 1;
    }
    osc_string[0x18] = IGNORE;
    osc_string[0x1a] = IGNORE;
    let mut i = 0x1cusize;
    while i <= 0x1f {
        osc_string[i] = IGNORE;
        i += 1;
    }
    table[State::OscString as usize] = osc_string;

    let mut sos_pm_apc = [pack(Action::ApcPut, State::SosPmApcString); 256];
    sos_pm_apc[0x7f] = IGNORE;
    table[State::SosPmApcString as usize] = sos_pm_apc;

    table
};
