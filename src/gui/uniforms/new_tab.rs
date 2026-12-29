use bytemuck::{Pod, Zeroable};
use navix_macros::Std140;

use crate::{
    gui::{
        uniforms::{OverflowUniform, TOOLBAR_HEIGHT, primary_foreground_rgba},
        widgets::{TAB_MAX_WIDTH, TabBar},
    },
    manifest::{TabBarPosition, Theme},
};

pub const NEW_TAB_SIZE_FOLLOW: f32 = 10.0;
pub const NEW_TAB_SIZE_FIXED: f32 = 14.0;
pub const NEW_TAB_GAP: f32 = 8.0;

/// GPU uniform for the "New Tab" button.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Std140)]
pub struct NewTabUniform {
    pub icon_rgba: [f32; 4],
    pub hover_rgba: [f32; 4],
    pub size: f32,
    pub center_x: f32,
    pub center_y: f32,
    pub line_thickness: f32,
    pub line_width: f32,
    pub line_gap: f32,
    pub hover_radius: f32,
    _padding: f32,
}

impl NewTabUniform {
    /// Creates a new "New Tab" button uniform for the default appearance
    /// palette.
    pub fn new(is_dark: bool) -> Self {
        let theme = if is_dark {
            Theme::default_dark()
        } else {
            Theme::default_light()
        };
        Self::with_theme(is_dark, &theme)
    }

    /// Creates a new "New Tab" button uniform for an explicit theme.
    pub fn with_theme(is_dark: bool, theme: &Theme) -> Self {
        Self {
            icon_rgba: primary_foreground_rgba(theme),
            hover_rgba: OverflowUniform::hover_color(is_dark),
            size: NEW_TAB_SIZE_FIXED,
            center_x: 0.0,
            center_y: 0.0,
            line_thickness: 1.0,
            line_width: 3.5,
            line_gap: NEW_TAB_SIZE_FIXED,
            hover_radius: 4.0,
            _padding: 0.0,
        }
    }

    /// Updates colors based on appearance and active theme.
    pub fn set_color(&mut self, is_dark: bool, theme: &Theme) {
        self.icon_rgba = primary_foreground_rgba(theme);
        self.hover_rgba = OverflowUniform::hover_color(is_dark);
    }

    /// Updates the button's screen position based on tab bar state.
    pub fn update_position(
        &mut self,
        tab_bar: &TabBar,
        overflow: &OverflowUniform,
        logical_h: f32,
    ) {
        if tab_bar.is_vertical() {
            // Left/Right sidebar header: `<controls>     <+> <overflow>`
            self.size = NEW_TAB_SIZE_FIXED;
            self.center_y = TOOLBAR_HEIGHT * 0.5;
            let overflow_cx = tab_bar.bounds.x + tab_bar.bounds.width - overflow.margin_right;
            self.center_x = overflow_cx - overflow.size - NEW_TAB_GAP * 0.5 - self.size;
            return;
        }

        let is_bottom = matches!(tab_bar.position, TabBarPosition::Bottom);
        let bar_center_y = if is_bottom {
            logical_h - TOOLBAR_HEIGHT * 0.5
        } else {
            TOOLBAR_HEIGHT * 0.5
        };

        let content_right = tab_bar.bounds.x + tab_bar.content_width();
        let at_right = tab_bar.has_overflow()
            || (tab_bar.unpinned_count() > 0 && tab_bar.tab_width < TAB_MAX_WIDTH);
        if at_right {
            self.size = NEW_TAB_SIZE_FIXED;
            self.center_y = bar_center_y;
            self.center_x = tab_bar.bounds.x + tab_bar.bounds.width + self.size + NEW_TAB_GAP;
        } else {
            self.size = NEW_TAB_SIZE_FOLLOW;
            self.center_y = tab_bar.bounds.y + tab_bar.bounds.height * 0.5;
            self.center_x = content_right + self.size + NEW_TAB_GAP;
        }
    }

    /// Performs hit testing for the button.
    pub fn hit_test(&self, scale_factor: f32, mouse_x: f32, mouse_y: f32) -> bool {
        let center_x = self.center_x * scale_factor;
        let center_y = self.center_y * scale_factor;
        let half_size = self.size * scale_factor;

        mouse_x >= center_x - half_size
            && mouse_x <= center_x + half_size
            && mouse_y >= center_y - half_size
            && mouse_y <= center_y + half_size
    }
}
