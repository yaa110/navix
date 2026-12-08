use crate::gui::{
    Context,
    render::{Engine, EventListener},
    widgets::{
        FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, FLOATING_PANE_TOP_BAR_HEIGHT,
        PaneState,
    },
};

impl Engine {
    /// Resizes the floating pane PTY to match new panel dimensions.
    pub(crate) fn resize_floating_pane_pty(&self, ctx: &Context, fp_w: f32, fp_h: f32) {
        let Some(pty) = &self.floating_pane_pty else {
            return;
        };
        let padding = ctx.config.pane.padding;
        let glyph_w = ctx.glyph_size.0.max(1.0);
        let glyph_h = ctx.glyph_size.1.max(1.0);
        let body_h = (fp_h - FLOATING_PANE_TOP_BAR_HEIGHT - 2.0 * padding).max(0.0);
        let body_w = (fp_w - 2.0 * padding).max(0.0);
        let cols = (body_w / glyph_w).max(2.0) as u16;
        let rows = (body_h / glyph_h).max(1.0) as u16;
        if let Err(err) = ctx.pty_pool.resize(pty, cols, rows) {
            tracing::error!(error = %err, cols, rows, "failed to resize floating pane pty");
        }
    }
}

/// High-level operations for managing the floating pane.
pub trait FloatingPaneOperator {
    fn floating_pane_close_is_pressed(&self) -> bool;
    fn floating_pane_close_pressed(&mut self);
    fn floating_pane_close(&mut self, ctx: &Context);
    fn floating_pane_drag_begin(&mut self, logical_mouse_x: f32, logical_mouse_y: f32);
    fn floating_pane_drag_end(&mut self);
    fn floating_pane_drag_to(&mut self, ctx: &Context, logical_mouse_x: f32, logical_mouse_y: f32);
    fn floating_pane_is_dragging(&self) -> bool;
    fn floating_pane_is_resizing(&self) -> bool;
    fn floating_pane_is_visible(&self) -> bool;
    fn floating_pane_move(&mut self, ctx: &Context, dx: f32, dy: f32);
    fn floating_pane_open(&mut self, ctx: &Context);
    /// Returns a reference to the floating pane's persistent PTY, if one has been created.
    fn floating_pane_pty(&self) -> Option<&crate::term::pty::PtyHandle>;
    fn floating_pane_resize_begin(&mut self, logical_mouse_x: f32, logical_mouse_y: f32);
    fn floating_pane_resize_end(&mut self);
    fn floating_pane_resize_to(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    );
    fn floating_pane_resize(&mut self, ctx: &Context, dw: f32, dh: f32);
    fn floating_pane_update_hover(&mut self, logical_x: f32, logical_y: f32) -> bool;
}

impl FloatingPaneOperator for Engine {
    fn floating_pane_open(&mut self, ctx: &Context) {
        let decorations = ctx.config.window.decorations_state();
        let content_top = PaneState::top(decorations.toolbar, decorations.custom_buttons);

        {
            let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
            fp.toggle(&ctx.screen, content_top);
        }

        // Create the floating pane PTY on first open; reuse across all subsequent opens.
        if self.floating_pane_pty.is_none() {
            let fp = &self.renderer.floating_pane.pipeline.bindings.floating_pane;
            if fp.is_visible {
                let padding = ctx.config.pane.padding;
                let glyph_w = ctx.glyph_size.0.max(1.0);
                let glyph_h = ctx.glyph_size.1.max(1.0);
                let body_h = (fp.height - FLOATING_PANE_TOP_BAR_HEIGHT - 2.0 * padding).max(0.0);
                let body_w = (fp.width - 2.0 * padding).max(0.0);
                let cols = (body_w / glyph_w).max(2.0) as u16;
                let rows = (body_h / glyph_h).max(1.0) as u16;
                let shell = ctx.shell.as_ref();
                match ctx.pty_pool.create_pty(
                    (&shell.command, &shell.args, &shell.envs),
                    shell.login,
                    (cols, rows),
                    ctx.config.terminal.scrollback_size,
                    (glyph_w, glyph_h),
                ) {
                    Ok(pty) => {
                        self.floating_pane_pty = Some(pty);
                    },
                    Err(err) => {
                        tracing::error!(error = %err, "failed to create floating pane pty");
                    },
                }
            }
        }

        self.renderer.floating_pane.update_buffer(&self.queue);
        self.renderer.render_floating_pane_text(ctx, &self.queue);
        self.renderer.on_escape(ctx, &self.device, &self.queue);
    }

    fn floating_pane_is_dragging(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_dragging()
    }

