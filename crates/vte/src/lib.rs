//! A high-performance, zero-copy, table-driven VT parser for production use.
//!
//! This parser implements the VT100/VT220 state machine based on ECMA-48 and
//! Paul Williams' vt100.net documentation. It's optimized for correctness,
//! speed, and ease of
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
//! - **End**: `ST` (String Terminator: `ESC \`` or C1: `0x9C`)
//!
//! Example: `ESC _ {"action":"tab-new"} ESC \`
//!
//! This sequence is standard-compliant and collision-free because:
//! - ESC _ is the ECMA-48 defined APC sequence
//! - It's reserved for application-specific commands

#![no_std]

mod handler;
mod parse;
mod state;
mod transitions;
mod utils;

pub mod parser {
    mod context;
    mod state;

    pub use self::context::*;
    pub use self::state::*;
}

pub use self::handler::*;
pub use self::parse::*;
