use crate::gui::{
    Screen,
    floating_pane::FloatingPaneRenderer,
    text::{Atlas, TextPipeline},
    uniforms::{PaneUniform, TabUniform},
    widgets::{Menu, PaneState, TabBar},
};
use cosmic_text::FontSystem;
use wgpu::{Device, Queue, TextureFormat};

pub struct TextRenderer {
    pub pipeline: TextPipeline,
    atlas: Atlas,
    font_system: FontSystem,
}

impl TextRenderer {
    pub fn new(device: &Device, format: TextureFormat, scale_factor: f32) -> Self {
        let mut font_system = FontSystem::new();
        font_system
            .db_mut()
            .load_font_data(include_bytes!("../../../fonts/lucide/lucide.ttf").into());
        font_system
            .db_mut()
            .load_font_data(include_bytes!("../../../fonts/inter/Inter-Regular.ttf").into());

        let atlas = Atlas::new(device, 4096);

        Self {
            pipeline: TextPipeline::new(device, format, &atlas, scale_factor),
            atlas,
            font_system,
        }
    }

    pub fn render_menu(&mut self, queue: &Queue, menu: &Menu, scale_factor: f32) {
        self.pipeline.bindings.menu.render(
            queue,
            &mut self.atlas,
            &mut self.font_system,
            menu,
            scale_factor,
        );
    }

    pub fn render_tabs(
        &mut self,
        queue: &Queue,
        tab_bar: &TabBar,
        uniform: &TabUniform,
        scale_factor: f32,
    ) {
        self.pipeline.bindings.tab.render(
            queue,
            &mut self.atlas,
            &mut self.font_system,
            tab_bar,
            uniform,
            scale_factor,
        );
    }

    pub fn render_panes(
        &mut self,
        queue: &Queue,
        pane_state: &PaneState,
        uniform: &PaneUniform,
        screen: &Screen,
        show_toolbar: bool,
        custom_buttons: bool,
    ) {
        self.pipeline.bindings.pane.render(
            queue,
            &mut self.atlas,
            &mut self.font_system,
            pane_state,
            uniform,
            screen,
            show_toolbar,
            custom_buttons,
        );
    }

    pub fn render_floating_pane(
        &mut self,
        queue: &Queue,
        fp: &mut FloatingPaneRenderer,
        scale_factor: f32,
    ) {
        self.pipeline.bindings.pane.render_floating(
            queue,
            &mut self.atlas,
            &mut self.font_system,
            &fp.pipeline.bindings.floating_pane,
            scale_factor,
        );
    }

    pub fn measure_pane_title_width(&mut self, scale_factor: f32) -> f32 {
        self.pipeline
            .bindings
            .pane
            .measure_width(&mut self.font_system, scale_factor)
    }

    pub fn configure(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        queue.write_buffer(
            &self.pipeline.buffers.screen,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.screen]),
        );
    }
}
