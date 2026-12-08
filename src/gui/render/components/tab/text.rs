use std::num::NonZeroUsize;

use cosmic_text::{Attrs, Buffer as TextBuffer, FontSystem, Metrics, Shaping};
use lru::LruCache;
use wgpu::{Buffer, BufferUsages, Device, Queue, wgt::BufferDescriptor};

use crate::gui::{
    FONT_ICON, FONT_UI,
    text::{Atlas, TextVertex},
    uniforms::TabUniform,
    widgets::{
        TAB_CLOSE_BG_SIZE, TAB_CLOSE_PADDING_RIGHT, TAB_FONT_SIZE, TAB_HEIGHT, TAB_PADDING_LEFT,
        TAB_PINNED_ICON_FONT_SIZE, TAB_PINNED_NUMBER_FONT_SIZE, TAB_PINNED_OVERFLOW_GLYPH,
        TAB_TITLE_CAP_HEIGHT, TabBar,
    },
};

/// Manages text rendering for tabs, including title and index caching.
pub struct TabText {
    pub buffer: Buffer,
    pub count: u32,
    pub drag_vertex_start: u32,
    pub unpinned_vertex_start: u32,
    cached_scale_factor: f32,
    cache: LruCache<String, TextBuffer>,
}

impl TabText {
    /// Creates a new tab text renderer.
    pub fn new(device: &Device, scale_factor: f32) -> Self {
        Self {
            buffer: device.create_buffer(&BufferDescriptor {
                label: Some("tabs.text.buffer"),
                size: 2 * 1024 * 1024, // TODO enough?
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
            drag_vertex_start: 0,
            unpinned_vertex_start: 0,
            cached_scale_factor: scale_factor,
            cache: LruCache::new(NonZeroUsize::new(1024).unwrap()),
        }
    }

    /// Invalidates the text cache if the scale factor has changed.
    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

    /// Rasterizes and uploads tab titles and indices to the GPU.
    pub fn render(
        &mut self,
        queue: &Queue,
        atlas: &mut Atlas,
        font_system: &mut FontSystem,
        tab_bar: &TabBar,
        uniform: &TabUniform,
        scale_factor: f32,
    ) {
        if tab_bar.is_empty() {
            self.count = 0;
            self.drag_vertex_start = 0;
            self.unpinned_vertex_start = 0;
            return;
        }

        let estimated_chars = tab_bar.tabs.len() * 15;
        let mut vertices = Vec::with_capacity(estimated_chars);

        let bar_x = tab_bar.bounds.x * scale_factor;
        let y = tab_bar.bounds.y * scale_factor;
        let baseline_offset = ((TAB_HEIGHT + TAB_TITLE_CAP_HEIGHT) * 0.5) * scale_factor;
        let pc = tab_bar.state.pinned_count;

        let drag_id = tab_bar.dragging_id();
        let mut unpinned_start_seen = false;
        self.unpinned_vertex_start = 0;

        for (index, tab) in tab_bar.tabs.iter().enumerate() {
            if Some(tab.id) == drag_id {
                continue;
            }

            let is_pinned = index < pc;
            if !is_pinned && !unpinned_start_seen {
                self.unpinned_vertex_start = vertices.len() as u32;
                unpinned_start_seen = true;
            }

            let tab_w = tab_bar.tab_width_at(index) * scale_factor;
            let scroll = tab_bar.scroll_offset_for(index) * scale_factor;
            let tab_x = bar_x + tab_bar.tab_left_local(index) * scale_factor - scroll;

            if is_pinned {
                self.render_pinned_glyph(
                    &mut vertices,
                    atlas,
                    queue,
                    font_system,
                    index,
                    (
                        [tab_x, y, tab_w, TAB_HEIGHT * scale_factor],
                        scale_factor,
                        uniform.pinned_index_rgba,
                    ),
                );
                continue;
            }

            let buf = self.cache.get_or_insert_ref(&tab.title, || {
                Self::build_cache(
                    font_system,
                    &tab.title,
                    TAB_FONT_SIZE * scale_factor,
                    &FONT_UI,
                )
            });

            let is_selected = tab_bar.is_selected(tab.id);
            let is_hovered = tab_bar.is_hovered(tab.id);

            let color = if is_selected {
                uniform.title_selected_rgba
            } else if is_hovered {
                uniform.title_hover_rgba
            } else {
                uniform.title_normal_rgba
            };

            vertices.extend(TextVertex::new(
                buf,
                atlas,
                queue,
                font_system,
                (tab_x + TAB_PADDING_LEFT * scale_factor, y + baseline_offset),
                color,
            ));

            if !is_selected && !is_hovered && index < 9 {
                let index_text = std::char::from_u32(0x2780 + index as u32)
                    .unwrap()
                    .to_string();

                let index_buf = self.cache.get_or_insert_ref(&index_text, || {
                    Self::build_cache(
                        font_system,
                        &index_text,
                        TAB_FONT_SIZE * 0.8 * scale_factor,
                        &FONT_UI,
                    )
                });

                let mut text_width = 0.0;
                if let Some(run) = index_buf.layout_runs().next() {
                    text_width = run.line_w;
                }

                let close_center_x =
                    tab_w - (TAB_CLOSE_PADDING_RIGHT + TAB_CLOSE_BG_SIZE * 0.5) * scale_factor;
                let text_x = tab_x + close_center_x - text_width * 0.5;

                vertices.extend(TextVertex::new(
                    index_buf,
                    atlas,
                    queue,
                    font_system,
                    (text_x, y + baseline_offset),
                    uniform.index_rgba,
                ));
            }
        }

        if !unpinned_start_seen {
            self.unpinned_vertex_start = vertices.len() as u32;
        }
        self.drag_vertex_start = vertices.len() as u32;

        if let (Some(id), Some(left_local), Some(drag_index)) = (
            drag_id,
            tab_bar.dragging_left_local(),
            drag_id.and_then(|id| tab_bar.position(id)),
        ) && let Some(tab) = tab_bar.tabs.iter().find(|t| t.id == id)
        {
            let is_pinned = drag_index < pc;
            let tab_w = tab_bar.tab_width_at(drag_index) * scale_factor;
            let drag_x = (tab_bar.bounds.x + left_local) * scale_factor;

            if is_pinned {
                self.render_pinned_glyph(
                    &mut vertices,
                    atlas,
                    queue,
                    font_system,
                    drag_index,
                    (
                        [drag_x, y, tab_w, TAB_HEIGHT * scale_factor],
                        scale_factor,
                        uniform.pinned_index_rgba,
                    ),
                );
            } else {
                let buf = self.cache.get_or_insert_ref(&tab.title, || {
                    Self::build_cache(
                        font_system,
                        &tab.title,
                        TAB_FONT_SIZE * scale_factor,
                        &FONT_UI,
                    )
                });

                let color = if tab_bar.is_selected(tab.id) {
                    uniform.title_selected_rgba
                } else if tab_bar.is_hovered(tab.id) {
                    uniform.title_hover_rgba
                } else {
                    uniform.title_normal_rgba
                };

                vertices.extend(TextVertex::new(
                    buf,
                    atlas,
                    queue,
                    font_system,
                    (
                        drag_x + TAB_PADDING_LEFT * scale_factor,
                        y + baseline_offset,
                    ),
                    color,
                ));
            }
        }

        let max_verts = self.buffer.size() as usize / std::mem::size_of::<TextVertex>();
        if vertices.len() > max_verts {
            vertices.truncate(max_verts);
        }
        self.count = vertices.len() as u32;
        if self.count > 0 {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&vertices));
        }
    }

