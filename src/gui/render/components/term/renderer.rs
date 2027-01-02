use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use navix_bsp_tree::NodeId;
use rustc_hash::{FxHashMap, FxHashSet};
use wgpu::{
    BindGroup, Color, Device, Extent3d, LoadOp, Origin3d, Queue, TexelCopyBufferLayout,
    TexelCopyTextureInfo, Texture, TextureAspect, TextureDimension, TextureFormat, TextureUsages,
    TextureView, TextureViewDescriptor, wgt::TextureDescriptor,
};

use crate::{
    color::SRGB_SUPPORTED,
    gui::{
        Context,
        render::{
            EventListener,
            components::term::{
                BLINK_HALF_PERIOD_MS, BgVertex, CompositeVertex, DirtyResult, DirtyTracker,
                GlyphVertex, HoveredUrl, KittyImageDraw, RtlOverhangTracker, TermPipeline,
                TermShaper,
                overlay::{
                    blink_phase, cursor_screen_row, fp_occluder, push_cursor_vertices,
                    push_helix_overlay_vertices, push_hovered_url_underline,
                    push_progress_bar_vertices,
                },
            },
        },
        text::Atlas,
        widgets::PaneState,
    },
    manifest::TabBarPosition,
    term::{
        pty::{CursorRenderState, PtyHandle},
        scrollback::{Cell, CellExtra, ScrollbackBuffer},
        vte::state::{KittyImage, KittyPlacement},
    },
};

struct CachedKittyTexture {
    data_ptr: usize,
    _texture: Texture,
    bind_group: Arc<BindGroup>,
}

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
    /// Logical rows whose previous frame rendered shaped RTL glyphs which may
    /// overhang their cell band into neighboring rows.
    overhang_trackers: FxHashMap<NodeId, RtlOverhangTracker>,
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
    /// Tracks whether at least one visible pane has an active indeterminate
    /// OSC 9;4;3 progress bar animation that needs VSync-paced redraws.
    pub has_progress_animation: bool,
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
    /// Set when any row read contended with concurrent PTY writes this frame so
    /// the redraw handler schedules an immediate follow-up frame to self-heal.
    pub needs_retry_redraw: bool,
    /// Whether printable ASCII glyphs have been pre-rasterized.
    prewarmed: bool,
    /// Currently hovered URL (when Shift is held over a link in history buffer).
    pub hovered_url: Option<HoveredUrl>,
    /// Ready-to-draw Kitty Graphics image quads for the current frame.
    pub kitty_draws: Vec<KittyImageDraw>,
    /// Cached GPU textures & bind groups keyed by `(pty_id, image_id)`.
    kitty_textures: FxHashMap<(u64, u32), CachedKittyTexture>,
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

fn record_row_overhang(
    trackers: &mut FxHashMap<NodeId, RtlOverhangTracker>,
    node_id: NodeId,
    logical_row: usize,
    cells: &[Cell],
) {
    trackers
        .entry(node_id)
        .or_default()
        .record_row(logical_row, cells);
}

impl TermRenderer {
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        let atlas_size = 8192.min(device.limits().max_texture_dimension_2d);
        let atlas = Atlas::new(device, atlas_size);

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
            overhang_trackers: FxHashMap::default(),
            row_pool: Vec::new(),
            is_dirty: true,
            has_blinking_cursor: false,
            has_progress_animation: false,
            blink_epoch: Instant::now(),
            prev_had_floating: false,
            prev_floating_rect: (0.0, 0.0, 0.0, 0.0),
            last_tab: None,
            last_pane_count: 0,
            last_zoomed: None,
            last_pane_padding: f32::NEG_INFINITY,
            pending_accum_draw: true,
            force_rebuild: true,
            needs_retry_redraw: false,
            prewarmed: false,
            hovered_url: None,
            kitty_draws: Vec::new(),
            kitty_textures: FxHashMap::default(),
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
        floating_pty: Option<(&PtyHandle, f32, f32, f32, f32)>,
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
        self.needs_retry_redraw = false;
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
            let is_alt = sb.is_alt.load(Ordering::Acquire);
            let visible_rows = sb.alt_rows.load(Ordering::Acquire);
            let total = sb.len();
            let reader = if is_alt {
                0
            } else {
                sb.reader.load(Ordering::Acquire).max(0) as usize
            };
            let viewport_start = total.saturating_sub(visible_rows).saturating_sub(reader);
            let viewport_end = viewport_start + visible_rows;
            let subpixel_y = if is_alt {
                0.0
            } else {
                (pty.scroll_accum.get().clamp(0.0, 0.9999) * glyph_wh.1).round()
            };
            let content = pane_state
                .stack_content_rect(*node_id)
                .unwrap_or(stack.bounds);
            let inner_x = (content.x * scale_factor + padding).round();
            let inner_y = (content.y * scale_factor + padding).round();
            let origin = (
                inner_x,
                inner_y,
                content.w * scale_factor,
                content.h * scale_factor,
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
            let is_alt = sb.is_alt.load(Ordering::Acquire);
            let visible_rows = sb.alt_rows.load(Ordering::Acquire);
            let total = sb.len();
            let reader = if is_alt {
                0
            } else {
                sb.reader.load(Ordering::Acquire).max(0) as usize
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

        // Expand row damage around shaped RTL glyph overhang before choosing
        // between incremental and full repaint. ASCII rows have no tracked
        // overhang, so their narrow column ranges remain unchanged.
        for (&node_id, snap) in pane_snaps.iter_mut() {
            let Some(tracker) = self.overhang_trackers.get(&node_id) else {
                continue;
            };
            let dirty = std::mem::replace(&mut snap.dirty, DirtyResult::Clean);
            snap.dirty = tracker.expand_damage(
                dirty,
                snap.sb.cols(),
                snap.viewport_start,
                snap.visible_rows,
            );
        }
        self.overhang_trackers.retain(|node_id, tracker| {
            let Some(snap) = pane_snaps.get(node_id) else {
                return false;
            };
            tracker.retain_visible(
                snap.viewport_start,
                snap.viewport_start.saturating_add(snap.visible_rows),
            );
            true
        });

        // Reset blink & progress animation trackers — re-set if active.
        self.has_blinking_cursor = false;
        self.has_progress_animation = false;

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
            self.rebuild_kitty_images(
                device,
                queue,
                pane_state,
                floating_pty,
                &pane_snaps,
                scale_factor,
                padding,
                fp_padding,
                glyph_wh,
            );
            return;
        }

        // Incremental path: repaint only dirty rows (or only the single pane
        // whose viewport shifted) over the existing accumulation texture,
        // leaving all other clean panes untouched. Requires an opaque primary
        // background so new cell/pane backgrounds cleanly replace old pixels.
        // If a floating pane is visible and a background pane is dirty, do a
        // full rebuild so background rows cannot paint over the floating pane.
        let bg_rgba: [f32; 4] = (&ctx.active_theme().surface.primary.background).into();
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
            self.rebuild_kitty_images(
                device,
                queue,
                pane_state,
                floating_pty,
                &pane_snaps,
                scale_factor,
                padding,
                fp_padding,
                glyph_wh,
            );
            return;
        }

        self.vertices.clear();
        self.scroll_blits.clear();
        self.overhang_trackers.clear();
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

            let content = pane_state
                .stack_content_rect(*node_id)
                .unwrap_or(stack.bounds);
            let pane_left = content.x * scale_factor;
            let pane_right = (content.x + content.w) * scale_factor;
            let pane_top = content.y * scale_factor;
            let pane_bottom = (content.y + content.h) * scale_factor;

