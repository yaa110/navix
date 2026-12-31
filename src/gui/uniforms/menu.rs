use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{color::Color, gui::widgets::MenuCacheKey};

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
    /// Creates a new menu uniform.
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

    /// Refreshes per-corner radii and modal styling from the active menu type.
    pub fn sync_corner_radii(&mut self, cache_key: MenuCacheKey) {
        self.corner_radii = corner_radii_for(cache_key, self.radius);
        self.shadow_softness = match cache_key {
            MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts => 28.0,
            MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog => 20.0,
            _ => 16.0,
        };
        let is_dark = self.text_rgba[0] > 0.5;
        self.rgba = match cache_key {
            MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog => if is_dark {
                Color::new(30, 30, 32, 1.0)
            } else {
                Color::new(250, 250, 252, 1.0)
            }
            .into(),
            _ => Self::color(is_dark),
        };
        self.border_rgba = match cache_key {
            MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog => if is_dark {
                Color::new(255, 255, 255, 0.12)
            } else {
                Color::new(0, 0, 0, 0.12)
            }
            .into(),
            _ => Self::border_color(is_dark),
        };
        self.backdrop_rgba = match cache_key {
            MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts => {
                if is_dark {
                    [0.0, 0.0, 0.0, 0.38]
                } else {
                    [0.0, 0.0, 0.0, 0.16]
                }
            },
            MenuCacheKey::CloseConfirm | MenuCacheKey::CaptureDialog => {
                if is_dark {
                    [0.0, 0.0, 0.0, 0.46]
                } else {
                    [0.0, 0.0, 0.0, 0.24]
                }
            },
            _ => [0.0; 4],
        };
    }

    /// Updates all menu colors based on appearance.
    pub fn set_color(&mut self, is_dark: bool) {
        self.rgba = Self::color(is_dark);
        self.border_rgba = Self::border_color(is_dark);
        self.shadow_rgba = Self::shadow_color(is_dark);
        self.hover_rgba = Self::hover_color(is_dark);
        self.text_rgba = Self::text_color(is_dark);
    }

    pub(crate) fn color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(34, 34, 38, 1.0)
        } else {
            Color::new(248, 248, 250, 1.0)
        }
        .into()
    }

    pub(crate) fn border_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.14)
        } else {
            Color::new(0, 0, 0, 0.14)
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
        if is_dark {
            Color::new(255, 255, 255, 0.12)
        } else {
            Color::new(0, 0, 0, 0.10)
        }
        .into()
    }

    pub(crate) fn text_color(is_dark: bool) -> [f32; 4] {
        if is_dark {
            Color::new(255, 255, 255, 0.92)
        } else {
            Color::new(0, 0, 0, 0.88)
        }
        .into()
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
