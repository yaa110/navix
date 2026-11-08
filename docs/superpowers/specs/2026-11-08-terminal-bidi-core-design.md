# Terminal BiDi Core Semantics — Design Spec

Date: 2026-11-08
Status: Draft for review
Scope: First subproject of the "complete Zepix terminal" effort.

## 1. Purpose

Make Zepix's terminal text pipeline correctly display and interact with bidirectional text (Arabic, Persian, Hebrew, and mixed LTR/RTL content) while preserving the existing cell-grid model, VTE/PTY architecture, and performance characteristics. This phase focuses on terminal BiDi semantics, not cosmetic UI additions.

Success means:
- RTL and mixed-direction rows render in correct visual order.
- Cursor, selection, mouse hit-testing, and mouse reporting agree on one shared visual↔logical mapping.
- Arabic/Persian shaping is not broken by style boundaries or selection boundaries.
- Wrapping/reflow and resize preserve logical cell order and recompute visual order.
- Conformance-style tests cover representative BiDi cases.

## 2. Constraints

- No new external crates for VTE, PTY, terminal core, or BiDi. Existing dependencies only (`unicode-bidi`, `cosmic-text`, `swash`, etc.).
- Keep `cosmic-text` for shaping/layout/metrics.
- Preserve the current UI and rendering architecture.
- Keep allocations out of hot render paths where practical; reuse existing dirty-tracking and shaping caches.
- Do not change public VTE/PTY interfaces except where required for correctness.

## 3. Non-goals for this phase

- Combining-mark attachment and grapheme-cluster cell spanning beyond current wide-char handling.
- Full Unicode line-breaking/wrapping algorithm changes (terminal fixed-width wrapping remains).
- Terminal mode/config hooks for explicit BiDi controls (LRE/RLE/PDF are already data; mode toggles may follow later).
- Product/UI features (About, shortcuts, search bar widget, screenshot polish) — separate subprojects.
- Performance audit beyond avoiding regressions in this phase.

## 4. Current architecture summary

Relevant components:
- `src/term/bidi.rs`: per-row UAX#9 mapping (`map_row`), span-aware helpers, visual/logical conversion.
- `src/gui/render/components/term/shaper.rs`: per-style-span shaping using `cosmic-text`; caches `CachedGlyphs`.
- `src/term/grid.rs`, `src/term/scrollback/*`: logical cell grid, cursor, reflow.
- Mouse/cursor code uses `bidi::*` conversions.
- Atlas (`src/gui/text/atlas.rs`) rasterizes glyphs via cosmic-text/swash.

Current gaps:
- Shaper uses span heuristics and per-span mirroring; it does not consume the shared `BidiMap` end-to-end.
- Style boundaries can split Arabic/Persian joining.
- Cursor/selection/mouse use different conversion paths (span-aware vs UAX#9).
- No shared cache of per-row maps; repeated computation.
- Limited conformance tests.

## 5. Design

### 5.1 Single source of truth: `BidiMap`

`BidiMap` (already defined in `src/term/bidi.rs`) becomes the only conversion API used by:
- shaper (glyph placement and logical↔visual mapping),
- cursor rendering,
- selection highlighting,
- mouse hit-testing,
- mouse reporting.

Rules:
- One `BidiMap` is built per physical row from the logical cell slice.
- `visual_to_logical_col` and `logical_to_visual_col` are the only conversion entry points.
- Span-aware helpers may remain as fast paths but must be validated against `map_row` in tests.

### 5.2 Shaping model

Replace per-span `Buffer` creation with row-level rich-text shaping:
- Build one `cosmic-text::Buffer` per physical row.
- Append each style span as a rich-text span with its `Attrs` (font family, weight, style) while preserving logical cell order.
- Shape once with `Shaping::Advanced`.
- Use `glyph.start` byte offsets to map each shaped glyph back to its logical cell/span.
- Use `BidiMap` to convert logical cell to visual column for placement.
- Keep per-glyph color/flags from the owning span.

This avoids breaking Arabic joining across style boundaries while preserving per-cell styling for backgrounds/decorations.

Fallback:
- If rich-text shaping fails or produces invalid positions, fall back to current per-span shaping for that row.
- Fallback must be logged at debug level and not panic.

### 5.3 Cursor model

- Cursor position is stored as logical `(row, col)` (unchanged).
- Rendering maps logical col to visual col using the row's `BidiMap`.
- Left/Right arrow handling increments/decrements logical col (existing terminal semantics).
- Mouse click maps visual col to logical col via `BidiMap`, then sets cursor logical col.
- Cursor blink/render uses visual position only for display.

### 5.4 Selection model

- Selection anchor and extent remain logical `(row, col)`.
- Highlighting maps each logical cell to its visual position for background drawing, or draws per logical cell with visual x from `BidiMap`.
- Copy/export remains logical order (already).
- Mouse drag converts each visual position to logical before updating selection.

### 5.5 Mouse reporting

- Report the visual column (screen coordinate) to applications, as terminals conventionally do.
- Internally, convert to logical for selection and cursor.
- No change to mouse protocol encoding.

### 5.6 Wrapping and reflow

- Cells remain in logical order in scrollback.
- `map_row` is applied per physical row at render/interaction time.
- Resize reflow continues to operate on logical cells; visual maps are recomputed after reflow.
- Wrapped lines are treated as separate physical rows for BiDi purposes (standard terminal behavior).

### 5.7 Caching

- Add a small, bounded cache for `BidiMap` keyed by row content hash (or reuse shaper cache key inputs).
- Invalidate implicitly when row content changes (hash mismatch).
- Cache may be thread-local/renderer-local; no cross-thread sharing required.
- Initial implementation may compute on demand if caching adds complexity; performance phase will optimize.

### 5.8 Testing

Add tests in `src/term/bidi.rs` and VTE/grid tests:
- Pure LTR identity.
- Pure RTL reversal.
- Mixed LTR/RTL with numbers and punctuation (UAX#9).
- Wide CJK/Arabic characters.
- Style-boundary shaping does not break joining (shaper-level test if feasible).
- Cursor logical↔visual round trips.
- Selection endpoints round trip through visual↔logical.
- Resize/reflow preserves logical order.

Conformance:
- Use a small table of expected visual strings for representative inputs.
- Avoid requiring external test data.

## 6. Implementation phases

1. Make `BidiMap` the single conversion API (remove divergent span-aware calls from cursor/mouse where possible).
2. Refactor shaper to row-level rich-text shaping with `BidiMap` placement and fallback.
3. Update cursor rendering and mouse hit-testing to use shared maps.
4. Update selection highlight to use shared maps.
5. Add caching for `BidiMap`.
6. Add tests and conformance table.

## 7. Risks

- `cosmic-text` rich-text API may not expose per-span metrics needed; fallback path mitigates.
- Performance of row-level shaping and `BidiMap` computation must be measured; cache mitigates.
- Arabic joining correctness depends on font availability; existing font loading remains.
- Wide-char mapping in UAX#9 can produce off-by-one visual slots; tests required.

## 8. Acceptance criteria

- `cargo test --workspace` passes.
- New BiDi tests pass.
- Manual/automated representative Arabic/Persian/Hebrew/mixed rows render correctly.
- No new dependencies.
- No regressions in existing VTE/grid/scroll tests.