            let Some(snap) = pane_snaps.get(node_id) else {
                continue;
            };
            let sb = &snap.sb;
            let cols = sb.cols();
            let is_alt = snap.is_alt;
            let visible_rows = snap.visible_rows;
            let viewport_start = snap.viewport_start;
            let subpixel_y = snap.subpixel_y;
            let grid_bounds = terminal_grid_clip_bounds(
                content.x,
                content.y,
                content.w,
                content.h,
                scale_factor,
                padding,
                cols,
                visible_rows,
                glyph_wh,
            );
            let inner_x = grid_bounds[0];
            let inner_y = grid_bounds[1];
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
            let (snapshot, mut needs_extra, had_contended) =
                sb.read_rows_batched(viewport_start, visible_rows, &mut self.row_pool);
            if had_contended {
                self.force_rebuild = true;
                self.needs_retry_redraw = true;
            }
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
                if row_y >= grid_bounds[3] {
                    break;
                }
                let logical_row = viewport_start + screen_row;
                record_row_overhang(
                    &mut self.overhang_trackers,
                    *node_id,
                    logical_row,
                    sliced_cells,
                );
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

            // ALWAYS clip this pane's bg & glyph vertices to the exact visible
            // cell grid so glyphs, decorations, and backgrounds can never
            // bleed into padding, bottom slack, split borders, or neighbors.
            clip_pane_vertices_to_bounds(
                &mut self.vertices.bg,
                bg_start_idx,
                &mut self.vertices.glyph,
                glyph_start_idx,
                grid_bounds,
            );

            // Progress bar and cursor are rendered in the overlay pass.
            let progress_edge = if ctx.config.window.toolbar {
                ctx.config.tab.position
            } else {
                TabBarPosition::Top
            };
            let mut progress_animating = false;
            push_progress_bar_vertices(
                ctx,
                effective_pane_progress(
                    sb.progress_state.load(Ordering::Acquire),
                    pane_state.is_linux(),
                ),
                pane_left,
                pane_top,
                pane_right - pane_left,
                pane_bottom - pane_top,
                progress_edge,
                scale_factor,
                self.blink_epoch,
                &mut progress_animating,
                &mut self.vertices.cursor,
            );
            if progress_animating {
                self.has_progress_animation = true;
            }
            let is_focused = floating_pty.is_none() && *node_id == pane_state.focused;
            if pty.helix.borrow().is_some() {
                push_helix_overlay_vertices(
                    ctx,
                    pty,
                    sb,
                    viewport_start,
                    visible_rows,
                    inner_x,
                    inner_y + subpixel_y,
                    glyph_wh,
                    scale_factor,
                    grid_bounds,
                    fp_occluder(floating_pty, scale_factor),
                    &mut self.vertices.cursor,
                );
            } else {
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
                        grid_bounds,
                        is_focused,
                        &mut blinking,
                        &mut self.vertices.cursor,
                        fp_occluder(floating_pty, scale_factor),
                    );
                    if blinking {
                        self.has_blinking_cursor = true;
                    }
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
            let fp_glyph_start = self.vertices.glyph.len();
            let fp_left = (fp_body_x * scale_factor).round();
            let fp_top = (fp_body_y * scale_factor).round();
            let fp_w = ((fp_body_x + fp_body_w) * scale_factor).round() - fp_left;
            let fp_h = ((fp_body_y + fp_body_h) * scale_factor).round() - fp_top;
            // The backdrop fills the floating body up to the top-bar edge
            // (including padding) so the underlying pane never shows through
            // the gap. Only cell backgrounds/glyphs emitted afterwards are
            // clipped to the inner viewport.
            let fp_content_bg_start = push_floating_pane_backdrop(
                &mut self.vertices.bg,
                fp_body_x,
                fp_body_y,
                fp_body_w,
                fp_body_h,
                scale_factor,
                bg_rgba,
            );

            let sb = &fp_snap.sb;
            let cols = sb.cols();
            let is_alt = fp_snap.is_alt;
            let visible_rows = fp_snap.visible_rows;
            let viewport_start = fp_snap.viewport_start;
            let fp_grid_bounds = terminal_grid_clip_bounds(
                fp_body_x,
                fp_body_y,
                fp_body_w,
                fp_body_h,
                scale_factor,
                fp_padding,
                cols,
                visible_rows,
                glyph_wh,
            );
            let inner_x = fp_grid_bounds[0];
            let inner_y = fp_grid_bounds[1];

            let (fp_snapshot, fp_needs_extra, fp_contended) =
                sb.read_rows_batched(viewport_start, visible_rows, &mut self.row_pool);
            if fp_contended {
                self.force_rebuild = true;
                self.needs_retry_redraw = true;
            }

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
                // Skip rows that would render outside the floating pane grid.
                if row_y >= fp_grid_bounds[3] {
                    break;
                }
                let logical_row = viewport_start + screen_row;
                record_row_overhang(
                    &mut self.overhang_trackers,
                    u64::MAX as NodeId,
                    logical_row,
                    sliced_cells,
                );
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

            clip_pane_vertices_to_bounds(
                &mut self.vertices.bg,
                fp_content_bg_start,
                &mut self.vertices.glyph,
                fp_glyph_start,
                fp_grid_bounds,
            );

