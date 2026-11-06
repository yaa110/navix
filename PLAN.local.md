# Zepix production-readiness plan (local, do not commit)

## Goals (from user)
- Production-ready terminal emulator, competitive with Ghostty/others.
- Linux + macOS, GPU-accelerated, low latency/high performance, reasonable resource usage.
- **No 3rd-party libs for core components such as PTY** (custom `pty`/`vte` crates kept).
- Keep current UI.
- Fix issues (reported: scrolling buggy/not smooth).
- Support LTR languages and Persian/Arabic with **full terminal BiDi semantics**.
- Support shells: **bash, fish, zsh, nushell, ash** (spawning, login/interactive behavior, env/term compatibility).

## Phases

### 1. Scrolling correctness & smoothness (highest priority)
- [x] Audit mouse wheel path: `WindowEvent::MouseWheel` -> `MouseWheelHandler` -> `sb.reader`/redraw.
- [x] Fix smoothness: handle `PixelDelta` proportionally (trackpad), accumulate fractional deltas, use magnitude for `LineDelta`, tune steps, logical tab-bar pixel dx.
- [x] Added `PtyHandle.scroll_accum` for fractional buffering (GUI thread).
- [x] Alt-screen/mouse-tracking wheel handling improved (magnitude-aware steps/events, capped).
- [x] Keyboard scroll actions target `active_ptys()` (focused pane in normal mode; broadcast-aware).
- [x] Dirty tracker forces `DirtyResult::All` on viewport move; renderer rebuilds.
- [x] `cargo check` / `cargo test` / `cargo test -p zepix-pty` pass.

### 2. Stability & correctness baseline
- [x] Fixed `ScrollbackBuffer::clear_history()` (reset `first_row`) and `TerminalGrid` ED 3 / CSI `3J` handling to preserve visible screen, reset reader, keep buffer invariants.
- [x] `reset::hard` reinitializes a valid scrollback buffer after clear.
- [x] Added GUI actions: `Action::Clear` and `Action::Reset` via worker requests (`PtyRequest::Clear/Reset`, `PtyHandle::clear/reset_terminal`, `ThreadPool` methods, worker publishes cursor/keyboard/scrollback state).
- [x] Added `Action::FontSizeIncrease/Decrease/Reset` with glyph remeasurement, `PaneState::set_glyph_metrics` (PTY resize), term/text cache invalidation.
- [ ] Remaining TODO actions: `About`, `KeyboardShortcuts`, `CaptureScreenshot` (platform/GPU readback), `Search` (UI+content), `Save` semantics.
- [ ] Broader automated tests (viewport, selection, resize/reflow, RTL/BiDi, key paths).

### 3. Text shaping & BiDi (full terminal semantics target, incremental)
- [x] Mapped pipeline: custom term `shaper.rs` + `cosmic-text`/`swash`; cosmic-text used for menu/config/font metrics.
- [x] Term shaper uses layout `glyph.x` snapped to grid for visual placement (cosmic-text BiDi reordering).
- [x] RTL-predominant spans: perso-arabic font selection, per-cell background/decoration mirroring for alignment with visual glyph placement.
- [x] `is_rtl_char` covers Hebrew/Arabic/extended/presentation forms (Persian/Arabic supported).
- [ ] **Full terminal BiDi semantics NOT complete**: line/paragraph base direction, logical↔visual cursor mapping, cursor movement/editing, mouse hit-testing/selection in visual order, shaping across style boundaries, wrapping/reflow, explicit BiDi controls/modes, combining/ZWJ edge cases, conformance tests. (Large, spec-sensitive work.)

### 4. Production readiness / shells
- [x] Shell support improvements: `Ash` integration (`ShellIntegrationName::Ash`, `crates/pty` `ash_integration_script()` aliases POSIX), ash/dash/sh detection, nushell/nu detection and `ZEPIX_NUSHELL_INTEGRATION_SCRIPT` injection (nushell doesn’t auto-source POSIX `ENV`).
- [ ] Full runtime verification for bash/fish/zsh/nushell/ash (TERM, integration sourcing, login/interactive behavior, TERMINFO).
- [ ] Perf/resource audit (scroll/render rebuild cost, shaping cache, PTY throughput).

## Progress notes (2026-11-05)
- Mouse wheel: magnitude-aware + fractional accumulation + physical→row conversion; fixed “not smooth/buggy” input quantization. Floating pane PTY now targeted for wheel/mouse events/selection (`pty_under_cursor`/`cell_under_cursor`/`send_mouse_event`/`start_selection`).
- Fixed ED 3/clear_history invariant bug; added emulator Clear/Reset request path; added ED3/viewport tests (`src/tests/vte.rs`).
- Font size actions implemented (relayout + PTY resize + cache clears). Floating-pane PTY sizing/focus-targeting for keyboard actions may need follow-up.
- BiDi foundation improved for display (cosmic-text visual `glyph.x`, RTL span font/bg/decoration alignment) and best-effort RTL visual→logical mouse selection. **Full terminal BiDi semantics remain a major follow-up** (complete logical↔visual maps, cursor/editing, wrapping, style-boundary shaping, conformance). No 3rd-party core PTY libs added; existing deps only.

### 2. Stability & correctness baseline
- [ ] Run `cargo test` / workspace checks; fix obvious failures/warnings relevant to touched areas.
- [ ] Review PTY/VTE/grid hot paths for obvious latency/resource issues (allocations in render loop already partly optimized).
- [ ] Selection/copy, resize/reflow, alternate screen edge cases related to scrolling/viewport.

