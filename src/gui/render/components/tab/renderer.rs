use wgpu::{Device, Queue, TextureFormat};

use crate::{
    gui::{
        Context, Screen,
        render::{
            EventListener,
            components::tab::{TabPipeline, TabVertex},
        },
        widgets::{SIDEBAR_TAB_HEIGHT, TAB_FADE_WIDTH, TAB_HEIGHT, TabBar},
    },
    manifest::Theme,
};

/// Specialized renderer for terminal tabs.
pub struct TabRenderer {
    pub pipeline: TabPipeline,
    pub drag_instance_start: u32,
    pub unpinned_instance_start: u32,
    pub fade_vertices_count: u32,
}

impl TabRenderer {
    /// Creates a new tab renderer.
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: TabPipeline::new(ctx, device, format),
            drag_instance_start: 0,
            unpinned_instance_start: 0,
            fade_vertices_count: 0,
        }
    }

    /// Returns the total number of tab instances (vertices).
    pub fn vertices_count(&self) -> u32 {
        self.pipeline.bindings.vertices.len() as _
    }

    /// Updates screen dimensions and re-syncs the pipeline buffer.
    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
    }

    /// Updates appearance-specific properties (colors) and re-syncs the buffer.
    pub fn update_appearance(&mut self, queue: &Queue, is_dark: bool, theme: &Theme) {
        self.pipeline.bindings.update_appearance(is_dark, theme);
        queue.write_buffer(
            &self.pipeline.buffers.tab,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.tab]),
        );
    }

    /// Generates instance data for all visible tabs and uploads it to the GPU.
    pub fn render(
        &mut self,
        queue: &Queue,
        tab_bar: &mut TabBar,
        scale_factor: f32,
        scrollbar_is_visible: f32,
    ) {
        let is_vertical_f32: f32 = tab_bar.is_vertical().into();
        let uniform_dirty =
            (self.pipeline.bindings.tab.scrollbar_is_visible - scrollbar_is_visible).abs()
                > f32::EPSILON
                || (self.pipeline.bindings.tab.is_vertical - is_vertical_f32).abs() > f32::EPSILON;
        if uniform_dirty {
            self.pipeline.bindings.tab.scrollbar_is_visible = scrollbar_is_visible;
            self.pipeline.bindings.tab.is_vertical = is_vertical_f32;
            queue.write_buffer(
                &self.pipeline.buffers.tab,
                0,
                bytemuck::cast_slice(&[self.pipeline.bindings.tab]),
            );
        }

        if !tab_bar.dirty && !tab_bar.is_dragging() {
            return;
        }

        let vertices = &mut self.pipeline.bindings.vertices;
        vertices.clear();

        let is_vertical = tab_bar.is_vertical();
        let bar_x = tab_bar.bounds.x * scale_factor;
        let bar_y = tab_bar.bounds.y * scale_factor;
        let tab_h = if is_vertical {
            SIDEBAR_TAB_HEIGHT * scale_factor
        } else {
            TAB_HEIGHT * scale_factor
        };

        let drag_id = tab_bar.dragging_id();
        let mut unpinned_start_seen = false;
        self.unpinned_instance_start = 0;
        for (index, tab) in tab_bar.tabs.iter().enumerate() {
            if Some(tab.id) == drag_id {
                continue;
            }

            let is_pinned = index < tab_bar.state.pinned_count;
            if !is_pinned && !unpinned_start_seen {
                self.unpinned_instance_start = vertices.len() as u32;
                unpinned_start_seen = true;
            }

            let w = tab_bar.tab_width_at(index) * scale_factor;
            let scroll = tab_bar.scroll_offset_for(index) * scale_factor;
            let (origin_x, origin_y) = if is_vertical {
                let y = bar_y
                    + (tab_bar.tab_start_local(index) + tab.visual_offset_x) * scale_factor
                    - scroll;
                (bar_x, y)
            } else {
                let x = bar_x
                    + (tab_bar.tab_left_local(index) + tab.visual_offset_x) * scale_factor
                    - scroll;
                (x, bar_y)
            };

            vertices.push(TabVertex {
                origin: [origin_x, origin_y],
                size: [w, tab_h],
                state: [
                    tab_bar.is_selected(tab.id).into(),
                    tab_bar.is_hovered(tab.id).into(),
                    tab_bar.is_close_hovered(tab.id).into(),
                    tab_bar.is_right_splitter_visible(index).into(),
                ],
                flags: [is_pinned.into(), 0.0],
                _padding: [0.0, 0.0],
            });
        }

        if !unpinned_start_seen {
            self.unpinned_instance_start = vertices.len() as u32;
        }

        self.drag_instance_start = vertices.len() as u32;

        if let (Some(id), Some(start_local), Some(index)) = (
            drag_id,
            tab_bar.dragging_left_local(),
            drag_id.and_then(|id| tab_bar.position(id)),
        ) {
            let is_pinned = index < tab_bar.state.pinned_count;
            let w = tab_bar.tab_width_at(index) * scale_factor;
            let scroll = tab_bar.scroll_offset_for(index);
            let (drag_x, drag_y) = if is_vertical {
                (
                    bar_x,
                    (tab_bar.bounds.y + start_local - scroll) * scale_factor,
                )
            } else {
                (
                    (tab_bar.bounds.x + start_local - scroll) * scale_factor,
                    bar_y,
                )
            };
            vertices.push(TabVertex {
                origin: [drag_x, drag_y],
                size: [w, tab_h],
                state: [
                    tab_bar.is_selected(id).into(),
                    tab_bar.is_hovered(id).into(),
                    tab_bar.is_close_hovered(id).into(),
                    0.0,
                ],
                flags: [is_pinned.into(), 0.0],
                _padding: [0.0, 0.0],
            });
        }

        if !vertices.is_empty() {
            queue.write_buffer(
                &self.pipeline.buffers.vertices,
                0,
                bytemuck::cast_slice(vertices),
            );
        }

        let mut fade_vertices = Vec::with_capacity(2);
        let pinned_fixed = !tab_bar.pinned_scrolls();
        if is_vertical {
            let fade_h = 18.0;
            let top_fade_y = if pinned_fixed {
                tab_bar.bounds.y + tab_bar.pinned_region_extent()
            } else {
                tab_bar.bounds.y
            };
            let w_px = tab_bar.bounds.width * scale_factor;
            if tab_bar.state.scroll_offset > 0.5 {
                fade_vertices.push(TabVertex {
                    origin: [bar_x, top_fade_y * scale_factor],
                    size: [w_px, fade_h * scale_factor],
                    state: [1.0, 0.0, 0.0, 0.0],
                    flags: [0.0, 0.0],
                    _padding: [0.0, 0.0],
                });
            }
            if tab_bar.state.scroll_offset + 0.5 < tab_bar.max_scroll() {
                let bottom_y = tab_bar.bounds.y + tab_bar.bounds.height - fade_h;
                fade_vertices.push(TabVertex {
                    origin: [bar_x, bottom_y * scale_factor],
                    size: [w_px, fade_h * scale_factor],
                    state: [0.0, 0.0, 0.0, 0.0],
                    flags: [0.0, 0.0],
                    _padding: [0.0, 0.0],
                });
            }
        } else {
            // Only show fade edges based on scroll position — not during drag.
            // Drag starts on mouse press before any movement occurs, so using
            // is_dragging() here would flash the edges on every mouse-down.
            let left_fade_x = if pinned_fixed {
                tab_bar.bounds.x + tab_bar.pinned_region_width()
            } else {
                tab_bar.bounds.x
            };

            if tab_bar.state.scroll_offset > 0.5 {
                fade_vertices.push(TabVertex {
                    origin: [left_fade_x * scale_factor, bar_y],
                    size: [TAB_FADE_WIDTH * scale_factor, tab_h],
                    state: [1.0, 0.0, 0.0, 0.0],
                    flags: [0.0, 0.0],
                    _padding: [0.0, 0.0],
                });
            }
            if tab_bar.state.scroll_offset + 0.5 < tab_bar.max_scroll() {
                let right_x = tab_bar.bounds.x + tab_bar.bounds.width - TAB_FADE_WIDTH;
                fade_vertices.push(TabVertex {
                    origin: [right_x * scale_factor, bar_y],
                    size: [TAB_FADE_WIDTH * scale_factor, tab_h],
                    state: [0.0, 0.0, 0.0, 0.0],
                    flags: [0.0, 0.0],
                    _padding: [0.0, 0.0],
                });
            }
        }
        self.fade_vertices_count = fade_vertices.len() as u32;
        if !fade_vertices.is_empty() {
            queue.write_buffer(
                &self.pipeline.buffers.fade_vertices,
                0,
                bytemuck::cast_slice(&fade_vertices),
            );
        }

        tab_bar.dirty = false;
    }
}

impl EventListener for TabRenderer {
    fn on_config(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.update_appearance(queue, ctx.is_dark, theme);
    }

    fn on_appearance(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.update_appearance(queue, ctx.is_dark, theme);
    }

    fn on_screen(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_screen(queue, &ctx.screen);
    }
}
