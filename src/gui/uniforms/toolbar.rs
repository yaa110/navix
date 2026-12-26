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
    /// `0.0` = top horizontal bar, `1.0` = left vertical sidebar.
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
            orientation: matches!(position, TabBarPosition::Left).into(),
            sidebar_width: SIDEBAR_WIDTH,
            height: TOOLBAR_HEIGHT,
            border_thickness: TOOLBAR_BORDER_THICKNESS,
        }
    }

    pub fn set_position(&mut self, position: TabBarPosition) {
        self.orientation = matches!(position, TabBarPosition::Left).into();
    }

    pub fn is_left(&self) -> bool {
        self.orientation >= 0.5
    }

    /// Performs hit testing for the toolbar / sidebar header drag area.
    pub fn hit_test(&self, scale_factor: f32, mouse_x: f32, mouse_y: f32) -> bool {
        if self.is_left() {
            mouse_x > 0.0
                && mouse_x <= self.sidebar_width * scale_factor
                && mouse_y > 0.0
                && mouse_y <= self.height * scale_factor
        } else {
            mouse_y > 0.0 && mouse_y <= self.height * scale_factor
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

    /// Returns the toolbar background color. Uses the default toolbar color
    /// unless the active theme's background matches it, in which case a darker
    /// shade is used to preserve contrast.
    pub fn color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        let default = if is_dark {
            Color::new(25, 25, 25, 1.0)
        } else {
            Color::new(245, 245, 245, 1.0)
        };
        let bg = &theme.surface.primary.background;
        const EPS: f32 = 8.0 / 255.0;
        let same_as_default = (bg.red - default.red).abs() <= EPS
            && (bg.green - default.green).abs() <= EPS
            && (bg.blue - default.blue).abs() <= EPS;

        if same_as_default {
            if is_dark {
                Color::new(15, 15, 15, 1.0)
            } else {
                Color::new(232, 232, 232, 1.0)
            }
        } else {
            default
        }
        .into()
    }
}
