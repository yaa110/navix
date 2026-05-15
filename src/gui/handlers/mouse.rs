use crate::gui::{
    Context, Engine,
    chrome::HitObject,
    uniforms::TOOLBAR_HEIGHT,
    widgets::{MenuCacheKey, MenuID, MenuItem},
};
use winit::{
    dpi::PhysicalPosition,
    event::{ButtonSource, ElementState, MouseButton},
    event_loop::ActiveEventLoop,
    monitor::Fullscreen,
};

pub struct PointerMovedHandler;

pub struct PointerButtonHandler;

impl PointerMovedHandler {
    pub fn handle(ctx: &mut Context, engine: &mut Engine, position: PhysicalPosition<f64>) {
        let x = position.x as f32;
        let y = position.y as f32;
        let mut dirty = false;

        if engine.renderer.chrome.pipeline.bindings.menu.is_visible {
            let sf = ctx.screen.scale_factor;
            dirty = engine
                .renderer
                .chrome
                .pipeline
                .bindings
                .menu
                .update_hover(x / sf, y / sf);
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
                dirty |= Self::on_press(ctx, engine);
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

    fn on_press(ctx: &Context, engine: &mut Engine) -> bool {
        if let HitObject::Toolbar = engine.renderer.chrome.pipeline.bindings.hit_test() {
            // TODO do not drag when pressing a tab.
            let _ = ctx.window.drag_window().map_err(|err| {
                tracing::error!(error = %err, "failed to drag window");
            });
            return false;
        }
        true
    }

    fn on_click(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
    ) -> bool {
        match engine.renderer.chrome.pipeline.bindings.hit_test() {
            HitObject::CloseButton => {
                event_loop.exit();
                false
            }
            HitObject::MinimizeButton => {
                ctx.window.set_minimized(true);
                false
            }
            HitObject::MaximizeButton => {
                ctx.window.set_maximized(!ctx.window.is_maximized());
                false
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
            HitObject::MenuAction(id) => {
                let mut dirty = Self::hide_menu(engine);
                dirty |= Self::on_menu(ctx, engine, event_loop, conf_path, id);
                dirty
            }
            HitObject::MenuSplitter => false,
            HitObject::MenuOutside => Self::hide_menu(engine),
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
        if let HitObject::MenuAction(id) = engine.renderer.chrome.pipeline.bindings.hit_test() {
            let mut dirty = Self::hide_menu(engine);
            dirty |= Self::on_menu(ctx, engine, event_loop, conf_path, id);
            return dirty;
        }

        let x = position.x as f32 / ctx.screen.scale_factor;
        let y = position.y as f32 / ctx.screen.scale_factor;

        if y < TOOLBAR_HEIGHT {
            return Self::hide_menu(engine);
        }

        engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .menu
            .set_items(MenuCacheKey::ContextMenu, MenuItem::context_items());
        engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .menu
            .show(&ctx.screen, x, y);
        engine.render_menu();
        true
    }

    fn on_menu(
        ctx: &mut Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        conf_path: &str,
        id: MenuID,
    ) -> bool {
        match id {
            MenuID::About => false, // TODO
            MenuID::FullScreen => {
                ctx.window
                    .set_fullscreen(if ctx.window.fullscreen().is_some() {
                        None
                    } else {
                        Some(Fullscreen::Borderless(None))
                    });
                false
            }
            MenuID::Quit => {
                event_loop.exit();
                false
            }
            MenuID::Screenshot => false, // TODO
            MenuID::Settings => false,   // TODO
            MenuID::ReloadConfig => ctx
                .reload_config(engine, conf_path)
                .map_err(|err| {
                    tracing::error!(
                        error = %err, path = conf_path,
                        "failed to reload config"
                    );
                })
                .unwrap_or(false),
            MenuID::Copy => false,          // TODO
            MenuID::Paste => false,         // TODO
            MenuID::ResetTerminal => false, // TODO
        }
    }
}
