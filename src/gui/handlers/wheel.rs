use std::sync::atomic::Ordering;

use winit::{dpi::PhysicalPosition, event::MouseScrollDelta};

use crate::{
    gui::{
        Context,
        handlers::mouse::{mouse_mods, pty_under_cursor, send_mouse_wheel_event},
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
        // event). Never clamp sub-row trackpad deltas up to 1 event per tick or
        // multiply discrete wheel notches by 3x.
        let steps = match delta {
            MouseScrollDelta::LineDelta(_, dy) => {
                (dy * scroll_speed).abs().round().clamp(1.0, 24.0) as usize
            },
            MouseScrollDelta::PixelDelta(_) => {
                // Standard ~2.5 wheel events per cell height of pixel travel
                // (accumulated smoothly across 120Hz trackpad ticks), matching
                // Ghostty/Alacritty responsiveness in Helix/Neovim/tmux while
                // letting the app apply its own `scroll-lines` setting.
                let accum = pty.scroll_accum.get() + raw_dy * 2.5 * scroll_speed;
                let whole = accum.trunc() as i32;
                pty.scroll_accum.set(accum - whole as f32);
                whole.unsigned_abs().min(24) as usize
            },
            _ => 0,
        };
        if steps > 0 {
            let btn = if raw_dy > 0.0 { 4u8 } else { 5u8 };
            for _ in 0..steps {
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
        // Alt screen, no mouse tracking: send navigation keys.
        let steps = match delta {
            MouseScrollDelta::LineDelta(_, dy) => {
                (dy * scroll_speed).abs().round().clamp(1.0, 24.0) as usize
            },
            MouseScrollDelta::PixelDelta(_) => {
                let accum = pty.scroll_accum.get() + raw_dy * scroll_speed;
                let whole = accum.trunc() as i32;
                pty.scroll_accum.set(accum - whole as f32);
                whole.unsigned_abs().min(24) as usize
            },
            _ => 0,
        };
        for _ in 0..steps {
            if raw_dy > 0.0 {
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
            let next = pty.current_scroll_pos() + raw_dy * scroll_speed;
            if pty.set_scroll_pos(next) {
                ctx.window.request_redraw();
            }
        },
        MouseScrollDelta::LineDelta(_, dy) => {
            // Mouse wheel: smoothly animate toward the target row.
            let max_reader = pty.scroll_max_reader() as f32;
            let base = pty
                .scroll_target
                .get()
                .unwrap_or_else(|| pty.current_scroll_pos());
            let target = (base + dy * 3.0 * scroll_speed).clamp(0.0, max_reader);
            pty.scroll_target.set(Some(target));
            pty.tick_smooth_scroll();
            ctx.window.request_redraw();
        },
        _ => {},
    }
}
