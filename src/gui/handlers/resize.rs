use crate::gui::{Context, render::Engine};

/// Responds to surface resize events.
pub struct SurfaceResizedHandler;

impl SurfaceResizedHandler {
    /// Updates screen dimensions and reconfigures the engine.
    ///
    /// The WGPU surface and BSP tree are always updated immediately for
    /// smooth visuals. PTY resize (the expensive scrollback reflow) is
    /// throttled inside `PaneState::sync_rects`.
    pub fn handle(ctx: &mut Context, engine: &mut Engine, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        ctx.screen.width = width;
        ctx.screen.height = height;
        engine.config.width = width;
        engine.config.height = height;
        engine.surface.configure(&engine.device, &engine.config);
        engine.update_screen(ctx);
        let fp = &engine
            .renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane;
        if fp.is_visible {
            let (w, h) = (fp.width, fp.height);
            engine.resize_floating_pane_pty(ctx, w, h, true);
        }
        ctx.window.request_redraw();
    }
}
