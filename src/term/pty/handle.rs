use std::{
    cell::{Cell, RefCell},
    io,
    os::fd::RawFd,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering},
    },
};

use libc::{EINTR, c_void, pid_t};
use navix_pty::PtyId;
use tracing::warn;

use crate::{
    collections::RingWriteHalf,
    gui::widgets::TextInput,
    term::{
        KeyboardEncoder,
        helix::HelixState,
        pty::ThreadPool,
        scrollback::{CellExtra, ScrollbackBuffer},
    },
    utils::clipboard,
};

/// Selection state for a terminal pane.
///
/// Only accessed from the GUI thread, so `Cell` is sufficient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SelectionMode {
    Char,
    Word { start_col: usize, end_col: usize },
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Selection {
    pub active: bool,
    pub anchor_row: usize,
    pub anchor_col: usize,
    pub extent_row: usize,
    pub extent_col: usize,
    pub mode: SelectionMode,
}

impl Selection {
    pub fn new() -> Self {
        Self {
            active: false,
            anchor_row: 0,
            anchor_col: 0,
            extent_row: 0,
            extent_col: 0,
            mode: SelectionMode::Char,
        }
    }

    /// Returns (start_row, start_col, end_row, end_col) with normalized ordering.
    pub fn normalized(&self) -> (usize, usize, usize, usize) {
        if self.anchor_row < self.extent_row
            || (self.anchor_row == self.extent_row && self.anchor_col <= self.extent_col)
        {
            (
                self.anchor_row,
                self.anchor_col,
                self.extent_row,
                self.extent_col,
            )
        } else {
            (
                self.extent_row,
                self.extent_col,
                self.anchor_row,
                self.anchor_col,
            )
        }
    }

    /// Returns true if the given (row, col) is within the selection.
    pub fn contains(&self, row: usize, col: usize) -> bool {
        if !self.active {
            return false;
        }
        let (sr, sc, er, ec) = self.normalized();
        if row < sr || row > er {
            return false;
        }
        if row == sr && col < sc {
            return false;
        }
        if row == er && col > ec {
            return false;
        }
        true
    }
}

/// Per-pane isolated search state (GUI thread only).
#[derive(Debug, Clone, Default)]
pub struct PaneSearchState {
    /// Text input for this pane's search query, preserved across clear so
    /// SearchNext / SearchPrevious continue working on the last search.
    pub input: TextInput,
    /// Case sensitivity toggle (false = case-insensitive by default).
    pub case_sensitive: bool,
    /// Matches `(logical_row, start_col, end_col)` in scrollback order.
    pub matches: Vec<(usize, usize, usize)>,
    /// Currently focused match index, if any.
    pub current: Option<usize>,
    /// True while the pane's active selection highlights a search match.
    pub highlight_active: bool,
}

impl Default for Selection {
    fn default() -> Self {
        Self::new()
    }
}

/// Unpacked cursor state read from the scrollback buffer.
#[derive(Debug, Clone, Copy, Default)]
pub struct CursorRenderState {
    pub row: usize,
    pub col: usize,
    pub shape: u8,
    pub visible: bool,
    /// Explicit application blink override (`CSI ?12`), if any.
    pub blink: Option<bool>,
}

impl CursorRenderState {
    #[inline]
    pub fn from_scrollback(sb: &ScrollbackBuffer) -> Self {
        let packed = sb.cursor_state.load(Ordering::Acquire);
        Self {
            row: (packed & 0xffffffff) as usize,
            col: ((packed >> 32) & 0xffff) as usize,
            shape: ((packed >> 48) & 0x7) as u8,
            visible: (packed >> 51) & 1 != 0,
            blink: ((packed >> 52) & 1 != 0).then_some((packed >> 53) & 1 != 0),
        }
    }
}

/// Process identity shared with the owning PTY worker so the GUI can check
/// whether the shell has a foreground job on demand.
#[derive(Debug)]
pub struct PtyProcessInfo {
    pub(crate) primary_fd: AtomicI32,
    pub(crate) shell_pid: AtomicU32,
}

impl Default for PtyProcessInfo {
    fn default() -> Self {
        Self {
            primary_fd: AtomicI32::new(-1),
            shell_pid: AtomicU32::new(0),
        }
    }
}

