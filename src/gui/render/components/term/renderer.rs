use std::{sync::Arc, time::Instant};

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
        widgets::{
            FLOATING_PANE_TOP_BAR_HEIGHT, PaneState, TERM_SCROLLBAR_MARGIN,
            TERM_SCROLLBAR_MIN_THUMB, TERM_SCROLLBAR_WIDTH,
        },
    },
    term::{
        pty::CursorRenderState,
        scrollback::{Cell, CellExtra, ScrollbackBuffer},
    },
};

/// Half-period of the cursor blink cycle (ms). The cursor is visible for this
/// duration, then invisible for the same duration.
pub const BLINK_HALF_PERIOD_MS: u128 = 600;

/// GPU texture-to-texture scroll copy performed before `term.accum.pass`.
#[derive(Clone, Copy)]
pub struct ScrollBlit {
    pub x: u32,
    pub src_y: u32,
    pub dst_y: u32,
    pub width: u32,
    pub height: u32,
}

pub struct TermRenderer {
    pub pipeline: TermPipeline,
    pub accum_texture: Texture,
    pub accum_view: TextureView,
    pub accum_load_op: LoadOp<Color>,
    /// Lazily allocated scratch texture used for VRAM-to-VRAM scroll blits
    /// (`accum -> scroll_scratch -> accum`), avoiding full-viewport CPU
    /// reshapes on scroll-by-N.
    pub scroll_scratch: Option<Texture>,
    pub scroll_blits: Vec<ScrollBlit>,
    pub bg_count: usize,
    pub glyph_count: usize,
    pub composite_count: usize,
    pub cursor_count: usize,
    /// Index where floating-pane vertices begin inside `bg`, `glyph`, and
    /// `composite` buffers so the floating pane renders *above* tiled panes
    /// and tiled pane borders.
    pub fp_bg_start: usize,
    pub fp_glyph_start: usize,
    pub fp_composite_start: usize,
    pub fp_cursor_start: usize,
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
    /// Tracks whether the floating pane PTY was rendered in the previous frame.
    /// When this transitions (None ↔ Some) or the floating-pane PTY changes,
    /// we must force a full rebuild — otherwise the accum texture and
    /// composite vertices still hold the previous frame's floating pane
    /// content, causing the text to linger after close.
    prev_had_floating: bool,
    /// Tracks the floating pane body rect of the previous frame so we can
    /// also detect move/resize and force a rebuild.
    prev_floating_rect: (f32, f32, f32, f32),
    /// Selected tab rendered last frame. Tab switches must fully repaint the
    /// accumulation texture because different tabs may reuse BSP node ids.
    last_tab: Option<u64>,
    last_pane_count: usize,
    last_zoomed: Option<u64>,
    /// Pane content padding (physical px) used by the previous frame; a change
    /// (frame doubling, zoom, config) must force a full rebuild.
    last_pane_padding: f32,
    /// True when a full/incremental accum pass was prepared but not yet drawn
    /// on the GPU. Prevents a duplicate `render()` call from discarding it.
    pending_accum_draw: bool,
    /// Set when a caller knows the accumulation texture is stale (pane closed,
    /// screen/font changed, ...).
    force_rebuild: bool,
    /// Whether printable ASCII glyphs have been pre-rasterized.
    prewarmed: bool,
}

