use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    color::Color,
    gui::{
        Screen,
        uniforms::{foreground_rgba_with_opacity, has_dark_primary_text},
    },
    manifest::Theme,
};

#[cfg(target_os = "linux")]
pub const WINDOW_RADIUS: f32 = 0.0;

#[cfg(target_os = "macos")]
pub const WINDOW_RADIUS: f32 = 20.0;

/// GPU uniform for general application state.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct StateUniform {
    background_rgba: [f32; 4],
    pub mouse_position: [f32; 2],
    pub resolution: [f32; 2],
    _padding: [f32; 2],
    pub window_radius: f32,
    pub scale_factor: f32,
    pub left_is_pressed: f32,
    pub native_decorations: f32,
    pub custom_buttons: f32,
    pub show_toolbar: f32,
    quick_border_rgba: [f32; 4],
    quick_border_edge: f32,
    _quick_padding: [f32; 3],
}

impl StateUniform {
    /// Creates a new state uniform.
    pub fn new(
        color: &Color,
        screen: &Screen,
        native_decorations: bool,
        custom_buttons: bool,
        show_toolbar: bool,
    ) -> Self {
        Self {
            background_rgba: color.into(),
            mouse_position: [0.0; 2],
            resolution: [screen.width as _, screen.height as _],
            window_radius: WINDOW_RADIUS,
            scale_factor: screen.scale_factor,
            left_is_pressed: 0.0,
            native_decorations: native_decorations.into(),
            custom_buttons: custom_buttons.into(),
            show_toolbar: show_toolbar.into(),
            quick_border_rgba: [0.0; 4],
            quick_border_edge: 0.0,
            _quick_padding: [0.0; 3],
            _padding: [0.0; 2],
        }
    }

    /// Sets the outer window corner radius (Quick Terminal uses square corners).
    pub fn set_window_radius(&mut self, radius: f32) {
        self.window_radius = radius;
    }

    /// Configures the Quick Terminal exposed-edge hairline border.
    /// `edge`: `0.0` = none, `1.0` = bottom, `2.0` = top.
    pub fn set_quick_border(&mut self, rgba: [f32; 4], edge: f32) {
        self.quick_border_rgba = rgba;
        self.quick_border_edge = edge;
    }

    pub fn quick_border_edge(&self) -> f32 {
        self.quick_border_edge
    }

    /// Subtle theme-derived hairline color for Quick Terminal edges.
    pub fn quick_border_color(theme: &Theme) -> [f32; 4] {
        foreground_rgba_with_opacity(
            theme,
            if has_dark_primary_text(theme) {
                0.28
            } else {
                0.17
            },
        )
    }

    /// Updates visibility flags for UI regions.
    pub fn set_visiblity(
        &mut self,
        native_decorations: bool,
        custom_buttons: bool,
        show_toolbar: bool,
    ) {
        self.custom_buttons = custom_buttons.into();
        self.show_toolbar = show_toolbar.into();
        self.native_decorations = native_decorations.into();
    }

    /// Updates the main background color.
    pub fn set_color(&mut self, color: &Color) {
        self.background_rgba = color.into();
    }

    /// Updates the resolution and scale factor.
    pub fn update_screen(&mut self, screen: &Screen) {
        self.resolution = [screen.width as _, screen.height as _];
        self.scale_factor = screen.scale_factor;
    }
}
