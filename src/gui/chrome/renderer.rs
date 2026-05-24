use crate::{
    gui::{Context, Screen, chrome::ChromePipeline},
    manifest::Theme,
};
use wgpu::{Device, Queue, TextureFormat, wgt::SurfaceConfiguration};

pub struct ChromeRenderer {
    pub pipeline: ChromePipeline,
}

impl ChromeRenderer {
    pub fn new(
        ctx: &Context,
        device: &Device,
        config: &SurfaceConfiguration<Vec<TextureFormat>>,
    ) -> Self {
        Self {
            pipeline: ChromePipeline::new(ctx, device, config),
        }
    }

    pub fn scale_factor(&self) -> f32 {
        self.pipeline.bindings.state.scale_factor
    }

    pub fn update_theme(&mut self, queue: &Queue, theme: &Theme) {
        self.pipeline.bindings.update_theme(theme);
        self.update_state(queue);
    }

    pub fn update_visibility(
        &mut self,
        queue: &Queue,
        screen: &Screen,
        native_decorations: bool,
        custom_buttons: bool,
        show_toolbar: bool,
    ) {
        self.pipeline.bindings.update_visibility(
            screen,
            native_decorations,
            custom_buttons,
            show_toolbar,
        );
        self.update_state(queue);
        self.update_tabs_scrollbar(queue);
    }

    pub fn update_appearance(&mut self, queue: &Queue, is_dark: bool, theme: &Theme) {
        self.pipeline.bindings.update_appearance(is_dark, theme);
        self.update_buttons(queue);
        self.update_toolbar(queue);
        self.update_overflow(queue);
        self.update_new_tab(queue);
        self.update_state(queue);
        self.update_tabs_scrollbar(queue);
    }

    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        self.update_state(queue);
        self.update_tabs_scrollbar(queue);
    }

    pub fn update_mouse_position(&mut self, queue: &Queue, x: f32, y: f32) -> bool {
        let dirty = self.pipeline.bindings.update_mouse_position(x, y);
        if dirty {
            self.update_state(queue);
            self.update_tabs_scrollbar(queue);
        }
        dirty
    }

    pub fn update_mouse_pressed(&mut self, queue: &Queue, is_pressed: bool) {
        self.pipeline.bindings.update_mouse_pressed(is_pressed);
        self.update_state(queue);
    }

    fn update_state(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.state,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.state]),
        );
    }

    fn update_buttons(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.buttons,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.button]),
        );
    }

    fn update_toolbar(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.toolbar,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.toolbar]),
        );
    }

    fn update_overflow(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.overflow,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.overflow]),
        );
    }

    pub fn update_new_tab(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.new_tab,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.new_tab]),
        );
    }

    pub fn update_tabs_scrollbar(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.tabs_scrollbar,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.tabs_scrollbar.uniform]),
        );
    }
}