struct PaneFrameSnapshot {
    sb: Arc<ScrollbackBuffer>,
    dirty: DirtyResult,
    visible_rows: usize,
    viewport_start: usize,
    is_alt: bool,
    subpixel_y: f32,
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
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            view_formats: &[format],
            texture_binding_view_dimension: None,
        });
        let accum_view = accum_texture.create_view(&TextureViewDescriptor::default());

        Self {
            pipeline: TermPipeline::new(ctx, device, &accum_view, format, &atlas),
            shaper: TermShaper::default(),
            accum_load_op: LoadOp::Clear(Color::TRANSPARENT),
            scroll_scratch: None,
            scroll_blits: Vec::new(),
            vertices: Vertices::new(),
            bg_count: 0,
            glyph_count: 0,
            composite_count: 0,
            cursor_count: 0,
            fp_bg_start: 0,
            fp_glyph_start: 0,
            fp_composite_start: 0,
            fp_cursor_start: 0,
            accum_texture,
            accum_view,
            atlas,
            dirty_trackers: FxHashMap::default(),
            row_pool: Vec::new(),
            is_dirty: true,
            has_blinking_cursor: false,
            blink_epoch: Instant::now(),
            prev_had_floating: false,
            prev_floating_rect: (0.0, 0.0, 0.0, 0.0),
            last_tab: None,
            last_pane_count: 0,
            last_zoomed: None,
            last_pane_padding: f32::NEG_INFINITY,
            pending_accum_draw: true,
            force_rebuild: true,
            prewarmed: false,
        }
    }

    /// Marks the accumulation texture stale so the next GPU redraw performs a
    /// full rebuild (used on tab switches, pane splits/closes/resizes, etc.).
    pub fn invalidate(&mut self) {
        self.force_rebuild = true;
    }

    /// Called by `RedrawRequestedHandler` right after `term.accum.pass` is
    /// recorded into the GPU command encoder.
    pub fn mark_accum_drawn(&mut self) {
        self.pending_accum_draw = false;
        self.scroll_blits.clear();
    }

    fn ensure_scroll_scratch(&mut self, device: &Device) {
        if self.scroll_scratch.is_some() {
            return;
        }
        let format = self.accum_texture.format();
        self.scroll_scratch = Some(device.create_texture(&TextureDescriptor {
            label: Some("term.scroll.scratch"),
            size: Extent3d {
                width: self.accum_texture.width().max(1),
                height: self.accum_texture.height().max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
            view_formats: &[format],
            texture_binding_view_dimension: None,
        }));
    }

    // floating_pty: optional (pty, body_x, body_y, body_w, body_h) for the floating pane.
    pub fn render(
        &mut self,
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        pane_state: &PaneState,
        floating_pty: Option<(&crate::term::pty::PtyHandle, f32, f32, f32, f32)>,
        tab_id: u64,
    ) {
        let scale_factor = ctx.screen.scale_factor;
        // Panes use the frame-aware padding (doubled inside titled frames);
        // the floating pane always keeps the configured padding.
        let padding = pane_state.padding() * scale_factor;
        let fp_padding = ctx.config.pane.padding * scale_factor;
        let glyph_wh = (
            (ctx.glyph_size.0 * scale_factor).round().max(1.0),
            (ctx.glyph_size.1 * scale_factor).round().max(1.0),
        );
        if !self.prewarmed {
            self.shaper
                .prewarm_ascii(ctx, queue, &mut self.atlas, glyph_wh.1);
            self.prewarmed = true;
        }
        let accum_w = ctx.screen.width as f32;
        let accum_h = ctx.screen.height as f32;

        // Check if anything is dirty. If every pane is clean, skip vertex building
        // and GPU uploads entirely — the accum texture still has the last rendered content.
        let mut full_rebuild = self.force_rebuild
            || self.pending_accum_draw
            || self.last_tab != Some(tab_id)
            || self.last_pane_count != pane_state.stacks.len()
            || self.last_zoomed != pane_state.zoomed
            || (self.last_pane_padding - padding).abs() > f32::EPSILON;
        let mut any_dirty = full_rebuild;
        self.force_rebuild = false;
        self.last_tab = Some(tab_id);
        self.last_pane_count = pane_state.stacks.len();
        self.last_zoomed = pane_state.zoomed;
        self.last_pane_padding = padding;
        let mut pane_snaps: FxHashMap<u64, PaneFrameSnapshot> = FxHashMap::default();
        for (node_id, stack) in &pane_state.stacks {
            if let Some(zoomed) = pane_state.zoomed
                && *node_id != zoomed
            {
                continue;
            }
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };

            let sb = Arc::clone(&pty.scrollback.read().unwrap_or_else(|e| e.into_inner()));
            let is_alt = sb.is_alt.load(std::sync::atomic::Ordering::Acquire);
            let visible_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
            let total = sb.len();
            let reader = if is_alt {
                0
            } else {
                sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize
            };
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let viewport_end = viewport_start + visible_rows;
            let subpixel_y = if is_alt {
                0.0
            } else {
                (pty.scroll_accum.get().clamp(0.0, 0.9999) * glyph_wh.1).round()
            };
            let inner_x = (stack.bounds.x * scale_factor + padding).round();
            let inner_y = (stack.bounds.y * scale_factor + padding).round();
            let origin = (
                inner_x,
                inner_y,
                stack.bounds.w * scale_factor,
                stack.bounds.h * scale_factor,
            );

            let tracker = self.dirty_trackers.entry(*node_id).or_default();
            let dirty = tracker.check(&sb, viewport_start, viewport_end, pty, origin);
            if !matches!(dirty, DirtyResult::Clean) {
                any_dirty = true;
            }
            pane_snaps.insert(
                *node_id,
                PaneFrameSnapshot {
                    sb,
                    dirty,
                    visible_rows,
                    viewport_start,
                    is_alt,
                    subpixel_y,
                },
            );
        }

        // Also check the floating pane PTY for dirtiness.
        let fp_present = floating_pty.is_some();
        let fp_rect = floating_pty
            .map(|(_, x, y, w, h)| (x, y, w, h))
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        if let Some((fp_pty, _, _, _, _)) = &floating_pty {
            let sb = Arc::clone(&fp_pty.scrollback.read().unwrap_or_else(|e| e.into_inner()));
            let is_alt = sb.is_alt.load(std::sync::atomic::Ordering::Acquire);
            let visible_rows = sb.alt_rows.load(std::sync::atomic::Ordering::Acquire);
            let total = sb.len();
            let reader = if is_alt {
                0
            } else {
                sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize
            };
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let viewport_end = viewport_start + visible_rows;
            // Use a stable NodeId (sentinel u64::MAX) for the floating pane's dirty tracker.
            let fp_node_id: NodeId = u64::MAX;
            let tracker = self.dirty_trackers.entry(fp_node_id).or_default();
            let dirty = tracker.check(
                &sb,
                viewport_start,
                viewport_end,
                fp_pty,
                (0.0, 0.0, 0.0, 0.0),
            );
            if !matches!(dirty, DirtyResult::Clean) {
                any_dirty = true;
            }
            pane_snaps.insert(
                fp_node_id,
                PaneFrameSnapshot {
                    sb,
                    dirty,
                    visible_rows,
                    viewport_start,
                    is_alt,
                    subpixel_y: 0.0,
                },
            );
        }

        // Force a full rebuild when the floating pane visibility/rect changes.
        // Otherwise the accum texture still holds the previous frame's floating
        // pane content and the composite vertex from last frame keeps blitting
        // it to the screen, causing text to linger after close (or to render
        // in stale positions after a move/resize).
        let floating_changed =
            fp_present != self.prev_had_floating || fp_rect != self.prev_floating_rect;
        if floating_changed {
            any_dirty = true;
            full_rebuild = true;
            if !fp_present {
                // Remove the floating-pane dirty tracker on close so reopening
                // starts fresh. Regular pane trackers were already updated above
                // and this frame runs a full rebuild, so do NOT reset them (that
                // would trigger a spurious second full rebuild on the next frame).
                self.dirty_trackers.remove(&(u64::MAX as NodeId));
            }
        }
        self.prev_had_floating = fp_present;
        self.prev_floating_rect = fp_rect;

        // Reset blink tracker — will be re-set if a blinking cursor is visible.
        self.has_blinking_cursor = false;

        // Clean path: keep the accumulated terminal text untouched and only
        // refresh the cursor overlay. This is what makes cursor movement and
        // blinking cheap (no full viewport reshape per keystroke/tick).
        if !any_dirty && self.composite_count > 0 {
            self.accum_load_op = LoadOp::Load;
            self.scroll_blits.clear();
            self.bg_count = 0;
            self.glyph_count = 0;
            self.is_dirty = false;
            self.rebuild_cursor_only(
                ctx,
                pane_state,
                floating_pty,
                &pane_snaps,
                scale_factor,
                padding,
                fp_padding,
                glyph_wh,
            );
            if self.cursor_count > 0 {
                self.pipeline
                    .buffers
                    .ensure_capacity(device, 0, 0, 0, self.cursor_count);
                queue.write_buffer(
                    &self.pipeline.buffers.cursor,
                    0,
                    bytemuck::cast_slice(&self.vertices.cursor),
                );
            }
            return;
        }

        // Incremental path: repaint only dirty rows (or only the single pane
        // whose viewport shifted) over the existing accumulation texture,
        // leaving all other clean panes untouched. Requires an opaque primary
        // background so new cell/pane backgrounds cleanly replace old pixels.
        // If a floating pane is visible and a background pane is dirty, do a
        // full rebuild so background rows cannot paint over the floating pane.
        let bg_rgba: [f32; 4] = (&ctx.config.theme(ctx.is_dark).surface.primary.background).into();
        let opaque_bg = bg_rgba[3] >= 0.999;
        let bg_dirty_under_floating = fp_present
            && pane_snaps
                .iter()
                .any(|(&id, snap)| id != u64::MAX && !matches!(snap.dirty, DirtyResult::Clean));
        if !full_rebuild && opaque_bg && !bg_dirty_under_floating && self.composite_count > 0 {
            self.render_incremental(
                ctx,
                device,
                queue,
                pane_state,
                floating_pty,
                scale_factor,
                padding,
                fp_padding,
                glyph_wh,
                &pane_snaps,
                bg_rgba,
            );
            return;
        }

        self.vertices.clear();
        self.scroll_blits.clear();
        self.accum_load_op = LoadOp::Clear(Color::TRANSPARENT);
        self.is_dirty = true;
        self.pending_accum_draw = true;

        for (node_id, stack) in &pane_state.stacks {
            if let Some(zoomed) = pane_state.zoomed
                && *node_id != zoomed
            {
                continue;
            }
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };

            let inner_x = (stack.bounds.x * scale_factor + padding).round();
            let inner_y = (stack.bounds.y * scale_factor + padding).round();
            let pane_left = stack.bounds.x * scale_factor;
            let pane_right = (stack.bounds.x + stack.bounds.w) * scale_factor;
            let pane_top = stack.bounds.y * scale_factor;
            let pane_bottom = (stack.bounds.y + stack.bounds.h) * scale_factor;

            let Some(snap) = pane_snaps.get(node_id) else {
                continue;
            };
            let sb = &snap.sb;
            let cols = sb.cols();
            let is_alt = snap.is_alt;
            let visible_rows = snap.visible_rows;
            let viewport_start = snap.viewport_start;
            let subpixel_y = snap.subpixel_y;
            let has_top_partial = subpixel_y > 0.0 && viewport_start > 0;
            let mut top_partial_row: Option<Vec<Cell>> = if has_top_partial {
                let mut row_buf = self
                    .row_pool
                    .pop()
                    .unwrap_or_else(|| vec![Cell::BLANK; cols]);
                row_buf.resize(cols, Cell::BLANK);
                if sb.read_row(viewport_start - 1, &mut row_buf).is_some() {
                    Some(row_buf)
                } else {
                    self.row_pool.push(row_buf);
                    None
                }
            } else {
                None
            };

            // Snapshot all visible rows using a single PageList RwLock::read
            // (instead of visible_rows locks).
            let (snapshot, mut needs_extra) =
                sb.read_rows_batched(viewport_start, visible_rows, &mut self.row_pool);
            if !needs_extra
                && let Some(ref top) = top_partial_row
                && top.iter().any(|c| c.extra_index != 0)
            {
                needs_extra = true;
            }

            // Only lock/clone extra_table when a visible cell actually references it.
            let extra_table: Vec<CellExtra> = if needs_extra {
                pty.extra_table
                    .read()
                    .map(|g| g.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            let bg_start_idx = self.vertices.bg.len();
            let glyph_start_idx = self.vertices.glyph.len();
            let sel = pty.selection.get();
            let sel_ref = if sel.active { Some(&sel) } else { None };

            // Render incoming partial row above the top when sub-pixel scrolling.
            if let Some(ref top_cells) = top_partial_row {
                let row_y = inner_y - glyph_wh.1 + subpixel_y;
                self.shaper.shape_row(
                    ctx,
                    queue,
                    &mut self.atlas,
                    top_cells,
                    &extra_table,
                    (inner_x, row_y),
                    glyph_wh,
                    sel_ref,
                    viewport_start - 1,
                    &mut self.vertices.bg,
                    &mut self.vertices.glyph,
                );
            }
            if let Some(buf) = top_partial_row.take() {
                self.row_pool.push(buf);
            }

            for (screen_row, row_opt) in snapshot.iter().enumerate().take(visible_rows) {
                let Some(sliced_cells) = row_opt else {
                    continue;
                };
                let row_y = inner_y + screen_row as f32 * glyph_wh.1 + subpixel_y;
                if row_y >= pane_bottom {
                    break;
                }
                let logical_row = viewport_start + screen_row;
                self.shaper.shape_row(
                    ctx,
                    queue,
                    &mut self.atlas,
                    sliced_cells,
                    &extra_table,
                    (inner_x, row_y),
                    glyph_wh,
                    sel_ref,
                    logical_row,
                    &mut self.vertices.bg,
                    &mut self.vertices.glyph,
                );
            }

            // ALWAYS clip this pane's bg & glyph vertices to its own bounding
            // rect `[pane_left, pane_right] x [pane_top, pane_bottom]` so rows
            // from an un-resized/reflowing pane can NEVER bleed into a neighbor.
            clip_pane_vertices(
                &mut self.vertices.bg,
                bg_start_idx,
                &mut self.vertices.glyph,
                glyph_start_idx,
                pane_left,
                pane_top,
                pane_right,
                pane_bottom,
            );

            // Cursor is rendered as an overlay (in the final compositing pass),
            // so it can be refreshed without rebuilding the accumulated text.
            let is_focused = floating_pty.is_none() && *node_id == pane_state.focused;
            let cursor = CursorRenderState::from_scrollback(sb);
            if let Some(screen_row) =
                cursor_screen_row(cursor, is_alt, viewport_start, visible_rows)
            {
                let cells = snapshot.get(screen_row).and_then(|r| r.as_ref());
                let mut blinking = false;
                push_cursor_vertices(
                    ctx,
                    cursor,
                    cells.map(|v| v.as_slice()),
                    screen_row,
                    cols,
                    inner_x,
                    inner_y + subpixel_y,
                    glyph_wh,
                    scale_factor,
                    blink_phase(self.blink_epoch),
                    pane_bottom,
                    is_focused,
                    &mut blinking,
                    &mut self.vertices.cursor,
                    fp_occluder(floating_pty, scale_factor),
                );
                if blinking {
                    self.has_blinking_cursor = true;
                }
            }

            // Return snapshot row buffers to the pool for reuse next frame.
            for buf in snapshot.into_iter().flatten() {
                self.row_pool.push(buf);
            }
            self.row_pool.truncate(64);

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

        // Mark where floating-pane vertices start so the accum pass draws
        // tiled panes (bg + glyphs) first, then the floating pane's opaque bg
        // and glyphs on top, and the final pass composites the floating pane
        // above tiled pane borders.
        self.fp_bg_start = self.vertices.bg.len();
        self.fp_glyph_start = self.vertices.glyph.len();
        self.fp_composite_start = self.vertices.composite.len();
        self.fp_cursor_start = self.vertices.cursor.len();

        // Render floating pane PTY content into the accum texture.
        if let Some((fp_pty, fp_body_x, fp_body_y, fp_body_w, fp_body_h)) = floating_pty
            && let Some(fp_snap) = pane_snaps.get(&(u64::MAX as NodeId))
        {
            let fp_bg_start = self.vertices.bg.len();
            let fp_glyph_start = self.vertices.glyph.len();
            let fp_left = (fp_body_x * scale_factor).round();
            let fp_top = (fp_body_y * scale_factor).round();
            let fp_w = ((fp_body_x + fp_body_w) * scale_factor).round() - fp_left;
            let fp_h = ((fp_body_y + fp_body_h) * scale_factor).round() - fp_top;
            let mut opaque_bg = bg_rgba;
            opaque_bg[3] = 1.0;
            self.vertices.bg.push(BgVertex {
                origin: [fp_left, fp_top],
                size: [fp_w.max(0.0), fp_h.max(0.0)],
                color: opaque_bg,
            });

            let inner_x = (fp_body_x * scale_factor + fp_padding).round();
            let inner_y = (fp_body_y * scale_factor + fp_padding).round();

            let sb = &fp_snap.sb;
            let cols = sb.cols();
            let is_alt = fp_snap.is_alt;
            let visible_rows = fp_snap.visible_rows;
            let viewport_start = fp_snap.viewport_start;

            let (fp_snapshot, fp_needs_extra) =
                sb.read_rows_batched(viewport_start, visible_rows, &mut self.row_pool);

            let fp_extra_table: Vec<CellExtra> = if fp_needs_extra {
                fp_pty
                    .extra_table
                    .read()
                    .map(|g| g.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            let sel = fp_pty.selection.get();
            let sel_ref = if sel.active { Some(&sel) } else { None };

            for (screen_row, row_opt) in fp_snapshot.iter().enumerate().take(visible_rows) {
                let Some(sliced_cells) = row_opt else {
                    continue;
                };
                let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                // Skip rows that would render outside the floating pane body.
                if row_y + glyph_wh.1 > (fp_body_y + fp_body_h) * scale_factor {
                    break;
                }
                let logical_row = viewport_start + screen_row;
                self.shaper.shape_row(
                    ctx,
                    queue,
                    &mut self.atlas,
                    sliced_cells,
                    &fp_extra_table,
                    (inner_x, row_y),
                    glyph_wh,
                    sel_ref,
                    logical_row,
                    &mut self.vertices.bg,
                    &mut self.vertices.glyph,
                );
            }

            clip_pane_vertices(
                &mut self.vertices.bg,
                fp_bg_start,
                &mut self.vertices.glyph,
                fp_glyph_start,
                fp_left,
                fp_top,
                fp_left + fp_w.max(0.0),
                fp_top + fp_h.max(0.0),
            );

            // Cursor for the floating pane (overlay pass, like regular panes).
            let cursor = CursorRenderState::from_scrollback(sb);
            if let Some(screen_row) =
                cursor_screen_row(cursor, is_alt, viewport_start, visible_rows)
            {
                let cells = fp_snapshot.get(screen_row).and_then(|r| r.as_ref());
                let mut blinking = false;
                push_cursor_vertices(
                    ctx,
                    cursor,
                    cells.map(|v| v.as_slice()),
                    screen_row,
                    cols,
                    inner_x,
                    inner_y,
                    glyph_wh,
                    scale_factor,
                    blink_phase(self.blink_epoch),
                    (fp_body_y + fp_body_h) * scale_factor,
                    true,
                    &mut blinking,
                    &mut self.vertices.cursor,
                    None,
                );
                if blinking {
                    self.has_blinking_cursor = true;
                }
            }

            for buf in fp_snapshot.into_iter().flatten() {
                self.row_pool.push(buf);
            }
            self.row_pool.truncate(64);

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

    /// Incremental frame: repaint only dirty rows (or only panes whose viewport
    /// shifted) over the existing accumulation texture, then refresh the cursor
    /// overlay. Clean rows/panes and GPU composite vertices remain untouched.
    #[allow(clippy::too_many_arguments)]
    fn render_incremental(
        &mut self,
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        pane_state: &PaneState,
        floating_pty: Option<(&crate::term::pty::PtyHandle, f32, f32, f32, f32)>,
        scale_factor: f32,
        padding: f32,
        fp_padding: f32,
        glyph_wh: (f32, f32),
        pane_snaps: &FxHashMap<u64, PaneFrameSnapshot>,
        bg_rgba: [f32; 4],
    ) {
        self.vertices.bg.clear();
        self.vertices.glyph.clear();
        self.vertices.cursor.clear();
        self.scroll_blits.clear();
        self.accum_load_op = LoadOp::Load;
        self.is_dirty = true;
        self.pending_accum_draw = true;
        let accum_w_u32 = self.accum_texture.width();
        let accum_h_u32 = self.accum_texture.height();
        let row_h_exact = (glyph_wh.1 - glyph_wh.1.round()).abs() < 0.01 && glyph_wh.1 >= 1.0;

        for (node_id, stack) in &pane_state.stacks {
            if let Some(zoomed) = pane_state.zoomed
                && *node_id != zoomed
            {
                continue;
            }
            let Some(snap) = pane_snaps.get(node_id) else {
                continue;
            };
            if matches!(snap.dirty, DirtyResult::Clean) {
                continue;
            }
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };
            let inner_x = (stack.bounds.x * scale_factor + padding).round();
            let inner_y = (stack.bounds.y * scale_factor + padding).round();
            let pane_left = stack.bounds.x * scale_factor;
            let pane_right = (stack.bounds.x + stack.bounds.w) * scale_factor;
            let pane_top = stack.bounds.y * scale_factor;
            let pane_bottom = (stack.bounds.y + stack.bounds.h) * scale_factor;

            let bg_start_idx = self.vertices.bg.len();
            let glyph_start_idx = self.vertices.glyph.len();
            let sel = pty.selection.get();
            let sel_ref = if sel.active { Some(&sel) } else { None };

            // For Scroll, attempt a GPU VRAM-to-VRAM blit of the surviving rows
            // so we only shape the newly revealed row(s). Fall back to per-pane
            // All if row height is fractional or bounds don't permit blitting.
            let mut scroll_fallback_all = false;
            if let DirtyResult::Scroll { delta, .. } = &snap.dirty {
                let row_h = glyph_wh.1.round() as u32;
                let x = pane_left.round().clamp(0.0, accum_w_u32 as f32) as u32;
                let right = pane_right.round().clamp(0.0, accum_w_u32 as f32) as u32;
                let w = right.saturating_sub(x);
                let top_y = inner_y.round().clamp(0.0, accum_h_u32 as f32) as u32;
                let bottom_y = pane_bottom.round().clamp(0.0, accum_h_u32 as f32) as u32;
                let expected_h = (snap.visible_rows as u32).saturating_mul(row_h);
                let avail_h = bottom_y.saturating_sub(top_y);
                let shift_px = (delta.unsigned_abs() as u32).saturating_mul(row_h);
                // Only use VRAM scroll-blit when all `visible_rows` fit inside
                // `[top_y, bottom_y]` as an exact multiple of `row_h`. Clamping
                // `visible_h` mid-row would leave a stale horizontal pixel strip
                // between `copy_h` and the newly revealed rows.
                if row_h_exact
                    && snap.subpixel_y == 0.0
                    && w > 0
                    && expected_h > 0
                    && expected_h <= avail_h
                    && shift_px > 0
                    && shift_px < expected_h
                {
                    let copy_h = expected_h - shift_px;
                    let (src_y, dst_y) = if *delta > 0 {
                        (top_y + shift_px, top_y)
                    } else {
                        (top_y, top_y + shift_px)
                    };
                    if x + w <= accum_w_u32
                        && src_y + copy_h <= accum_h_u32
                        && dst_y + copy_h <= accum_h_u32
                    {
                        self.ensure_scroll_scratch(device);
                        self.scroll_blits.push(ScrollBlit {
                            x,
                            src_y,
                            dst_y,
                            width: w,
                            height: copy_h,
                        });
                    } else {
                        scroll_fallback_all = true;
                    }
                } else {
                    scroll_fallback_all = true;
                }
            }

            match &snap.dirty {
                DirtyResult::Clean => continue,
                DirtyResult::Partial(rows)
                | DirtyResult::Scroll {
                    dirty_rows: rows, ..
                } if !scroll_fallback_all => {
                    let mut dirty_rows: Vec<(usize, usize, usize, usize, Vec<Cell>)> =
                        Vec::with_capacity(rows.len());
                    let mut needs_extra = false;
                    {
                        let sb = &snap.sb;
                        let cols = sb.cols();
                        for &(logical_row, col_start, col_end) in rows {
                            let Some(screen_row) = logical_row.checked_sub(snap.viewport_start)
                            else {
                                continue;
                            };
                            if screen_row >= snap.visible_rows {
                                continue;
                            }
                            let mut row_buf = self
                                .row_pool
                                .pop()
                                .unwrap_or_else(|| vec![Cell::BLANK; cols]);
                            row_buf.resize(cols, Cell::BLANK);
                            if sb.read_row(logical_row, &mut row_buf).is_some() {
                                if !needs_extra && row_buf.iter().any(|c| c.extra_index != 0) {
                                    needs_extra = true;
                                }
                                dirty_rows.push((
                                    screen_row,
                                    logical_row,
                                    col_start,
                                    col_end,
                                    row_buf,
                                ));
                            } else {
                                // Dirty bit was already flushed; re-mark and force a
                                // rebuild on the next frame so stale pixels cannot linger.
                                sb.mark_row_dirty(logical_row);
                                self.force_rebuild = true;
                                self.row_pool.push(row_buf);
                            }
                        }
                    }

                    let extra_table: Vec<CellExtra> = if needs_extra {
                        pty.extra_table
                            .read()
                            .map(|g| g.clone())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };

                    for (screen_row, logical_row, col_start, col_end, row_buf) in dirty_rows {
                        let row_y = inner_y + screen_row as f32 * glyph_wh.1 + snap.subpixel_y;
                        if row_y < pane_bottom {
                            self.shaper.shape_row_range(
                                ctx,
                                queue,
                                &mut self.atlas,
                                &row_buf,
                                &extra_table,
                                (inner_x, row_y),
                                glyph_wh,
                                sel_ref,
                                logical_row,
                                Some((col_start, col_end)),
                                &mut self.vertices.bg,
                                &mut self.vertices.glyph,
                            );
                        }
                        self.row_pool.push(row_buf);
                    }
                    self.row_pool.truncate(64);
                },
                DirtyResult::All | DirtyResult::Scroll { .. } | DirtyResult::Partial(_) => {
                    // Repaint only this pane's region over the existing accum
                    // texture, leaving other clean panes untouched.
                    self.vertices.bg.push(BgVertex {
                        origin: [pane_left, pane_top],
                        size: [
                            (pane_right - pane_left).max(0.0),
                            (pane_bottom - pane_top).max(0.0),
                        ],
                        color: bg_rgba,
                    });

                    let has_top_partial = snap.subpixel_y > 0.0 && snap.viewport_start > 0;
                    let (mut top_partial_row, snapshot, needs_extra) = {
                        let sb = &snap.sb;
                        let cols = sb.cols();
                        let mut needs_extra = false;
                        let top = if has_top_partial {
                            let mut row_buf = self
                                .row_pool
                                .pop()
                                .unwrap_or_else(|| vec![Cell::BLANK; cols]);
                            row_buf.resize(cols, Cell::BLANK);
                            if sb.read_row(snap.viewport_start - 1, &mut row_buf).is_some() {
                                if row_buf.iter().any(|c| c.extra_index != 0) {
                                    needs_extra = true;
                                }
                                Some(row_buf)
                            } else {
                                self.row_pool.push(row_buf);
                                None
                            }
                        } else {
                            None
                        };
                        let (snapshot, batch_extra) = sb.read_rows_batched(
                            snap.viewport_start,
                            snap.visible_rows,
                            &mut self.row_pool,
                        );
                        (top, snapshot, needs_extra || batch_extra)
                    };

                    let extra_table: Vec<CellExtra> = if needs_extra {
                        pty.extra_table
                            .read()
                            .map(|g| g.clone())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };

                    if let Some(ref top_cells) = top_partial_row {
                        let row_y = inner_y - glyph_wh.1 + snap.subpixel_y;
                        self.shaper.shape_row(
                            ctx,
                            queue,
                            &mut self.atlas,
                            top_cells,
                            &extra_table,
                            (inner_x, row_y),
                            glyph_wh,
                            sel_ref,
                            snap.viewport_start - 1,
                            &mut self.vertices.bg,
                            &mut self.vertices.glyph,
                        );
                    }
                    if let Some(buf) = top_partial_row.take() {
                        self.row_pool.push(buf);
                    }

                    for (screen_row, row_opt) in snapshot.iter().enumerate().take(snap.visible_rows)
                    {
                        let Some(sliced_cells) = row_opt else {
                            continue;
                        };
                        let row_y = inner_y + screen_row as f32 * glyph_wh.1 + snap.subpixel_y;
                        if row_y >= pane_bottom {
                            break;
                        }
                        let logical_row = snap.viewport_start + screen_row;
                        self.shaper.shape_row(
                            ctx,
                            queue,
                            &mut self.atlas,
                            sliced_cells,
                            &extra_table,
                            (inner_x, row_y),
                            glyph_wh,
                            sel_ref,
                            logical_row,
                            &mut self.vertices.bg,
                            &mut self.vertices.glyph,
                        );
                    }

                    for buf in snapshot.into_iter().flatten() {
                        self.row_pool.push(buf);
                    }
                    self.row_pool.truncate(64);
                },
            }

            clip_pane_vertices(
                &mut self.vertices.bg,
                bg_start_idx,
                &mut self.vertices.glyph,
                glyph_start_idx,
                pane_left,
                pane_top,
                pane_right,
                pane_bottom,
            );
        }

        self.fp_bg_start = self.vertices.bg.len();
        self.fp_glyph_start = self.vertices.glyph.len();

        if let Some((fp_pty, fp_body_x, fp_body_y, fp_body_w, fp_body_h)) = floating_pty
            && let Some(snap) = pane_snaps.get(&(u64::MAX as NodeId))
            && !matches!(snap.dirty, DirtyResult::Clean)
        {
            let inner_x = (fp_body_x * scale_factor + fp_padding).round();
            let inner_y = (fp_body_y * scale_factor + fp_padding).round();
            let fp_left = fp_body_x * scale_factor;
            let fp_top = fp_body_y * scale_factor;
            let fp_right = (fp_body_x + fp_body_w) * scale_factor;
            let fp_bottom = (fp_body_y + fp_body_h) * scale_factor;
            let bg_start_idx = self.vertices.bg.len();
            let glyph_start_idx = self.vertices.glyph.len();
            let sel = fp_pty.selection.get();
            let sel_ref = if sel.active { Some(&sel) } else { None };

            match &snap.dirty {
                DirtyResult::Clean => {},
                DirtyResult::Partial(rows) => {
                    let mut dirty_rows: Vec<(usize, usize, usize, usize, Vec<Cell>)> =
                        Vec::with_capacity(rows.len());
                    let mut needs_extra = false;
                    {
                        let sb = &snap.sb;
                        let cols = sb.cols();
                        for &(logical_row, col_start, col_end) in rows {
                            let Some(screen_row) = logical_row.checked_sub(snap.viewport_start)
                            else {
                                continue;
                            };
                            if screen_row >= snap.visible_rows {
                                continue;
                            }
                            let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                            if row_y + glyph_wh.1 > fp_bottom {
                                break;
                            }
                            let mut row_buf = self
                                .row_pool
                                .pop()
                                .unwrap_or_else(|| vec![Cell::BLANK; cols]);
                            row_buf.resize(cols, Cell::BLANK);
                            if sb.read_row(logical_row, &mut row_buf).is_some() {
                                if !needs_extra && row_buf.iter().any(|c| c.extra_index != 0) {
                                    needs_extra = true;
                                }
                                dirty_rows.push((
                                    screen_row,
                                    logical_row,
                                    col_start,
                                    col_end,
                                    row_buf,
                                ));
                            } else {
                                // Dirty bit was already flushed; re-mark and force a
                                // rebuild on the next frame so stale pixels cannot linger.
                                sb.mark_row_dirty(logical_row);
                                self.force_rebuild = true;
                                self.row_pool.push(row_buf);
                            }
                        }
                    }

                    let extra_table: Vec<CellExtra> = if needs_extra {
                        fp_pty
                            .extra_table
                            .read()
                            .map(|g| g.clone())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };

                    for (screen_row, logical_row, col_start, col_end, row_buf) in dirty_rows {
                        let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                        self.shaper.shape_row_range(
                            ctx,
                            queue,
                            &mut self.atlas,
                            &row_buf,
                            &extra_table,
                            (inner_x, row_y),
                            glyph_wh,
                            sel_ref,
                            logical_row,
                            Some((col_start, col_end)),
                            &mut self.vertices.bg,
                            &mut self.vertices.glyph,
                        );
                        self.row_pool.push(row_buf);
                    }
                    self.row_pool.truncate(64);
                },
                DirtyResult::All | DirtyResult::Scroll { .. } => {
                    let mut opaque_bg = bg_rgba;
                    opaque_bg[3] = 1.0;
                    self.vertices.bg.push(BgVertex {
                        origin: [fp_left, fp_top],
                        size: [(fp_right - fp_left).max(0.0), (fp_bottom - fp_top).max(0.0)],
                        color: opaque_bg,
                    });
                    let (snapshot, needs_extra) = snap.sb.read_rows_batched(
                        snap.viewport_start,
                        snap.visible_rows,
                        &mut self.row_pool,
                    );
                    let extra_table: Vec<CellExtra> = if needs_extra {
                        fp_pty
                            .extra_table
                            .read()
                            .map(|g| g.clone())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    for (screen_row, row_opt) in snapshot.iter().enumerate().take(snap.visible_rows)
                    {
                        let Some(sliced_cells) = row_opt else {
                            continue;
                        };
                        let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                        if row_y + glyph_wh.1 > fp_bottom {
                            break;
                        }
                        let logical_row = snap.viewport_start + screen_row;
                        self.shaper.shape_row(
                            ctx,
                            queue,
                            &mut self.atlas,
                            sliced_cells,
                            &extra_table,
                            (inner_x, row_y),
                            glyph_wh,
                            sel_ref,
                            logical_row,
                            &mut self.vertices.bg,
                            &mut self.vertices.glyph,
                        );
                    }
                    for buf in snapshot.into_iter().flatten() {
                        self.row_pool.push(buf);
                    }
                    self.row_pool.truncate(64);
                },
            }

            clip_pane_vertices(
                &mut self.vertices.bg,
                bg_start_idx,
                &mut self.vertices.glyph,
                glyph_start_idx,
                fp_left,
                fp_top,
                fp_right,
                fp_bottom,
            );
        }

        self.rebuild_cursor_only(
            ctx,
            pane_state,
            floating_pty,
            pane_snaps,
            scale_factor,
            padding,
            fp_padding,
            glyph_wh,
        );

        self.bg_count = self.vertices.bg.len();
        self.glyph_count = self.vertices.glyph.len();

        self.pipeline.buffers.ensure_capacity(
            device,
            self.bg_count,
            self.glyph_count,
            0,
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
        if self.cursor_count > 0 {
            queue.write_buffer(
                &self.pipeline.buffers.cursor,
                0,
                bytemuck::cast_slice(&self.vertices.cursor),
            );
        }
    }

    /// Append scrollback scrollbar quads to the cursor overlay buffer. They
    /// are drawn after the terminal composite so they can change on every
    /// frame without rebuilding the accumulated text.
    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    fn append_scrollbars(
        &mut self,
        ctx: &Context,
        pane_state: &PaneState,
        floating_pty: Option<(&crate::term::pty::PtyHandle, f32, f32, f32, f32)>,
        scale_factor: f32,
        padding: f32,
        fp_padding: f32,
        glyph_wh: (f32, f32),
    ) {
        let theme = ctx.config.theme(ctx.is_dark);
        let fg: [f32; 4] = (&theme.surface.primary.foreground).into();
        let color = [fg[0] * 0.30, fg[1] * 0.30, fg[2] * 0.30, 0.30];
        let width = TERM_SCROLLBAR_WIDTH * scale_factor;
        let margin = TERM_SCROLLBAR_MARGIN * scale_factor;
        let min_thumb = TERM_SCROLLBAR_MIN_THUMB * scale_factor;

        for stack in pane_state.stacks.values() {
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };
            let (cols, visible, total, reader, is_alt) = {
                let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                (
                    sb.cols(),
                    sb.alt_rows.load(std::sync::atomic::Ordering::Acquire),
                    sb.len(),
                    sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize,
                    sb.is_alt.load(std::sync::atomic::Ordering::Acquire),
                )
            };
            if is_alt || total <= visible {
                continue;
            }
            let inner_x = (stack.bounds.x * scale_factor + padding).round();
            let inner_y = (stack.bounds.y * scale_factor + padding).round();
            let track_x = inner_x + cols as f32 * glyph_wh.0 - width - margin;
            let inner_h = (stack.bounds.h * scale_factor - 2.0 * padding).max(0.0);
            let track_h = (visible as f32 * glyph_wh.1).min(inner_h);
            Self::push_term_scrollbar(
                &mut self.vertices.cursor,
                track_x,
                inner_y,
                width,
                track_h,
                total,
                visible,
                reader,
                min_thumb,
                color,
            );
        }

        if let Some((fp_pty, fp_body_x, fp_body_y, _fp_body_w, fp_body_h)) = floating_pty {
            let (cols, visible, total, reader, is_alt) = {
                let sb = fp_pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                (
                    sb.cols(),
                    sb.alt_rows.load(std::sync::atomic::Ordering::Acquire),
                    sb.len(),
                    sb.reader.load(std::sync::atomic::Ordering::Acquire).max(0) as usize,
                    sb.is_alt.load(std::sync::atomic::Ordering::Acquire),
                )
            };
            if !is_alt && total > visible {
                let inner_x = fp_body_x * scale_factor + fp_padding;
                let inner_y = fp_body_y * scale_factor + fp_padding;
                let track_x = inner_x + cols as f32 * glyph_wh.0 - width - margin;
                let inner_h = (fp_body_h * scale_factor - 2.0 * fp_padding).max(0.0);
                let track_h = (visible as f32 * glyph_wh.1).min(inner_h);
                Self::push_term_scrollbar(
                    &mut self.vertices.cursor,
                    track_x,
                    inner_y,
                    width,
                    track_h,
                    total,
                    visible,
                    reader,
                    min_thumb,
                    color,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_term_scrollbar(
        out: &mut Vec<BgVertex>,
        track_x: f32,
        track_y: f32,
        width: f32,
        track_h: f32,
        total: usize,
        visible: usize,
        reader: usize,
        min_thumb: f32,
        color: [f32; 4],
    ) {
        if track_h <= 0.0 || width <= 0.0 || total <= visible {
            return;
        }
        let max_reader = total.saturating_sub(visible);
        let progress = if max_reader == 0 {
            0.0
        } else {
            max_reader.saturating_sub(reader.min(max_reader)) as f32 / max_reader as f32
        };
        let thumb_h = (track_h * visible as f32 / total as f32)
            .max(min_thumb)
            .min(track_h);
        let thumb_y = track_y + progress * (track_h - thumb_h);
        out.push(BgVertex {
            origin: [track_x, thumb_y],
            size: [width, thumb_h],
            color,
        });
    }

    /// Recompute only the cursor overlay for a frame where the terminal text
    /// is clean. This avoids rebuilding/shaping every row just to move or blink
    /// the cursor, and reuses the frame's `Arc<ScrollbackBuffer>` snapshots
    /// without acquiring any extra `pty.scrollback` locks.
    #[allow(clippy::too_many_arguments)]
    fn rebuild_cursor_only(
        &mut self,
        ctx: &Context,
        pane_state: &PaneState,
        floating_pty: Option<(&crate::term::pty::PtyHandle, f32, f32, f32, f32)>,
        pane_snaps: &FxHashMap<u64, PaneFrameSnapshot>,
        scale_factor: f32,
        padding: f32,
        fp_padding: f32,
        glyph_wh: (f32, f32),
    ) {
        let phase = blink_phase(self.blink_epoch);
        self.vertices.cursor.clear();
        self.has_blinking_cursor = false;

        for (node_id, stack) in &pane_state.stacks {
            if let Some(zoomed) = pane_state.zoomed
                && *node_id != zoomed
            {
                continue;
            }
            let Some(snap) = pane_snaps.get(node_id) else {
                continue;
            };
            let pane_left = (stack.bounds.x * scale_factor).round();
            let pane_top = (stack.bounds.y * scale_factor).round();
            let pane_w = (stack.bounds.w * scale_factor).round();
            let inner_x = (stack.bounds.x * scale_factor + padding).round();
            let inner_y = (stack.bounds.y * scale_factor + padding).round();
            let pane_bottom = (stack.bounds.y + stack.bounds.h) * scale_factor;
            let sb = &snap.sb;
            let mut progress_animating = false;
            push_progress_bar_vertices(
                ctx,
                sb.progress_state.load(std::sync::atomic::Ordering::Acquire),
                pane_left,
                pane_top,
                pane_w,
                scale_factor,
                self.blink_epoch,
                &mut progress_animating,
                &mut self.vertices.cursor,
            );
            if progress_animating {
                self.has_blinking_cursor = true;
            }
            let cursor = CursorRenderState::from_scrollback(sb);
            let cols = sb.cols();
            let Some(screen_row) =
                cursor_screen_row(cursor, snap.is_alt, snap.viewport_start, snap.visible_rows)
            else {
                continue;
            };
            // Reuse a pooled row buffer instead of allocating per pane per frame.
            let mut row_buf = self
                .row_pool
                .pop()
                .unwrap_or_else(|| vec![Cell::BLANK; cols]);
            row_buf.resize(cols, Cell::BLANK);
            let loaded = sb
                .read_row(snap.viewport_start + screen_row, &mut row_buf)
                .is_some();

            let is_focused = floating_pty.is_none() && *node_id == pane_state.focused;
            let mut blinking = false;
            push_cursor_vertices(
                ctx,
                cursor,
                loaded.then_some(row_buf.as_slice()),
                screen_row,
                cols,
                inner_x,
                inner_y + snap.subpixel_y,
                glyph_wh,
                scale_factor,
                phase,
                pane_bottom,
                is_focused,
                &mut blinking,
                &mut self.vertices.cursor,
                fp_occluder(floating_pty, scale_factor),
            );
            if blinking {
                self.has_blinking_cursor = true;
            }
            self.row_pool.push(row_buf);
            self.row_pool.truncate(64);
        }

        self.fp_cursor_start = self.vertices.cursor.len();

        if let Some((_fp_pty, fp_body_x, fp_body_y, fp_body_w, fp_body_h)) = floating_pty
            && let Some(snap) = pane_snaps.get(&(u64::MAX as NodeId))
        {
            let inner_x = (fp_body_x * scale_factor + fp_padding).round();
            let inner_y = (fp_body_y * scale_factor + fp_padding).round();
            let sb = &snap.sb;
            let mut progress_animating = false;
            push_progress_bar_vertices(
                ctx,
                sb.progress_state.load(std::sync::atomic::Ordering::Acquire),
                (fp_body_x * scale_factor).round(),
                (fp_body_y * scale_factor).round(),
                (fp_body_w * scale_factor).round(),
                scale_factor,
                self.blink_epoch,
                &mut progress_animating,
                &mut self.vertices.cursor,
            );
            if progress_animating {
                self.has_blinking_cursor = true;
            }
            let cursor = CursorRenderState::from_scrollback(sb);
            let cols = sb.cols();
            if let Some(screen_row) =
                cursor_screen_row(cursor, snap.is_alt, snap.viewport_start, snap.visible_rows)
            {
                let mut row_buf = self
                    .row_pool
                    .pop()
                    .unwrap_or_else(|| vec![Cell::BLANK; cols]);
                row_buf.resize(cols, Cell::BLANK);
                let loaded = sb
                    .read_row(snap.viewport_start + screen_row, &mut row_buf)
                    .is_some();
                let mut blinking = false;
                push_cursor_vertices(
                    ctx,
                    cursor,
                    loaded.then_some(row_buf.as_slice()),
                    screen_row,
                    cols,
                    inner_x,
                    inner_y,
                    glyph_wh,
                    scale_factor,
                    phase,
                    (fp_body_y + fp_body_h) * scale_factor,
                    true,
                    &mut blinking,
                    &mut self.vertices.cursor,
                    None,
                );
                if blinking {
                    self.has_blinking_cursor = true;
                }
                self.row_pool.push(row_buf);
                self.row_pool.truncate(64);
            }
        }

        self.cursor_count = self.vertices.cursor.len();
    }

    /// Remove dirty trackers for stacks that no longer exist.
    /// Called from PaneOperator when a pane split is closed.
    pub fn prune_dirty_tracker(&mut self, pane_state: &PaneState) {
        self.dirty_trackers
            .retain(|node_id, _| *node_id == u64::MAX || pane_state.stacks.contains_key(node_id));
        self.force_rebuild = true;
    }

    /// Force the next render to rebuild the accumulation texture.
    pub fn request_full_redraw(&mut self) {
        self.force_rebuild = true;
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
        self.force_rebuild = true;
        self.prewarmed = false;
    }
}

fn blink_phase(epoch: Instant) -> u128 {
    epoch.elapsed().as_millis() % (2 * BLINK_HALF_PERIOD_MS)
}

fn cursor_screen_row(
    cursor: crate::term::pty::CursorRenderState,
    is_alt: bool,
    viewport_start: usize,
    visible_rows: usize,
) -> Option<usize> {
    if !cursor.visible {
        return None;
    }
    let row = if is_alt {
        cursor.row
    } else {
        cursor.row.checked_sub(viewport_start)?
    };
    (row < visible_rows).then_some(row)
}

/// Build the cursor overlay quad for one pane.
/// Clips background and glyph vertices emitted for a single pane strictly to
/// `[left, right] × [top, bottom]` in physical pixels so a pane can never bleed
/// or overwrite an adjacent split pane in the shared accumulation texture.
#[allow(clippy::too_many_arguments)]
fn clip_pane_vertices(
    bg: &mut [BgVertex],
    bg_start: usize,
    glyph: &mut Vec<GlyphVertex>,
    glyph_start: usize,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) {
    for v in &mut bg[bg_start..] {
        let x0 = v.origin[0].max(left);
        let x1 = (v.origin[0] + v.size[0]).min(right);
        let y0 = v.origin[1].max(top);
        let y1 = (v.origin[1] + v.size[1]).min(bottom);
        v.origin[0] = x0;
        v.origin[1] = y0;
        v.size[0] = (x1 - x0).max(0.0);
        v.size[1] = (y1 - y0).max(0.0);
    }

    let mut write = 0usize;
    let len = glyph.len() - glyph_start;
    for read in 0..len {
        let g = glyph[glyph_start + read];
        let gx0 = g.origin[0];
        let gx1 = gx0 + g.size[0];
        let gy0 = g.origin[1];
        let gy1 = gy0 + g.size[1];
        if gx1 > left && gx0 < right && gy1 > top && gy0 < bottom {
            glyph[glyph_start + write] = g;
            write += 1;
        }
    }
    glyph.truncate(glyph_start + write);
}

#[allow(clippy::too_many_arguments)]
fn push_cursor_vertices(
    ctx: &Context,
    cursor: crate::term::pty::CursorRenderState,
    cursor_cells: Option<&[Cell]>,
    screen_row: usize,
    cols: usize,
    inner_x: f32,
    inner_y: f32,
    glyph_wh: (f32, f32),
    scale_factor: f32,
    phase_ms: u128,
    clip_bottom: f32,
    is_focused: bool,
    blinking: &mut bool,
    out: &mut Vec<BgVertex>,
    occluder: Option<[f32; 4]>,
) {
    if cols == 0 {
        return;
    }
    let clamped_col = cursor.col.min(cols - 1);
    let visual_col = cursor_cells
        .map(|cells| crate::term::bidi::logical_to_visual(cells, clamped_col))
        .unwrap_or(clamped_col)
        .min(cols - 1);
    let cursor_x = inner_x + visual_col as f32 * glyph_wh.0;
    let cursor_y = inner_y + screen_row as f32 * glyph_wh.1;
    if cursor_y >= clip_bottom {
        return;
    }
    // A cursor hidden behind an opaque overlay (e.g. the floating pane)
    // must not draw on top of it.
    if occluder.is_some_and(|r| {
        rects_overlap(
            [
                cursor_x,
                cursor_y,
                cursor_x + glyph_wh.0,
                cursor_y + glyph_wh.1,
            ],
            r,
        )
    }) {
        return;
    }

    let theme = ctx.config.theme(ctx.is_dark);
    let cursor_color: [f32; 4] = (&theme.surface.cursor.background).into();

    // Unfocused panes never blink; render according to `cursor.unfocused`.
    if !is_focused {
        match ctx.config.terminal.cursor.unfocused {
            crate::manifest::UnfocusedCursorShape::Hidden => return,
            crate::manifest::UnfocusedCursorShape::Hollow => {
                let t = (1.0 * scale_factor).round().max(1.0);
                // Top, bottom, left, right outline edges.
                out.push(BgVertex {
                    origin: [cursor_x, cursor_y],
                    size: [glyph_wh.0, t],
                    color: cursor_color,
                });
                out.push(BgVertex {
                    origin: [cursor_x, cursor_y + glyph_wh.1 - t],
                    size: [glyph_wh.0, t],
                    color: cursor_color,
                });
                out.push(BgVertex {
                    origin: [cursor_x, cursor_y + t],
                    size: [t, (glyph_wh.1 - 2.0 * t).max(0.0)],
                    color: cursor_color,
                });
                out.push(BgVertex {
                    origin: [cursor_x + glyph_wh.0 - t, cursor_y + t],
                    size: [t, (glyph_wh.1 - 2.0 * t).max(0.0)],
                    color: cursor_color,
                });
                return;
            },
            crate::manifest::UnfocusedCursorShape::Steady => {},
        }
    }

    let (render_shape, shape_blink) = match cursor.shape {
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
    // DEC blink mode (CSI ?12) overrides the shape/config default when set,
    // but only the focused pane is allowed to blink.
    let blink = is_focused && cursor.blink.unwrap_or(shape_blink);

    let blink_visible = if blink {
        *blinking = true;
        phase_ms < BLINK_HALF_PERIOD_MS
    } else {
        true
    };
    if !blink_visible {
        return;
    }

    let vertex = match render_shape {
        crate::manifest::CursorShape::Block => BgVertex {
            origin: [cursor_x, cursor_y],
            size: [glyph_wh.0, glyph_wh.1],
            color: cursor_color,
        },
        crate::manifest::CursorShape::Beam => {
            let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                .round()
                .max(1.0);
            BgVertex {
                origin: [cursor_x, cursor_y],
                size: [t, glyph_wh.1],
                color: cursor_color,
            }
        },
        crate::manifest::CursorShape::Underline => {
            let t = (ctx.config.terminal.cursor.thickness * scale_factor)
                .round()
                .max(1.0);
            BgVertex {
                origin: [cursor_x, cursor_y + glyph_wh.1 - t],
                size: [glyph_wh.0, t],
                color: cursor_color,
            }
        },
    };
    out.push(vertex);
}

#[allow(clippy::too_many_arguments)]
fn push_progress_bar_vertices(
    ctx: &Context,
    packed: u16,
    pane_x: f32,
    pane_y: f32,
    pane_w: f32,
    scale_factor: f32,
    epoch: std::time::Instant,
    animating: &mut bool,
    out: &mut Vec<BgVertex>,
) {
    let state = (packed >> 8) as u8;
    if state == 0 || pane_w <= 0.0 {
        return;
    }
    let progress = (packed & 0x7f).min(100) as f32 / 100.0;
    let theme = ctx.config.theme(ctx.is_dark);
    let bar_h = (3.0 * scale_factor).round().max(2.0);
    let color: [f32; 4] = match state {
        2 => (&theme.palettes.normal.red).into(),
        4 => (&theme.palettes.normal.yellow).into(),
        _ => (&theme.palettes.normal.green).into(),
    };
    if state == 3 {
        *animating = true;
        // Smooth 1.2s pulsing/sliding bar across the pane top edge.
        let t = (epoch.elapsed().as_millis() % 1200) as f32 / 1200.0;
        let seg_w = (pane_w * 0.28).max(16.0).min(pane_w);
        let travel = pane_w + seg_w;
        let x0 = (pane_x - seg_w + t * travel).clamp(pane_x, pane_x + pane_w);
        let x1 = (pane_x - seg_w + t * travel + seg_w).clamp(pane_x, pane_x + pane_w);
        if x1 > x0 {
            out.push(BgVertex {
                origin: [x0, pane_y],
                size: [x1 - x0, bar_h],
                color,
            });
        }
    } else {
        let w = (pane_w * progress).round().clamp(0.0, pane_w);
        if w > 0.0 {
            out.push(BgVertex {
                origin: [pane_x, pane_y],
                size: [w, bar_h],
                color,
            });
        }
    }
}

impl EventListener for TermRenderer {
    fn on_config(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {
        self.shaper.clear();
        self.prewarmed = false;
        self.force_rebuild = true;
    }

    fn on_appearance(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {
        self.force_rebuild = true;
    }

    fn on_screen(&mut self, ctx: &Context, device: &Device, queue: &Queue) {
        // Glyph cache keys depend on the rasterized font size; invalidate them
        // when the scale factor/screen changes.
        self.shaper.clear();
        self.prewarmed = false;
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
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            view_formats: &[format],
            texture_binding_view_dimension: None,
        });
        self.scroll_scratch = None;
        self.scroll_blits.clear();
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
        self.force_rebuild = true;
        self.bg_count = 0;
        self.glyph_count = 0;
        self.composite_count = 0;
        self.cursor_count = 0;
        self.accum_load_op = LoadOp::Clear(Color::TRANSPARENT);
    }
}

/// Floating-pane occluder in physical pixels for cursor culling.
///
/// `floating_pty` carries the pane *body* rect in logical pixels; the occluder
/// covers the whole floating pane including its title bar, converted with the
/// same `scale_factor` rounding the background vertices use. Pass `None` when
/// no floating pane is visible.
fn fp_occluder(
    floating_pty: Option<(&crate::term::pty::PtyHandle, f32, f32, f32, f32)>,
    scale_factor: f32,
) -> Option<[f32; 4]> {
    floating_pty.map(|(_, x, y, w, h)| fp_occluder_rect(x, y, w, h, scale_factor))
}

/// Whole floating-pane rect (body plus title bar) in physical pixels.
fn fp_occluder_rect(x: f32, y: f32, w: f32, h: f32, scale_factor: f32) -> [f32; 4] {
    [
        (x * scale_factor).round(),
        ((y - FLOATING_PANE_TOP_BAR_HEIGHT) * scale_factor).round(),
        ((x + w) * scale_factor).round(),
        ((y + h) * scale_factor).round(),
    ]
}

/// True when the two `[x0, y0, x1, y1]` rectangles overlap with positive area.
fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

#[cfg(test)]
mod cursor_occlusion_tests {
    use super::{fp_occluder_rect, rects_overlap};

    #[test]
    fn test_overlap_inside() {
        assert!(rects_overlap(
            [10.0, 10.0, 20.0, 20.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_overlap_partial() {
        assert!(rects_overlap(
            [90.0, 90.0, 110.0, 110.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_no_overlap_touching_edge() {
        assert!(!rects_overlap(
            [100.0, 0.0, 110.0, 10.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_no_overlap_apart() {
        assert!(!rects_overlap(
            [200.0, 200.0, 210.0, 210.0],
            [0.0, 0.0, 100.0, 100.0]
        ));
    }

    #[test]
    fn test_occluder_scales_to_physical_pixels_and_covers_title_bar() {
        // Body (10, 40, 100, 100) at 2x: title bar starts 30 logical px above.
        let r = fp_occluder_rect(10.0, 40.0, 100.0, 100.0, 2.0);
        assert_eq!(r, [20.0, 20.0, 220.0, 280.0]);
        // A tiled cursor inside the scaled rect is occluded...
        assert!(rects_overlap([100.0, 100.0, 110.0, 120.0], r));
        // ...one outside is not.
        assert!(!rects_overlap([230.0, 100.0, 240.0, 120.0], r));
    }
}
