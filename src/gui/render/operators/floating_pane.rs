use std::time::{Duration, Instant};

use tracing::error;

use crate::{
    gui::{
        Context,
        render::{Engine, EventListener},
        widgets::{
            FLOATING_PANE_CLOSE_MARGIN, FLOATING_PANE_CLOSE_RADIUS, FLOATING_PANE_TOP_BAR_HEIGHT,
            PaneState,
        },
    },
    term::pty::PtyHandle,
};

/// Minimum interval between floating-pane PTY resizes during a corner drag.
/// Resizing both width and height simultaneously sends rapid `SIGWINCH` bursts;
/// 60ms keeps live reflow responsive while giving shells (Fish/Zsh) time to
/// finish each prompt redraw without leaving duplicated prompt lines, and the
/// exact final size is flushed immediately on drag end.
const FLOATING_RESIZE_THROTTLE: Duration = Duration::from_millis(60);

/// Coalesces floating-pane PTY resize requests and suppresses duplicates.
#[derive(Default)]
pub struct FloatingResizeThrottle {
    last: Option<Instant>,
    last_sent: Option<(u16, u16)>,
    pending: Option<(u16, u16)>,
}

impl FloatingResizeThrottle {
    /// Records the initial PTY size when the floating pane is created.
    fn set_initial(&mut self, size: (u16, u16)) {
        self.last_sent = Some(size);
        self.pending = None;
    }

    /// Records a requested size and returns the size to apply now, if any.
    fn request(&mut self, now: Instant, size: (u16, u16), force: bool) -> Option<(u16, u16)> {
        if self.last_sent == Some(size) {
            self.pending = None;
            return None;
        }
        if !force && self.pending == Some(size) {
            return None;
        }
        let due = self
            .last
            .is_none_or(|last| now.duration_since(last) >= FLOATING_RESIZE_THROTTLE);
        if force || due {
            self.last = Some(now);
            self.last_sent = Some(size);
            self.pending = None;
            Some(size)
        } else {
            self.pending = Some(size);
            None
        }
    }

    /// Returns and clears the pending size (applied when the drag ends).
    fn flush(&mut self) -> Option<(u16, u16)> {
        let pending = self.pending.take()?;
        if self.last_sent == Some(pending) {
            return None;
        }
        self.last = Some(Instant::now());
        self.last_sent = Some(pending);
        Some(pending)
    }
}

