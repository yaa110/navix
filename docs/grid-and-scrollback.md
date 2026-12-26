# Grid and Scrollback Hot Path

Implementation: `src/term/scrollback/buffer.rs`, `src/term/scrollback/reflow.rs`, `src/term/grid/state.rs`, `src/term/grid.rs`, `src/term/vte/print.rs`

## Paged Storage & 16-Byte Cells

`Cell` is `#[repr(C)]` and compile-time asserted to **16 bytes** (`char` + `fg` + `bg` + `flags: u16` + `extra_index: u16`, with per-grid `extra_table` bounded to `MAX_EXTRA_TABLE = 2048`), enabling vectorized SIMD fills/copies and single-`memcmp` row equality (`cells_bytes_eq`).

`ScrollbackBuffer` stores terminal rows in fixed-size `Page` blocks (`PAGE_ROWS = 64` rows per page) managed by a `PageList` ring with a 4-page eviction recycle pool.

- **Lockless metadata reads**: `len()`, `first_row`, `clear_gen`, and `epoch()` read cached atomics updated whenever pages are appended, evicted, or cleared.
- **Per-row seqlock**: Each row inside a `Page` has an atomic sequence counter. The PTY worker (single writer) increments it to odd before writing cells and even after; the GUI thread reads row snapshots lock-free by retrying if the counter changed or was odd.
- **O(1) `row_map` rotation & `written_cols` high-water blanking**: Each `Page` maintains a logical-to-physical `row_map` (`[AtomicU8; 64]`) and per-physical-slot `written_cols` (`[AtomicU32; 64]`). Scroll regions rotate `row_map` in place with zero cell `memmove` and blank only `0..written_cols[phys]` when erasing with `Cell::BLANK`.

## Active-Page Caching & Bulk ASCII / UTF-8 Writes

- `GridState` caches `(sb_ptr, clear_gen, page_abs_start, Arc<Page>)` for the current write row so consecutive writes on the same page never acquire the `PageList` `RwLock`.
- A unified 48 KiB 2-bit-per-codepoint LUT (`char_width_class`) classifies codepoints `< 0x30000` into zero-width/extender (`0`), narrow (`1`), wide (`2`), or Regional Indicator (`3`) in O(1).
- On **both** main and alternate screens (when insert mode, underline color, and hyperlinks are inactive), `write_ascii_slice` and Mode 2027-safe `write_str_fast` write entire runs directly into row slices with one seqlock/dirty update per row, pausing only for zero-width extenders, ZWJ continuations, or Regional Indicator pairs.

## Alternate Screen

`AlternateScreen` stores cells in a flat `Box<[Cell]>` indexed through a compact `Box<[u16]>` `row_map`, with per-physical-row `written` high-water marks, lazy `line_types` rotation, and a `u128` `dirty_rows` bitmask (zero `memset` on scroll). `ScrollbackBuffer::sync_alt_rows` skips clean rows with zero locks and acquires `alt_cells.write()` at most once per frame to diff and publish dirty spans via `cells_bytes_eq`.

## Reflow on Resize

`scrollback::reflow_with_prompt` groups physical rows into logical lines via per-row `wrapped` flags, trims trailing blank screen-padding rows below the cursor, and rewraps each logical line to `new_cols` while tracking cursor and viewport positions cell-by-cell. Pure-ASCII lines use a slice-chunking fast path without per-character width lookup.
