use bytemuck::{Pod, Zeroable};
use zepix_macros::Std140;

use crate::{color::Color, gui::Screen};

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
            _padding: [0.0; 2],
        }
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