    fn floating_pane_drag_begin(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .begin_drag(logical_mouse_x, logical_mouse_y);
        self.renderer.floating_pane.update_buffer(&self.queue);
    }

    fn floating_pane_drag_to(&mut self, ctx: &Context, logical_mouse_x: f32, logical_mouse_y: f32) {
        let decorations = ctx.config.window.decorations_state();

        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.drag_to(logical_mouse_x, logical_mouse_y);
        fp.clamp_to_screen(
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            PaneState::top(decorations.toolbar, decorations.custom_buttons),
        );
        fp.sync_uniform();

        self.renderer.floating_pane.update_buffer(&self.queue);
        self.renderer.render_floating_pane_text(ctx, &self.queue);
    }

    fn floating_pane_drag_end(&mut self) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .end_drag();
    }

    fn floating_pane_resize_begin(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .begin_resize(logical_mouse_x, logical_mouse_y);
        self.renderer.floating_pane.update_buffer(&self.queue);
    }

    fn floating_pane_resize_to(
        &mut self,
        ctx: &Context,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) {
        let decorations = ctx.config.window.decorations_state();

        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.resize_to(logical_mouse_x, logical_mouse_y);
        fp.clamp_to_screen(
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            PaneState::top(decorations.toolbar, decorations.custom_buttons),
        );
        fp.sync_uniform();

        // Notify the floating pane PTY of the new terminal size.
        let (fp_w, fp_h) = {
            let fp = &self.renderer.floating_pane.pipeline.bindings.floating_pane;
            (fp.width, fp.height)
        };
        self.resize_floating_pane_pty(ctx, fp_w, fp_h);

        self.renderer.floating_pane.update_buffer(&self.queue);
        self.renderer.render_floating_pane_text(ctx, &self.queue);
    }

    fn floating_pane_resize_end(&mut self) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .end_resize();
    }

    fn floating_pane_is_resizing(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_resizing()
    }

    fn floating_pane_is_visible(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .is_visible
    }

    fn floating_pane_move(&mut self, ctx: &Context, dx: f32, dy: f32) {
        let decorations = ctx.config.window.decorations_state();
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.move_by(
            dx,
            dy,
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            PaneState::top(decorations.toolbar, decorations.custom_buttons),
        );
        self.renderer.floating_pane.update_buffer(&self.queue);
        self.renderer.render_floating_pane_text(ctx, &self.queue);
    }

    fn floating_pane_resize(&mut self, ctx: &Context, dw: f32, dh: f32) {
        let decorations = ctx.config.window.decorations_state();
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.resize_by(
            dw,
            dh,
            ctx.screen.logical_width(),
            ctx.screen.logical_height(),
            PaneState::top(decorations.toolbar, decorations.custom_buttons),
        );

        // Notify the floating pane PTY of the new terminal size.
        let (fp_w, fp_h) = {
            let fp = &self.renderer.floating_pane.pipeline.bindings.floating_pane;
            (fp.width, fp.height)
        };
        self.resize_floating_pane_pty(ctx, fp_w, fp_h);

        self.renderer.floating_pane.update_buffer(&self.queue);
        self.renderer.render_floating_pane_text(ctx, &self.queue);
    }

    fn floating_pane_update_hover(&mut self, logical_x: f32, logical_y: f32) -> bool {
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        if !fp.is_visible {
            fp.close_hovered = false;
            return false;
        }
        let r = FLOATING_PANE_CLOSE_RADIUS;
        let m = FLOATING_PANE_CLOSE_MARGIN;
        let cx = fp.x + m + r;
        let cy = fp.y + m + r;
        let dx = logical_x - cx;
        let dy = logical_y - cy;
        let hovered = dx * dx + dy * dy <= r * r;
        if fp.close_hovered != hovered {
            fp.close_hovered = hovered;
            fp.sync_uniform();
            self.renderer.floating_pane.update_buffer(&self.queue);
            return true;
        }
        false
    }

    fn floating_pane_close_pressed(&mut self) {
        let fp = &mut self
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane;
        fp.close_pressed = true;
        fp.sync_uniform();
        self.renderer.floating_pane.update_buffer(&self.queue);
    }

    fn floating_pane_close_is_pressed(&self) -> bool {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .close_pressed
    }

    fn floating_pane_close(&mut self, ctx: &Context) {
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.close_pressed = false;
        fp.hide();
        self.renderer.floating_pane.update_buffer(&self.queue);
        self.renderer.render_floating_pane_text(ctx, &self.queue);
    }

    fn floating_pane_pty(&self) -> Option<&crate::term::pty::PtyHandle> {
        self.floating_pane_pty.as_ref()
    }
}
