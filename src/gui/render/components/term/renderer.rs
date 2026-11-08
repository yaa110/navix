use std::time::Instant;

use rustc_hash::FxHashMap;
use wgpu::{
    Color, Device, Extent3d, LoadOp, Queue, Texture, TextureDimension, TextureFormat,
    TextureUsages, TextureView, TextureViewDescriptor, wgt::TextureDescriptor,
};
use zepix_bsp_tree::NodeId;

use crate::{
    gui::{
        Context,
        render::{
            EventListener,
            components::term::{
                BgVertex, CompositeVertex, DirtyResult, DirtyTracker, GlyphVertex, TermPipeline,
                TermShaper,
            },
        },
        text::Atlas,
        widgets::PaneState,
    },
    term::scrollback::{Cell, CellExtra},
};

/// Half-period of the cursor blink cycle (ms). The cursor is visible for this
/// duration, then invisible for the same duration.
pub const BLINK_HALF_PERIOD_MS: u128 = 600;

pub struct TermRenderer {
    pub pipeline: TermPipeline,
    pub accum_texture: Texture,
    pub accum_view: TextureView,
    pub accum_load_op: LoadOp<Color>,
    pub bg_count: usize,
    pub glyph_count: usize,
    pub composite_count: usize,
    pub cursor_count: usize,
    atlas: Atlas,
    shaper: TermShaper,
    vertices: Vertices,
    dirty_trackers: FxHashMap<NodeId, DirtyTracker>,
    /// Reusable row buffers returned from the previous frame's snapshot.
    /// Avoids per-frame Vec allocation for each visible terminal row.
    row_pool: Vec<Vec<Cell>>,
    /// True when at least one pane's content is dirty. Set during render(), used by redraw
    /// handler.
    pub is_dirty: bool,
    /// Tracks whether at least one visible cursor has blink enabled.
    /// When true the redraw handler must schedule another redraw after the
    /// blink half-period even if no terminal content changed.
    pub has_blinking_cursor: bool,
    /// Reference point for the blink phase. The cursor is visible when
    /// `blink_epoch.elapsed().as_millis() % (2 * HALF) < HALF`.
    blink_epoch: Instant,
    /// Blink phase tick at last render; used to force redraw on phase changes.
    last_blink_tick: u128,
    /// Tracks whether the floating pane PTY was rendered in the previous frame.
    /// When this transitions (None ↔ Some) or the floating-pane PTY changes,
    /// we must force a full rebuild — otherwise the accum texture and
    /// composite vertices still hold the previous frame's floating pane
    /// content, causing the text to linger after close.
    prev_had_floating: bool,
    /// Tracks the floating pane body rect of the previous frame so we can
    /// also detect move/resize and force a rebuild.
    prev_floating_rect: (f32, f32, f32, f32),
}

struct Vertices {
    bg: Vec<BgVertex>,
    glyph: Vec<GlyphVertex>,
    composite: Vec<CompositeVertex>,
    cursor: Vec<BgVertex>,
}

impl Vertices {
    fn new() -> Self {
        Self {
            bg: Vec::with_capacity(8192),
            glyph: Vec::with_capacity(16384),
            composite: Vec::with_capacity(16),
            cursor: Vec::with_capacity(4),
        }
    }

    fn clear(&mut self) {
        self.bg.clear();
        self.glyph.clear();
        self.composite.clear();
        self.cursor.clear();
    }
}

impl TermRenderer {
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        let atlas = Atlas::new(device, 8192);

