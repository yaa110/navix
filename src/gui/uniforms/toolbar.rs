use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    color::Color,
    gui::uniforms::{BUTTON_MARGIN, BUTTON_RADIUS},
    manifest::{TabBarPosition, Theme},
};

pub const TOOLBAR_HEIGHT: f32 = (BUTTON_MARGIN + BUTTON_RADIUS) * 2.0;
pub const TOOLBAR_BORDER_THICKNESS: f32 = 1.0;
pub const SIDEBAR_WIDTH: f32 = 220.0;

/// GPU uniform for the application toolbar.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct ToolbarUniform {
    rgba: [f32; 4],
    border_rgba: [f32; 4],
    /// `0.0` = top, `1.0` = left, `2.0` = bottom, `3.0` = right.
    pub orientation: f32,
    pub sidebar_width: f32,
    pub height: f32,
    border_thickness: f32,
}

impl ToolbarUniform {
    /// Creates a new toolbar uniform.
    pub fn new(is_dark: bool, theme: &Theme, position: TabBarPosition) -> Self {
        Self {
            rgba: Self::color(is_dark, theme),
            border_rgba: Self::border_color(is_dark),
            orientation: position.as_shader_f32(),
            sidebar_width: SIDEBAR_WIDTH,
            height: TOOLBAR_HEIGHT,
            border_thickness: TOOLBAR_BORDER_THICKNESS,
        }
    }

    pub fn set_position(&mut self, position: TabBarPosition) {
        self.orientation = position.as_shader_f32();
    }

    pub fn position(&self) -> TabBarPosition {
        if self.orientation >= 2.5 {
            TabBarPosition::Right
        } else if self.orientation >= 1.5 {
            TabBarPosition::Bottom
        } else if self.orientation >= 0.5 {
            TabBarPosition::Left
        } else {
            TabBarPosition::Top
        }
    }

    /// Physical pixel `(origin_x, origin_y)` of the window-control button cluster.
    pub fn button_origin_px(&self, scale_factor: f32, res_x: f32, res_y: f32) -> (f32, f32) {
        match self.position() {
            TabBarPosition::Top | TabBarPosition::Left => (0.0, 0.0),
            TabBarPosition::Bottom => (0.0, res_y - self.height * scale_factor),
            TabBarPosition::Right => (res_x - self.sidebar_width * scale_factor, 0.0),
        }
    }

    /// Physical pixel `(center_x, center_y)` of the overflow menu button.
    pub fn overflow_center_px(
        &self,
        scale_factor: f32,
        res_x: f32,
        res_y: f32,
        margin_right: f32,
    ) -> (f32, f32) {
        let half_h = self.height * scale_factor * 0.5;
        let mr = margin_right * scale_factor;
        match self.position() {
            TabBarPosition::Top | TabBarPosition::Right => (res_x - mr, half_h),
            TabBarPosition::Left => (self.sidebar_width * scale_factor - mr, half_h),
            TabBarPosition::Bottom => (res_x - mr, res_y - half_h),
        }
    }

    /// Performs hit testing for the toolbar / sidebar header drag area.
    pub fn hit_test(
        &self,
        scale_factor: f32,
        res_x: f32,
        res_y: f32,
        mouse_x: f32,
        mouse_y: f32,
    ) -> bool {
        let h = self.height * scale_factor;
        let sw = self.sidebar_width * scale_factor;
        match self.position() {
            TabBarPosition::Top => mouse_y > 0.0 && mouse_y <= h,
            TabBarPosition::Bottom => mouse_y >= res_y - h && mouse_y <= res_y,
            TabBarPosition::Left => mouse_x > 0.0 && mouse_x <= sw && mouse_y > 0.0 && mouse_y <= h,
            TabBarPosition::Right => {
                mouse_x >= res_x - sw && mouse_x <= res_x && mouse_y > 0.0 && mouse_y <= h
            },
        }
    }

    /// Updates colors based on appearance and theme.
    pub fn set_color(&mut self, is_dark: bool, theme: &Theme) {
        self.rgba = Self::color(is_dark, theme);
        self.border_rgba = Self::border_color(is_dark);
    }

