use crate::{
    gui::{
        Context, Engine,
        chrome::HitObject,
        handlers::ActionHandler,
        uniforms::TOOLBAR_HEIGHT,
        widgets::{MenuCacheKey, MenuItem, SCROLLBAR_WHEEL_STEP, TABS_LEFT_INSET_SHOW_BUTTONS},
    },
    manifest::Action,
};
use winit::{
    dpi::PhysicalPosition,
    event::{ButtonSource, ElementState, MouseButton, MouseScrollDelta},
    event_loop::ActiveEventLoop,
};

pub struct PointerMovedHandler;

pub struct PointerButtonHandler;

pub struct MouseWheelHandler;

impl PointerMovedHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, position: PhysicalPosition<f64>) {
        let x = position.x as f32;
        let y = position.y as f32;
        let scale_factor = ctx.screen.scale_factor;

        if engine.is_tab_dragging() {
            if engine.tab_drag_to(x / scale_factor) {
                ctx.window.request_redraw();
            }
            engine.update_mouse_position(x, y);
            return;
        }

        let mut dirty = false;

        if engine.is_scrollbar_dragging() {
            dirty |= engine.tabs_scrollbar_drag_to(x / scale_factor);
        } else if engine.renderer.chrome.pipeline.bindings.menu.is_visible {
            dirty = engine
                .renderer
                .chrome
                .pipeline
                .bindings
                .menu
                .update_hover(x / scale_factor, y / scale_factor);
            if dirty {
                engine.update_menu();
            }
        }

        dirty |= engine.update_mouse_position(x, y);

        if dirty {
            ctx.window.request_redraw();
        }
    }
}

impl PointerButtonHandler {
    pub fn handle(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        state: ElementState,
        button: ButtonSource,
        position: PhysicalPosition<f64>,
    ) {
        let is_pressed = matches!(state, ElementState::Pressed);
        let mut dirty = false;

        if is_pressed {
            if matches!(button, ButtonSource::Mouse(MouseButton::Left)) {
                dirty |= Self::on_press(ctx, engine, position);
            }
        } else {
            match button {
                ButtonSource::Mouse(MouseButton::Left) => {
                    dirty |= Self::on_click(ctx, engine, event_loop, conf_path);
                }
                ButtonSource::Mouse(MouseButton::Right) => {
                    // TODO show context menu when mouse is_pressed (not when released). It should handle movement.
                    dirty |= Self::on_right_click(ctx, engine, event_loop, conf_path, position);
                }
                _ => (),
            };
        }

        engine.update_mouse_pressed(is_pressed);

        if dirty {
            ctx.window.request_redraw();
        }
    }

    fn on_press(ctx: &Context, engine: &mut Engine, position: PhysicalPosition<f64>) -> bool {
        match engine.renderer.chrome.pipeline.bindings.hit_test() {
            HitObject::Toolbar => {
                let _ = ctx.window.drag_window().map_err(|err| {
                    tracing::error!(error = %err, "failed to drag window");
                });
                false
            }
            HitObject::TabsScrollbarThumb => {
                engine.tabs_scrollbar_drag_begin();
                true
            }
            HitObject::TabsScrollbarTrack => {
                engine.tabs_scrollbar_jump(position.x as f32 / ctx.screen.scale_factor);
                true
            }
            HitObject::Tab(id) => {
                engine.tab_drag_begin(id, position.x as f32 / ctx.screen.scale_factor)
            }
            HitObject::CloseButton | HitObject::MaximizeButton | HitObject::MinimizeButton => true,
            _ => false,
        }
    }

    fn on_click(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
    ) -> bool {
        if engine.is_tab_dragging() {
            return engine.tab_drag_end();
        }

        if engine.is_scrollbar_dragging() {
            engine.tabs_scrollbar_drag_end();
            return true;
        }

        match engine.renderer.chrome.pipeline.bindings.hit_test() {
            HitObject::CloseButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::Quit)
            }
            HitObject::MinimizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMinimize)
            }
            HitObject::MaximizeButton => {
                ActionHandler::handle(ctx, engine, event_loop, conf_path, Action::WindowMaximize)
            }
            HitObject::Overflow => {
                engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .menu
                    .set_items(MenuCacheKey::OverflowMenu, MenuItem::overflow_items());
                engine.renderer.chrome.pipeline.bindings.menu.show(
                    &ctx.screen,
                    ctx.screen.logical_width(),
                    engine.renderer.chrome.pipeline.bindings.toolbar.height
                        - engine.renderer.chrome.pipeline.bindings.overflow.line_gap,
                );
                engine.render_menu();
                true
            }
            HitObject::MenuAction(action) => {
                let mut dirty = Self::hide_menu(engine);
                dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
                dirty
            }
            HitObject::MenuSplitter => false,
            HitObject::MenuOutside => Self::hide_menu(engine),
            HitObject::TabCloseButton(id) => {
                engine.tab_close(id);
                if engine.tabs_is_empty() {
                    event_loop.exit();
                }
                true
            }
            _ => false,
        }
    }

    fn hide_menu(engine: &mut Engine) -> bool {
        if engine.renderer.chrome.pipeline.bindings.menu.is_visible {
            engine.renderer.chrome.pipeline.bindings.menu.hide();
            engine.render_menu();
            return true;
        }
        false
    }

    fn on_right_click(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        position: PhysicalPosition<f64>,
    ) -> bool {
        let bindings = &mut engine.renderer.chrome.pipeline.bindings;

        if let HitObject::MenuAction(action) = bindings.hit_test() {
            let mut dirty = Self::hide_menu(engine);
            dirty |= ActionHandler::handle(ctx, engine, event_loop, conf_path, action);
            return dirty;
        }

        let x = position.x as f32 / ctx.screen.scale_factor;
        let y = position.y as f32 / ctx.screen.scale_factor;

        let show_custom_buttons = bindings.state.custom_buttons > 0.5;
        let show_toolbar = bindings.state.show_toolbar > 0.5;
        if y < TOOLBAR_HEIGHT
            && (show_toolbar || (show_custom_buttons && x < TABS_LEFT_INSET_SHOW_BUTTONS))
        {
            return Self::hide_menu(engine);
        }

        bindings
            .menu
            .set_items(MenuCacheKey::ContextMenu, MenuItem::context_items());
        bindings.menu.show(&ctx.screen, x, y);
        engine.render_menu();
        true
    }
}

impl MouseWheelHandler {
    pub fn handle(
        ctx: &Context,
        engine: &mut Engine,
        delta: MouseScrollDelta,
        position: PhysicalPosition<f64>,
    ) {
        let scale_factor = ctx.screen.scale_factor;
        let x = position.x as f32 / scale_factor;
        let y = position.y as f32 / scale_factor;
        if !engine.tab_bar_in_zone(x, y) {
            return;
        }

        let dx = match delta {
            MouseScrollDelta::LineDelta(dx, _) => dx * SCROLLBAR_WHEEL_STEP,
            MouseScrollDelta::PixelDelta(p) => p.x as f32,
        };
        if dx.abs() <= f32::EPSILON {
            return;
        }

        // Wheel right (positive dx) → scroll content left → scroll_offset increases.
        if engine.scroll_tab_bar(-dx) {
            ctx.window.request_redraw();
        }
    }
}
