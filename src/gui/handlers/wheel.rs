use std::sync::atomic::Ordering;

use winit::{dpi::PhysicalPosition, event::MouseScrollDelta};

use crate::{
    gui::{
        Context,
        handlers::{
            HelixController,
            mouse::{mouse_mods, pty_under_cursor, send_mouse_wheel_event},
        },
        render::{
            Engine,
            operators::{MenuOperator, TabOperator},
        },
        widgets::{MENU_ITEM_HEIGHT, SCROLLBAR_WHEEL_STEP},
    },
    term::pty::PtyHandle,
};

/// Responds to mouse wheel and trackpad scroll events.
pub struct MouseWheelHandler;

impl MouseWheelHandler {
    /// Handles mouse wheel scrolling for menus, terminal panes, and the tab bar.
    pub fn handle(
        ctx: &Context,
        engine: &mut Engine,
        delta: MouseScrollDelta,
        position: PhysicalPosition<f64>,
    ) {
        let scale_factor = ctx.screen.scale_factor;
        let x = position.x as f32 / scale_factor;
        let y = position.y as f32 / scale_factor;

        // Menus (notably the scrollable shortcuts table) consume wheel input
        // while the pointer is over them.
        {
            let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
            if menu.is_visible && menu.cache_key.is_dialog() {
                return;
            }
            if menu.is_visible && menu.contains(x, y) {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, dy) => dy * MENU_ITEM_HEIGHT,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / scale_factor,
                    _ => 0.0,
                };
                if menu.scroll_by(-dy) {
                    engine.menu_render(ctx);
                    ctx.window.request_redraw();
                }
                return;
            }
        }

        let mods = mouse_mods(ctx);

        if let Some((pty, _, _)) = pty_under_cursor(ctx, engine, x, y) {
            scroll_pty_wheel(ctx, engine, x, y, pty, delta, mods);
            return;
        }

        // Fallback for a stale cached pointer position: if the wheel event is
        // inside the terminal area, scroll the focused pane anyway. This avoids
        // "wheel does nothing" when the OS sends the first wheel event before a
        // PointerMoved event.
        if !engine.renderer.menu.pipeline.bindings.menu.is_visible && !engine.tab_bar_in_zone(x, y)
        {
            let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
            if let Some(pty) = tab_bar.active_ptys().first().copied() {
                scroll_pty_wheel(ctx, engine, x, y, pty, delta, mods);
            }
            return;
        }

        if engine.renderer.menu.pipeline.bindings.menu.is_visible || !engine.tab_bar_in_zone(x, y) {
            return;
        }

        let is_vertical = engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .is_vertical();
        let scroll_delta = match delta {
            MouseScrollDelta::LineDelta(dx, dy) => {
                let raw = if is_vertical {
                    if dy.abs() > f32::EPSILON { dy } else { dx }
                } else if dx.abs() > f32::EPSILON {
                    dx
                } else {
                    dy
                };
                raw * SCROLLBAR_WHEEL_STEP
            },
            MouseScrollDelta::PixelDelta(p) => {
                let raw = if is_vertical {
                    if (p.y as f32).abs() > f32::EPSILON {
                        p.y as f32
                    } else {
                        p.x as f32
                    }
                } else if (p.x as f32).abs() > f32::EPSILON {
                    p.x as f32
                } else {
                    p.y as f32
                };
                raw / scale_factor.max(1.0)
            },
            _ => 0.0,
        };
        if scroll_delta.abs() <= f32::EPSILON {
            return;
        }

        if engine.tab_scroll(ctx, -scroll_delta) {
            ctx.window.request_redraw();
        }
    }
}

/// Adds a fractional row delta to `pending` and returns the whole rows to
/// report, leaving the fractional remainder for the next event. Truncates
/// toward zero like Ghostty's `ScrollAmount.accumulate`.
fn accumulate_scroll_rows(pending: &mut f32, rows: f32) -> i32 {
    if !rows.is_finite() || rows == 0.0 {
        return 0;
    }
    if !pending.is_finite() {
        *pending = 0.0;
    }
    let total = *pending + rows;
    let whole = total.trunc();
    *pending = total - whole;
    whole as i32
}