/// External thread's reference to a single pty.
///
/// Writing input via [`write`] pushes bytes to a lock-free SPSC ring
/// buffer and wakes the owning worker thread. All PTY I/O happens on the
/// worker thread exclusively.
///
/// Dropping a [`PtyHandle`] automatically closes the PTY — the child
/// process group is killed and the worker is told to release the fd.
/// This is the RAII guard that prevents PTY leaks regardless of which
/// code path drops a pane (tab close, pane close, split, etc.).
#[derive(Debug)]
pub struct PtyHandle {
    pub pty_id: PtyId,
    pub thread_index: usize,
    pub waker: RawFd,
    pub writer: RingWriteHalf,
    /// Shared scrollback buffer that the worker updates on resize.
    /// The worker holds the same `RwLock` in `PtyContext` and replaces
    /// the `Arc` inside whenever the grid is resized.  The GUI reads
    /// the latest scrollback via `scrollback.read().unwrap_or_else(|e| e.into_inner())`.
    pub scrollback: Arc<RwLock<Arc<ScrollbackBuffer>>>,
    /// Shared copy of the grid's `extra_table` (combining char / underline
    /// colour data).  The worker publishes a snapshot here after every VTE
    /// output batch so the renderer can resolve `Cell::extra_index` without
    /// touching the worker thread's data.
    pub extra_table: Arc<RwLock<Vec<CellExtra>>>,
    pub(super) pool: Arc<ThreadPool>,
    pub(super) process_info: Arc<PtyProcessInfo>,
    pub selection: Cell<Selection>,
    pub is_selecting: Cell<bool>,
    /// Per-pane isolated search state (query, matches, current index).
    /// GUI thread only.
    pub search: RefCell<PaneSearchState>,
    /// Per-pane read-only Helix scrollback mode state.
    /// GUI thread only.
    pub helix: RefCell<Option<HelixState>>,
    /// Fractional scroll accumulator (in rows, `[0.0, 1.0)`) for sub-pixel smooth scrolling.
    /// GUI thread only.
    pub scroll_accum: Cell<f32>,
    /// Target continuous scroll position (in rows from bottom) for smooth wheel animation.
    /// GUI thread only.
    pub scroll_target: Cell<Option<f32>>,
    pub(super) closed: AtomicBool,
}

impl PtyHandle {
    /// Returns true when the terminal is in alternate-screen mode or a
    /// foreground job other than the shell owns the PTY. Called only on close
    /// requests, so it stays off the hot rendering/IO paths.
    pub fn is_busy(&self) -> bool {
        let is_alt = self
            .scrollback
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_alt
            .load(Ordering::Acquire);
        if is_alt {
            return true;
        }
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        let fd = self.process_info.primary_fd.load(Ordering::Acquire);
        let shell_pid = self.process_info.shell_pid.load(Ordering::Acquire);
        if fd < 0 || shell_pid == 0 {
            return false;
        }
        let foreground_pgid = unsafe { libc::tcgetpgrp(fd) };
        is_busy_state(false, foreground_pgid, shell_pid)
    }