### 3. Text shaping & BiDi (full terminal semantics target, incremental)
- [ ] Map current text pipeline: `cosmic-text`/`swash` usage, cell model, shaper, renderer, width/grapheme handling.
- [ ] Define terminal BiDi model: per-line logical cells, paragraph direction detection (LTR base with RTL runs / config?), UAX#9 reordering for display, cursor movement in logical vs visual order, selection, mouse hit-testing, line wrapping interactions.
- [ ] Implement shaping for complex scripts (Arabic/Persian joining) and glyph fallback; ensure fonts cover Arabic/Persian or use fallback.
- [ ] Implement BiDi reordering in rendering/interaction paths; add mode/config hooks if needed; tests.
- [ ] Note dependency constraint: Unicode algorithms may require existing deps or careful minimal implementation; prefer correctness.

### 4. Production readiness
- [ ] Error handling/logging polish, config defaults, platform parity (Linux/macOS).
- [ ] Performance profiling hotspots (if reproducible) and low-hanging optimizations.
- [ ] Documentation updates for supported scripts/limitations.

## Working notes
- Started: 2026-11-05
- Do not commit this plan file.

## Adversarial review fixes (2026-11-06, subagent review)
- [x] Fixed floating pane left-press: starts selection (`MouseHandler::start_selection`) on `FloatingPaneBody` (mouse.rs).
- [x] Fixed floating pane selection drag: clears `is_selecting` on release for floating pane PTY (mouse.rs).
- [x] Fixed blinking cursor freeze on idle: renderer detects blinking cursors on clean path and forces redraw on blink phase tick; redraw scheduler keeps ticking (renderer.rs).
- [x] Fixed `prune_dirty_tracker` evicting floating-pane sentinel `u64::MAX` (renderer.rs).
- [x] Reduced wheel/alt-nav event flood caps (12/8) and reset `scroll_accum` in mouse-tracking wheel path (mouse.rs).
- [x] Centralized RTL detection (`scrollback::is_rtl_char` now covers Syriac/extended ranges); bidi.rs/mouse/shaper use centralized logic.
- [x] Improved mouse visual↔logical mapping: span-aware RTL mirroring aligned with shaper segmentation (`term::bidi::visual_to_logical_col_span_aware`). **Still best-effort**; full shared per-row visual map needed for mixed BiDi, cursor, selection rendering, and mouse reporting.
- [x] `ScrollbackBuffer::selected_text_with_extras` skips `WIDE_CONT`/NUL and appends `CellExtra` suffix chars; Copy/Save use extras (buffer.rs, action.rs).
- [x] Implemented minimal `Save` (exports scrollback to `~/Downloads/zepix-scrollback-<ts>.txt`) and minimal `Search` (clipboard text, case-insensitive row scan, jumps viewport). `CaptureScreenshot` logs unimplemented GPU readback.
- [x] Shaper cache key includes RTL family mode.

## Still not complete (honest)
- **Full terminal BiDi semantics**: shared per-row visual↔logical map across shaper/cursor/selection/highlight/mouse reporting; no selection-boundary shaping splits; shaping across style boundaries for Arabic joining; logical cursor/editing; explicit BiDi controls/modes; wrapping/reflow; combining/ZWJ/wide edge cases; conformance tests.
- **Production parity**: full search UI, screenshot/GPU readback, settings/shortcuts/about UI, scroll/render profiling, floating-pane keyboard focus/metrics parity, macOS+Linux runtime/terminfo/login-interactive shell verification, broader automated/runtime coverage.

## "All 5" implementation pass (2026-11-06)
1. **Shared row visual map (UAX#9 foundation, wired)**: `src/term/bidi.rs` `map_row` now uses `unicode-bidi` 0.3 `visual_runs`/levels for UAX#9 visual reordering (byte->char->cell mapping, wide-char slot handling). Wired to mouse visual->logical and cursor logical->visual (regular+floating). Selection/copy remain logical. *Remaining*: shaper end-to-end consumption of the same UAX#9 map for all glyph/bg/decoration placement (currently shaper uses span heuristics + cosmic-text `glyph.x`/mirror; interaction is improved).
2. **Arabic-joining-safe shaping**: shaper no longer splits spans on selection boundaries; per-cell selection bg/fg. *Remaining*: style-boundary-safe shaping/clustering for fg/bg/flags changes without breaking Arabic/Persian joining.
3. **Search UI (functional)**: `Engine.search` state; `Action::Search` toggles/find-next; keyboard capture while active (type, Backspace, Enter next, Shift+Enter prev, Esc close); row scan produces `(row,start,end)` matches; current match jumped + highlighted via PTY selection. *Remaining*: rendered on-screen search bar/highlight styling component.
4. **Screenshot/GPU readback**: surface config requests `COPY_SRC` when supported; `Action::CaptureScreenshot` schedules capture; redraw handler does `copy_texture_to_buffer` + `PollType::wait_indefinitely()` map, BGRA/RGBA swizzle, saves PPM to `~/Downloads/zepix-screenshot-<ts>.ppm` (best-effort if COPY_SRC unavailable).
5. **Shell runtime validation (best-effort)**: `cargo test -p zepix-pty -q` pass (4 tests incl. ash). System has bash/zsh/fish/dash/sh; nushell/ash binaries may be absent here but integration/detection/env code supports bash/fish/zsh/nushell/ash. *Remaining*: full interactive GUI/runtime terminfo+login validation across macOS+Linux for all 5 shells.

## Verification
- `cargo test --workspace -q` ✅ (all suites pass after UAX#9 bidi, shaper selection refactor, cursor visual mapping, search, screenshot, engine changes).
