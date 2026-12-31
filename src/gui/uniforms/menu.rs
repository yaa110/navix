use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::{
        uniforms::{
            context_menu_background_rgba, context_menu_border_rgba, hover_foreground_rgba,
            primary_foreground_rgba, shadow_rgba,
        },
        widgets::MenuCacheKey,
    },
    manifest::Theme,
};

/// GPU uniform for context menus.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct MenuUniform {
    rgba: [f32; 4],
    pub border_rgba: [f32; 4],
    shadow_rgba: [f32; 4],
    pub hover_rgba: [f32; 4],
    pub text_rgba: [f32; 4],
    pub bounds: [f32; 4],
    pub hover_bounds: [f32; 4],
    pub is_visible: f32,
    radius: f32,
    border_thickness: f32,
    shadow_softness: f32,
    /// Per-corner radii in logical pixels: (top-left, top-right,
    /// bottom-right, bottom-left). Synced from `radius` (or the toast
    /// override) before every uniform upload.
    pub corner_radii: [f32; 4],
    /// Toast action-button rect `[x, y, w, h]` in logical pixels, plus its
    /// fill color. Alpha 0 disables the button (all non-toast menus).
    pub button_bounds: [f32; 4],
    pub button_rgba: [f32; 4],
    /// Full-viewport dim backdrop behind modal dialogs (e.g. Shortcuts).
    /// Alpha 0 disables the backdrop.
    pub backdrop_rgba: [f32; 4],
    /// Close-confirm secondary and primary pill buttons, rendered by the
    /// analytic SDF shader for smooth anti-aliased curves.
    pub secondary_button_bounds: [f32; 4],
    pub secondary_button_rgba: [f32; 4],
    pub primary_button_bounds: [f32; 4],
    pub primary_button_rgba: [f32; 4],
}

impl MenuUniform {
    /// Creates a new menu uniform for the default appearance theme.
    pub fn new(is_dark: bool) -> Self {
        let theme = if is_dark {
            Theme::default_dark()
        } else {
            Theme::default_light()
        };
        Self::with_theme(is_dark, &theme)
    }

    /// Creates a new menu uniform derived from the active theme.
    pub fn with_theme(is_dark: bool, theme: &Theme) -> Self {
        Self {
            rgba: context_menu_background_rgba(theme),
            border_rgba: context_menu_border_rgba(theme),
            shadow_rgba: shadow_rgba(theme, if is_dark { 0.50 } else { 0.18 }),
            hover_rgba: hover_foreground_rgba(theme),
            text_rgba: primary_foreground_rgba(theme),
            bounds: [0.0; 4],
            hover_bounds: [0.0; 4],
            is_visible: 0.0,
            radius: 10.0,
            border_thickness: 1.0,
            shadow_softness: 16.0,
            corner_radii: [10.0; 4],
            button_bounds: [0.0; 4],
            button_rgba: [0.0; 4],
            backdrop_rgba: [0.0; 4],
            secondary_button_bounds: [0.0; 4],
            secondary_button_rgba: [0.0; 4],
            primary_button_bounds: [0.0; 4],
            primary_button_rgba: [0.0; 4],
        }
    }

    /// Background fill color of the menu surface.
    pub fn background_rgba(&self) -> [f32; 4] {
        self.rgba
    }

    /// Sets the background fill color of the menu surface.
    pub fn set_background_rgba(&mut self, rgba: [f32; 4]) {
        self.rgba = rgba;
    }

    /// Refreshes per-corner radii and modal styling from the active menu type.
    pub fn sync_corner_radii(&mut self, cache_key: MenuCacheKey) {
        self.corner_radii = corner_radii_for(cache_key, self.radius);
        self.shadow_softness = match cache_key {
            MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts => 28.0,
            MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog => 20.0,
            _ => 16.0,
        };
        let is_dark = self.shadow_rgba[3] > 0.34;
        let shadow = [
            self.shadow_rgba[0],
            self.shadow_rgba[1],
            self.shadow_rgba[2],
        ];
        self.backdrop_rgba = match cache_key {
            MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts => {
                if is_dark {
                    [shadow[0], shadow[1], shadow[2], 0.38]
                } else {
                    [shadow[0], shadow[1], shadow[2], 0.16]
                }
            },
            MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog => {
                if is_dark {
                    [shadow[0], shadow[1], shadow[2], 0.46]
                } else {
                    [shadow[0], shadow[1], shadow[2], 0.24]
                }
            },
            _ => [0.0; 4],
        };
    }

    /// Updates all menu colors from the active theme.
    pub fn set_color(&mut self, is_dark: bool, theme: &Theme) {
        self.rgba = context_menu_background_rgba(theme);
        self.border_rgba = context_menu_border_rgba(theme);
        self.shadow_rgba = shadow_rgba(theme, if is_dark { 0.50 } else { 0.18 });
        self.hover_rgba = hover_foreground_rgba(theme);
        self.text_rgba = primary_foreground_rgba(theme);
    }
}

