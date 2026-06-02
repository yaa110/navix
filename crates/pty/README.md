# Zepix Pseudoterminal

Asynchronous Pseudoterminal (PTY) management for Linux and macOS. It provides a unified interface for spawning and communicating with shell processes.

## Architecture

- **Linux**: High-performance I/O via `io_uring`, with a `mio` fallback. Monitors child processes using `pidfd`.
- **macOS**: Readiness-based I/O via `mio` (kqueue).

## Getting Started

```rust
use zepix_pty::{EventLoop, EventLoopConfig, PtyHandler, PtyId, Termination};

struct MyHandler;

impl PtyHandler {
    fn output(&mut self, id: PtyId, data: &[u8]) {
        println!("Received: {:?}", data);
    }
    fn exit(&mut self, id: PtyId, termination: Termination) {
        println!("Process exited");
    }
}

let mut event_loop = EventLoop::new(EventLoopConfig::default()).unwrap();
let mut handler = MyHandler;

let pty_id = event_loop.create_pty("bash", &[], &[], true, 80, 24).unwrap();

loop {
    event_loop.poll(&mut handler).unwrap();
}
```
