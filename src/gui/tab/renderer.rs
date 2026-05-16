use crate::{
    gui::{
        Context, Screen,
        tab::{TabPipeline, TabVertex},
        widgets::{TAB_HEIGHT, TabBar},
    },
    manifest::Theme,
};
use wgpu::{Device, Queue, TextureFormat};

pub struct TabRenderer {
    pub pipeline: TabPipeline,
}

impl TabRenderer {
    pub fn new(ctx: &Context, device: &Device, format: TextureFormat) -> Self {
        Self {
            pipeline: TabPipeline::new(ctx, device, format),
        }
    }

    pub fn vertices_count(&self) -> u32 {
        self.pipeline.bindings.vertices.len() as _
    }

    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
    }

    pub fn update_appearance(&mut self, queue: &Queue, is_dark: bool, theme: &Theme) {
        self.pipeline.bindings.update_appearance(is_dark, theme);
        queue.write_buffer(
            &self.pipeline.buffers.tab,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.tab]),
        );
    }

    pub fn render(&mut self, queue: &Queue, tab_bar: &mut TabBar, scale_factor: f32) {
        if !tab_bar.dirty {
            return;
        }

        let vertices = &mut self.pipeline.bindings.vertices;
        vertices.clear();

        let x = (tab_bar.bounds.x - tab_bar.state.scroll_offset) * scale_factor;
        let y = tab_bar.bounds.y * scale_factor;
        let h = TAB_HEIGHT * scale_factor;
        let w = tab_bar.tab_width * scale_factor;

        vertices.extend(
            tab_bar
                .tabs
                .iter()
                .enumerate()
                .map(|(index, tab)| TabVertex {
                    origin: [x + index as f32 * w, y],
                    size: [w, h],
                    state: [
                        tab_bar.is_selected(tab.id).into(),
                        tab_bar.is_hovered(tab.id).into(),
                        tab_bar.is_close_hovered(tab.id).into(),
                        tab_bar.is_right_splitter_visible(index).into(),
                    ],
                }),
        );

        if !vertices.is_empty() {
            queue.write_buffer(
                &self.pipeline.buffers.vertices,
                0,
                bytemuck::cast_slice(vertices),
            );
        }

        tab_bar.dirty = false;
    }
}
