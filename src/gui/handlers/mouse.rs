use crate::gui::{
    Context, HitObject, Renderer,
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
    pub fn handle(ctx: &mut Context, renderer: &mut Renderer, position: PhysicalPosition<f64>) {
        renderer.update_mouse_position(position.x as _, position.y as _);

        if renderer.chrome.menu.is_visible {
            renderer.chrome.menu.update_hover(
                position.x as f32 / ctx.screen.scale_factor,
                position.y as f32 / ctx.screen.scale_factor,
            );
            renderer.update_menu();
        }

        ctx.window.request_redraw();
    }
}

impl PointerButtonHandler {
    pub fn handle(
        ctx: &Context,
        renderer: &mut Renderer,
        event_loop: &dyn ActiveEventLoop,
        state: ElementState,
        button: ButtonSource,
    ) {
        let is_pressed = matches!(state, ElementState::Pressed);
        if is_pressed {
            if matches!(button, ButtonSource::Mouse(MouseButton::Left)) {
                Self::on_press(ctx, renderer);
            }
        } else {
            match button {
                ButtonSource::Mouse(MouseButton::Left) => Self::on_click(ctx, renderer, event_loop),
                _ => (),
            };
        }
        renderer.update_mouse_pressed(is_pressed);
        ctx.window.request_redraw();
    }

    fn on_press(ctx: &Context, renderer: &mut Renderer) {
        match renderer.chrome.hit_test(&ctx.config) {
            HitObject::Toolbar => {
                let _ = ctx.window.drag_window().map_err(|err| {
                    tracing::error!(error = %err, "failed to drag window");
                });
            }
            _ => (),
        }
    }

    fn on_click(ctx: &Context, renderer: &mut Renderer, event_loop: &dyn ActiveEventLoop) {
        match renderer.chrome.hit_test(&ctx.config) {
            HitObject::CloseButton => event_loop.exit(),
            HitObject::MinimizeButton => ctx.window.set_minimized(true),
            HitObject::MaximizeButton => ctx.window.set_maximized(!ctx.window.is_maximized()),
            HitObject::Overflow => {
                renderer.chrome.menu.set_items(MenuItem::overflow_items());
                renderer.chrome.menu.show(
                    &ctx.screen,
                    ctx.screen.logical_width(),
                    renderer.chrome.toolbar.height - renderer.chrome.overflow.line_gap,
                );
                renderer.render_menu();
                ctx.window.request_redraw();
            }
            HitObject::MenuAction(id) => {
                renderer.chrome.menu.hide();
                renderer.render_menu();
                ctx.window.request_redraw();
                Self::on_menu(ctx, event_loop, id);
            }
            HitObject::MenuSplitter => (),
            HitObject::MenuOutside => {
                renderer.chrome.menu.hide();
                renderer.render_menu();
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
