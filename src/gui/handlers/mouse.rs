use crate::gui::{Context, HitObject, Renderer};
use winit::{
    dpi::PhysicalPosition,
    event::{ButtonSource, ElementState, MouseButton},
    event_loop::ActiveEventLoop,
};

pub struct PointerMovedHandler;

pub struct PointerButtonHandler;

impl PointerMovedHandler {
    pub fn handle(ctx: &mut Context, renderer: &mut Renderer, position: PhysicalPosition<f64>) {
        renderer.update_mouse_position(position.x as _, position.y as _);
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
            HitObject::Overflow => (), // TODO
            _ => (),
        }
    }
}