fn mouse_tracking_scroll_steps(
    delta: MouseScrollDelta,
    cell_height_px: f32,
    scroll_speed: f32,
    pending: &mut f32,
) -> i32 {
    match delta {
        MouseScrollDelta::LineDelta(_, dy) => {
            if cfg!(target_os = "macos") {
                // macOS reports wheel clicks as line deltas that can be
                // fractional (slow clicks ~0.1) or accelerated (>1).
                let scaled = dy * scroll_speed;
                let magnitude = scaled.abs().round().clamp(1.0, 24.0);
                if scaled < 0.0 {
                    -(magnitude as i32)
                } else {
                    magnitude as i32
                }
            } else {
                // Wayland/X11 high-resolution wheels emit fractional line
                // deltas; accumulate them so tiny ticks do not each become
                // a full wheel press.
                accumulate_scroll_rows(pending, dy * scroll_speed)
            }
        },
        MouseScrollDelta::PixelDelta(p) => {
            // winit supplies physical pixels; normalize by the physical cell
            // height. Factor 1x matches Ghostty's default precision multiplier
            // (and our non-TUI smooth-scroll path).
            let rows = p.y as f32 / cell_height_px.max(1.0) * scroll_speed;
            accumulate_scroll_rows(pending, rows)
        },
        _ => 0,
    }
}

fn scroll_pty_wheel(
    ctx: &Context,
    engine: &Engine,
    x: f32,
    y: f32,
    pty: &PtyHandle,
    delta: MouseScrollDelta,
    mods: u8,
) {
    let scale_factor = ctx.screen.scale_factor;
    let scroll_speed = ctx.config.terminal.scroll_speed.clamp(0.1, 10.0);
    let raw_dy = match delta {
        MouseScrollDelta::LineDelta(_, dy) => dy,
        MouseScrollDelta::PixelDelta(p) => {
            let scale = (ctx.glyph_size.1 * scale_factor).max(1.0);
            p.y as f32 / scale
        },
        _ => 0.0,
    };
    if raw_dy.abs() <= f32::EPSILON {
        return;
    }

    let encoder = pty.keyboard_encoder();
    if encoder.mouse_tracking_mode > 0 && !ctx.key_modifiers.shift_key() {
        // Mouse tracking on: TUI apps (Helix, Neovim, tmux, htop) already apply
        // their own per-event line multiplier (typically 3 lines per wheel
        // event). Match Ghostty's precision default of one wheel report per
        // cell height of finger travel, accumulating fractional deltas across
        // high-frequency events instead of multiplying them by 2.5x.
        let cell_height_px = (ctx.glyph_size.1 * scale_factor).max(1.0);
        let mut pending = pty.scroll_accum.get();
        let steps = mouse_tracking_scroll_steps(delta, cell_height_px, scroll_speed, &mut pending);
        pty.scroll_accum.set(pending);
        if steps != 0 {
            let btn = if steps > 0 { 4u8 } else { 5u8 };
            for _ in 0..steps.unsigned_abs().min(24) {
                send_mouse_wheel_event(ctx, engine, x, y, btn, mods);
            }
        }
        return;
    }

    if pty
        .scrollback
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .is_alt
        .load(Ordering::Acquire)
    {
        // Alt screen, no mouse tracking: send navigation keys using the same
        // normalized accumulation as mouse reporting.
        let cell_height_px = (ctx.glyph_size.1 * scale_factor).max(1.0);
        let mut pending = pty.scroll_accum.get();
        let steps = mouse_tracking_scroll_steps(delta, cell_height_px, scroll_speed, &mut pending);
        pty.scroll_accum.set(pending);
        for _ in 0..steps.unsigned_abs().min(24) {
            if steps > 0 {
                if mods & 8 != 0 {
                    pty.write(b"\x1b[5~");
                } else {
                    pty.write(b"\x1b[A");
                }
            } else if mods & 8 != 0 {
                pty.write(b"\x1b[6~");
            } else {
                pty.write(b"\x1b[B");
            }
        }
        ctx.window.request_redraw();
        return;
    }

    // Normal screen, no mouse tracking: sub-pixel smooth scrolling.
    match delta {
        MouseScrollDelta::PixelDelta(_) => {
            // Trackpad: immediate sub-pixel tracking scaled by scroll_speed.
            pty.scroll_target.set(None);
            let previous_viewport = pty
                .helix
                .borrow()
                .is_some()
                .then(|| HelixController::scroll_viewport_start(pty));
            let next = pty.current_scroll_pos() + raw_dy * scroll_speed;
            if pty.set_scroll_pos(next) {
                if let Some(previous_viewport) = previous_viewport {
                    HelixController::sync_cursor_after_scroll(pty, previous_viewport);
                }
                ctx.window.request_redraw();
            }
        },
        MouseScrollDelta::LineDelta(_, dy) => {
            // Mouse wheel: smoothly animate toward the target row.
            let previous_viewport = pty
                .helix
                .borrow()
                .is_some()
                .then(|| HelixController::scroll_viewport_start(pty));
            let max_reader = pty.scroll_max_reader() as f32;
            let base = pty
                .scroll_target
                .get()
                .unwrap_or_else(|| pty.current_scroll_pos());
            let target = (base + dy * 3.0 * scroll_speed).clamp(0.0, max_reader);
            pty.scroll_target.set(Some(target));
            pty.tick_smooth_scroll();
            if let Some(previous_viewport) = previous_viewport {
                HelixController::sync_cursor_after_scroll(pty, previous_viewport);
            }
            ctx.window.request_redraw();
        },
        _ => {},
    }
}

