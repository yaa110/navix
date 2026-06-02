# Zepix VT parser

A high-performance, zero-copy VT parser based on Paul Williams' state machine. It implements the VT100/VT220 state machine and is optimized for correctness and speed.

## Features

- **Stateless API**: Pure functions with explicit state tracking.
- **Fast Path**: Bulk ASCII scanning (0x20-0x7e) for performance.
- **UTF-8**: Proper validation and handling of multi-byte sequences.
- **Custom APC**: Support for Application Program Command sequences for custom actions.

## Getting Started

Implement the `Handler` trait and use the `parse` function:

```rust
use zepix_vte::{Handler, ParserState, parse, PtyId};

struct MyHandler;

impl Handler for MyHandler {
    fn print(&mut self, c: char) {
        println!("Print: {}", c);
    }
    // ... implement other methods
}

let mut state = ParserState::new();
let mut handler = MyHandler;
let input = b"\x1b[31mHello\x1b[0m";

state = parse(&state, input, &mut handler);
```