    /// Returns true when this pane may enter read-only Helix scrollback mode:
    /// main screen and the shell owning the foreground process group. Scrollback
    /// beyond the visible viewport is not required, so Helix mode also works in
    /// fresh tabs. Interactive shell line editors (fish/zsh) keep the prompt in
    /// non-canonical raw mode for key handling, so termios state is not used
    /// here; foreground ownership plus the main screen still keeps full-screen
    /// foreground applications from being eligible.
    pub fn helix_eligible(&self) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        {
            let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
            if sb.is_alt.load(Ordering::Acquire) {
                return false;
            }
            let visible = sb.alt_rows.load(Ordering::Acquire);
            if sb.len() == 0 || sb.cols() == 0 || visible == 0 {
                return false;
            }
        }
        let fd = self.process_info.primary_fd.load(Ordering::Acquire);
        let shell_pid = self.process_info.shell_pid.load(Ordering::Acquire);
        if fd < 0 || shell_pid == 0 {
            return false;
        }
        let foreground_pgid = unsafe { libc::tcgetpgrp(fd) };
        foreground_pgid > 0 && foreground_pgid as u32 == shell_pid
    }

    /// Returns true when the foreground process group is owned by a command
    /// other than the shell (e.g. a running program or full-screen TUI).
    pub fn helix_other_command_foreground(&self) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        let fd = self.process_info.primary_fd.load(Ordering::Acquire);
        let shell_pid = self.process_info.shell_pid.load(Ordering::Acquire);
        if fd < 0 || shell_pid == 0 {
            return false;
        }
        let foreground_pgid = unsafe { libc::tcgetpgrp(fd) };
        foreground_pgid > 0 && foreground_pgid as u32 != shell_pid
    }

    /// Writes user input (keyboard, mouse escape sequences, paste) to the PTY.
    ///
    /// Data goes into the lock-free SPSC ring buffer first; that is the part
    /// the worker actually consumes. The byte we then write to the wake pipe
    /// is purely a low-latency hint that work is pending — the worker drains
    /// rings on every loop iteration regardless. So if the wake write itself
    /// fails (`EAGAIN` because the pipe is full, transient `EINTR`, etc.) we
    /// log and move on rather than tell the caller the write failed, because
    /// dropping the keystroke would be incorrect — it's already in the ring.
    pub fn write(&self, data: &[u8]) {
        let n = self.writer.write(data);
        if n != data.len() {
            // Ring full: input bytes beyond capacity are dropped (non-blocking
            // design). Log so paste/hold-key loss is visible instead of silent.
            warn!(
                written = n,
                total = data.len(),
                "pty input ring full, dropped bytes"
            );
        }
        self.wake_worker();
    }

    /// Atomically writes a complete escape sequence (such as an SGR mouse report)
    /// into the PTY input ring, or drops the entire sequence if insufficient space
    /// remains so partial prefixes like `\x1b[<` can never leak into the child.
    pub fn write_atomic(&self, data: &[u8]) -> bool {
        if !self.writer.write_atomic(data) {
            warn!(
                total = data.len(),
                "pty input ring full, dropped atomic sequence"
            );
            return false;
        }
        self.wake_worker();
        true
    }

    fn wake_worker(&self) {
        let buf = [1u8; 1];
        loop {
            let n = unsafe { libc::write(self.waker, buf.as_ptr() as *const c_void, 1) };
            if n > 0 {
                break;
            }
            match io::Error::last_os_error().raw_os_error().unwrap_or(0) {
                EINTR => continue,
                // Pipe full / closed / other: input is already in the ring;
                // the worker will pick it up on its next iteration.
                _ => break,
            }
        }
    }

    /// Drains clipboard data written by OSC 52 from the worker thread
    /// and pushes it to the OS clipboard. Returns true if data was synced.
    pub fn drain_clipboard(&self) -> bool {
        use std::sync::atomic::Ordering;
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        if !sb.clipboard_pending.load(Ordering::Acquire) {
            return false;
        }
        let text = {
            let data = sb.clipboard_data.lock().unwrap_or_else(|e| e.into_inner());
            // Clear the flag while holding `clipboard_data` so a concurrent
            // OSC 52 write cannot be lost.
            sb.clipboard_pending.store(false, Ordering::Release);
            data.clone()
        };
        drop(sb);
        if !text.is_empty() {
            let _ = clipboard::write_text(&text);
        }
        true
    }

    pub fn keyboard_encoder(&self) -> KeyboardEncoder {
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        KeyboardEncoder::unpack(sb.keyboard_state.load(Ordering::Acquire))
    }

    pub fn scroll_max_reader(&self) -> usize {
        use std::sync::atomic::Ordering;
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let total = sb.len();
        let visible = sb.alt_rows.load(Ordering::Acquire);
        total.saturating_sub(visible)
    }

    pub fn current_scroll_pos(&self) -> f32 {
        use std::sync::atomic::Ordering;
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let reader = sb.reader.load(Ordering::Acquire).max(0) as f32;
        reader + self.scroll_accum.get().clamp(0.0, 0.9999)
    }

    /// Sets the continuous scrollback position (in rows from bottom), splitting
    /// into integer `sb.reader` and fractional `scroll_accum` in `[0.0, 1.0)`.
    /// Returns `true` if the visual position changed.
    pub fn set_scroll_pos(&self, pos: f32) -> bool {
        use std::sync::atomic::Ordering;
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let total = sb.len() as i64;
        let visible = sb.alt_rows.load(Ordering::Acquire) as i64;
        let max_reader = (total - visible).max(0);
        let clamped = pos.clamp(0.0, max_reader as f32);
        let whole = clamped.floor() as i64;
        let frac = if whole >= max_reader {
            0.0
        } else {
            (clamped - whole as f32).clamp(0.0, 0.9999)
        };
        let prev_reader = sb.reader.swap(whole, Ordering::AcqRel);
        let prev_frac = self.scroll_accum.replace(frac);
        prev_reader != whole || (prev_frac - frac).abs() > 1e-4
    }

    /// Advances smooth mouse-wheel scroll animation toward `scroll_target`.
    /// Returns `true` while the animation is still active.
    pub fn tick_smooth_scroll(&self) -> bool {
        let Some(target) = self.scroll_target.get() else {
            return false;
        };
        let current = self.current_scroll_pos();
        let diff = target - current;
        if diff.abs() < 0.02 {
            self.set_scroll_pos(target);
            self.scroll_target.set(None);
            return false;
        }
        let next = current + diff * 0.32;
        self.set_scroll_pos(next);
        true
    }

    /// Reads the latest cursor state published by the worker thread.
    pub fn cursor_state(&self) -> CursorRenderState {
        let sb = self.scrollback.read().unwrap_or_else(|e| e.into_inner());
        CursorRenderState::from_scrollback(&sb)
    }

    /// Clears the visible screen and scrollback history (emulator-side).
    pub fn clear(&self) {
        if let Err(err) = self.pool.clear(self) {
            warn!(error = %err, "pty clear dropped (queue full)");
        }
    }

    /// Performs a hard terminal reset (emulator-side).
    pub fn reset_terminal(&self) {
        if let Err(err) = self.pool.reset(self) {
            warn!(error = %err, "pty reset dropped (queue full)");
        }
    }
}

impl Drop for PtyHandle {
    fn drop(&mut self) {
        let _ = self.pool.close(self);
    }
}

fn is_busy_state(is_alt: bool, foreground_pgid: pid_t, shell_pid: u32) -> bool {
    if is_alt {
        return true;
    }
    let Ok(shell_pid) = pid_t::try_from(shell_pid) else {
        return false;
    };
    shell_pid > 0 && foreground_pgid > 0 && foreground_pgid != shell_pid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_state_detects_alt_screen_and_foreground_jobs() {
        assert!(is_busy_state(true, 100, 100));
        assert!(is_busy_state(false, 200, 100));
        assert!(!is_busy_state(false, 100, 100));
        assert!(!is_busy_state(false, -1, 100));
        assert!(!is_busy_state(false, 200, 0));
    }
}
