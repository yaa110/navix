use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::uniforms::{hover_foreground_rgba, primary_foreground_rgba},
    manifest::Theme,
};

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
    /// Creates a new overflow button uniform for the default appearance
    /// palette.
    pub fn new(is_dark: bool) -> Self {
        let theme = if is_dark {
            Theme::default_dark()
        } else {
            Theme::default_light()
        };
        Self::with_theme(is_dark, &theme)
    }

    /// Creates a new overflow button uniform for an explicit theme.
    pub fn with_theme(_is_dark: bool, theme: &Theme) -> Self {
        Self {
            icon_rgba: Self::icon_color(theme),
            hover_rgba: Self::hover_color(theme),
            size: 14.0,
            margin_right: 22.0,
            dot_radius: 1.5,
            _dot_padding: 0.0,
            dot_gap: 4.5,
            hover_radius: 4.0,
            _padding: [0.0; 2],
        }
    }

    /// Returns the icon color from the active theme's primary foreground.
    pub fn icon_color(theme: &Theme) -> [f32; 4] {
        primary_foreground_rgba(theme)
    }

    /// Returns the theme-derived hover background color.
    pub fn hover_color(theme: &Theme) -> [f32; 4] {
        hover_foreground_rgba(theme)
    }

    /// Updates colors based on the active theme.
    pub fn set_color(&mut self, _is_dark: bool, theme: &Theme) {
        self.icon_rgba = Self::icon_color(theme);
        self.hover_rgba = Self::hover_color(theme);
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
    fn overflow_icon_and_new_tab_icon_use_theme_foreground() {
        use crate::{gui::uniforms::NewTabUniform, manifest::Theme};
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let expected: [f32; 4] = (&theme.surface.primary.foreground).into();
            assert_eq!(OverflowUniform::new(is_dark).icon_rgba, expected);
            assert_eq!(NewTabUniform::new(is_dark).icon_rgba, expected);
        }
    }

    #[test]
    fn overflow_and_new_tab_hover_use_theme_primary_foreground_at_30_percent() {
        use crate::{gui::uniforms::NewTabUniform, manifest::Theme};
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let expected = crate::gui::uniforms::hover_foreground_rgba(&theme);
            assert_eq!(OverflowUniform::new(is_dark).hover_rgba, expected);
            assert_eq!(
                OverflowUniform::with_theme(is_dark, &theme).hover_rgba,
                expected
            );
            assert_eq!(NewTabUniform::new(is_dark).hover_rgba, expected);
            assert_eq!(
                NewTabUniform::with_theme(is_dark, &theme).hover_rgba,
                expected
            );
        }
    }

    #[test]
    fn overflow_and_new_tab_hover_refresh_when_theme_changes() {
        use crate::{color::Color, gui::uniforms::NewTabUniform, manifest::Theme};
        let mut spec = (*Theme::default_dark()).clone();
        spec.surface.primary.foreground = Color::new(12, 34, 56, 1.0);
        let custom = Theme::Owned(Box::new(spec));
        let expected = crate::gui::uniforms::hover_foreground_rgba(&custom);

        let mut overflow = OverflowUniform::new(true);
        overflow.set_color(true, &custom);
        assert_eq!(overflow.hover_rgba, expected);

        let mut new_tab = NewTabUniform::new(true);
        new_tab.set_color(true, &custom);
        assert_eq!(new_tab.hover_rgba, expected);
    }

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
