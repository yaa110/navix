# Terminal BiDi Core Semantics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make terminal BiDi display and interaction consistent via a shared per-row `BidiMap`, row-level shaping, and conformance tests.

**Architecture:** Keep logical cells in scrollback. Compute one `BidiMap` per physical row using existing `unicode-bidi`. Use it for shaper glyph placement, cursor rendering, selection, and mouse conversion. Shape each row as rich text so Arabic/Persian joining survives style boundaries, with per-span fallback. Add tests for UAX#9 cases and round trips.

**Tech Stack:** Rust, cosmic-text, unicode-bidi, wgpu (unchanged), existing scrollback/grid.

**Spec:** `docs/superpowers/specs/2026-11-08-terminal-bidi-core-design.md`

## Global Constraints

- No new external crates.
- Keep `cosmic-text` for shaping/layout/metrics.
- Preserve VTE/PTY/grid public behavior except correctness fixes.
- `cargo test --workspace` must remain green.

## Review Focus

- Mixed LTR/RTL with numbers and punctuation must follow UAX#9, not naive span reversal.
- Arabic/Persian joining must not break at style boundaries.
- Cursor position must round-trip through logical↔visual conversion.
- Mouse click/drag endpoints must map to the same logical cells used for selection.
- Wide-character rows must not cause out-of-range visual indices.

---

### Task 1: Stabilize `BidiMap` conversion API and tests

**Files:**
- Modify: `src/term/bidi.rs`
- Test: `src/term/bidi.rs` (module tests)

**Interfaces:**
- Produces: `BidiMap::visual_to_logical_col`, `BidiMap::logical_to_visual_col`, `map_row`, `visual_to_logical`, `logical_to_visual`.
- Consumes: `Cell`, `scrollback::is_rtl_char`, `scrollback::char_col_width`.

- [ ] **Step 1: Add failing tests for mixed BiDi and wide chars**

Add tests asserting:
- LTR row identity.
- Pure RTL row maps visual 0 to last logical.
- Mixed `"abc 123 سلام"` has valid in-range mappings and round trips.
- Wide-char row does not panic and indices stay in range.

- [ ] **Step 2: Run tests to verify failures**

Run: `cargo test --package zepix bidi::tests -q`
Expected: at least one new test fails or is missing.

- [ ] **Step 3: Fix `map_row` edge cases**

Adjust wide-char handling and inverse-map construction so every logical col has a visual col and every visual col is in range. Keep identity for rows without RTL.

- [ ] **Step 4: Run tests**

Run: `cargo test --package zepix bidi::tests -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/term/bidi.rs
git commit -m "fix: stabilize BidiMap conversion and wide-char handling"
```

---

### Task 2: Add a small `BidiMap` cache

**Files:**
- Modify: `src/term/bidi.rs`
- Create: `src/term/bidi_cache.rs` (optional; only if needed)
- Modify: `src/lib.rs` or module exports if new module

**Interfaces:**
- Produces: `bidi::cached_map_row(cells) -> BidiMap` or `BidiMap` cache helper.
- Consumes: `BidiMap`, row content.

- [ ] **Step 1: Write failing test for cache reuse**

Test that repeated calls for identical rows return equal maps and do not panic.

- [ ] **Step 2: Implement minimal cache**

Use a small bounded LRU or function-level memoization by content hash. Keep it simple; correctness first.

- [ ] **Step 3: Run tests**

Run: `cargo test --package zepix bidi -q`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add src/term/bidi.rs src/term/bidi_cache.rs
git commit -m "perf: add bounded BidiMap cache"
```

---

### Task 3: Refactor shaper to use shared `BidiMap`

**Files:**
- Modify: `src/gui/render/components/term/shaper.rs`

**Interfaces:**
- Consumes: `crate::term::bidi::map_row`, `BidiMap::visual_to_logical_col`, `logical_to_visual_col`.
- Produces: unchanged `TermShaper::shape_row` signature.

- [ ] **Step 1: Add failing shaper-focused test if feasible**

If no direct unit test exists, add a smoke test in `src/tests` or document manual verification. Prefer unit-testable helper extraction.

- [ ] **Step 2: Replace span mirroring with `BidiMap` placement**

In `shape_row`, compute `bidi_map = bidi::map_row(cells)` once per row. For each shaped glyph, map its logical cell to visual col via `bidi_map.logical_to_visual_col(logical_col)` instead of span-local mirroring. Keep background/decoration logic aligned with the same map.

- [ ] **Step 3: Keep fallback**

If `map_row` or placement fails, fall back to current span behavior and log at debug.

- [ ] **Step 4: Run tests and check**

Run: `cargo test --workspace -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/gui/render/components/term/shaper.rs
git commit -m "refactor: use shared BidiMap in terminal shaper"
```

---

### Task 4: Row-level rich-text shaping

**Files:**
- Modify: `src/gui/render/components/term/shaper.rs`

**Interfaces:**
- Consumes: `cosmic_text::Buffer::set_rich_text`.
- Produces: unchanged cached glyph output.

- [ ] **Step 1: Build one `Buffer` per row using rich text spans**

Replace per-span `Buffer::new` + `set_text` with one `Buffer` and `set_rich_text` containing style spans. Preserve attrs per span.

- [ ] **Step 2: Map glyphs by `glyph.start` to logical cells**

Use byte offsets to identify owning span/cell. Use `BidiMap` for visual placement.

- [ ] **Step 3: Fallback on invalid layout**

If rich-text shaping yields NaN/infinite positions or empty runs, fall back to per-span shaping.

- [ ] **Step 4: Run tests**

Run: `cargo test --workspace -q`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/gui/render/components/term/shaper.rs
git commit -m "feat: row-level rich-text shaping for BiDi correctness"
```

---

### Task 5: Unify mouse and selection conversion

**Files:**
- Modify: `src/gui/handlers/mouse.rs`
- Modify: selection rendering if separate

**Interfaces:**
- Consumes: `crate::term::bidi::map_row`, `BidiMap`.
- Produces: no signature changes.

- [ ] **Step 1: Replace span-aware conversion with `map_row`-based conversion in mouse hit-testing**

Use `bidi::visual_to_logical` / `logical_to_visual` for click and drag.

- [ ] **Step 2: Ensure selection endpoints round trip**

Add tests or manual verification that visual click -> logical selection -> visual highlight agrees.

- [ ] **Step 3: Run tests**

Run: `cargo test --workspace -q`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add src/gui/handlers/mouse.rs
git commit -m "fix: unify mouse BiDi conversion with shared BidiMap"
```

---

### Task 6: Cursor rendering and conformance tests

**Files:**
- Modify: `src/gui/render/components/term/renderer.rs` (if needed)
- Modify: `src/term/bidi.rs` tests
- Modify: `src/tests/vte.rs` or new test file

**Interfaces:**
- Consumes: `bidi::logical_to_visual`.

- [ ] **Step 1: Verify cursor uses shared map**

Ensure renderer's `logical_to_visual` call uses `map_row`-based function (already does via `logical_to_visual`).

- [ ] **Step 2: Add conformance table tests**

Add a table of input strings and expected visual/logical mappings or expected reordered display strings. Keep expected values explicit.

- [ ] **Step 3: Run full verification**

Run: `cargo test --workspace -q && cargo check --workspace`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add src/term/bidi.rs src/tests
git commit -m "test: add BiDi conformance and round-trip coverage"
```

---

## Execution notes

- Implement tasks in order.
- If rich-text shaping proves unstable, keep fallback and file a follow-up; do not break existing tests.
- Performance optimizations are deferred to the next subproject.
