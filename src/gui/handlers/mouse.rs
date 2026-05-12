use crate::gui::{
    Context, Engine,
    chrome::HitObject,
    widgets::{MenuID, MenuItem},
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
        ctx: &Context,
        engine: &mut Engine,
        event_loop: &dyn ActiveEventLoop,
        state: ElementState,
        button: ButtonSource,
    ) {
        let is_pressed = matches!(state, ElementState::Pressed);
        if is_pressed {
            if matches!(button, ButtonSource::Mouse(MouseButton::Left)) {
                Self::on_press(ctx, engine);
            }
        } else {
            match button {
                ButtonSource::Mouse(MouseButton::Left) => Self::on_click(ctx, engine, event_loop),
                _ => (),
            };
        }
        engine.update_mouse_pressed(is_pressed);
        ctx.window.request_redraw();
    }

    fn on_press(ctx: &Context, engine: &mut Engine) {
        match engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .hit_test(&ctx.config)
        {
            HitObject::Toolbar => {
                let _ = ctx.window.drag_window().map_err(|err| {
                    tracing::error!(error = %err, "failed to drag window");
                });
            }
            _ => (),
        }
    }

    fn on_click(ctx: &Context, engine: &mut Engine, event_loop: &dyn ActiveEventLoop) {
        match engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .hit_test(&ctx.config)
        {
            HitObject::CloseButton => event_loop.exit(),
            HitObject::MinimizeButton => ctx.window.set_minimized(true),
            HitObject::MaximizeButton => ctx.window.set_maximized(!ctx.window.is_maximized()),
            HitObject::Overflow => {
                engine
                    .renderer
                    .chrome
                    .pipeline
                    .bindings
                    .menu
                    .set_items(MenuItem::overflow_items());
                engine.renderer.chrome.pipeline.bindings.menu.show(
                    &ctx.screen,
                    ctx.screen.logical_width(),
                    engine.renderer.chrome.pipeline.bindings.toolbar.height
                        - engine.renderer.chrome.pipeline.bindings.overflow.line_gap,
                );
                engine.render_menu();
                ctx.window.request_redraw();
            }
            HitObject::MenuAction(id) => {
                engine.renderer.chrome.pipeline.bindings.menu.hide();
                engine.render_menu();
                ctx.window.request_redraw();
                Self::on_menu(ctx, event_loop, id);
            }
            HitObject::MenuSplitter => (),
            HitObject::MenuOutside => {
                engine.renderer.chrome.pipeline.bindings.menu.hide();
                engine.render_menu();
                ctx.window.request_redraw();
            }
            _ => (),
        }
    }

    fn on_menu(ctx: &Context, event_loop: &dyn ActiveEventLoop, id: MenuID) {
        match id {
            MenuID::About => (), // TODO
            MenuID::FullScreen => ctx
                .window
                .set_fullscreen(if ctx.window.fullscreen().is_some() {
                    None
                } else {
                    Some(Fullscreen::Borderless(None))
                }),
            MenuID::Quit => event_loop.exit(),
            MenuID::Screenshot => (),   // TODO
            MenuID::Settings => (),     // TODO
            MenuID::ReloadConfig => (), // TODO
        }
    }
}
