use crate::gui::{
    text::{Atlas, TextVertex},
    uniforms::TabUniform,
    widgets::{
        TAB_CLOSE_BG_SIZE, TAB_CLOSE_PADDING_RIGHT, TAB_FONT_SIZE, TAB_HEIGHT, TAB_PADDING_LEFT,
        TAB_TITLE_CAP_HEIGHT, TabBar,
    },
};
use cosmic_text::{Attrs, Buffer as TextBuffer, Family, FontSystem, Metrics, Shaping};
use std::collections::HashMap;
use wgpu::{Buffer, BufferUsages, Device, Queue, wgt::BufferDescriptor};

pub struct TabTitleVertex {
    pub buffer: Buffer,
    pub count: u32,
    pub drag_vertex_start: u32,
    cached_scale_factor: f32,
    cache: HashMap<String, TextBuffer>, // TODO change it to an LRU for size estimation
}

impl TabTitleVertex {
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
            cached_scale_factor: scale_factor,
            cache: HashMap::new(),
        }
    }

    pub fn invalidate_cache(&mut self, scale_factor: f32) {
        if (self.cached_scale_factor - scale_factor).abs() > f32::EPSILON {
            self.cache.clear();
        }
        self.cached_scale_factor = scale_factor;
    }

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
            return;
        }

        let font = Attrs::new().family(Family::Name("Inter"));
        let mut vertices = Vec::new();

        let x = (tab_bar.bounds.x - tab_bar.state.scroll_offset) * scale_factor;
        let y = tab_bar.bounds.y * scale_factor;
        let baseline_offset = ((TAB_HEIGHT + TAB_TITLE_CAP_HEIGHT) * 0.5) * scale_factor;
        let w = tab_bar.tab_width * scale_factor;

        let drag_id = tab_bar.dragging_id();

        for (index, tab) in tab_bar.tabs.iter().enumerate() {
            if Some(tab.id) == drag_id {
                continue;
            }

            let buf = if let Some(buf) = self.cache.get(&tab.title) {
                buf
            } else {
                self.cache.entry(tab.title.clone()).or_insert_with(|| {
                    Self::build_cache(font_system, &tab.title, TAB_FONT_SIZE * scale_factor, &font)
                })
            };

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
                (
                    x + index as f32 * w + TAB_PADDING_LEFT * scale_factor,
                    y + baseline_offset,
                ),
                color,
            ));

            if !is_selected && !is_hovered && index < 9 {
                // Circled Numbers: ① ② ③ ④ ⑤ ⑥ ⑦ ⑧ ⑨
                let index_text = std::char::from_u32(0x2780 + index as u32)
                    .unwrap()
                    .to_string();
                let index_buf = if let Some(buf) = self.cache.get(&index_text) {
                    buf
                } else {
                    self.cache.entry(index_text.clone()).or_insert_with(|| {
                        Self::build_cache(
                            font_system,
                            &index_text,
                            TAB_FONT_SIZE * 0.8 * scale_factor,
                            &font,
                        )
                    })
                };

                let mut text_width = 0.0;
                if let Some(run) = index_buf.layout_runs().next() {
                    text_width = run.line_w;
                }

                let close_center_x =
                    w - (TAB_CLOSE_PADDING_RIGHT + TAB_CLOSE_BG_SIZE * 0.5) * scale_factor;
                let text_x = x + index as f32 * w + close_center_x - text_width * 0.5;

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

        self.drag_vertex_start = vertices.len() as u32;

        if let (Some(id), Some(left_local)) = (drag_id, tab_bar.dragging_left_local())
            && let Some(tab) = tab_bar.tabs.iter().find(|t| t.id == id)
        {
            let buf = if let Some(buf) = self.cache.get(&tab.title) {
                buf
            } else {
                self.cache.entry(tab.title.clone()).or_insert_with(|| {
                    Self::build_cache(font_system, &tab.title, TAB_FONT_SIZE * scale_factor, &font)
                })
            };

            let color = if tab_bar.is_selected(tab.id) {
                uniform.title_selected_rgba
            } else if tab_bar.is_hovered(tab.id) {
                uniform.title_hover_rgba
            } else {
                uniform.title_normal_rgba
            };

            let drag_x =
                (tab_bar.bounds.x + left_local - tab_bar.state.scroll_offset) * scale_factor;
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

        self.count = vertices.len() as u32;
        if self.count > 0 {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&vertices));
        }
    }

    pub fn should_render(&self) -> bool {
        self.count > 0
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