    /// Returns the toolbar border color based on appearance.
    pub fn border_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(20, 20, 20, 1.0)
        } else {
            Color::new(0, 0, 0, 0.25)
        }
        .into()
    }

    /// Returns the tab-bar/toolbar background color derived from the active
    /// theme's primary background. The background is darkened by 30% in dark
    /// appearance and 20% in light appearance; if the theme background is too
    /// dark to represent a darker color (for example pure black), it is
    /// lightened toward white using the same appearance-specific shift.
    pub fn color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        toolbar_color_for_background(&theme.surface.primary.background, is_dark).into()
    }
}

const TOOLBAR_DARK_SHIFT: f32 = 0.30;
const TOOLBAR_LIGHT_SHIFT: f32 = 0.20;

fn toolbar_color_shift(is_dark: bool) -> f32 {
    if is_dark {
        TOOLBAR_DARK_SHIFT
    } else {
        TOOLBAR_LIGHT_SHIFT
    }
}

fn toolbar_color_for_background(bg: &Color, is_dark: bool) -> Color {
    let shift = toolbar_color_shift(is_dark);
    let darker = Color {
        red: (bg.red * (1.0 - shift)).clamp(0.0, 1.0),
        green: (bg.green * (1.0 - shift)).clamp(0.0, 1.0),
        blue: (bg.blue * (1.0 - shift)).clamp(0.0, 1.0),
        alpha: bg.alpha,
    };
    let to_u8 = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    let darker_is_visible = to_u8(darker.red) != to_u8(bg.red)
        || to_u8(darker.green) != to_u8(bg.green)
        || to_u8(darker.blue) != to_u8(bg.blue);

    if darker_is_visible {
        darker
    } else {
        let lighter = |channel: f32| (channel + (1.0 - channel) * shift).clamp(0.0, 1.0);
        Color {
            red: lighter(bg.red),
            green: lighter(bg.green),
            blue: lighter(bg.blue),
            alpha: bg.alpha,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ToolbarUniform, toolbar_color_for_background};
    use crate::{color::Color, manifest::Theme};

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-5,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn toolbar_color_darkens_dark_theme_by_30_percent_and_light_theme_by_20_percent() {
        let dark = Theme::default_dark();
        let dark_bg = &dark.surface.primary.background;
        let derived_dark = toolbar_color_for_background(dark_bg, true);
        assert_close(derived_dark.red, dark_bg.red * 0.70);
        assert_close(derived_dark.green, dark_bg.green * 0.70);
        assert_close(derived_dark.blue, dark_bg.blue * 0.70);
        assert_close(derived_dark.alpha, dark_bg.alpha);
        let expected_dark: [f32; 4] = derived_dark.into();
        assert_eq!(ToolbarUniform::color(true, &dark), expected_dark);

        let light = Theme::default_light();
        let light_bg = &light.surface.primary.background;
        let derived_light = toolbar_color_for_background(light_bg, false);
        assert_close(derived_light.red, light_bg.red * 0.80);
        assert_close(derived_light.green, light_bg.green * 0.80);
        assert_close(derived_light.blue, light_bg.blue * 0.80);
        assert_close(derived_light.alpha, light_bg.alpha);
        let expected_light: [f32; 4] = derived_light.into();
        assert_eq!(ToolbarUniform::color(false, &light), expected_light);
    }

    #[test]
    fn toolbar_color_falls_back_to_lighter_using_appearance_shift_for_black() {
        let black = Color::new(0, 0, 0, 1.0);
        for (is_dark, shift) in [(true, 0.30), (false, 0.20)] {
            let derived = toolbar_color_for_background(&black, is_dark);
            assert_close(derived.red, shift);
            assert_close(derived.green, shift);
            assert_close(derived.blue, shift);
            assert_close(derived.alpha, 1.0);
        }
    }

    #[test]
    fn toolbar_color_falls_back_when_darkening_rounds_back_to_same_color() {
        let near_black = Color::new(1, 1, 1, 0.75);
        for (is_dark, shift) in [(true, 0.30), (false, 0.20)] {
            let derived = toolbar_color_for_background(&near_black, is_dark);
            let expected = 1.0 / 255.0 + (1.0 - 1.0 / 255.0) * shift;
            assert_close(derived.red, expected);
            assert_close(derived.green, expected);
            assert_close(derived.blue, expected);
            assert_close(derived.alpha, 0.75);
        }
    }
}