    /// Returns true if there is tab text to render.
    pub fn should_render(&self) -> bool {
        self.count > 0
    }

    fn render_pinned_glyph(
        &mut self,
        vertices: &mut Vec<TextVertex>,
        atlas: &mut Atlas,
        queue: &Queue,
        font_system: &mut FontSystem,
        index: usize,
        layout: ([f32; 4], f32, [f32; 4]),
    ) {
        let tab_bounds = layout.0;
        let scale_factor = layout.1;
        let color = layout.2;

        let (text, font, size) = if index < 9 {
            (
                std::char::from_u32(0x2780 + index as u32)
                    .unwrap()
                    .to_string(),
                &FONT_UI,
                TAB_PINNED_NUMBER_FONT_SIZE * scale_factor,
            )
        } else {
            (
                TAB_PINNED_OVERFLOW_GLYPH.to_string(),
                &FONT_ICON,
                TAB_PINNED_ICON_FONT_SIZE * scale_factor,
            )
        };

        let cache_key = format!("pinned:{text}");
        let buf = self.cache.get_or_insert_ref(&cache_key, || {
            Self::build_cache(font_system, &text, size, font)
        });

        let tab_center_y = tab_bounds[1] + tab_bounds[3] * 0.5;

        let mut text_width = 0.0f32;
        let mut min_top = f32::INFINITY;
        let mut max_bottom = f32::NEG_INFINITY;
        for run in buf.layout_runs() {
            text_width = text_width.max(run.line_w);
            for layout_glyph in run.glyphs.iter() {
                if layout_glyph.x.is_nan()
                    || layout_glyph.y.is_nan()
                    || layout_glyph.x.is_infinite()
                    || layout_glyph.y.is_infinite()
                {
                    continue;
                }
                let physical_glyph = layout_glyph.physical((0.0, 0.0), 1.0);
                let Some(glyph) = atlas.get(queue, font_system, physical_glyph.cache_key) else {
                    continue;
                };
                let top = -(glyph.offset[1] as f32);
                let bottom = top + glyph.size[1] as f32;
                if top < min_top {
                    min_top = top;
                }
                if bottom > max_bottom {
                    max_bottom = bottom;
                }
            }
        }

        let baseline_y = if min_top.is_finite() && max_bottom.is_finite() {
            tab_center_y - (min_top + max_bottom) * 0.5
        } else {
            tab_center_y
        };

        vertices.extend(TextVertex::new(
            buf,
            atlas,
            queue,
            font_system,
            (
                tab_bounds[0] + (tab_bounds[2] - text_width) * 0.5,
                baseline_y,
            ),
            color,
        ));
    }

    fn build_cache(
        font_system: &mut FontSystem,
        text: &str,
        font_size: f32,
        font: &Attrs<'_>,
    ) -> TextBuffer {
        let mut buf = TextBuffer::new(font_system, Metrics::new(font_size, font_size * 1.2));
        buf.set_text(text, font, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);
        buf
    }
}
