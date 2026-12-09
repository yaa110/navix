# Grid and Scrollback Hot Path

Implementation: `src/term/scrollback/buffer.rs`, `src/term/scrollback/reflow.rs`, `src/term/grid/state.rs`, `src/term/grid.rs`, `src/term/vte/print.rs`

## Paged Storage

`ScrollbackBuffer` stores terminal rows in fixed-size `Page` blocks (`PAGE_ROWS` rows per page) managed by a `PageList` ring. Eviction drops whole oldest pages rather than shifting rows.

- **Lockless metadata reads**: `len()` and `epoch()` read cached `AtomicUsize` / `AtomicU64` fields updated whenever pages are appended, evicted, or cleared.
- **Per-row seqlock**: Each row inside a `Page` has an atomic sequence counter (`row_seq`). The PTY worker (single writer) increments `row_seq` to odd before writing cells and even after; the GUI thread reads row snapshots lock-free by retrying if `row_seq` changed or was odd.

## Active-Page Caching and Bulk ASCII Writes

- `GridState` caches `(page_logical_start, Arc<Page>)` for the current write row so consecutive writes on the same page do not acquire the `PageList` `RwLock`.
- When `Handler::print_ascii_bulk` runs on the main screen with default charset, no insert mode, no underline color, and no active hyperlink, `TerminalGrid::write_ascii_slice` writes up to `cols - col` ASCII cells into the current row in one pass:
  - One seqlock open/close per row instead of per character.
  - One atomic `dirty_cols` range update per row.
  - Wraps at the right margin by advancing rows and continuing the slice.

## Alternate Screen

`AlternateScreen` keeps a flat `Vec<Cell>` grid for full-screen TUI applications. `sync_alt_to_scrollback()` diffs each alt row against the published snapshot and only copies/marks dirty the `[first_diff, last_diff)` column span of rows that actually changed.

## Reflow on Resize

`scrollback::reflow_with_prompt` groups physical rows into logical lines via per-row `wrapped` flags, trims trailing blank screen-padding rows below the cursor, and rewraps each logical line to `new_cols` while tracking cursor and viewport positions cell-by-cell. Pure-ASCII lines use a slice-chunking fast path without per-character width lookup.