impl Engine {
    /// Resizes the floating pane PTY to match new panel dimensions.
    ///
    /// `force` bypasses the throttle for discrete events (keyboard resize,
    /// window resize, drag end).
    pub(crate) fn resize_floating_pane_pty(
        &mut self,
        ctx: &Context,
        fp_w: f32,
        fp_h: f32,
        force: bool,
    ) {
        if self.floating_pane_pty.is_none() {
            return;
        }
        let padding = ctx.config.pane.padding;
        let glyph_w = ctx.glyph_size.0.max(1.0);
        let glyph_h = ctx.glyph_size.1.max(1.0);
        let body_h = (fp_h - FLOATING_PANE_TOP_BAR_HEIGHT - 2.0 * padding).max(0.0);
        let body_w = (fp_w - 2.0 * padding).max(0.0);
        let cols = (body_w / glyph_w).max(2.0) as u16;
        let rows = (body_h / glyph_h).max(1.0) as u16;

        let Some((cols, rows)) =
            self.floating_resize_throttle
                .request(Instant::now(), (cols, rows), force)
        else {
            return;
        };
        let Some(pty) = &self.floating_pane_pty else {
            return;
        };
        pty.scroll_accum.set(0.0);
        pty.scroll_target.set(None);
        if let Err(err) = ctx.pty_pool.resize(pty, cols, rows) {
            error!(error = %err, cols, rows, "failed to resize floating pane pty");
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
    fn floating_pane_pty(&self) -> Option<&PtyHandle>;
    fn floating_pane_resize_begin(&mut self, logical_mouse_x: f32, logical_mouse_y: f32);
    fn floating_pane_resize_end(&mut self, ctx: &Context);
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
        let content_top = PaneState::top(
            decorations.toolbar,
            decorations.custom_buttons,
            ctx.config.tab.position,
        );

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
                let sf = ctx.screen.scale_factor;
                match ctx.pty_pool.create_pty(
                    (&shell.command, &shell.args, &shell.envs),
                    shell.login,
                    (cols, rows),
                    ctx.config.terminal.scrollback_size,
                    (
                        (glyph_w * sf).round().max(1.0),
                        (glyph_h * sf).round().max(1.0),
                    ),
                ) {
                    Ok(pty) => {
                        self.floating_pane_pty = Some(pty);
                        self.floating_resize_throttle.set_initial((cols, rows));
                    },
                    Err(err) => {
                        error!(error = %err, "failed to create floating pane pty");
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
            PaneState::top(
                decorations.toolbar,
                decorations.custom_buttons,
                ctx.config.tab.position,
            ),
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
            PaneState::top(
                decorations.toolbar,
                decorations.custom_buttons,
                ctx.config.tab.position,
            ),
        );
        fp.sync_uniform();

        // Notify the floating pane PTY of the new terminal size.
        let (fp_w, fp_h) = {
            let fp = &self.renderer.floating_pane.pipeline.bindings.floating_pane;
            (fp.width, fp.height)
        };
        self.resize_floating_pane_pty(ctx, fp_w, fp_h, false);

        self.renderer.floating_pane.update_buffer(&self.queue);
        self.renderer.render_floating_pane_text(ctx, &self.queue);
    }

    fn floating_pane_resize_end(&mut self, ctx: &Context) {
        self.renderer
            .floating_pane
            .pipeline
            .bindings
            .floating_pane
            .end_resize();
        // Apply the final size that was throttled away during the drag.
        if let Some((cols, rows)) = self.floating_resize_throttle.flush()
            && let Some(pty) = &self.floating_pane_pty
            && let Err(err) = ctx.pty_pool.resize(pty, cols, rows)
        {
            error!(error = %err, cols, rows, "failed to resize floating pane pty");
        }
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
            PaneState::top(
                decorations.toolbar,
                decorations.custom_buttons,
                ctx.config.tab.position,
            ),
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
            PaneState::top(
                decorations.toolbar,
                decorations.custom_buttons,
                ctx.config.tab.position,
            ),
        );

        // Notify the floating pane PTY of the new terminal size.
        let (fp_w, fp_h) = {
            let fp = &self.renderer.floating_pane.pipeline.bindings.floating_pane;
            (fp.width, fp.height)
        };
        self.resize_floating_pane_pty(ctx, fp_w, fp_h, true);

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
        let fp = &mut self.renderer.floating_pane.pipeline.bindings.floating_pane;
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

    fn floating_pane_pty(&self) -> Option<&PtyHandle> {
        self.floating_pane_pty.as_ref()
    }
}

#[cfg(test)]
mod throttle_tests {
    use super::*;

    #[test]
    fn throttle_coalesces_rapid_resizes_to_the_latest_size() {
        let mut t = FloatingResizeThrottle::default();
        let now = Instant::now();
        assert_eq!(t.request(now, (80, 24), false), Some((80, 24)));
        assert_eq!(
            t.request(now + Duration::from_millis(1), (79, 24), false),
            None
        );
        assert_eq!(
            t.request(now + Duration::from_millis(2), (78, 23), false),
            None
        );
        assert_eq!(t.flush(), Some((78, 23)));
        assert_eq!(t.flush(), None);
    }

    #[test]
    fn throttle_applies_due_and_forced_requests() {
        let mut t = FloatingResizeThrottle::default();
        let now = Instant::now();
        assert_eq!(t.request(now, (80, 24), false), Some((80, 24)));
        assert_eq!(
            t.request(now + Duration::from_millis(65), (81, 25), false),
            Some((81, 25))
        );
        assert_eq!(
            t.request(now + Duration::from_millis(70), (82, 26), false),
            None
        );
        assert_eq!(
            t.request(now + Duration::from_millis(75), (83, 27), true),
            Some((83, 27))
        );
        assert_eq!(t.flush(), None);
    }

    #[test]
    fn throttle_suppresses_duplicate_already_sent_size() {
        let mut t = FloatingResizeThrottle::default();
        let now = Instant::now();
        t.set_initial((80, 24));
        assert_eq!(t.request(now, (80, 24), false), None);
        assert_eq!(
            t.request(now + Duration::from_millis(100), (80, 24), true),
            None
        );
        assert_eq!(t.flush(), None);
    }

    #[test]
    fn throttle_does_not_queue_a_size_already_pending() {
        let mut t = FloatingResizeThrottle::default();
        let now = Instant::now();
        assert_eq!(t.request(now, (80, 24), false), Some((80, 24)));
        assert_eq!(t.request(now, (70, 20), false), None);
        assert_eq!(t.request(now, (70, 20), false), None);
        assert_eq!(t.flush(), Some((70, 20)));
    }
}
