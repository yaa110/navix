# PTY I/O and Input Hot Path

Implementation: `src/term/pty/worker.rs`, `src/term/pty/pool.rs`, `src/gui/handlers/keyboard.rs`, `src/gui/handlers/mouse.rs`, `crates/vte/src/encode/`

## Dedicated PTY Worker Pool

PTY file descriptors are owned by background worker threads (`Worker` / `Runner`) multiplexed via `kqueue` (macOS) or `epoll` (Linux):

- **Read path**: Worker drains up to 64 KiB per `read_fd` call into `EventLoop::read_buf`, feeds bytes into `navix_vte::parse`, and marks the PTY ID in `dirty_ptys`.
- **Frame-paced state publication & redraw coalescing**: Both `publish_context_state` (alt-screen diffing, cursor/title/extra-table snapshots) and `window.request_redraw()` are paced to ~120 Hz (`REDRAW_MIN_INTERVAL = 8 ms`) during flood output, avoiding redundant 96 KiB alt-screen copies and lock contention between frames while publishing and waking immediately (0 ms delay) after idle gaps.
- **Write path**: Keystrokes and paste payloads are enqueued into a lock-free queue with a 16 KB non-blocking PTY write buffer (`WRITE_BUF_SIZE`), avoiding blocking the GUI thread on full kernel pipe buffers.

## Lock-Free Input Encoding

`TermHandler::build_keyboard_encoder().pack()` packs active terminal input modes (Kitty keyboard flags, `modifyOtherKeys`, application cursor/keypad, mouse tracking mode/encoding, SGR-pixels, focus tracking, bracketed paste) into a single `AtomicU64` on `ScrollbackBuffer`.

- The GUI thread reads this single atomic on every key or mouse event without locking the PTY worker or grid.
- Key events are encoded in `crates/vte/src/encode/key.rs` (legacy xterm, `modifyOtherKeys`, and Kitty progressive enhancement).
- Mouse wheel events in mouse-tracking mode accumulate trackpad `PixelDelta` in `pty.scroll_accum` (~3 cell heights per event) and emit 1 event per discrete `LineDelta` notch so TUI applications (Helix, Neovim, tmux) scroll at natural speed.

## Synchronized Resize

Pane drags throttle `pool.resize()` in `PaneState`, and `Runner::process_request` coalesces pending resizes per `pty_id`. When applied, `grid.resize(cols, rows)` and `event_loop.resize(pty_id, cols, rows)` (`TIOCSWINSZ` / `SIGWINCH`) execute synchronously together so grid dimensions and kernel winsize never drift out of sync.
