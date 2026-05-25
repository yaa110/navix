use wgpu::{Device, Queue};

use crate::gui::Context;

pub trait EventListener {
    fn on_config(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {}
    fn on_appearance(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {}
    fn on_screen(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) {}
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
    fn on_mouse_press(
        &mut self,
        _ctx: &Context,
        _device: &Device,
        _queue: &Queue,
        _is_pressed: bool,
    ) {
    }
    fn on_escape(&mut self, _ctx: &Context, _device: &Device, _queue: &Queue) -> bool {
        false
    }
}