        let accum_texture = device.create_texture(&TextureDescriptor {
            label: Some("term.accum.texture"),
            size: Extent3d {
                width: ctx.screen.width,
                height: ctx.screen.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[format],
        });
        let accum_view = accum_texture.create_view(&TextureViewDescriptor::default());

        Self {
            pipeline: TermPipeline::new(ctx, device, &accum_view, format, &atlas),
            shaper: TermShaper::default(),
            accum_load_op: LoadOp::Clear(Color::TRANSPARENT),
            vertices: Vertices::new(),
            bg_count: 0,
            glyph_count: 0,
            composite_count: 0,
            cursor_count: 0,
            accum_texture,
            accum_view,
            atlas,
            dirty_trackers: FxHashMap::default(),
            row_pool: Vec::new(),
            is_dirty: true,
            has_blinking_cursor: false,
            blink_epoch: Instant::now(),
            last_blink_tick: 0,
            prev_had_floating: false,
            prev_floating_rect: (0.0, 0.0, 0.0, 0.0),
        }
    }

    // floating_pty: optional (pty, body_x, body_y, body_w, body_h) for the floating pane.
    pub fn render(
        &mut self,
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        pane_state: &PaneState,
        floating_pty: Option<(&crate::term::pty::PtyHandle, f32, f32, f32, f32)>,
    ) {
        let scale_factor = ctx.screen.scale_factor;
        let padding = ctx.config.pane.padding * scale_factor;
        let glyph_wh = (
            ctx.glyph_size.0 * scale_factor,
            ctx.glyph_size.1 * scale_factor,
        );
        let accum_w = ctx.screen.width as f32;
        let accum_h = ctx.screen.height as f32;

        // Check if anything is dirty. If every pane is clean, skip vertex building
        // and GPU uploads entirely — the accum texture still has the last rendered content.
        let mut any_dirty = false;
        let mut pane_dirty: FxHashMap<u64, DirtyResult> = FxHashMap::default();
        for (node_id, stack) in &pane_state.stacks {
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };

            let sb = pty.scrollback.read().unwrap();
            let visible_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
            let total = sb.len();
            let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let viewport_end = viewport_start + visible_rows;

            let tracker = self.dirty_trackers.entry(*node_id).or_default();
            let dirty = tracker.check(&sb, viewport_start, viewport_end);
            if !matches!(dirty, DirtyResult::Clean) {
                any_dirty = true;
            }
            pane_dirty.insert(*node_id, dirty);
        }

        // Also check the floating pane PTY for dirtiness.
        let fp_present = floating_pty.is_some();
        let fp_rect = floating_pty
            .map(|(_, x, y, w, h)| (x, y, w, h))
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        if let Some((fp_pty, _, _, _, _)) = &floating_pty {
            let sb = fp_pty.scrollback.read().unwrap();
            let visible_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
            let total = sb.len();
            let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let viewport_end = viewport_start + visible_rows;
            // Use a stable NodeId (sentinel u64::MAX) for the floating pane's dirty tracker.
            let fp_node_id: NodeId = u64::MAX;
            let tracker = self.dirty_trackers.entry(fp_node_id).or_default();
            let dirty = tracker.check(&sb, viewport_start, viewport_end);
            if !matches!(dirty, DirtyResult::Clean) {
                any_dirty = true;
            }
            pane_dirty.insert(fp_node_id, dirty);
        }

        // Force a full rebuild when the floating pane visibility/rect changes.
        // Otherwise the accum texture still holds the previous frame's floating
        // pane content and the composite vertex from last frame keeps blitting
        // it to the screen, causing text to linger after close (or to render
        // in stale positions after a move/resize).
        let floating_changed = fp_present != self.prev_had_floating || fp_rect != self.prev_floating_rect;
        if floating_changed {
            any_dirty = true;
            // Also invalidate the floating-pane dirty tracker so it does a
            // full redraw next time the pane is opened (rather than thinking
            // the buffer is clean because nothing has changed since hide).
            self.dirty_trackers.remove(&(u64::MAX as NodeId));
            // And invalidate the regular-pane trackers so the pane area
            // previously covered by the floating pane gets fully repainted
            // (otherwise its dirty tracker may report "clean" and leave the
            // accum in its previous state).
            for tracker in self.dirty_trackers.values_mut() {
                *tracker = DirtyTracker::default();
            }
        }
        self.prev_had_floating = fp_present;
        self.prev_floating_rect = fp_rect;

