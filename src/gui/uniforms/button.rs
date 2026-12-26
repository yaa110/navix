use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{color::Color, gui::handlers::HitObject};

pub const BUTTON_RADIUS: f32 = 6.5;
pub const BUTTON_MARGIN: f32 = 14.0;
pub const BUTTON_SPACING: f32 = 22.0;

/// GPU uniform for chrome control buttons.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ButtonUniform {
    rgba: [f32; 4],
    radius: f32,
    margin: f32,
    spacing: f32,
    _padding: f32,
}

impl ButtonUniform {
    /// Creates a new button uniform.
    pub fn new(is_dark: bool) -> Self {
        Self {
            rgba: Self::color(is_dark),
            radius: BUTTON_RADIUS,
            margin: BUTTON_MARGIN,
            spacing: BUTTON_SPACING,
            _padding: 0.0,
        }
    }

    /// Updates the button color.
    pub fn set_color(&mut self, is_dark: bool) {
        self.rgba = Self::color(is_dark);
    }

    /// Performs hit testing for the three control buttons.
    pub fn hit_test(
        &self,
        scale_factor: f32,
        origin_x: f32,
        origin_y: f32,
        mouse_x: f32,
        mouse_y: f32,
    ) -> HitObject {
        let radius_squared = (self.radius * scale_factor).powi(2);
        let center_y = origin_y + (self.margin + self.radius) * scale_factor;

        for i in 0..3 {
            let center_x =
                origin_x + (self.margin + self.radius + (i as f32 * self.spacing)) * scale_factor;
            let distance_squared = (mouse_x - center_x).powi(2) + (mouse_y - center_y).powi(2);
            if distance_squared <= radius_squared {
                return match i {
                    0 => HitObject::CloseButton,
                    1 => HitObject::MinimizeButton,
                    2 => HitObject::MaximizeButton,
                    _ => HitObject::None,
                };
            }
        }

        HitObject::None
    }

    /// Returns true if the mouse is within the general button cluster area.
    pub fn in_zone(
        &self,
        scale_factor: f32,
        origin_x: f32,
        origin_y: f32,
        mouse_x: f32,
        mouse_y: f32,
    ) -> bool {
        let margin = self.margin * scale_factor;
        let radius = self.radius * scale_factor;
        let spacing = self.spacing * scale_factor;
        mouse_x >= origin_x + margin
            && mouse_x <= origin_x + margin + 2.0 * radius + 2.0 * spacing
            && mouse_y >= origin_y + margin
            && mouse_y <= origin_y + margin + 2.0 * radius
    }

    /// Returns the button background color based on appearance.
    pub fn color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(140, 140, 140, 1.0)
        } else {
            Color::new(152, 152, 152, 1.0)
        }
        .into()
    }
}
