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
    pub dot_radius: f32,
    pub _dot_padding: f32,
    pub dot_gap: f32,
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
            dot_radius: 1.5,
            _dot_padding: 0.0,
            dot_gap: 4.5,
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
        center_x: f32,
        center_y: f32,
        mouse_x: f32,
        mouse_y: f32,
    ) -> bool {
        let half_size = self.size * scale_factor;

        mouse_x >= center_x - half_size
            && mouse_x <= center_x + half_size
            && mouse_y >= center_y - half_size
            && mouse_y <= center_y + half_size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_icon_uses_three_vertical_dots() {
        let uniform = OverflowUniform::new(true);
        assert!(uniform.dot_radius > 0.0);
        assert!(
            uniform.dot_gap > uniform.dot_radius * 2.0,
            "vertical dots must have a visible gap between them"
        );
        let shader = include_str!("../shaders/chrome.wgsl");
        let start = shader.find("fn apply_overflow").expect("apply_overflow");
        let end = shader[start..]
            .find("fn apply_new_tab")
            .map_or(shader.len(), |offset| start + offset);
        let overflow = &shader[start..end];
        assert!(
            overflow.matches("sd_circle").count() >= 3,
            "overflow icon must draw three round dots"
        );
        assert!(
            !overflow.contains("sd_segment"),
            "overflow icon must not draw horizontal hamburger bars"
        );
        assert!(
            overflow.contains("-gap") && overflow.contains("gap"),
            "overflow dots must be stacked vertically"
        );
    }
}