        // Reset blink tracker — will be re-set if a blinking cursor is visible.
        self.has_blinking_cursor = false;

        // Detect blinking cursors on clean path so idle terminals animate and
        // the redraw scheduler keeps ticking (adversarial review fix).
        let blink_tick = self.blink_epoch.elapsed().as_millis() / BLINK_HALF_PERIOD_MS;
        if !any_dirty && self.bg_count > 0 {
            let mut any_blinking = false;
            if let Some((fp_pty, _, _, _, _)) = &floating_pty {
                let c = fp_pty.cursor_state();
                if c.visible {
                    let blink = match c.shape {
                        0 => ctx.config.terminal.cursor.blink,
                        1 | 3 => (c.shape & 1) == 1,
                        _ => (c.shape & 1) == 1,
                    };
                    any_blinking |= blink;
                }
            }
            for stack in pane_state.stacks.values() {
                if any_blinking { break; }
                let Some(pane) = stack.panes.get(stack.active) else { continue };
                let Some(pty) = pane.pty.as_ref() else { continue };
                let c = pty.cursor_state();
                if c.visible {
                    let blink = match c.shape {
                        0 => ctx.config.terminal.cursor.blink,
                        1 | 3 => (c.shape & 1) == 1,
                        _ => (c.shape & 1) == 1,
                    };
                    any_blinking |= blink;
                }
            }
            if any_blinking {
                self.has_blinking_cursor = true;
                if blink_tick == self.last_blink_tick {
                    self.accum_load_op = LoadOp::Load;
                    self.is_dirty = false;
                    self.bg_count = 0;
                    self.glyph_count = 0;
                    self.cursor_count = 0;
                    return;
                }
                // phase changed; fall through to rebuild cursor
            } else {
                self.accum_load_op = LoadOp::Load;
                self.is_dirty = false;
                self.bg_count = 0;
                self.glyph_count = 0;
                self.cursor_count = 0;
                return;
            }
        }
        self.last_blink_tick = blink_tick;

        self.vertices.clear();
        let has_all_dirty = floating_changed
            || pane_dirty.values().any(|d| matches!(d, DirtyResult::All));
        self.accum_load_op = if has_all_dirty {
            LoadOp::Clear(Color::TRANSPARENT)
        } else {
            LoadOp::Load
        };
        self.is_dirty = true;

        for (node_id, stack) in &pane_state.stacks {
            let dirty = pane_dirty.get(node_id).cloned().unwrap_or(DirtyResult::All);
            if matches!(dirty, DirtyResult::Clean) {
                continue;
            }
            let dirty_rows: Option<Vec<usize>> = match &dirty {
                DirtyResult::Partial(rows) => Some(rows.clone()),
                _ => None,
            };
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };

            let inner_x = stack.bounds.x * scale_factor + padding;
            let inner_y = stack.bounds.y * scale_factor + padding;

            let sb = pty.scrollback.read().unwrap();
            let cols = sb.cols();
            let visible_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
            let total = sb.len();
            let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let is_alt = sb.is_alt.load(std::sync::atomic::Ordering::Acquire);

            // Snapshot all visible rows into a local buffer while holding the lock.
            // Row buffers are taken from `row_pool` (reused from the previous frame)
            // to avoid per-frame allocation. Each buffer is moved into the snapshot
            // rather than cloned, eliminating the previous double-copy.
            let mut snapshot: Vec<Option<Vec<Cell>>> = Vec::with_capacity(visible_rows);
            for screen_row in 0..visible_rows {
                let logical = viewport_start + screen_row;
                // Take a buffer from the pool or allocate a fresh one.
                let mut row_buf = self
                    .row_pool
                    .pop()
                    .unwrap_or_else(|| vec![Cell::BLANK; cols]);
                // Ensure the buffer matches the current column count.
                row_buf.resize(cols, Cell::BLANK);
                if sb.read_row(logical, &mut row_buf).is_some() {
                    snapshot.push(Some(row_buf)); // Move — no clone
                } else {
                    self.row_pool.push(row_buf); // Return unused buffer to pool
                    snapshot.push(None);
                }
            }
            drop(sb); // Drop read lock immediately!

