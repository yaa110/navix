//! A high-performance, zero-copy VT parser based on Paul Williams' state machine.
//!
//! This parser implements the VT100/VT220 state machine based on ECMA-48. It is
//! designed for production use, prioritizing correctness and performance through
//! SIMD-friendly ASCII scanning and a packed transition table.
//!
//! # Architecture
//!
//! The parser is stateless, meaning it doesn't hold internal buffers or mutable
//! state between calls. Instead, it uses a `ParserState` struct to track the
//! current state of the machine.
//!
//! - **Fast Path**: Printable ASCII sequences (0x20-0x7e) are scanned in bulk
//!   to minimize state machine transitions.
//! - **UTF-8 Support**: Multi-byte sequences are validated and handled in-place.
//! - **Transition Table**: A packed `u16` table provides O(1) transitions
//!   without branching.

#![no_std]

mod handler;
mod parse;
mod state;
mod transitions;
mod utils;

mod encode {
    pub mod key;
    pub mod kitty;
    pub mod mouse;
    pub mod types;
    pub use self::key::encode as encode_key;
    pub use self::mouse::Mode as MouseMode;
    pub use self::mouse::encode as encode_mouse;
    pub use self::types::*;
}

pub mod parser {
    mod context;
    mod state;

    pub use self::context::*;
    pub use self::state::*;
}

pub use self::encode::*;
pub use self::handler::*;
pub use self::parse::*;

#[cfg(test)]
mod tests {
    mod parser;
    mod utf8;
}