/// Per-corner radii in logical pixels for a menu: every corner rounded for
/// regular menus, only the top-left corner for the toast bar (whose right
/// and bottom edges sit flush with the viewport).
///
/// Order: (top-left, top-right, bottom-right, bottom-left).
pub fn corner_radii_for(cache_key: MenuCacheKey, radius: f32) -> [f32; 4] {
    match cache_key {
        MenuCacheKey::Toast => [radius, 0.0, 0.0, 0.0],
        MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts => [12.0; 4],
        MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog => [20.0; 4],
        _ => [radius; 4],
    }
}

#[cfg(test)]
mod menu_uniform_tests {
    use super::{MenuCacheKey, MenuUniform, corner_radii_for};

    #[test]
    fn test_default_corners_are_uniformly_rounded() {
        let uniform = MenuUniform::new(true);
        assert_eq!(uniform.corner_radii, [10.0, 10.0, 10.0, 10.0]);
    }

    #[test]
    fn menu_colors_derive_from_tab_bar_surface_and_primary_foreground() {
        use crate::{
            gui::uniforms::{
                context_menu_background_rgba, context_menu_border_rgba, hover_foreground_rgba,
                primary_foreground_rgba,
            },
            manifest::Theme,
        };
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let uniform = MenuUniform::with_theme(is_dark, &theme);
            let expected_bg = context_menu_background_rgba(&theme);
            let expected_text = primary_foreground_rgba(&theme);
            let expected_hover = hover_foreground_rgba(&theme);
            let expected_border = context_menu_border_rgba(&theme);
            assert_eq!(uniform.background_rgba(), expected_bg);
            assert_eq!(uniform.text_rgba, expected_text);
            assert_eq!(uniform.hover_rgba, expected_hover);
            assert_eq!(uniform.border_rgba, expected_border);
            for cache_key in [
                MenuCacheKey::ContextMenu,
                MenuCacheKey::Shortcuts,
                MenuCacheKey::HelixShortcuts,
                MenuCacheKey::CloseConfirm,
                MenuCacheKey::CaptureDialog,
                MenuCacheKey::Toast,
            ] {
                let mut synced = uniform;
                synced.sync_corner_radii(cache_key);
                assert_eq!(synced.background_rgba(), expected_bg);
                assert_eq!(synced.text_rgba, expected_text);
                assert_eq!(synced.hover_rgba, expected_hover);
                assert_eq!(synced.border_rgba, expected_border);
            }
        }
    }

    #[test]
    fn custom_menu_hover_matches_tab_and_small_button_hover() {
        use crate::{
            gui::uniforms::{NewTabUniform, OverflowUniform, TabUniform},
            manifest::Theme,
        };
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let menu = MenuUniform::with_theme(is_dark, &theme);
            let tab = TabUniform::new(is_dark, &theme);
            let overflow = OverflowUniform::new(is_dark);
            let new_tab = NewTabUniform::new(is_dark);
            assert_eq!(menu.hover_rgba, tab.hover_rgba);
            assert_eq!(menu.hover_rgba, overflow.hover_rgba);
            assert_eq!(menu.hover_rgba, new_tab.hover_rgba);
            assert_eq!(
                menu.hover_rgba,
                crate::gui::uniforms::hover_foreground_rgba(&theme)
            );
            assert_eq!(
                menu.hover_rgba[3],
                crate::gui::uniforms::hover_foreground_opacity(&theme)
            );
        }
    }

    #[test]
    fn menu_colors_refresh_when_theme_changes() {
        use crate::{
            color::Color,
            gui::uniforms::{
                context_menu_background_rgba, hover_foreground_rgba, primary_foreground_rgba,
            },
            manifest::Theme,
        };
        let mut spec = (*Theme::default_dark()).clone();
        spec.surface.primary.background = Color::new(10, 20, 30, 1.0);
        spec.surface.primary.foreground = Color::new(240, 230, 220, 1.0);
        let custom = Theme::Owned(Box::new(spec));

        let mut uniform = MenuUniform::with_theme(true, &Theme::default_dark());
        assert_ne!(
            uniform.background_rgba(),
            context_menu_background_rgba(&custom)
        );
        uniform.set_color(true, &custom);
        assert_eq!(
            uniform.background_rgba(),
            context_menu_background_rgba(&custom)
        );
        assert_eq!(uniform.text_rgba, primary_foreground_rgba(&custom));
        assert_eq!(uniform.hover_rgba, hover_foreground_rgba(&custom));
    }

    #[test]
    fn test_toast_rounds_only_top_left() {
        // Order: (top-left, top-right, bottom-right, bottom-left).
        assert_eq!(
            corner_radii_for(MenuCacheKey::Toast, 10.0),
            [10.0, 0.0, 0.0, 0.0]
        );
        assert_eq!(
            corner_radii_for(MenuCacheKey::ContextMenu, 10.0),
            [10.0, 10.0, 10.0, 10.0]
        );
    }
}
