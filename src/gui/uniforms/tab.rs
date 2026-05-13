use crate::{
    color::Color,
    gui::uniforms::{TOOLBAR_BORDER_THICKNESS, ToolbarUniform},
    manifest::Theme,
};
use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct TabUniform {
    pub normal_rgba: [f32; 4],
    pub selected_rgba: [f32; 4],
    pub hover_rgba: [f32; 4],
    pub border_selected_rgba: [f32; 4],
    pub title_normal_rgba: [f32; 4],
    pub title_selected_rgba: [f32; 4],
    pub title_hover_rgba: [f32; 4],
    pub close_icon_rgba: [f32; 4],
    pub close_hover_rgba: [f32; 4],
    pub border_radius: f32,
    pub close_size: f32,
    pub close_icon_extent: f32,
    pub close_hover_radius: f32,
    pub close_padding_right: f32,
    pub scroll_step: f32,
    pub border_thickness: f32,
    pub _padding: f32,
}

impl TabUniform {
    pub fn new(is_dark: bool, theme: &Theme) -> Self {
        Self {
            normal_rgba: Self::normal_color(is_dark),
            selected_rgba: theme.surface.primary.background.clone().into(),
            hover_rgba: Self::hover_color(is_dark),
            border_selected_rgba: ToolbarUniform::border_color(is_dark),
            title_normal_rgba: Self::title_normal_color(is_dark),
            title_selected_rgba: theme.surface.primary.foreground.clone().into(),
            title_hover_rgba: Self::title_hover_color(is_dark),
            close_icon_rgba: Self::close_icon_color(is_dark),
            close_hover_rgba: Self::close_hover_color(is_dark),
            border_radius: 12.0,
            close_size: 16.0,
            close_icon_extent: 4.0,
            close_hover_radius: 4.0,
            close_padding_right: 8.0,
            scroll_step: 40.0,
            border_thickness: TOOLBAR_BORDER_THICKNESS,
            _padding: 0.0,
        }
    }

    pub fn set_color(&mut self, is_dark: bool, theme: &Theme) {
        self.normal_rgba = Self::normal_color(is_dark);
        self.selected_rgba = theme.surface.primary.background.clone().into();
        self.hover_rgba = Self::hover_color(is_dark);
        self.border_selected_rgba = ToolbarUniform::border_color(is_dark);
        self.title_normal_rgba = Self::title_normal_color(is_dark);
        self.title_selected_rgba = theme.surface.primary.foreground.clone().into();
        self.title_hover_rgba = Self::title_hover_color(is_dark);
        self.close_icon_rgba = Self::close_icon_color(is_dark);
        self.close_hover_rgba = Self::close_hover_color(is_dark);
    }

    fn normal_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(34, 34, 34, 1.0)
        } else {
            Color::new(228, 228, 228, 1.0)
        }
        .into()
    }

    fn hover_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(48, 48, 48, 1.0)
        } else {
            Color::new(238, 238, 238, 1.0)
        }
        .into()
    }

    fn title_normal_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(180, 180, 180, 1.0)
        } else {
            Color::new(70, 70, 70, 1.0)
        }
        .into()
    }

    fn title_hover_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(220, 220, 220, 1.0)
        } else {
            Color::new(35, 35, 35, 1.0)
        }
        .into()
    }

    fn close_icon_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(220, 220, 220, 1.0)
        } else {
            Color::new(40, 40, 40, 1.0)
        }
        .into()
    }

    fn close_hover_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(80, 80, 80, 1.0)
        } else {
            Color::new(195, 195, 195, 1.0)
        }
        .into()
    }
}
