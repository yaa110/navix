use crate::gui::{
    Context,
    render::{Engine, EventListener},
    widgets::{FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, PaneState},
};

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

        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
        fp.toggle(
            &ctx.screen,
            PaneState::top(decorations.toolbar, decorations.custom_buttons),
        );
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
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .close_pressed = true;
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
}
