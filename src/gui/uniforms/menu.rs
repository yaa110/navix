use crate::color::Color;
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct MenuUniform {
    rgba: [f32; 4],
    pub border_rgba: [f32; 4],
    shadow_rgba: [f32; 4],
    hover_rgba: [f32; 4],
    pub text_rgba: [f32; 4],
    pub bounds: [f32; 4],       // [x, y, w, h]
    pub hover_bounds: [f32; 4], // [x, y, w, h]
    pub is_visible: f32,
    radius: f32,
    border_thickness: f32,
    shadow_softness: f32,
}

impl MenuUniform {
    pub fn new(is_dark: bool) -> Self {
        Self {
            rgba: Self::color(is_dark),
            border_rgba: Self::border_color(is_dark),
            shadow_rgba: Self::shadow_color(is_dark),
            hover_rgba: Self::hover_color(is_dark),
            text_rgba: Self::text_color(is_dark),
            bounds: [0.0; 4],
            hover_bounds: [0.0; 4],
            is_visible: 0.0,
            radius: 10.0,
            border_thickness: 1.0,
            shadow_softness: 16.0,
        }
    }

    pub fn set_color(&mut self, is_dark: bool) {
        self.rgba = Self::color(is_dark);
        self.border_rgba = Self::border_color(is_dark);
        self.shadow_rgba = Self::shadow_color(is_dark);
        self.hover_rgba = Self::hover_color(is_dark);
        self.text_rgba = Self::text_color(is_dark);
    }

    // macOS 26 (Tahoe) "Liquid Glass" menu palette: translucent material
    // surfaces, hairline borders, system-blue selection.

    fn color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(30, 30, 32, 0.85)
        } else {
            Color::new(246, 246, 246, 0.85)
        }
        .into()
    }

    fn border_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.08)
        } else {
            Color::new(0, 0, 0, 0.10)
        }
        .into()
    }

    fn shadow_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(0, 0, 0, 0.50)
        } else {
            Color::new(0, 0, 0, 0.18)
        }
        .into()
    }

    fn hover_color(is_dark: bool) -> [f32; 4] {
        // Translucent grey fill — reads as a soft selection over the menu's
        // glass background in either appearance.
        if is_dark {
            Color::new(255, 255, 255, 0.12)
        } else {
            Color::new(0, 0, 0, 0.10)
        }
        .into()
    }

    fn text_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.92)
        } else {
            Color::new(0, 0, 0, 0.88)
        }
        .into()
    }
}
