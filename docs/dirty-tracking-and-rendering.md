# Dirty Tracking and GPU Rendering Hot Path

Implementation: `src/gui/render/components/term/dirty.rs`, `src/gui/render/components/term/renderer.rs`, `src/gui/handlers/redraw.rs`, `src/gui/render/engine.rs`

## Per-Row Column-Range Dirty Tracking

Each row in `ScrollbackBuffer` maintains an atomic packed `(col_start, col_end)` dirty span alongside a dirty bit. On each frame, `DirtyTracker::check` classifies every visible pane into one of four outcomes:

- `DirtyResult::Clean`: No cells, viewport offset, selection, or layout changed; skips text shaping and GPU vertex upload completely.
- `DirtyResult::Partial(rows)`: Only the listed `(logical_row, col_start, col_end)` spans are reshaped and drawn onto the persistent `accum_texture`. Rows that rendered shaped RTL glyph runs (whose vertical metrics can overhang the nominal cell box) are tracked separately; when such a row is changed or cleared, its damage expands to the full row plus neighboring row bands so old overhanging ink is erased and adjacent overhangs are restored. ASCII partial damage stays narrow.
- `DirtyResult::Scroll { delta, dirty_rows }`: When the viewport shifts vertically by `delta` rows with integer row height and no structural change, the renderer records a `ScrollBlit` (VRAM-to-VRAM texture copy via a scratch texture) to shift surviving rows and shapes only the newly revealed rows.
- `DirtyResult::All`: Triggered on column/row count changes, `epoch` bumps (clear/eviction/reset), alt-screen transitions, selection changes, sub-pixel scroll changes, or pane bounds changes. Rebuilds the full pane region.
- **Selection invalidation**: When terminal output rewrites rows covered by an active selection (or evicts/shrinks history), `DirtyTracker::check` automatically clears the selection so stale highlight backgrounds never linger over new content.

## Accumulation Texture and Overlay Separation

Terminal backgrounds and glyphs render into an offscreen `accum_texture`. The final swapchain pass composites:

1. `accum_texture` (cached terminal content) and clipped Kitty Graphics image quads
2. Window chrome (top or left-sidebar tab bar, pane borders, floating pane chrome)
3. Dedicated scrollbar overlay (`fs_scrollbar`) and dynamic cursor / `OSC 9;4` progress bar overlay, rebuilt independently so cursor movement, blinking, or progress animations never invalidate `accum_texture` or re-shape text.

## Frame Pacing and Latency

- `wgpu::SurfaceConfiguration::desired_maximum_frame_latency` is set to `1` to avoid multi-frame swapchain queuing.
- The event loop uses `ControlFlow::WaitUntil` driven by a single `next_redraw_at` deadline (cursor blink, smooth wheel scroll, selection drag auto-scroll) rather than spawning timer threads or spinning at 60 Hz when idle.
- Window cursor icon updates are deduplicated through `Engine::set_cursor_icon` to avoid redundant OS cursor IPC on pointer movement.
