use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    color::Color,
    gui::{
        uniforms::{TOOLBAR_BORDER_THICKNESS, ToolbarUniform},
        widgets::{TAB_CLOSE_BG_SIZE, TAB_CLOSE_ICON_SIZE, TAB_CLOSE_PADDING_RIGHT},
    },
    manifest::Theme,
};

/// GPU uniform for terminal tabs.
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
    pub index_rgba: [f32; 4],
    pub pinned_index_rgba: [f32; 4],
    pub toolbar_bg_rgba: [f32; 4],
    pub scrollbar_is_visible: f32,
    pub border_radius: f32,
    pub close_icon_size: f32,
    pub close_bg_size: f32,
    pub close_bg_radius: f32,
    pub close_padding_right: f32,
    pub border_thickness: f32,
    pub splitter_height: f32,
    pub splitter_thickness: f32,
    pub splitter_opacity: f32,
    pub hover_inset: f32,
    pub hover_radius: f32,
    /// `0.0` = top, `1.0` = left, `2.0` = bottom, `3.0` = right.
    pub orientation: f32,
    _padding: [f32; 3],
}

impl TabUniform {
    /// Creates a new tab uniform.
    pub fn new(is_dark: bool, theme: &Theme) -> Self {
        Self {
            normal_rgba: Self::normal_color(is_dark),
            selected_rgba: theme.surface.primary.background.clone().into(),
            hover_rgba: Self::hover_color(is_dark),
            border_selected_rgba: ToolbarUniform::border_color(is_dark),
            title_normal_rgba: Self::title_normal_color(is_dark),
            title_selected_rgba: Self::title_selected_color(is_dark, theme),
            title_hover_rgba: Self::title_hover_color(is_dark),
            close_icon_rgba: Self::close_icon_color(is_dark),
            close_hover_rgba: Self::close_hover_color(is_dark),
            index_rgba: Self::index_color(is_dark),
            pinned_index_rgba: Self::pinned_index_color(is_dark),
            toolbar_bg_rgba: ToolbarUniform::color(is_dark, theme),
            scrollbar_is_visible: 0.0,
            border_radius: 12.0,
            close_icon_size: TAB_CLOSE_ICON_SIZE,
            close_bg_size: TAB_CLOSE_BG_SIZE,
            close_bg_radius: 6.0,
            close_padding_right: TAB_CLOSE_PADDING_RIGHT,
            border_thickness: TOOLBAR_BORDER_THICKNESS,
            splitter_height: 16.0,
            splitter_thickness: 2.0,
            splitter_opacity: Self::splitter_opacity(is_dark),
            hover_inset: 4.0,
            hover_radius: 6.0,
            orientation: 0.0,
            _padding: [0.0; 3],
        }
    }

    /// Updates tab colors based on theme and appearance.
    pub fn set_color(&mut self, is_dark: bool, theme: &Theme) {
        self.normal_rgba = Self::normal_color(is_dark);
        self.selected_rgba = theme.surface.primary.background.clone().into();
        self.hover_rgba = Self::hover_color(is_dark);
        self.border_selected_rgba = ToolbarUniform::border_color(is_dark);
        self.title_normal_rgba = Self::title_normal_color(is_dark);
        self.title_selected_rgba = Self::title_selected_color(is_dark, theme);
        self.title_hover_rgba = Self::title_hover_color(is_dark);
        self.close_icon_rgba = Self::close_icon_color(is_dark);
        self.close_hover_rgba = Self::close_hover_color(is_dark);
        self.index_rgba = Self::index_color(is_dark);
        self.pinned_index_rgba = Self::pinned_index_color(is_dark);
        self.toolbar_bg_rgba = ToolbarUniform::color(is_dark, theme);
        self.splitter_opacity = Self::splitter_opacity(is_dark);
    }

    fn index_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(140, 140, 140, 1.0)
        } else {
            Color::new(55, 55, 55, 1.0)
        }
        .into()
    }

    fn pinned_index_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(200, 200, 200, 1.0)
        } else {
            Color::new(40, 40, 40, 1.0)
        }
        .into()
    }

    fn normal_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(0, 0, 0, 0.0)
        } else {
            Color::new(255, 255, 255, 0.0)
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
            Color::new(45, 45, 45, 1.0)
        }
        .into()
    }

    fn title_hover_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(220, 220, 220, 1.0)
        } else {
            Color::new(20, 20, 20, 1.0)
        }
        .into()
    }

    fn title_selected_color(is_dark: bool, theme: &Theme) -> [f32; 4] {
        let mut rgba: [f32; 4] = theme.surface.primary.foreground.clone().into();
        if !is_dark {
            // Light themes need a darker selected-title contrast against the
            // light toolbar; dark themes keep the theme foreground as-is.
            rgba[0] *= 0.72;
            rgba[1] *= 0.72;
            rgba[2] *= 0.72;
        }
        rgba
    }

    fn splitter_opacity(is_dark: bool) -> f32 {
        if is_dark { 1.0 } else { 0.45 }
    }

    fn close_icon_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(180, 180, 180, 1.0)
        } else {
            Color::new(90, 90, 90, 1.0)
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

#[cfg(test)]
mod tests {
    use super::TabUniform;
    use crate::manifest::Theme;

    #[test]
    fn tab_splitters_use_theme_background_color() {
        let shader = include_str!("../shaders/tab.wgsl");
        let splitter = shader
            .split("let splitter_half_w")
            .nth(1)
            .and_then(|section| section.split("// Close button").next())
            .expect("splitter shader block");
        assert!(splitter.contains("tab.selected_rgba"));
        assert!(splitter.contains("tab.splitter_opacity"));
        assert!(!splitter.contains("tab.hover_rgba"));
    }

    #[test]
    fn light_tabs_use_darker_titles_indices_and_softer_splitters() {
        let dark = TabUniform::new(true, &Theme::default_dark());
        let light = TabUniform::new(false, &Theme::default_light());
        assert!(light.title_normal_rgba[0] < dark.title_normal_rgba[0]);
        assert!(light.title_hover_rgba[0] < dark.title_hover_rgba[0]);
        assert!(light.index_rgba[0] < dark.index_rgba[0]);
        assert!(light.pinned_index_rgba[0] < dark.pinned_index_rgba[0]);
        assert!(light.title_selected_rgba[0] < 0.10);
        assert_eq!(dark.splitter_opacity, 1.0);
        assert!(light.splitter_opacity < dark.splitter_opacity);
    }
}