            // Progress bar and cursor for the floating pane (overlay pass).
            let mut progress_animating = false;
            push_progress_bar_vertices(
                ctx,
                sb.progress_state.load(Ordering::Acquire),
                fp_left,
                fp_top,
                fp_w.max(0.0),
                fp_h.max(0.0),
                TabBarPosition::Top,
                scale_factor,
                self.blink_epoch,
                &mut progress_animating,
                &mut self.vertices.cursor,
            );
            if progress_animating {
                self.has_progress_animation = true;
            }
            if fp_pty.helix.borrow().is_some() {
                push_helix_overlay_vertices(
                    ctx,
                    fp_pty,
                    sb,
                    viewport_start,
                    visible_rows,
                    inner_x,
                    inner_y,
                    glyph_wh,
                    scale_factor,
                    fp_grid_bounds,
                    None,
                    &mut self.vertices.cursor,
                );
            } else {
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
                        fp_grid_bounds,
                        true,
                        &mut blinking,
                        &mut self.vertices.cursor,
                        None,
                    );
                    if blinking {
                        self.has_blinking_cursor = true;
                    }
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
        self.rebuild_kitty_images(
            device,
            queue,
            pane_state,
            floating_pty,
            &pane_snaps,
            scale_factor,
            padding,
            fp_padding,
            glyph_wh,
        );
    }

    /// Rebuilds the list of visible Kitty Graphics image quads for the current
    /// frame, uploading any new RGBA textures lazily and pruning unused ones.
    #[allow(clippy::too_many_arguments)]
    fn rebuild_kitty_images(
        &mut self,
        device: &Device,
        queue: &Queue,
        pane_state: &PaneState,
        floating_pty: Option<(&PtyHandle, f32, f32, f32, f32)>,
        pane_snaps: &FxHashMap<u64, PaneFrameSnapshot>,
        scale_factor: f32,
        padding: f32,
        fp_padding: f32,
        glyph_wh: (f32, f32),
    ) {
        self.kitty_draws.clear();

        // Fast path: when no visible pane has ever published Kitty graphics,
        // avoid allocating or locking anything.
        let any_kitty = pane_snaps
            .values()
            .any(|snap| snap.sb.kitty_gen.load(Ordering::Acquire) != 0);
        if !any_kitty {
            if !self.kitty_textures.is_empty() {
                self.kitty_textures.clear();
            }
            return;
        }

        let mut vertices: Vec<CompositeVertex> = Vec::new();
        let mut live_keys: FxHashSet<(u64, u32)> = FxHashSet::default();
        let tex_format = if SRGB_SUPPORTED.load(Ordering::Acquire) {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        };

        let mut push_pane_images = |pty_id: u64,
                                    snap: &PaneFrameSnapshot,
                                    inner_x: f32,
                                    inner_y: f32,
                                    clip_rect: [f32; 4],
                                    is_floating: bool| {
            if snap.sb.kitty_gen.load(Ordering::Acquire) == 0 {
                return;
            }
            let frame_data = Arc::clone(
                &snap
                    .sb
                    .kitty_images
                    .read()
                    .unwrap_or_else(|e| e.into_inner()),
            );
            if frame_data.placements.is_empty() {
                return;
            }

            let mut img_map: FxHashMap<u32, &KittyImage> = FxHashMap::default();
            for img in &frame_data.images {
                img_map.insert(img.id, img);
                live_keys.insert((pty_id, img.id));
            }

            // Sort placements by z-index ascending so higher z draws on top.
            let mut ordered: Vec<&KittyPlacement> = frame_data
                .placements
                .iter()
                .filter(|p| p.is_alt == snap.is_alt)
                .collect();
            ordered.sort_by_key(|p| p.z_index);
            let first_row = snap.sb.first_row();

            let [clip_l, clip_t, clip_r, clip_b] = clip_rect;
            for p in ordered {
                let Some(img) = img_map.get(&p.image_id) else {
                    continue;
                };
                if img.width == 0 || img.height == 0 {
                    continue;
                }

                // Compute destination rect in exact physical pixels:
                // - When `c=`/`r=` are omitted, render 1:1 at the image's native pixel size
                //   (razor-sharp on Retina, matching Kitty & Ghostty).
                // - When only one of `c=`/`r=` is given, preserve aspect ratio.
                let full_w = img.width as f32;
                let full_h = img.height as f32;
                let eff_w = if p.src_w > 0 { p.src_w as f32 } else { full_w };
                let eff_h = if p.src_h > 0 { p.src_h as f32 } else { full_h };
                let (dst_w, dst_h) = match (p.explicit_cols, p.explicit_rows) {
                    (c, r) if c > 0 && r > 0 => (c as f32 * glyph_wh.0, r as f32 * glyph_wh.1),
                    (c, 0) if c > 0 => {
                        let w = c as f32 * glyph_wh.0;
                        let h = if eff_w > 0.0 {
                            w * (eff_h / eff_w)
                        } else {
                            eff_h
                        };
                        (w, h)
                    },
                    (0, r) if r > 0 => {
                        let h = r as f32 * glyph_wh.1;
                        let w = if eff_h > 0.0 {
                            h * (eff_w / eff_h)
                        } else {
                            eff_w
                        };
                        (w, h)
                    },
                    _ => (eff_w, eff_h),
                };
                let Some(rel_row) = kitty_placement_rel_row(p, first_row, snap.viewport_start)
                else {
                    continue;
                };
                let dst_x0 =
                    (inner_x + p.anchor_col as f32 * glyph_wh.0 + p.cell_x_offset as f32).round();
                let dst_y0 = (inner_y
                    + rel_row as f32 * glyph_wh.1
                    + snap.subpixel_y
                    + p.cell_y_offset as f32)
                    .round();
                // If the pane narrowed (e.g. after splitting or resizing) so an
                // auto-sized image would overflow horizontally, scale it down
                // proportionally to fit the available inner pane width.
                let avail_w = (clip_r - dst_x0).max(1.0);
                let (dst_w, dst_h) = if p.explicit_cols == 0
                    && p.explicit_rows == 0
                    && dst_w > avail_w
                    && dst_w > 0.0
                {
                    let scale = avail_w / dst_w;
                    (
                        (dst_w * scale).round().max(1.0),
                        (dst_h * scale).round().max(1.0),
                    )
                } else {
                    (dst_w, dst_h)
                };
                let dst_x1 = dst_x0 + dst_w;
                let dst_y1 = dst_y0 + dst_h;

                // Source UV rect from optional crop.
                let sx0 = (p.src_x as f32 / full_w).clamp(0.0, 1.0);
                let sy0 = (p.src_y as f32 / full_h).clamp(0.0, 1.0);
                let sw = if p.src_w > 0 {
                    (p.src_w as f32 / full_w).clamp(0.0, 1.0 - sx0)
                } else {
                    1.0 - sx0
                };
                let sh = if p.src_h > 0 {
                    (p.src_h as f32 / full_h).clamp(0.0, 1.0 - sy0)
                } else {
                    1.0 - sy0
                };

                // Clip destination rect and adjust UVs proportionally.
                let cx0 = dst_x0.max(clip_l);
                let cy0 = dst_y0.max(clip_t);
                let cx1 = dst_x1.min(clip_r);
                let cy1 = dst_y1.min(clip_b);
                if cx1 <= cx0 || cy1 <= cy0 || dst_w <= 0.0 || dst_h <= 0.0 {
                    continue;
                }
                let u0 = sx0 + ((cx0 - dst_x0) / dst_w) * sw;
                let v0 = sy0 + ((cy0 - dst_y0) / dst_h) * sh;
                let u1 = sx0 + ((cx1 - dst_x0) / dst_w) * sw;
                let v1 = sy0 + ((cy1 - dst_y0) / dst_h) * sh;

                let key = (pty_id, img.id);
                let data_ptr = Arc::as_ptr(&img.rgba) as usize;
                let needs_upload = self
                    .kitty_textures
                    .get(&key)
                    .is_none_or(|c| c.data_ptr != data_ptr);
                if needs_upload {
                    let texture = device.create_texture(&TextureDescriptor {
                        label: Some("term.kitty.image"),
                        size: Extent3d {
                            width: img.width,
                            height: img.height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: TextureDimension::D2,
                        format: tex_format,
                        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    });
                    queue.write_texture(
                        TexelCopyTextureInfo {
                            texture: &texture,
                            mip_level: 0,
                            origin: Origin3d::ZERO,
                            aspect: TextureAspect::All,
                        },
                        &img.rgba,
                        TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(img.width * 4),
                            rows_per_image: Some(img.height),
                        },
                        Extent3d {
                            width: img.width,
                            height: img.height,
                            depth_or_array_layers: 1,
                        },
                    );
                    let view = texture.create_view(&TextureViewDescriptor::default());
                    let bind_group = Arc::new(TermPipeline::image_bind_group(device, &view));
                    self.kitty_textures.insert(
                        key,
                        CachedKittyTexture {
                            data_ptr,
                            _texture: texture,
                            bind_group,
                        },
                    );
                }

                if let Some(cached) = self.kitty_textures.get(&key) {
                    let vertex_index = vertices.len() as u32;
                    vertices.push(CompositeVertex {
                        dst_origin: [cx0, cy0],
                        dst_size: [cx1 - cx0, cy1 - cy0],
                        src_uv_origin: [u0, v0],
                        src_uv_size: [u1 - u0, v1 - v0],
                    });
                    self.kitty_draws.push(KittyImageDraw {
                        bind_group: Arc::clone(&cached.bind_group),
                        vertex_index,
                        is_floating,
                    });
                }
            }
        };

        for (node_id, stack) in &pane_state.stacks {
            if let Some(zoomed) = pane_state.zoomed
                && *node_id != zoomed
            {
                continue;
            }
            let Some(snap) = pane_snaps.get(node_id) else {
                continue;
            };
            let Some(pty) = stack.panes.get(stack.active).and_then(|p| p.pty.as_ref()) else {
                continue;
            };
            let content = pane_state
                .stack_content_rect(*node_id)
                .unwrap_or(stack.bounds);
            let clip_rect = terminal_grid_clip_bounds(
                content.x,
                content.y,
                content.w,
                content.h,
                scale_factor,
                padding,
                snap.sb.cols(),
                snap.visible_rows,
                glyph_wh,
            );
            let inner_x = clip_rect[0];
            let inner_y = clip_rect[1];
            push_pane_images(pty.pty_id.0, snap, inner_x, inner_y, clip_rect, false);
        }

        if let Some((fp_pty, fx, fy, fw, fh)) = floating_pty
            && let Some(snap) = pane_snaps.get(&(u64::MAX as NodeId))
        {
            let clip_rect = terminal_grid_clip_bounds(
                fx,
                fy,
                fw,
                fh,
                scale_factor,
                fp_padding,
                snap.sb.cols(),
                snap.visible_rows,
                glyph_wh,
            );
            let inner_x = clip_rect[0];
            let inner_y = clip_rect[1];
            push_pane_images(fp_pty.pty_id.0, snap, inner_x, inner_y, clip_rect, true);
        }

        self.kitty_textures.retain(|k, _| live_keys.contains(k));

        if !vertices.is_empty() {
            self.pipeline
                .buffers
                .ensure_image_capacity(device, vertices.len());
            queue.write_buffer(
                &self.pipeline.buffers.image,
                0,
                bytemuck::cast_slice(&vertices),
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
        floating_pty: Option<(&PtyHandle, f32, f32, f32, f32)>,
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
            let content = pane_state
                .stack_content_rect(*node_id)
                .unwrap_or(stack.bounds);
            let pane_left = content.x * scale_factor;
            let pane_right = (content.x + content.w) * scale_factor;
            let pane_top = content.y * scale_factor;
            let pane_bottom = (content.y + content.h) * scale_factor;
            let cols = snap.sb.cols();
            let grid_bounds = terminal_grid_clip_bounds(
                content.x,
                content.y,
                content.w,
                content.h,
                scale_factor,
                padding,
                cols,
                snap.visible_rows,
                glyph_wh,
            );
            let inner_x = grid_bounds[0];
            let inner_y = grid_bounds[1];
            let pane_bounds = [
                pane_left.round(),
                pane_top.round(),
                pane_right.round(),
                pane_bottom.round(),
            ];

            // For Scroll, attempt a GPU VRAM-to-VRAM blit of the surviving rows
            // so we only shape the newly revealed row(s). Fall back to per-pane
            // All if row height is fractional or bounds don't permit blitting.
            let mut scroll_fallback_all = false;
            if let DirtyResult::Scroll { delta, .. } = &snap.dirty {
                let row_h = glyph_wh.1.round() as u32;
                let x = grid_bounds[0].clamp(0.0, accum_w_u32 as f32) as u32;
                let right = grid_bounds[2].clamp(0.0, accum_w_u32 as f32) as u32;
                let w = right.saturating_sub(x);
                let top_y = grid_bounds[1].clamp(0.0, accum_h_u32 as f32) as u32;
                let bottom_y = grid_bounds[3].clamp(0.0, accum_h_u32 as f32) as u32;
                let expected_h = (snap.visible_rows as u32).saturating_mul(row_h);
                let avail_h = bottom_y.saturating_sub(top_y);
                let shift_px = (delta.unsigned_abs() as u32).saturating_mul(row_h);
                // Scroll only the exact visible cell-grid rect; the margin clear
                // below owns padding and unused slack, so no stale strip survives.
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

            let full_pane_repaint = matches!(snap.dirty, DirtyResult::All)
                || (matches!(snap.dirty, DirtyResult::Scroll { .. }) && scroll_fallback_all);
            if full_pane_repaint {
                self.overhang_trackers.entry(*node_id).or_default().clear();
                push_pane_full_clear(&mut self.vertices.bg, pane_bounds, bg_rgba);
            } else {
                // Partial/Scroll frames keep surviving rows inside the grid, but
                // padding and bottom slack must still be cleared every frame so
                // prior glyph overhangs can never accumulate there.
                push_pane_margin_clear(&mut self.vertices.bg, pane_bounds, grid_bounds, bg_rgba);
            }
            let bg_start_idx = self.vertices.bg.len();
            let glyph_start_idx = self.vertices.glyph.len();
            let sel = pty.selection.get();
            let sel_ref = if sel.active { Some(&sel) } else { None };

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
                                self.needs_retry_redraw = true;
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
                            record_row_overhang(
                                &mut self.overhang_trackers,
                                *node_id,
                                logical_row,
                                &row_buf,
                            );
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
                    // Full pane repaint over the background clear pushed above;
                    // other clean panes remain untouched.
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
                        let (snapshot, batch_extra, batch_contended) = sb.read_rows_batched(
                            snap.viewport_start,
                            snap.visible_rows,
                            &mut self.row_pool,
                        );
                        if batch_contended {
                            self.force_rebuild = true;
                            self.needs_retry_redraw = true;
                        }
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
                        if row_y >= grid_bounds[3] {
                            break;
                        }
                        let logical_row = snap.viewport_start + screen_row;
                        record_row_overhang(
                            &mut self.overhang_trackers,
                            *node_id,
                            logical_row,
                            sliced_cells,
                        );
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

            clip_pane_vertices_to_bounds(
                &mut self.vertices.bg,
                bg_start_idx,
                &mut self.vertices.glyph,
                glyph_start_idx,
                grid_bounds,
            );
        }

        self.fp_bg_start = self.vertices.bg.len();
        self.fp_glyph_start = self.vertices.glyph.len();

        if let Some((fp_pty, fp_body_x, fp_body_y, fp_body_w, fp_body_h)) = floating_pty
            && let Some(snap) = pane_snaps.get(&(u64::MAX as NodeId))
            && !matches!(snap.dirty, DirtyResult::Clean)
        {
            let cols = snap.sb.cols();
            let grid_bounds = terminal_grid_clip_bounds(
                fp_body_x,
                fp_body_y,
                fp_body_w,
                fp_body_h,
                scale_factor,
                fp_padding,
                cols,
                snap.visible_rows,
                glyph_wh,
            );
            let inner_x = grid_bounds[0];
            let inner_y = grid_bounds[1];
            let fp_pane_bounds = [
                (fp_body_x * scale_factor).round(),
                (fp_body_y * scale_factor).round(),
                ((fp_body_x + fp_body_w) * scale_factor).round(),
                ((fp_body_y + fp_body_h) * scale_factor).round(),
            ];
            let glyph_start_idx = self.vertices.glyph.len();
            let fp_content_bg_start = match &snap.dirty {
                DirtyResult::Partial(_) => push_pane_margin_clear(
                    &mut self.vertices.bg,
                    fp_pane_bounds,
                    grid_bounds,
                    bg_rgba,
                ),
                DirtyResult::All | DirtyResult::Scroll { .. } => push_floating_pane_backdrop(
                    &mut self.vertices.bg,
                    fp_body_x,
                    fp_body_y,
                    fp_body_w,
                    fp_body_h,
                    scale_factor,
                    bg_rgba,
                ),
                DirtyResult::Clean => self.vertices.bg.len(),
            };
            let bg_start_idx = fp_content_bg_start;
            let sel = fp_pty.selection.get();
            let sel_ref = if sel.active { Some(&sel) } else { None };
            if matches!(snap.dirty, DirtyResult::All | DirtyResult::Scroll { .. }) {
                self.overhang_trackers
                    .entry(u64::MAX as NodeId)
                    .or_default()
                    .clear();
            }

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
                            if row_y >= grid_bounds[3] {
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
                                self.needs_retry_redraw = true;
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
                        record_row_overhang(
                            &mut self.overhang_trackers,
                            u64::MAX as NodeId,
                            logical_row,
                            &row_buf,
                        );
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
                    let (snapshot, needs_extra, fp_contended) = snap.sb.read_rows_batched(
                        snap.viewport_start,
                        snap.visible_rows,
                        &mut self.row_pool,
                    );
                    if fp_contended {
                        self.force_rebuild = true;
                        self.needs_retry_redraw = true;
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
                    for (screen_row, row_opt) in snapshot.iter().enumerate().take(snap.visible_rows)
                    {
                        let Some(sliced_cells) = row_opt else {
                            continue;
                        };
                        let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                        if row_y >= grid_bounds[3] {
                            break;
                        }
                        let logical_row = snap.viewport_start + screen_row;
                        record_row_overhang(
                            &mut self.overhang_trackers,
                            u64::MAX as NodeId,
                            logical_row,
                            sliced_cells,
                        );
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

            clip_pane_vertices_to_bounds(
                &mut self.vertices.bg,
                bg_start_idx,
                &mut self.vertices.glyph,
                glyph_start_idx,
                grid_bounds,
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

    /// Recompute only the cursor overlay for a frame where the terminal text
    /// is clean. This avoids rebuilding/shaping every row just to move or blink
    /// the cursor, and reuses the frame's `Arc<ScrollbackBuffer>` snapshots
    /// without acquiring any extra `pty.scrollback` locks.
    #[allow(clippy::too_many_arguments)]
    fn rebuild_cursor_only(
        &mut self,
        ctx: &Context,
        pane_state: &PaneState,
        floating_pty: Option<(&PtyHandle, f32, f32, f32, f32)>,
        pane_snaps: &FxHashMap<u64, PaneFrameSnapshot>,
        scale_factor: f32,
        padding: f32,
        fp_padding: f32,
        glyph_wh: (f32, f32),
    ) {
        let phase = blink_phase(self.blink_epoch);
        self.vertices.cursor.clear();
        self.has_blinking_cursor = false;
        self.has_progress_animation = false;

        for (node_id, stack) in &pane_state.stacks {
            if let Some(zoomed) = pane_state.zoomed
                && *node_id != zoomed
            {
                continue;
            }
            let Some(snap) = pane_snaps.get(node_id) else {
                continue;
            };
            let content = pane_state
                .stack_content_rect(*node_id)
                .unwrap_or(stack.bounds);
            let pane_left = (content.x * scale_factor).round();
            let pane_top = (content.y * scale_factor).round();
            let pane_w = (content.w * scale_factor).round();
            let pane_bottom = (content.y + content.h) * scale_factor;
            let sb = &snap.sb;
            let cols = sb.cols();
            let grid_bounds = terminal_grid_clip_bounds(
                content.x,
                content.y,
                content.w,
                content.h,
                scale_factor,
                padding,
                cols,
                snap.visible_rows,
                glyph_wh,
            );
            let inner_x = grid_bounds[0];
            let inner_y = grid_bounds[1];
            let progress_edge = if ctx.config.window.toolbar {
                ctx.config.tab.position
            } else {
                TabBarPosition::Top
            };
            let mut progress_animating = false;
            push_progress_bar_vertices(
                ctx,
                effective_pane_progress(
                    sb.progress_state.load(Ordering::Acquire),
                    pane_state.is_linux(),
                ),
                pane_left,
                pane_top,
                pane_w,
                pane_bottom - pane_top,
                progress_edge,
                scale_factor,
                self.blink_epoch,
                &mut progress_animating,
                &mut self.vertices.cursor,
            );
            if progress_animating {
                self.has_progress_animation = true;
            }
            if let Some(hovered) = self.hovered_url.as_ref()
                && !snap.is_alt
                && stack
                    .panes
                    .get(stack.active)
                    .and_then(|p| p.pty.as_ref())
                    .is_some_and(|p| p.pty_id.0 == hovered.pty_id)
            {
                push_hovered_url_underline(
                    ctx,
                    hovered,
                    snap.viewport_start,
                    snap.visible_rows,
                    inner_x,
                    inner_y + snap.subpixel_y,
                    grid_bounds[2],
                    grid_bounds[3],
                    glyph_wh,
                    scale_factor,
                    fp_occluder(floating_pty, scale_factor),
                    &mut self.vertices.cursor,
                );
            }
            let pty = stack
                .panes
                .get(stack.active)
                .and_then(|pane| pane.pty.as_ref());
            let helix_active = pty.is_some_and(|pty| pty.helix.borrow().is_some());
            if helix_active && let Some(pty) = pty {
                push_helix_overlay_vertices(
                    ctx,
                    pty,
                    sb,
                    snap.viewport_start,
                    snap.visible_rows,
                    inner_x,
                    inner_y + snap.subpixel_y,
                    glyph_wh,
                    scale_factor,
                    grid_bounds,
                    fp_occluder(floating_pty, scale_factor),
                    &mut self.vertices.cursor,
                );
                continue;
            }
            let cursor = CursorRenderState::from_scrollback(sb);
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
                grid_bounds,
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

        if let Some((fp_pty, fp_body_x, fp_body_y, fp_body_w, fp_body_h)) = floating_pty
            && let Some(snap) = pane_snaps.get(&(u64::MAX as NodeId))
        {
            let sb = &snap.sb;
            let cols = sb.cols();
            let fp_grid_bounds = terminal_grid_clip_bounds(
                fp_body_x,
                fp_body_y,
                fp_body_w,
                fp_body_h,
                scale_factor,
                fp_padding,
                cols,
                snap.visible_rows,
                glyph_wh,
            );
            let inner_x = fp_grid_bounds[0];
            let inner_y = fp_grid_bounds[1];
            let mut progress_animating = false;
            push_progress_bar_vertices(
                ctx,
                sb.progress_state.load(Ordering::Acquire),
                (fp_body_x * scale_factor).round(),
                (fp_body_y * scale_factor).round(),
                (fp_body_w * scale_factor).round(),
                (fp_body_h * scale_factor).round(),
                TabBarPosition::Top,
                scale_factor,
                self.blink_epoch,
                &mut progress_animating,
                &mut self.vertices.cursor,
            );
            if progress_animating {
                self.has_progress_animation = true;
            }
            if let Some(hovered) = self.hovered_url.as_ref()
                && !snap.is_alt
                && fp_pty.pty_id.0 == hovered.pty_id
            {
                push_hovered_url_underline(
                    ctx,
                    hovered,
                    snap.viewport_start,
                    snap.visible_rows,
                    inner_x,
                    inner_y,
                    fp_grid_bounds[2],
                    fp_grid_bounds[3],
                    glyph_wh,
                    scale_factor,
                    None,
                    &mut self.vertices.cursor,
                );
            }
            if fp_pty.helix.borrow().is_some() {
                push_helix_overlay_vertices(
                    ctx,
                    fp_pty,
                    sb,
                    snap.viewport_start,
                    snap.visible_rows,
                    inner_x,
                    inner_y,
                    glyph_wh,
                    scale_factor,
                    fp_grid_bounds,
                    None,
                    &mut self.vertices.cursor,
                );
            } else {
                let cursor = CursorRenderState::from_scrollback(sb);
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
                        fp_grid_bounds,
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
        }

        self.cursor_count = self.vertices.cursor.len();
    }

    /// Remove dirty trackers for stacks that no longer exist.
    /// Called from PaneOperator when a pane split is closed.
    pub fn prune_dirty_tracker(&mut self, pane_state: &PaneState) {
        self.dirty_trackers
            .retain(|node_id, _| *node_id == u64::MAX || pane_state.stacks.contains_key(node_id));
        self.overhang_trackers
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

    /// Exact remaining delay until the next cursor blink phase flip, keeping
    /// blink cadence phase-locked even when unrelated redraws occur mid-cycle.
    pub fn next_blink_delay(&self) -> Duration {
        let elapsed = self.blink_epoch.elapsed().as_millis();
        let rem = (BLINK_HALF_PERIOD_MS - (elapsed % BLINK_HALF_PERIOD_MS)).max(16) as u64;
        Duration::from_millis(rem)
    }

    /// Clears caches after font/glyph metric changes.
    pub fn clear_caches(&mut self) {
        self.shaper.clear();
        self.dirty_trackers.clear();
        self.overhang_trackers.clear();
        self.is_dirty = true;
        self.row_pool.clear();
        self.force_rebuild = true;
        self.prewarmed = false;
    }
}

/// Resolves a Kitty placement's row relative to the current viewport.
/// Main-screen anchors are absolute scrollback rows (stored before evictions,
/// so they must be offset by `first_row`); alternate-screen anchors are already
/// 0-based screen rows.
fn kitty_placement_rel_row(
    placement: &KittyPlacement,
    first_row: usize,
    viewport_start: usize,
) -> Option<isize> {
    if placement.is_alt {
        Some(placement.anchor_row as isize)
    } else {
        let logical_anchor = placement.anchor_row.checked_sub(first_row)?;
        Some(logical_anchor as isize - viewport_start as isize)
    }
}

/// Pushes the opaque backdrop covering the entire floating pane body (from
/// directly below the top bar through its padding) and returns the index where
/// terminal cell vertices begin. The backdrop must stay outside inner-viewport
/// clipping so underlying panes never show through the padding gap.
fn push_floating_pane_backdrop(
    bg: &mut Vec<BgVertex>,
    body_x: f32,
    body_y: f32,
    body_w: f32,
    body_h: f32,
    scale_factor: f32,
    mut color: [f32; 4],
) -> usize {
    let left = (body_x * scale_factor).round();
    let top = (body_y * scale_factor).round();
    let width = ((body_x + body_w) * scale_factor).round() - left;
    let height = ((body_y + body_h) * scale_factor).round() - top;
    color[3] = 1.0;
    bg.push(BgVertex {
        origin: [left, top],
        size: [width.max(0.0), height.max(0.0)],
        color,
    });
    bg.len()
}

/// Returns the exact physical rectangle occupied by the visible terminal cell
/// grid inside a pane: the inner viewport bounded by the actual cell columns
/// and rows. This excludes top/bottom padding, unused floor-remainder slack,
/// and leaves no room for quads to linger outside the visible rows.
#[allow(clippy::too_many_arguments)]
fn terminal_grid_clip_bounds(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale_factor: f32,
    padding: f32,
    cols: usize,
    visible_rows: usize,
    glyph_wh: (f32, f32),
) -> [f32; 4] {
    let (left, inner_top, right, inner_bottom) =
        inner_viewport_clip_bounds(x, y, w, h, scale_factor, padding);
    let grid_right = (left + cols as f32 * glyph_wh.0).round().min(right);
    let grid_height = (visible_rows as f32 * glyph_wh.1).round();
    // Keep the grid anchored at the configured padding on every side. Any
    // floor-remainder slack stays at the bottom/right instead of shifting the
    // grid and making padding depend on the pane size.
    let top = inner_top;
    let grid_bottom = (top + grid_height).min(inner_bottom);
    [left, top, grid_right.max(left), grid_bottom.max(top)]
}

/// Splits the area between a full pane body rectangle and the visible cell
/// grid into non-overlapping margin strips (top, bottom, left, right). Used to
/// clear padding and leftover slack on incremental frames without touching
/// the surviving rows inside the scroll-blitted grid.
fn pane_margin_rects(pane: [f32; 4], grid: [f32; 4]) -> Vec<[f32; 4]> {
    let [pl, pt, pr, pb] = pane;
    let [gl, gt, gr, gb] = grid;
    let gl = gl.clamp(pl, pr);
    let gr = gr.clamp(pl, pr);
    let gt = gt.clamp(pt, pb);
    let gb = gb.clamp(pt, pb);
    let mut rects = Vec::with_capacity(4);
    if gt > pt {
        rects.push([pl, pt, pr, gt]);
    }
    if gb < pb {
        rects.push([pl, gb, pr, pb]);
    }
    if gl > pl && gb > gt {
        rects.push([pl, gt, gl, gb]);
    }
    if gr < pr && gb > gt {
        rects.push([gr, gt, pr, gb]);
    }
    rects
}

/// Pushes opaque background strips covering the pane's padding and bottom
/// slack outside the exact visible grid rectangle, returning the next bg
/// index so subsequent cell vertices can still be clipped to the grid.
fn push_pane_margin_clear(
    bg: &mut Vec<BgVertex>,
    pane: [f32; 4],
    grid: [f32; 4],
    mut color: [f32; 4],
) -> usize {
    color[3] = 1.0;
    for [x0, y0, x1, y1] in pane_margin_rects(pane, grid) {
        let w = x1 - x0;
        let h = y1 - y0;
        if w > 0.0 && h > 0.0 {
            bg.push(BgVertex {
                origin: [x0, y0],
                size: [w, h],
                color,
            });
        }
    }
    bg.len()
}

/// Pushes an opaque background rectangle covering the entire pane body,
/// including padding and floor-remainder slack, before a full pane repaint.
fn push_pane_full_clear(bg: &mut Vec<BgVertex>, bounds: [f32; 4], mut color: [f32; 4]) -> usize {
    color[3] = 1.0;
    let w = (bounds[2] - bounds[0]).max(0.0);
    let h = (bounds[3] - bounds[1]).max(0.0);
    if w > 0.0 && h > 0.0 {
        bg.push(BgVertex {
            origin: [bounds[0], bounds[1]],
            size: [w, h],
            color,
        });
    }
    bg.len()
}

/// Returns the physical inner terminal viewport bounds for a pane body after
/// subtracting configured padding. Terminal cell backgrounds and glyphs are
/// clipped to this rect so they cannot bleed into padding or split borders.
fn inner_viewport_clip_bounds(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale_factor: f32,
    padding: f32,
) -> (f32, f32, f32, f32) {
    let left = (x * scale_factor + padding).round();
    let top = (y * scale_factor + padding).round();
    let right = ((x + w) * scale_factor - padding).round();
    let bottom = ((y + h) * scale_factor - padding).round();
    (left, top, right.max(left), bottom.max(top))
}

/// Clips background and glyph vertices emitted for a single pane strictly to
/// a single physical-pixel rectangle so no content can bleed into padding,
/// slack, adjacent panes, or stale accumulation pixels. Bounds are snapped to
/// integer physical pixels so fractional scale factors leave no slivers.
fn clip_pane_vertices_to_bounds(
    bg: &mut [BgVertex],
    bg_start: usize,
    glyph: &mut Vec<GlyphVertex>,
    glyph_start: usize,
    bounds: [f32; 4],
) {
    let [left, top, right, bottom] = bounds.map(f32::round);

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

    // Glyph quads must be clipped to the visible grid bounds (with UVs
    // adjusted to the visible sub-rect), not merely culled when fully outside.
    // Otherwise partial rows or overflow glyphs bleed slivers into padding,
    // bottom slack, or adjacent panes on incremental redraws.
    let mut write = 0usize;
    let len = glyph.len() - glyph_start;
    for read in 0..len {
        let mut g = glyph[glyph_start + read];
        let gx0 = g.origin[0];
        let gy0 = g.origin[1];
        let gx1 = gx0 + g.size[0];
        let gy1 = gy0 + g.size[1];
        if gx1 <= left || gx0 >= right || gy1 <= top || gy0 >= bottom {
            continue;
        }
        let cx0 = gx0.max(left);
        let cy0 = gy0.max(top);
        let cx1 = gx1.min(right);
        let cy1 = gy1.min(bottom);
        if cx1 <= cx0 || cy1 <= cy0 || g.size[0] <= 0.0 || g.size[1] <= 0.0 {
            continue;
        }
        let u0 = g.uv[0] + ((cx0 - gx0) / g.size[0]) * (g.uv[2] - g.uv[0]);
        let v0 = g.uv[1] + ((cy0 - gy0) / g.size[1]) * (g.uv[3] - g.uv[1]);
        let u1 = g.uv[0] + ((cx1 - gx0) / g.size[0]) * (g.uv[2] - g.uv[0]);
        let v1 = g.uv[1] + ((cy1 - gy0) / g.size[1]) * (g.uv[3] - g.uv[1]);
        g.origin = [cx0, cy0];
        g.size = [cx1 - cx0, cy1 - cy0];
        g.uv = [u0, v0, u1, v1];
        glyph[glyph_start + write] = g;
        write += 1;
    }
    glyph.truncate(glyph_start + write);
}

/// Returns the packed OSC 9;4 progress bar value for a pane, showing an
/// indeterminate pulsing bar on Linux Machine tabs while Docker is installing
/// or starting in the background (without overriding an explicit pane progress
/// bar or touching normal host tabs).
fn effective_pane_progress(pane_progress: u16, is_linux: bool) -> u16 {
    #[cfg(target_os = "macos")]
    let docker_busy = crate::linux_vm::client::is_docker_setup_in_progress();
    #[cfg(not(target_os = "macos"))]
    let docker_busy = false;
    effective_pane_progress_with_docker(pane_progress, is_linux, docker_busy)
}

fn effective_pane_progress_with_docker(
    pane_progress: u16,
    is_linux: bool,
    docker_busy: bool,
) -> u16 {
    if pane_progress == 0 && is_linux && docker_busy {
        3u16 << 8
    } else {
        pane_progress
    }
}

#[cfg(test)]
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
    clip_pane_vertices_to_bounds(bg, bg_start, glyph, glyph_start, [left, top, right, bottom]);
}

impl EventListener for TermRenderer {
    fn on_config(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {
        self.shaper.clear();
        self.prewarmed = false;
        self.force_rebuild = true;
    }

    fn on_theme(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {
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
        self.overhang_trackers.clear();
        self.is_dirty = true;
        self.force_rebuild = true;
        self.bg_count = 0;
        self.glyph_count = 0;
        self.composite_count = 0;
        self.cursor_count = 0;
        self.accum_load_op = LoadOp::Clear(Color::TRANSPARENT);
    }
}

#[cfg(test)]
mod clipping_tests {
    use super::*;

    #[test]
    fn kitty_placement_rows_follow_scrollback_eviction_and_alt_screen() {
        let base = KittyPlacement {
            image_id: 1,
            placement_id: 0,
            anchor_row: 100,
            anchor_col: 0,
            is_alt: false,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            cell_x_offset: 0,
            cell_y_offset: 0,
            cols: 1,
            rows: 1,
            explicit_cols: 1,
            explicit_rows: 1,
            z_index: 0,
            saved_line: None,
            saved_row_in_line: 0,
        };
        // Main-screen anchors are absolute: after 20 rows were evicted, row
        // 100 is logical row 80; with viewport_start 70 it renders at row 10.
        assert_eq!(kitty_placement_rel_row(&base, 20, 70), Some(10));
        assert_eq!(kitty_placement_rel_row(&base, 101, 70), None);

        let alt = KittyPlacement {
            anchor_row: 3,
            is_alt: true,
            ..base
        };
        assert_eq!(
            kitty_placement_rel_row(&alt, 20, 70),
            Some(3),
            "alt-screen anchors are already screen-relative"
        );
    }

    #[test]
    fn incremental_row_redraw_clips_glyph_slivers_at_pane_bottom() {
        // Physical pane bounds; the last visible row starts 4px above the
        // bottom edge so its glyph quad spills 32px below the separator.
        let left = 20.0;
        let top = 40.0;
        let right = 500.0;
        let bottom = 400.0;
        let cell_h = 36.0;
        let last_row_y = bottom - 4.0;

        let mut bg = vec![BgVertex {
            origin: [left, last_row_y],
            size: [right - left, cell_h],
            color: [0.0, 0.0, 0.0, 1.0],
        }];
        let mut glyph = vec![
            // Full row above: untouched.
            GlyphVertex {
                origin: [left, last_row_y - cell_h],
                size: [10.0, cell_h],
                uv: [0.0, 0.0, 0.25, 1.0],
                color: [1.0, 1.0, 1.0, 1.0],
                flags: [0.0; 4],
            },
            // Last row crossing pane_bottom: must be clipped, not emitted whole.
            GlyphVertex {
                origin: [left + 10.0, last_row_y],
                size: [10.0, cell_h],
                uv: [0.25, 0.0, 0.5, 1.0],
                color: [1.0, 1.0, 1.0, 1.0],
                flags: [0.0; 4],
            },
            // Row entirely below pane_bottom: must be culled.
            GlyphVertex {
                origin: [left + 20.0, last_row_y + cell_h],
                size: [10.0, cell_h],
                uv: [0.5, 0.0, 0.75, 1.0],
                color: [1.0, 1.0, 1.0, 1.0],
                flags: [0.0; 4],
            },
        ];

        clip_pane_vertices(&mut bg, 0, &mut glyph, 0, left, top, right, bottom);

        assert_eq!(
            bg[0].origin[1] + bg[0].size[1],
            bottom,
            "row background must stop at pane bottom"
        );
        assert_eq!(glyph.len(), 2, "below-pane glyph must be culled");
        assert_eq!(
            glyph[1].origin[1] + glyph[1].size[1],
            bottom,
            "clipped glyph must not bleed below pane bottom"
        );
        // UV must follow the clipped geometry so the visible top 4px of the
        // glyph maps to the top 4/36 of the atlas tile (no stretching).
        let expected_v1 = 4.0 / cell_h;
        assert!(
            (glyph[1].uv[3] - expected_v1).abs() < 1e-5,
            "clipped UV v1={} expected {expected_v1}",
            glyph[1].uv[3]
        );
        assert_eq!(glyph[1].uv[0], 0.25);
        assert_eq!(glyph[1].uv[1], 0.0);
        assert_eq!(glyph[1].uv[2], 0.5);
        assert_eq!(
            glyph[0].origin[1] + glyph[0].size[1],
            last_row_y,
            "fully visible row above must be unchanged"
        );
    }

    #[test]
    fn incremental_separator_row_repaint_leaves_no_slivers_below_it() {
        use crate::term::{
            pty::Selection,
            scrollback::{Cell, ScrollbackBuffer},
        };

        // Simulate an OpenCode-style UI: a diff panel, a separator row of
        // box/text glyphs, and an input row below it. Only the separator row
        // is dirtied on the incremental frame (e.g. the diff panel shrank).
        let cols = 12;
        let visible = 4;
        let glyph_h = 36.0;
        let sb = ScrollbackBuffer::new(cols, visible, 100);
        for _ in 0..visible {
            sb.push_blank(Cell::BLANK);
        }
        let mut tracker = DirtyTracker::new();
        let origin = (20.0, 40.0, 240.0, 180.0);
        let no_sel = Selection::default();
        assert!(matches!(
            tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin),
            DirtyResult::All
        ));

        let separator_row = 2;
        sb.with_row_mut(separator_row, |row| {
            for cell in row.iter_mut() {
                cell.ch = ' ';
            }
        });
        let dirty_rows = match tracker.check_with_state(&sb, 0, visible, 1, no_sel, 0.0, origin) {
            DirtyResult::Partial(rows) => rows,
            other => panic!("expected Partial dirty rows, got {other:?}"),
        };
        assert_eq!(dirty_rows, vec![(separator_row, 0, cols)]);

        // Physical pane content ends 4px before the separator row's bottom,
        // matching a non-integral row-height / content-height ratio.
        let inner_y = 40.0;
        let pane_bottom = inner_y + separator_row as f32 * glyph_h + glyph_h - 4.0;
        let row_y = inner_y + separator_row as f32 * glyph_h;
        let bg_y = row_y.round();
        let bg_h = ((row_y + glyph_h).round() - bg_y).max(1.0);

        let mut bg = vec![BgVertex {
            origin: [20.0, bg_y],
            size: [240.0, bg_h],
            color: [0.0, 0.0, 0.0, 1.0],
        }];
        // Stale separator glyph from the previous frame that extends below
        // the pane's physical bottom edge.
        let mut glyph = vec![GlyphVertex {
            origin: [20.0, row_y],
            size: [10.0, glyph_h],
            uv: [0.0, 0.0, 0.1, 1.0],
            color: [1.0; 4],
            flags: [0.0; 4],
        }];
        clip_pane_vertices(&mut bg, 0, &mut glyph, 0, 20.0, 40.0, 260.0, pane_bottom);

        assert_eq!(bg[0].origin[1] + bg[0].size[1], pane_bottom);
        assert_eq!(glyph.len(), 1);
        assert_eq!(
            glyph[0].origin[1] + glyph[0].size[1],
            pane_bottom,
            "stale separator glyph must be clipped flush at the pane bottom"
        );
        assert!((glyph[0].uv[3] - 32.0 / glyph_h).abs() < 1e-5);
    }

    #[test]
    fn clip_pane_vertices_snaps_subpixel_bounds_to_physical_pixels() {
        let mut bg = vec![BgVertex {
            origin: [10.0, 10.0],
            size: [100.0, 100.0],
            color: [0.0; 4],
        }];
        let mut glyph = vec![GlyphVertex {
            origin: [12.0, 12.0],
            size: [10.0, 90.0],
            uv: [0.0, 0.0, 0.1, 1.0],
            color: [1.0; 4],
            flags: [0.0; 4],
        }];
        // Fractional physical clip bounds (e.g. 1.25x scale) must snap to
        // integers so no half-pixel slivers survive on row boundaries.
        clip_pane_vertices(&mut bg, 0, &mut glyph, 0, 10.2, 10.2, 110.4, 90.4);
        assert_eq!(bg[0].origin, [10.0, 10.0]);
        assert_eq!(bg[0].size, [100.0, 80.0]);
        assert_eq!(glyph[0].origin, [12.0, 12.0]);
        assert_eq!(glyph[0].size, [10.0, 78.0]);
    }

    #[test]
    fn inner_viewport_clip_prevents_glyphs_and_backgrounds_crossing_pane_padding() {
        let bounds = inner_viewport_clip_bounds(10.0, 20.0, 100.0, 80.0, 2.0, 4.0);
        assert_eq!(bounds, (24.0, 44.0, 216.0, 196.0));

        let mut bg = vec![BgVertex {
            origin: [20.0, 40.0],
            size: [200.0, 160.0],
            color: [0.0; 4],
        }];
        let mut glyph = vec![GlyphVertex {
            origin: [210.0, 50.0],
            size: [40.0, 30.0],
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [1.0; 4],
            flags: [0.0; 4],
        }];
        clip_pane_vertices(
            &mut bg, 0, &mut glyph, 0, bounds.0, bounds.1, bounds.2, bounds.3,
        );
        assert_eq!(bg[0].origin, [24.0, 44.0]);
        assert_eq!(bg[0].size, [192.0, 152.0]);
        assert_eq!(glyph.len(), 1);
        assert_eq!(glyph[0].origin, [210.0, 50.0]);
        assert_eq!(glyph[0].size, [6.0, 30.0]);
        assert_eq!(glyph[0].uv, [0.0, 0.0, 0.15, 1.0]);
    }

    #[test]
    fn visible_grid_clip_excludes_padding_and_unused_bottom_slack() {
        let bounds =
            terminal_grid_clip_bounds(0.0, 41.0, 800.0, 500.0, 2.0, 16.0, 80, 28, (17.0, 34.0));
        assert_eq!(bounds, [16.0, 98.0, 1376.0, 1050.0]);

        // Glyphs from a top partial row above the grid and from a bottom row
        // spilling into padding/slack must be clipped to the exact cell grid.
        let mut bg = vec![BgVertex {
            origin: [16.0, 60.0],
            size: [1360.0, 1100.0],
            color: [0.0; 4],
        }];
        let mut glyph = vec![
            GlyphVertex {
                origin: [20.0, 70.0],
                size: [10.0, 40.0],
                uv: [0.0, 0.0, 1.0, 1.0],
                color: [1.0; 4],
                flags: [0.0; 4],
            },
            GlyphVertex {
                origin: [20.0, 1030.0],
                size: [10.0, 60.0],
                uv: [0.0, 0.0, 1.0, 1.0],
                color: [1.0; 4],
                flags: [0.0; 4],
            },
        ];
        clip_pane_vertices_to_bounds(&mut bg, 0, &mut glyph, 0, bounds);
        assert_eq!(bg[0].origin, [16.0, 98.0]);
        assert_eq!(bg[0].size, [1360.0, 952.0]);
        assert_eq!(glyph.len(), 2);
        assert_eq!(glyph[0].origin, [20.0, 98.0]);
        assert_eq!(glyph[0].size, [10.0, 12.0]);
        assert_eq!(glyph[1].origin, [20.0, 1030.0]);
        assert_eq!(glyph[1].size, [10.0, 20.0]);
    }

    #[test]
    fn grid_clip_origin_stays_at_configured_padding_across_pane_sizes() {
        let expected_left = 10.0 * 2.0 + 16.0;
        let expected_top = 41.0 * 2.0 + 16.0;
        for (h, rows) in [(500.0, 28), (560.0, 31), (620.0, 35)] {
            let bounds =
                terminal_grid_clip_bounds(10.0, 41.0, 800.0, h, 2.0, 16.0, 80, rows, (17.0, 34.0));
            assert_eq!(bounds[0], expected_left);
            assert_eq!(bounds[1], expected_top);
        }
        for (w, cols) in [(600.0, 30), (700.0, 36), (800.0, 42)] {
            let bounds =
                terminal_grid_clip_bounds(10.0, 41.0, w, 500.0, 2.0, 16.0, cols, 28, (17.0, 34.0));
            assert_eq!(bounds[0], expected_left);
            assert_eq!(bounds[1], expected_top);
        }
    }

    #[test]
    fn full_pane_clear_covers_padding_and_slack() {
        let mut bg = Vec::new();
        let end = push_pane_full_clear(&mut bg, [0.0, 82.0, 1600.0, 1082.0], [0.1, 0.2, 0.3, 0.0]);
        assert_eq!(end, 1);
        assert_eq!(bg[0].origin, [0.0, 82.0]);
        assert_eq!(bg[0].size, [1600.0, 1000.0]);
        assert_eq!(bg[0].color, [0.1, 0.2, 0.3, 1.0]);
    }

    #[test]
    fn pane_margin_clear_covers_padding_and_slack_without_touching_grid() {
        let pane = [0.0, 82.0, 1600.0, 1082.0];
        let grid = [16.0, 98.0, 1376.0, 1050.0];
        let rects = pane_margin_rects(pane, grid);
        let area = |r: [f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
        let covered: f32 = rects.iter().map(|&r| area(r)).sum();
        let expected = area(pane) - area(grid);
        assert!(
            (covered - expected).abs() < 1e-3,
            "covered {covered} expected {expected}"
        );
        for r in rects {
            assert!(r[0] >= pane[0] && r[1] >= pane[1] && r[2] <= pane[2] && r[3] <= pane[3]);
            let overlaps_grid =
                r[0] < grid[2] && r[2] > grid[0] && r[1] < grid[3] && r[3] > grid[1];
            assert!(
                !overlaps_grid,
                "clear rect {r:?} must not overwrite visible grid rows"
            );
        }
    }

    #[test]
    fn floating_pane_backdrop_stays_unclipped_so_padding_gap_is_opaque() {
        // Floating body starts directly below the top bar (logical y=30).
        let (body_x, body_y, body_w, body_h) = (10.0, 30.0, 100.0, 80.0);
        let scale = 2.0;
        let padding = 4.0 * scale;
        let bounds = inner_viewport_clip_bounds(body_x, body_y, body_w, body_h, scale, padding);

        let mut bg = Vec::new();
        let content_start = push_floating_pane_backdrop(
            &mut bg,
            body_x,
            body_y,
            body_w,
            body_h,
            scale,
            [0.1, 0.2, 0.3, 0.0],
        );
        bg.push(BgVertex {
            origin: [bounds.0, bounds.1],
            size: [500.0, 500.0],
            color: [0.4; 4],
        });
        let mut glyph = vec![GlyphVertex {
            origin: [bounds.2 - 2.0, bounds.1],
            size: [20.0, 20.0],
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [1.0; 4],
            flags: [0.0; 4],
        }];

        clip_pane_vertices(
            &mut bg,
            content_start,
            &mut glyph,
            0,
            bounds.0,
            bounds.1,
            bounds.2,
            bounds.3,
        );

        assert_eq!(bg[0].origin, [20.0, 60.0]);
        assert_eq!(bg[0].size, [200.0, 160.0]);
        assert_eq!(bg[0].color, [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(bg[1].origin, [bounds.0, bounds.1]);
        assert_eq!(
            bg[1].size,
            [bounds.2 - bounds.0, bounds.3 - bounds.1],
            "terminal cell backgrounds still clip to the inner viewport"
        );
        assert_eq!(glyph[0].origin, [bounds.2 - 2.0, bounds.1]);
        assert_eq!(glyph[0].size, [2.0, 20.0]);
    }

    #[test]
    fn linux_panes_show_indeterminate_progress_while_docker_installs() {
        assert_eq!(
            effective_pane_progress_with_docker(0, true, true),
            3u16 << 8
        );
        assert_eq!(effective_pane_progress_with_docker(0, true, false), 0);
        assert_eq!(effective_pane_progress_with_docker(0, false, true), 0);
        // Explicit pane OSC 9;4 progress takes precedence over Docker install bar.
        let explicit = (1u16 << 8) | 42;
        assert_eq!(
            effective_pane_progress_with_docker(explicit, true, true),
            explicit
        );
    }
}
