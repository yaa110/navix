use crate::color::Color;
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct OverflowUniform {
    pub icon_rgba: [f32; 4],
    pub hover_rgba: [f32; 4],
    pub size: f32,
    pub margin_right: f32,
    pub line_thickness: f32,
    pub line_width: f32,
    pub line_gap: f32,
    pub hover_radius: f32,
    pub _padding: [f32; 2],
}

impl OverflowUniform {
    pub fn new(is_dark: bool) -> Self {
        let icon_color = Self::icon_color(is_dark);
        let hover_color = Self::hover_color(is_dark);
        Self {
            icon_rgba: [
                icon_color.red,
                icon_color.green,
                icon_color.blue,
                icon_color.alpha,
            ],
            hover_rgba: [
                hover_color.red,
                hover_color.green,
                hover_color.blue,
                hover_color.alpha,
            ],
            size: 14.0,
            margin_right: 22.0,
            line_thickness: 1.0,
            line_width: 6.0,
            line_gap: 4.5,
            hover_radius: 4.0,
            _padding: [0.0; 2],
        }
    }

    fn icon_color(is_dark: bool) -> Color {
        if is_dark {
            Color::new(227, 227, 227, 1.0)
        } else {
            Color::new(28, 28, 28, 1.0)
        }
    }

    fn hover_color(is_dark: bool) -> Color {
        if is_dark {
            Color::new(60, 60, 60, 1.0)
        } else {
            Color::new(195, 195, 195, 1.0)
        }
    }

    pub fn set_color(&mut self, is_dark: bool) {
        let icon_color = Self::icon_color(is_dark);
        let hover_color = Self::hover_color(is_dark);
        self.icon_rgba = [
            icon_color.red,
            icon_color.green,
            icon_color.blue,
            icon_color.alpha,
        ];
        self.hover_rgba = [
            hover_color.red,
            hover_color.green,
            hover_color.blue,
            hover_color.alpha,
        ];
    }

    pub fn hit_test(
        &self,
        scale_factor: f32,
        resolution_x: f32,
        toolbar_height: f32,
        mouse_x: f32,
        mouse_y: f32,
    ) -> bool {
        let half_size = self.size * scale_factor;
        let center_x = resolution_x - self.margin_right * scale_factor;
        let center_y = (toolbar_height * scale_factor) / 2.0;

        mouse_x >= center_x - half_size
            && mouse_x <= center_x + half_size
            && mouse_y >= center_y - half_size
            && mouse_y <= center_y + half_size
    }
}
