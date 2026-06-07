use rustc_hash::{FxHashMap, FxHashSet};
use wgpu::{
    Color, Device, Extent3d, LoadOp, Queue, Texture, TextureDimension, TextureFormat,
    TextureUsages, TextureView, TextureViewDescriptor, wgt::TextureDescriptor,
};
use zepix_bsp_tree::NodeId;

use crate::gui::{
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
};

pub struct TermRenderer {
    pub pipeline: TermPipeline,
    pub accum_texture: Texture,
    pub accum_view: TextureView,
    pub accum_load_op: LoadOp<Color>,
    pub bg_count: usize,
    pub glyph_count: usize,
    pub composite_count: usize,
    atlas: Atlas,
    shaper: TermShaper,
    dirty_trackers: FxHashMap<NodeId, DirtyTracker>,
    vertices: Vertices,
}

struct Vertices {
    bg: Vec<BgVertex>,
    glyph: Vec<GlyphVertex>,
    composite: Vec<CompositeVertex>,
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
            dirty_trackers: FxHashMap::default(),
            vertices: Vertices::new(),
            bg_count: 0,
            glyph_count: 0,
            composite_count: 0,
            accum_texture,
            accum_view,
            atlas,
        }
    }

    pub fn render(
        &mut self,
        ctx: &Context,
        device: &Device,
        queue: &Queue,
        pane_state: &PaneState,
    ) {
        self.vertices.clear();

        let scale_factor = ctx.screen.scale_factor;
        let padding = ctx.config.pane.padding as f32 * scale_factor;
        let glyph_wh = (
            ctx.glyph_size.0 * scale_factor,
            ctx.glyph_size.1 * scale_factor,
        );
        let accum_w = ctx.screen.width as f32;
        let accum_h = ctx.screen.height as f32;

        let mut dirty = false;
        for (node_id, stack) in &pane_state.stacks {
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };

            let inner_x = stack.bounds.x * scale_factor + padding;
            let inner_y = stack.bounds.y * scale_factor + padding;
            let inner_w = stack.bounds.w * scale_factor - 2.0 * padding;
            let inner_h = stack.bounds.h * scale_factor - 2.0 * padding;

            let visible_rows = (inner_h / glyph_wh.1).max(1.0) as usize;
            let cols = pty.scrollback.cols();
            let total = pty.scrollback.len();
            let viewport_start = total.saturating_sub(visible_rows);
            let viewport_end = total;

            let tracker = self
                .dirty_trackers
                .entry(*node_id)
                .or_insert_with(DirtyTracker::new);

            match tracker.check(pty.scrollback.as_ref(), viewport_start, viewport_end) {
                DirtyResult::All => {
                    dirty = true;
                    for screen_row in 0..visible_rows {
                        let logical = viewport_start + screen_row;
                        let Some(row_view) = pty.scrollback.read_row(logical) else {
                            continue;
                        };
                        let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                        let (bg, glyph) = self.shaper.shape_row(
                            ctx,
                            queue,
                            &mut self.atlas,
                            row_view.cells,
                            row_y,
                            glyph_wh,
                            cols,
                            inner_x,
                        );
                        self.vertices.bg.extend(bg);
                        self.vertices.glyph.extend(glyph);
                    }
                },
                DirtyResult::Partial(rows) => {
                    dirty = true;
                    for logical in rows {
                        let Some(row_view) = pty.scrollback.read_row(logical) else {
                            continue;
                        };
                        let screen_row = logical - viewport_start;
                        let row_y = inner_y + screen_row as f32 * glyph_wh.1;
                        let (bg, glyph) = self.shaper.shape_row(
                            ctx,
                            queue,
                            &mut self.atlas,
                            row_view.cells,
                            row_y,
                            glyph_wh,
                            cols,
                            inner_x,
                        );
                        self.vertices.bg.extend(bg);
                        self.vertices.glyph.extend(glyph);
                    }
                },
                DirtyResult::Clean => {},
            }

            self.vertices.composite.push(CompositeVertex {
                dst_origin: [stack.bounds.x * scale_factor, stack.bounds.y * scale_factor],
                dst_size: [stack.bounds.w * scale_factor, stack.bounds.h * scale_factor],
                src_uv_origin: [inner_x / accum_w, inner_y / accum_h],
                src_uv_size: [inner_w / accum_w, inner_h / accum_h],
            });
        }

        if dirty {
            self.accum_load_op = LoadOp::Load;
        }

        self.bg_count = self.vertices.bg.len();
        self.glyph_count = self.vertices.glyph.len();
        self.composite_count = self.vertices.composite.len();

        self.pipeline.buffers.ensure_capacity(
            device,
            self.bg_count,
            self.glyph_count,
            self.composite_count,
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
    }

    /// Remove dirty trackers for stacks that no longer exist.
    /// Called from PaneOperator when a pane split is closed.
    pub fn prune_dirty_tracker(&mut self, pane_state: &PaneState) {
        let active: FxHashSet<NodeId> = pane_state.stacks.keys().copied().collect();
        self.dirty_trackers.retain(|k, _| active.contains(k));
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
        self.accum_load_op = LoadOp::Clear(Color::TRANSPARENT);
    }
}

impl Vertices {
    fn new() -> Self {
        Self {
            bg: Vec::with_capacity(8192),
            glyph: Vec::with_capacity(16384),
            composite: Vec::with_capacity(16),
        }
    }

    fn clear(&mut self) {
        self.bg.clear();
        self.glyph.clear();
        self.composite.clear();
    }
}
