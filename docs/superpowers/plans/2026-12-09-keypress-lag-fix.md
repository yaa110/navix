# Keypress Lag + Dirty-Cell Soundness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Eliminate per-keypress lag and fix dirty-cell soundness bugs.

**Architecture:** Minimal targeted fixes on hot paths: consume dirty bits correctly, deduplicate per-frame locks/allocs, reuse buffers, preserve close flag across swaps, surface silent drops.

**Tech Stack:** Rust, wgpu, RwLock/Mutex PTY model.

**Spec:** Adversarial review P0-P2 findings 2026-12-09.

## Global Constraints

- No change to public APIs or default behavior except fixing stale/missed invalidation.
- No full texture scroll optimization in this plan (scroll-by-1 stays All, but correct).
- Every fix must keep `cargo check` exit 0 and `cargo test` 66/66.

## Review Focus

- Typing 1 char must stay Partial/Clean, not All.
- Newline scroll still All but without follow-up spurious Partial.
- Ring-full paste must log, not silently pass.
- Resize/Clear/Reset must not resurrect exited panes.
- Cursor-only frames must not allocate.

---

### Task 1: DirtyTracker stale-bit fix

**Files:**
- Modify: `src/gui/render/components/term/dirty.rs`

**Interfaces:**
- Consumes: `ScrollbackBuffer::flush_dirty_range`
- Produces: `DirtyResult::All` with bits consumed.

- [x] **Step 1:** Flush viewport dirty range before returning All.
- [x] **Step 2:** `cargo check` passes.
- [x] **Step 3:** Commit.

### Task 2: Seqlock + wrap/line-type invalidation

**Files:**
- Modify: `src/term/scrollback/page.rs`

- [x] **Step 1:** `read_row` second load `Relaxed` -> `Acquire`.
- [x] **Step 2:** `set_wrapped`/`set_line_type` bump seq by 2 + `dirty.fetch_or`.
- [x] **Step 3:** `cargo check` passes.

### Task 3: Redraw hot-path dedup

**Files:**
- Modify: `src/gui/handlers/redraw.rs`

- [x] **Step 1:** Cache `active_ptys()` once, reuse for smooth-scroll + clipboard.
- [x] **Step 2:** `cargo check` passes.

### Task 4: Cursor-only alloc fix

**Files:**
- Modify: `src/gui/render/components/term/renderer.rs`

- [x] **Step 1:** Reuse `row_pool` in `rebuild_cursor_only` (both normal + floating).
- [x] **Step 2:** `cargo check` passes.

### Task 5: Pane uniform redundant write

**Files:**
- Modify: `src/gui/render/components/pane/renderer.rs`

- [x] **Step 1:** Only `update_pane(queue)` when `focused_rect` changed.
- [x] **Step 2:** `cargo check` passes.

### Task 6: PTY lifecycle + silent drops

**Files:**
- Modify: `src/term/pty/worker.rs`, `src/term/pty/handle.rs`

- [x] **Step 1:** Preserve `is_closed` across Clear/Reset/Resize swaps.
- [x] **Step 2:** Log ring-full drops in `PtyHandle::write`; log pool full in `clear`/`reset_terminal`.
- [x] **Step 3:** `cargo check` + `cargo test` 66/66.
