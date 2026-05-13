use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ScreenUniform {
    pub resolution: [f32; 2],
    _padding: [f32; 2],
}

impl Default for ScreenUniform {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenUniform {
    pub fn new() -> Self {
        Self {
            resolution: [0.0; 2],
            _padding: [0.0; 2],
        }
    }
}
