use bytemuck::{Pod, Zeroable};
use zepix_macros::Std140;

use crate::gui::Screen;

/// GPU uniform for screen resolution and scale factor.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ScreenUniform {
    pub resolution: [f32; 2],
    pub scale_factor: f32,
    _padding: f32,
}

impl ScreenUniform {
    /// Creates a new screen uniform.
    pub fn new(scale_factor: f32) -> Self {
        Self {
            resolution: [0.0; 2],
            scale_factor,
            _padding: 0.0,
        }
    }

    /// Updates the resolution and scale factor from screen state.
    pub fn update(&mut self, screen: &Screen) {
        self.resolution = [screen.width as f32, screen.height as f32];
        self.scale_factor = screen.scale_factor;
    }
}