            // Snapshot the extra_table so we can resolve combining characters.
            // Cloning is intentional: the extra_table is small relative to the
            // scrollback and we need a stable snapshot for the duration of shaping.
            let extra_table: Vec<CellExtra> = pty
                .extra_table
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();

            for screen_row in 0..visible_rows {
                if let Some(ref rows) = dirty_rows {
                    let logical = viewport_start + screen_row;
                    if !rows.contains(&logical) {
                        continue;
                    }
                }
                let Some(ref sliced_cells) = snapshot[screen_row] else {
                    continue;
                };
                let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                let sel = pty.selection.get();
                let sel_ref = if sel.active { Some(&sel) } else { None };
                // Pass the logical (buffer-absolute) row so that Selection::contains,
                // which stores logical anchor/extent rows, correctly identifies selected
                // cells when the user has scrolled back into history.
                let logical_row = viewport_start + screen_row;
                let (bg, glyph) = self.shaper.shape_row(
                    ctx,
                    queue,
                    &mut self.atlas,
                    sliced_cells,
                    &extra_table,
                    (inner_x, row_y),
                    glyph_wh,
                    sel_ref,
                    logical_row,
                );
                self.vertices.bg.extend(bg);
                self.vertices.glyph.extend(glyph);
            }

            // Cursor rendering (compute visual column before returning snapshot buffers)
            let cursor = pty.cursor_state();
            let cursor_visual_col = if cursor.visible {
                let cursor_screen_row = if is_alt {
                    cursor.row
                } else if cursor.row >= viewport_start {
                    cursor.row - viewport_start
                } else {
                    visible_rows
                };
                if cursor_screen_row < visible_rows && cursor.col < cols {
                    snapshot
                        .get(cursor_screen_row)
                        .and_then(|r| r.as_ref())
                        .map(|cells| crate::term::bidi::logical_to_visual(cells, cursor.col))
                        .unwrap_or(cursor.col)
                } else {
                    cursor.col
                }
            } else {
                cursor.col
            };

            // Return snapshot row buffers to the pool for reuse next frame.
            for row in snapshot {
                if let Some(buf) = row {
                    self.row_pool.push(buf);
                }
            }
            self.row_pool.truncate(64);

            if cursor.visible {
                let cursor_screen_row = if is_alt {
                    cursor.row
                } else if cursor.row >= viewport_start {
                    cursor.row - viewport_start
                } else {
                    visible_rows // will be hidden by the check below
                };

                if cursor_screen_row < visible_rows && cursor.col < cols {
                    let cursor_x = inner_x + cursor_visual_col.min(cols.saturating_sub(1)) as f32 * glyph_wh.0;
                    let cursor_y = inner_y + cursor_screen_row as f32 * glyph_wh.1;
                    let theme = ctx.config.theme(ctx.is_dark);
                    let cursor_color: [f32; 4] = (&theme.surface.cursor.background).into();

                    let (render_shape, blink) = match cursor.shape {
                        0 => (
                            ctx.config.terminal.cursor.shape,
                            ctx.config.terminal.cursor.blink,
                        ),
                        1 | 2 => (crate::manifest::CursorShape::Block, cursor.shape & 1 == 1),
                        3 | 4 => (
                            crate::manifest::CursorShape::Underline,
                            cursor.shape & 1 == 1,
                        ),
                        _ => (crate::manifest::CursorShape::Beam, cursor.shape & 1 == 1),
                    };

                    // Blink: compute current phase.
                    // We use the blink_epoch as the reference point. The cursor
                    // is visible for BLINK_HALF_PERIOD_MS then invisible for the
                    // same duration, repeating. A new keystroke should reset the
                    // epoch so the cursor is always visible immediately after input.
                    let blink_visible = if blink {
                        self.has_blinking_cursor = true;
                        let phase_ms =
                            self.blink_epoch.elapsed().as_millis() % (2 * BLINK_HALF_PERIOD_MS);
                        phase_ms < BLINK_HALF_PERIOD_MS
                    } else {
                        true // Non-blinking cursor is always visible
                    };

                    if blink_visible {
                        match render_shape {
                            crate::manifest::CursorShape::Block => {
                                self.vertices.cursor.push(BgVertex {
                                    origin: [cursor_x, cursor_y],
                                    size: [glyph_wh.0, glyph_wh.1],
                                    color: cursor_color,
                                });
                            },
                            crate::manifest::CursorShape::Beam => {
                                let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                                    .round()
                                    .max(1.0);
                                self.vertices.cursor.push(BgVertex {
                                    origin: [cursor_x, cursor_y],
                                    size: [t, glyph_wh.1],
                                    color: cursor_color,
                                });
                            },
                            crate::manifest::CursorShape::Underline => {
                                let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                                    .round()
                                    .max(1.0);
                                self.vertices.cursor.push(BgVertex {
                                    origin: [cursor_x, cursor_y + glyph_wh.1 - t],
                                    size: [glyph_wh.0, t],
                                    color: cursor_color,
                                });
                            },
                        }
                    }
                }
            }