#[cfg(test)]
mod tests {
    use winit::{dpi::PhysicalPosition, event::MouseScrollDelta};

    use super::mouse_tracking_scroll_steps;

    #[test]
    fn precision_scroll_reports_one_wheel_event_per_cell_height() {
        let cell_height = 40.0_f32;
        let mut pending = 0.0_f32;

        // One full cell height must produce exactly one TUI wheel report, not
        // 2.5 reports as the old hardcoded multiplier did.
        let delta = MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, cell_height as f64));
        assert_eq!(
            mouse_tracking_scroll_steps(delta, cell_height, 1.0, &mut pending),
            1
        );
        assert!(pending.abs() < f32::EPSILON);
    }

    #[test]
    fn precision_scroll_accumulates_fractional_events_and_reverses_cleanly() {
        let cell_height = 40.0_f32;
        let mut pending = 0.0_f32;
        let quarter =
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, (cell_height / 4.0) as f64));

        assert_eq!(
            mouse_tracking_scroll_steps(quarter, cell_height, 1.0, &mut pending),
            0
        );
        assert_eq!(
            mouse_tracking_scroll_steps(quarter, cell_height, 1.0, &mut pending),
            0
        );
        assert_eq!(
            mouse_tracking_scroll_steps(quarter, cell_height, 1.0, &mut pending),
            0
        );
        assert_eq!(
            mouse_tracking_scroll_steps(quarter, cell_height, 1.0, &mut pending),
            1
        );
        assert!(pending.abs() < f32::EPSILON);

        // Opposite direction undoes a pending fraction instead of emitting a
        // spurious event.
        assert_eq!(
            mouse_tracking_scroll_steps(quarter, cell_height, 1.0, &mut pending),
            0
        );
        let reverse =
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -(cell_height / 4.0) as f64));
        assert_eq!(
            mouse_tracking_scroll_steps(reverse, cell_height, 1.0, &mut pending),
            0
        );
        assert!(pending.abs() < f32::EPSILON);
    }

    #[test]
    fn precision_scroll_respects_configured_speed_multiplier() {
        let cell_height = 40.0_f32;
        let mut pending = 0.0_f32;
        let delta = MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 20.0));

        assert_eq!(
            mouse_tracking_scroll_steps(delta, cell_height, 2.0, &mut pending),
            1
        );
        assert!(pending.abs() < f32::EPSILON);
    }
}
