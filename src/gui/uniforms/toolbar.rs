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