            let dst_x = (stack.bounds.x * scale_factor).round();
            let dst_y = (stack.bounds.y * scale_factor).round();
            let dst_w = ((stack.bounds.x + stack.bounds.w) * scale_factor).round() - dst_x;
            let dst_h = ((stack.bounds.y + stack.bounds.h) * scale_factor).round() - dst_y;

            self.vertices.composite.push(CompositeVertex {
                dst_origin: [dst_x, dst_y],
                dst_size: [dst_w, dst_h],
                src_uv_origin: [dst_x / accum_w, dst_y / accum_h],
                src_uv_size: [dst_w / accum_w, dst_h / accum_h],
            });
        }

        // Render floating pane PTY content into the accum texture.
        let fp_dirty = pane_dirty.get(&u64::MAX).cloned().unwrap_or(DirtyResult::All);
        if !matches!(fp_dirty, DirtyResult::Clean)
            && let Some((fp_pty, fp_body_x, fp_body_y, fp_body_w, fp_body_h)) = floating_pty {
            let inner_x = fp_body_x * scale_factor + padding;
            let inner_y = fp_body_y * scale_factor + padding;

            let sb = fp_pty.scrollback.read().unwrap();
            let cols = sb.cols();
            let visible_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
            let total = sb.len();
            let reader = sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize;
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let is_alt = sb.is_alt.load(std::sync::atomic::Ordering::Acquire);

            let mut fp_snapshot: Vec<Option<Vec<Cell>>> = Vec::with_capacity(visible_rows);
            for screen_row in 0..visible_rows {
                let logical = viewport_start + screen_row;
                let mut row_buf = self
                    .row_pool
                    .pop()
                    .unwrap_or_else(|| vec![Cell::BLANK; cols]);
                row_buf.resize(cols, Cell::BLANK);
                if sb.read_row(logical, &mut row_buf).is_some() {
                    fp_snapshot.push(Some(row_buf));
                } else {
                    self.row_pool.push(row_buf);
                    fp_snapshot.push(None);
                }
            }
            drop(sb);

            let fp_extra_table: Vec<CellExtra> = fp_pty
                .extra_table
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();

            let sel = fp_pty.selection.get();
            let sel_ref = if sel.active { Some(&sel) } else { None };

            for screen_row in 0..visible_rows {
                let Some(ref sliced_cells) = fp_snapshot[screen_row] else {
                    continue;
                };
                let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                // Skip rows that would render outside the floating pane body.
                if row_y + glyph_wh.1 > (fp_body_y + fp_body_h) * scale_factor {
                    break;
                }
                let logical_row = viewport_start + screen_row;
                let (bg, glyph) = self.shaper.shape_row(
                    ctx,
                    queue,
                    &mut self.atlas,
                    sliced_cells,
                    &fp_extra_table,
                    (inner_x, row_y),
                    glyph_wh,
                    sel_ref,
                    logical_row,
                );
                self.vertices.bg.extend(bg);
                self.vertices.glyph.extend(glyph);
            }

            // Cursor for floating pane (compute visual column before returning snapshot)
            let cursor = fp_pty.cursor_state();
            let cursor_visual_col = if cursor.visible {
                let cursor_screen_row = if is_alt {
                    cursor.row
                } else if cursor.row >= viewport_start {
                    cursor.row - viewport_start
                } else {
                    visible_rows
                };
                if cursor_screen_row < visible_rows && cursor.col < cols {
                    fp_snapshot
                        .get(cursor_screen_row)
                        .and_then(|r| r.as_ref())
                        .map(|cells| crate::term::bidi::logical_to_visual(cells, cursor.col))
                        .unwrap_or(cursor.col)
                } else {
                    cursor.col
                }
            } else {
                cursor.col
            };

            for row in fp_snapshot {
                if let Some(buf) = row {
                    self.row_pool.push(buf);
                }
            }
            self.row_pool.truncate(64);

            if cursor.visible {
                let cursor_screen_row = if is_alt {
                    cursor.row
                } else if cursor.row >= viewport_start {
                    cursor.row - viewport_start
                } else {
                    visible_rows
                };
                if cursor_screen_row < visible_rows && cursor.col < cols {
                    let cursor_x = inner_x + cursor_visual_col.min(cols.saturating_sub(1)) as f32 * glyph_wh.0;
                    let cursor_y = inner_y + cursor_screen_row as f32 * glyph_wh.1;
                    if cursor_y < (fp_body_y + fp_body_h) * scale_factor {
                        let theme = ctx.config.theme(ctx.is_dark);
                        let cursor_color: [f32; 4] = (&theme.surface.cursor.background).into();
                        let (render_shape, blink) = match cursor.shape {
                            0 => (
                                ctx.config.terminal.cursor.shape,
                                ctx.config.terminal.cursor.blink,
                            ),
                            1 | 2 => (crate::manifest::CursorShape::Block, cursor.shape & 1 == 1),
                            3 | 4 => (
                                crate::manifest::CursorShape::Underline,
                                cursor.shape & 1 == 1,
                            ),
                            _ => (crate::manifest::CursorShape::Beam, cursor.shape & 1 == 1),
                        };
                        let blink_visible = if blink {
                            self.has_blinking_cursor = true;
                            let phase_ms =
                                self.blink_epoch.elapsed().as_millis() % (2 * BLINK_HALF_PERIOD_MS);
                            phase_ms < BLINK_HALF_PERIOD_MS
                        } else {
                            true
                        };
                        if blink_visible {
                            match render_shape {
                                crate::manifest::CursorShape::Block => {
                                    self.vertices.cursor.push(BgVertex {
                                        origin: [cursor_x, cursor_y],
                                        size: [glyph_wh.0, glyph_wh.1],
                                        color: cursor_color,
                                    });
                                },
                                crate::manifest::CursorShape::Beam => {
                                    let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                                        .round()
                                        .max(1.0);
                                    self.vertices.cursor.push(BgVertex {
                                        origin: [cursor_x, cursor_y],
                                        size: [t, glyph_wh.1],
                                        color: cursor_color,
                                    });
                                },
                                crate::manifest::CursorShape::Underline => {
                                    let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                                        .round()
                                        .max(1.0);
                                    self.vertices.cursor.push(BgVertex {
                                        origin: [cursor_x, cursor_y + glyph_wh.1 - t],
                                        size: [glyph_wh.0, t],
                                        color: cursor_color,
                                    });
                                },
                            }
                        }
                    }
                }
            }

            // Composite the floating pane body area into the output.
            let dst_x = (fp_body_x * scale_factor).round();
            let dst_y = (fp_body_y * scale_factor).round();
            let dst_w = (fp_body_w * scale_factor).round();
            let dst_h = (fp_body_h * scale_factor).round();
            if dst_w > 0.0 && dst_h > 0.0 {
                self.vertices.composite.push(CompositeVertex {
                    dst_origin: [dst_x, dst_y],
                    dst_size: [dst_w, dst_h],
                    src_uv_origin: [dst_x / accum_w, dst_y / accum_h],
                    src_uv_size: [dst_w / accum_w, dst_h / accum_h],
                });
            }
        }

        self.bg_count = self.vertices.bg.len();
        self.glyph_count = self.vertices.glyph.len();
        self.composite_count = self.vertices.composite.len();
        self.cursor_count = self.vertices.cursor.len();

        if self.bg_count == 0
            && self.glyph_count == 0
            && self.composite_count == 0
            && self.cursor_count == 0
        {
            return;
        }

        self.pipeline.buffers.ensure_capacity(
            device,
            self.bg_count,
            self.glyph_count,
            self.composite_count,
            self.cursor_count,
        );

        if self.bg_count > 0 {
            queue.write_buffer(
                &self.pipeline.buffers.bg,
                0,
                bytemuck::cast_slice(&self.vertices.bg),
            );
        }
        if self.glyph_count > 0 {
            queue.write_buffer(
                &self.pipeline.buffers.glyph,
                0,
                bytemuck::cast_slice(&self.vertices.glyph),
            );
        }
        if self.composite_count > 0 {
            queue.write_buffer(
                &self.pipeline.buffers.composite,
                0,
                bytemuck::cast_slice(&self.vertices.composite),
            );
        }
        if self.cursor_count > 0 {
            queue.write_buffer(
                &self.pipeline.buffers.cursor,
                0,
                bytemuck::cast_slice(&self.vertices.cursor),
            );
        }
    }

    /// Remove dirty trackers for stacks that no longer exist.
    /// Called from PaneOperator when a pane split is closed.
    pub fn prune_dirty_tracker(&mut self, pane_state: &PaneState) {
        self.dirty_trackers.retain(|node_id, _| {
            *node_id == u64::MAX || pane_state.stacks.contains_key(node_id)
        });
    }

    /// Reset the blink epoch so the cursor is always fully visible immediately
    /// after user input (keystroke, click, paste). Call this whenever the user
    /// interacts with the terminal.
    pub fn reset_blink_epoch(&mut self) {
        self.blink_epoch = Instant::now();
    }

    /// Clears caches after font/glyph metric changes.
    pub fn clear_caches(&mut self) {
        self.shaper.clear();
        self.dirty_trackers.clear();
        self.is_dirty = true;
        self.row_pool.clear();
    }
}

impl EventListener for TermRenderer {
    fn on_config(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {
        self.shaper.clear();
    }

    fn on_screen(&mut self, ctx: &Context, device: &Device, queue: &Queue) {
        let format = self.accum_texture.format();
        self.accum_texture = device.create_texture(&TextureDescriptor {
            label: Some("term.accum.texture"),
            size: Extent3d {
                width: ctx.screen.width,
                height: ctx.screen.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[format],
        });
        self.accum_view = self
            .accum_texture
            .create_view(&TextureViewDescriptor::default());

        self.pipeline.composite_bind_group =
            TermPipeline::composite_bind_group(device, &self.accum_view);
        self.pipeline.bindings.update_screen(&ctx.screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
        // Screen changed (resize, scale). Invalidate all dirty trackers to force
        // a full rebuild since the accum texture was just recreated.
        self.dirty_trackers.clear();
        self.is_dirty = true;
        self.bg_count = 0;
        self.glyph_count = 0;
        self.composite_count = 0;
        self.cursor_count = 0;
        self.accum_load_op = LoadOp::Clear(Color::TRANSPARENT);
    }
}
