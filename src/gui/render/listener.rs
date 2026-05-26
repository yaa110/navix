use wgpu::{Device, Queue};

use crate::gui::Context;

/// Interface for UI components that respond to engine-level events.
pub trait EventListener {
    /// Invoked when the application configuration is reloaded.
    fn on_config(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {}
    /// Invoked when the system theme or appearance mode changes.
    fn on_appearance(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {}
    /// Invoked when screen dimensions or scale factor change.
    fn on_screen(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {}
    /// Invoked when the mouse cursor moves.
    fn on_cursor_move(
        &mut self,
        _ctx: &Context,
        _device: &Device,
        _queue: &Queue,
        _physical_x: f32,
        _physical_y: f32,
    ) -> bool {
        false
    }
    /// Invoked when a mouse button is pressed or released.
    fn on_mouse_press(
        &mut self,
        _ctx: &Context,
        _device: &Device,
        _queue: &Queue,
        _is_pressed: bool,
    ) {
    }
    /// Invoked when the Escape key is pressed or a generic "close" action is requested.
    fn on_escape(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) -> bool {
        false
    }
}
