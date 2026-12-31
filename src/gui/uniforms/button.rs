use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::{
        handlers::HitObject,
        uniforms::{darkest_theme_rgba, foreground_rgba_with_opacity, has_dark_primary_text},
    },
    manifest::Theme,
};

pub const BUTTON_RADIUS: f32 = 6.5;
pub const BUTTON_MARGIN: f32 = 14.0;
pub const BUTTON_SPACING: f32 = 22.0;

/// GPU uniform for chrome control buttons.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ButtonUniform {
    rgba: [f32; 4],
    pub icon_rgba: [f32; 4],
    radius: f32,
    margin: f32,
    spacing: f32,
    _padding: f32,
}

impl ButtonUniform {
    /// Creates a new button uniform.
    pub fn new(theme: &Theme) -> Self {
        Self {
            rgba: Self::color(theme),
            icon_rgba: Self::icon_color(theme),
            radius: BUTTON_RADIUS,
            margin: BUTTON_MARGIN,
            spacing: BUTTON_SPACING,
            _padding: 0.0,
        }
    }

    /// Updates the button colors from the active theme.
    pub fn set_color(&mut self, theme: &Theme) {
        self.rgba = Self::color(theme);
        self.icon_rgba = Self::icon_color(theme);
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

    /// Returns the theme-derived button background color.
    pub fn color(theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(
            theme,
            if has_dark_primary_text(theme) {
                0.50
            } else {
                0.30
            },
        )
    }

    /// Returns the theme-derived glyph color for window controls.
    pub fn icon_color(theme: &Theme) -> [f32; 4] {
        darkest_theme_rgba(theme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gui::uniforms::foreground_rgba_with_opacity, manifest::Theme};

    #[test]
    fn button_colors_follow_theme_foreground_and_surface_contrast() {
        for theme in [Theme::default_dark(), Theme::default_light()] {
            let uniform = ButtonUniform::new(&theme);
            let expected_fill = foreground_rgba_with_opacity(
                &theme,
                if has_dark_primary_text(&theme) {
                    0.50
                } else {
                    0.30
                },
            );
            assert_eq!(uniform.rgba, expected_fill);
            assert_eq!(uniform.icon_rgba, darkest_theme_rgba(&theme));
        }
    }
}
