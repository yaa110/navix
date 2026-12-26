use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::color::Color;

/// GPU uniform for the toolbar overflow menu button.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct OverflowUniform {
    pub icon_rgba: [f32; 4],
    pub hover_rgba: [f32; 4],
    _padding: [f32; 2],
    pub size: f32,
    pub margin_right: f32,
    pub line_thickness: f32,
    pub line_width: f32,
    pub line_gap: f32,
    pub hover_radius: f32,
}

impl OverflowUniform {
    /// Creates a new overflow button uniform.
    pub fn new(is_dark: bool) -> Self {
        Self {
            icon_rgba: Self::icon_color(is_dark),
            hover_rgba: Self::hover_color(is_dark),
            size: 14.0,
            margin_right: 22.0,
            line_thickness: 1.0,
            line_width: 6.0,
            line_gap: 4.5,
            hover_radius: 4.0,
            _padding: [0.0; 2],
        }
    }

    /// Returns the icon color based on appearance.
    pub fn icon_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(227, 227, 227, 1.0)
        } else {
            Color::new(28, 28, 28, 1.0)
        }
        .into()
    }

    /// Returns the hover background color based on appearance.
    pub fn hover_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(60, 60, 60, 1.0)
        } else {
            Color::new(195, 195, 195, 1.0)
        }
        .into()
    }

    /// Updates colors based on appearance.
    pub fn set_color(&mut self, is_dark: bool) {
        self.icon_rgba = Self::icon_color(is_dark);
        self.hover_rgba = Self::hover_color(is_dark);
    }

    /// Performs hit testing for the overflow button.
    pub fn hit_test(
        &self,
        scale_factor: f32,
        right_edge_px: f32,
        toolbar_height: f32,
        mouse_x: f32,
        mouse_y: f32,
    ) -> bool {
        let half_size = self.size * scale_factor;
        let center_x = right_edge_px - self.margin_right * scale_factor;
        let center_y = (toolbar_height * scale_factor) / 2.0;

        mouse_x >= center_x - half_size
            && mouse_x <= center_x + half_size
            && mouse_y >= center_y - half_size
            && mouse_y <= center_y + half_size
    }
}
