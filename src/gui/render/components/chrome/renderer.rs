use wgpu::{Device, Queue, TextureFormat, wgt::SurfaceConfiguration};

use crate::{
    gui::{
        Context, Screen,
        render::{EventListener, components::chrome::ChromePipeline},
    },
    manifest::Theme,
};

/// Specialized renderer for chrome elements (toolbar, buttons, etc.).
pub struct ChromeRenderer {
    pub pipeline: ChromePipeline,
}

impl ChromeRenderer {
    /// Creates a new chrome renderer.
    pub fn new(
        ctx: &Context,
        device: &Device,
        config: &SurfaceConfiguration<Vec<TextureFormat>>,
    ) -> Self {
        Self {
            pipeline: ChromePipeline::new(ctx, device, config),
        }
    }

    /// Updates the theme used by chrome elements.
    pub fn update_theme(&mut self, queue: &Queue, theme: &Theme) {
        self.pipeline.bindings.update_theme(theme);
        self.update_state(queue);
    }

    /// Updates the visibility of chrome elements and re-syncs buffers.
    pub fn update_visibility(
        &mut self,
        queue: &Queue,
        screen: &Screen,
        native_decorations: bool,
        draw_custom_buttons: bool,
        control_area: bool,
        show_toolbar: bool,
    ) {
        self.pipeline.bindings.update_visibility(
            screen,
            native_decorations,
            draw_custom_buttons,
            control_area,
            show_toolbar,
        );
        self.update_state(queue);
        self.update_tabs_scrollbar(queue);
    }

    /// Updates appearance-specific properties (colors).
    pub fn update_appearance(&mut self, queue: &Queue, is_dark: bool, theme: &Theme) {
        self.pipeline.bindings.update_appearance(is_dark, theme);
        self.update_buttons(queue);
        self.update_toolbar(queue);
        self.update_overflow(queue);
        self.update_new_tab(queue);
        self.update_state(queue);
        self.update_tabs_scrollbar(queue);
    }

    /// Processes any PTY resizes that were deferred during a resize burst.
    /// Returns true when at least one resize is still pending (the caller
    /// should schedule another tick).
    pub fn process_pending_resizes(&mut self) -> bool {
        let mut pending = false;
        for pane_state in self.pipeline.bindings.tab_bar.panes.values_mut() {
            pending |= pane_state.process_pending_resize();
        }
        pending
    }

    /// Updates screen dimensions and re-syncs buffers.
    pub fn update_screen(&mut self, queue: &Queue, screen: &Screen) {
        self.pipeline.bindings.update_screen(screen);
        self.update_state(queue);
        self.update_tabs_scrollbar(queue);
    }

    /// Updates the mouse position in the chrome bindings.
    pub fn update_mouse_position(&mut self, queue: &Queue, x: f32, y: f32) -> bool {
        let dirty = self.pipeline.bindings.update_mouse_position(x, y);
        // The shader reads the exact cursor position for button/scrollbar
        // hover masks even when the coarse hover class is unchanged, so keep
        // the uniform in sync on every pointer move.
        self.update_state(queue);
        if dirty {
            self.update_tabs_scrollbar(queue);
        }
        dirty
    }

    /// Updates the mouse button press state in the chrome bindings.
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

    /// Updates the "New Tab" button uniform buffer.
    pub fn update_new_tab(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.new_tab,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.new_tab]),
        );
    }

    /// Updates the tabs scrollbar uniform buffer.
    pub fn update_tabs_scrollbar(&mut self, queue: &Queue) {
        queue.write_buffer(
            &self.pipeline.buffers.tabs_scrollbar,
            0,
            bytemuck::cast_slice(&[self.pipeline.bindings.tabs_scrollbar.uniform]),
        );
    }

    /// Returns true if the scrollbar is currently being dragged.
    pub fn is_scrollbar_dragging(&self) -> bool {
        self.pipeline.bindings.tabs_scrollbar.is_dragging()
    }

    /// Returns true if a tab is currently being dragged.
    pub fn is_tab_dragging(&self) -> bool {
        self.pipeline.bindings.tab_bar.is_dragging()
    }

    fn tabs_bar_drop(&mut self, queue: &Queue) {
        let bar = &mut self.pipeline.bindings.tab_bar;
        if !bar.drop_tabs() {
            return;
        }
        self.pipeline.bindings.update_tab_bar();
        self.refresh_tab_hover();
        self.pipeline.bindings.update_tabs_scrollbar();
        self.update_tabs_scrollbar(queue);
        self.update_new_tab(queue);
    }

    fn refresh_tab_hover(&mut self) {
        let mouse_position = self.pipeline.bindings.state.mouse_position;
        let scale_factor = self.pipeline.bindings.state.scale_factor;
        self.pipeline.bindings.tab_bar.update_hover(
            mouse_position[0] / scale_factor,
            mouse_position[1] / scale_factor,
        );
    }
}

impl EventListener for ChromeRenderer {
    fn on_config(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.pipeline.bindings.update_quick_style(ctx);
        self.update_theme(queue, theme);
        self.update_appearance(queue, ctx.is_dark, theme);

        let decorations = ctx.config.window.decorations_state();
        self.pipeline
            .bindings
            .set_tab_bar_position(ctx.config.tab.position, &ctx.screen);
        self.update_toolbar(queue);
        self.update_visibility(
            queue,
            &ctx.screen,
            decorations.native,
            decorations.draw_custom_buttons,
            decorations.custom_buttons,
            decorations.toolbar,
        );
        self.pipeline.bindings.update_tab_bar();
        self.update_tabs_scrollbar(queue);
        self.update_new_tab(queue);
        if !decorations.toolbar {
            self.tabs_bar_drop(queue);
        }
        self.pipeline
            .bindings
            .tab_bar
            .set_pane_padding(ctx.config.pane.padding);
        self.pipeline
            .bindings
            .tab_bar
            .set_pane_border_style(ctx.config.pane.border);
    }

    fn on_appearance(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        let theme = ctx.config.theme(ctx.is_dark);
        self.pipeline.bindings.update_quick_style(ctx);
        self.update_appearance(queue, ctx.is_dark, theme);
    }

    fn on_screen(&mut self, ctx: &Context, _device: &Device, queue: &Queue) {
        self.update_screen(queue, &ctx.screen);
        self.pipeline.bindings.update_pane_layout(&ctx.screen);
        self.pipeline.bindings.update_tab_bar();
        self.update_tabs_scrollbar(queue);
        self.update_new_tab(queue);
    }

    fn on_cursor_move(
        &mut self,
        ctx: &Context,
        _device: &Device,
        queue: &Queue,
        physical_x: f32,
        physical_y: f32,
    ) -> bool {
        let mut dirty = self.update_mouse_position(queue, physical_x, physical_y);
        if self.is_scrollbar_dragging() || self.is_tab_dragging() {
            return dirty;
        }

        if ctx.config.window.toolbar
            && self.pipeline.bindings.tab_bar.update_hover(
                physical_x / ctx.screen.scale_factor,
                physical_y / ctx.screen.scale_factor,
            )
        {
            dirty = true;
        }

        dirty
    }

    fn on_mouse_press(
        &mut self,
        _ctx: &Context,
        _device: &Device,
        queue: &Queue,
        is_pressed: bool,
    ) {
        self.update_mouse_pressed(queue, is_pressed);
    }
}
