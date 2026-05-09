use crate::color::Color;
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

pub const BUTTON_RADIUS: f32 = 7.0;
pub const BUTTON_MARGIN: f32 = 14.0;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ButtonUniform {
    pub rgba: [f32; 4],
    pub radius: f32,
    pub margin: f32,
    pub spacing: f32,
    pub _padding: f32,
}

impl ButtonUniform {
    pub fn new(is_dark: bool) -> Self {
        let color = Self::color(is_dark);
        Self {
            rgba: [color.red, color.green, color.blue, color.alpha],
            radius: BUTTON_RADIUS,
            margin: BUTTON_MARGIN,
            spacing: 22.0,
            _padding: 0.0,
        }
    }

    pub fn set_color(&mut self, is_dark: bool) {
        let color = Self::color(is_dark);
        self.rgba = [color.red, color.green, color.blue, color.alpha];
    }

    /// Performs a geometric hit test to determine if a screen coordinate falls within
    /// the bounds of a window control button.
    ///
    /// # Returns
    /// * `0` - No button was hit (empty space).
    /// * `1` - The **Close** button (leftmost).
    /// * `2` - The **Minimize** button (middle).
    /// * `3` - The **Maximize** button (rightmost).
    pub fn hit_test(&self, scale_factor: f32, mouse_x: f32, mouse_y: f32) -> u8 {
        let radius_squared = (self.radius * scale_factor).powi(2);
        let center_y = (self.margin + self.radius) * scale_factor;

        for i in 0..3 {
            let center_x = (self.margin + self.radius + (i as f32 * self.spacing)) * scale_factor;
            // Calculate mouse and center squared distance using Pythagorean theorem.
            let distance_squared = (mouse_x - center_x).powi(2) + (mouse_y - center_y).powi(2);
            if distance_squared <= radius_squared {
                return i + 1;
            }
        }
        0
    }

    fn color(is_dark: bool) -> Color {
        if is_dark {
            Color::new(140, 140, 140, 1.0)
        } else {
            Color::new(152, 152, 152, 1.0)
        }
    }
}
