use crate::{
    gui::{
        Screen,
        handlers::HitObject,
        uniforms::{FloatingPaneUniform, primary_foreground_rgba},
    },
    manifest::Theme,
};

pub const FLOATING_PANE_BORDER_THICKNESS: f32 = 1.0;
pub const FLOATING_PANE_CLOSE_MARGIN: f32 = 9.0;
pub const FLOATING_PANE_CLOSE_RADIUS: f32 = 5.6;
pub const FLOATING_PANE_HEIGHT_RATIO: f32 = 0.45;
pub const FLOATING_PANE_MIN_HEIGHT: f32 = 58.0;
pub const FLOATING_PANE_MIN_WIDTH: f32 = 100.0;
pub const FLOATING_PANE_MOVE_STEP: f32 = 20.0;
pub const FLOATING_PANE_RADIUS: f32 = 6.0;
pub const FLOATING_PANE_RESIZE_BORDER: f32 = 14.0;
pub const FLOATING_PANE_RESIZE_STEP: f32 = 20.0;
pub const FLOATING_PANE_SHADOW_SOFTNESS: f32 = 32.0;
pub const FLOATING_PANE_TITLE_GAP: f32 = 16.0;
pub const FLOATING_PANE_TOP_BAR_HEIGHT: f32 = 30.0;
pub const FLOATING_PANE_WIDTH_RATIO: f32 = 0.65;

/// Logical state and layout manager for the floating pane.
#[derive(Debug, Clone)]
pub struct FloatingPane {
    pub title_color: [f32; 4],
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub is_visible: bool,
    is_dragging: bool,
    drag_grab_x: f32,
    drag_grab_y: f32,
    pub close_hovered: bool,
    pub close_pressed: bool,
    is_resizing: bool,
    resize_grab_x: f32,
    resize_grab_y: f32,
    resize_grab_w: f32,
    resize_grab_h: f32,
    pub uniform: FloatingPaneUniform,
    first_open: bool,
}

impl FloatingPane {
    /// Creates a new floating pane widget.
    pub fn new(is_dark: bool, theme: &Theme) -> Self {
        Self {
            title_color: Self::title_color(theme),
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            is_visible: false,
            is_dragging: false,
            drag_grab_x: 0.0,
            drag_grab_y: 0.0,
            close_hovered: false,
            close_pressed: false,
            is_resizing: false,
            resize_grab_x: 0.0,
            resize_grab_y: 0.0,
            resize_grab_w: 0.0,
            resize_grab_h: 0.0,
            uniform: FloatingPaneUniform::new(is_dark, theme),
            first_open: true,
        }
    }

    /// Initializes the pane size based on screen dimensions.
    pub fn init_size(&mut self, screen: &Screen, content_top: f32) {
        let content_h = screen.logical_height() - content_top;
        self.width = (screen.logical_width() * FLOATING_PANE_WIDTH_RATIO).round();
        self.height = (content_h * FLOATING_PANE_HEIGHT_RATIO).round();
    }

    /// Toggles the pane's visibility.
    pub fn toggle(&mut self, screen: &Screen, content_top: f32) {
        if self.is_visible {
            self.hide();
            return;
        }
        self.show(screen, content_top);
    }

    /// Shows the pane, centering it on first open.
    pub fn show(&mut self, screen: &Screen, content_top: f32) {
        if self.is_visible {
            return;
        }

        if self.first_open {
            self.first_open = false;
            self.init_size(screen, content_top);
            let content_h = screen.logical_height() - content_top;
            self.x = ((screen.logical_width() - self.width) * 0.5).round();
            self.y = (content_top + (content_h - self.height) * 0.5).round();
        }

        self.is_visible = true;
        self.sync_uniform();
    }

    /// Hides the pane and cancels any active drags.
    pub fn hide(&mut self) {
        self.is_visible = false;
        self.is_dragging = false;
        self.is_resizing = false;
        self.sync_uniform();
    }

    /// Begins a drag operation.
    pub fn begin_drag(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        self.is_dragging = true;
        self.drag_grab_x = logical_mouse_x - self.x;
        self.drag_grab_y = logical_mouse_y - self.y;
    }

    /// Updates the pane position during a drag.
    pub fn drag_to(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        self.x = logical_mouse_x - self.drag_grab_x;
        self.y = logical_mouse_y - self.drag_grab_y;
        self.sync_uniform();
    }

    /// Clamps the pane coordinates to the screen bounds.
    pub fn clamp_to_screen(&mut self, screen_w: f32, screen_h: f32, content_top: f32) {
        let avail_h = screen_h - content_top;
        if screen_w < FLOATING_PANE_MIN_WIDTH || avail_h < FLOATING_PANE_MIN_HEIGHT {
            self.hide();
            return;
        }

        self.width = self.width.clamp(FLOATING_PANE_MIN_WIDTH, screen_w);
        self.height = self.height.clamp(FLOATING_PANE_MIN_HEIGHT, avail_h);
        self.x = self.x.clamp(0.0, (screen_w - self.width).max(0.0));
        self.y = self
            .y
            .clamp(content_top, (screen_h - self.height).max(content_top));
    }

    /// Ends the current drag operation.
    pub fn end_drag(&mut self) {
        self.is_dragging = false;
    }

    /// Returns true if the pane is currently being dragged.
    pub fn is_dragging(&self) -> bool {
        self.is_dragging
    }

    /// Begins a resize operation.
    pub fn begin_resize(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        self.is_resizing = true;
        self.resize_grab_x = logical_mouse_x;
        self.resize_grab_y = logical_mouse_y;
        self.resize_grab_w = self.width;
        self.resize_grab_h = self.height;
    }

    /// Updates the pane dimensions during a resize.
    pub fn resize_to(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) {
        let dx = logical_mouse_x - self.resize_grab_x;
        let dy = logical_mouse_y - self.resize_grab_y;
        self.width = (self.resize_grab_w + dx).max(FLOATING_PANE_MIN_WIDTH);
        self.height = (self.resize_grab_h + dy).max(FLOATING_PANE_MIN_HEIGHT);
        self.sync_uniform();
    }

    /// Ends the current resize operation.
    pub fn end_resize(&mut self) {
        self.is_resizing = false;
    }

    /// Returns true if the pane is currently being resized.
    pub fn is_resizing(&self) -> bool {
        self.is_resizing
    }

    /// Moves the pane by the specified offset.
    pub fn move_by(&mut self, dx: f32, dy: f32, screen_w: f32, screen_h: f32, content_top: f32) {
        self.x += dx;
        self.y += dy;
        self.clamp_to_screen(screen_w, screen_h, content_top);
        self.sync_uniform();
    }

    /// Resizes the pane by the specified amounts.
    pub fn resize_by(&mut self, dw: f32, dh: f32, screen_w: f32, screen_h: f32, content_top: f32) {
        self.width = (self.width + dw).max(FLOATING_PANE_MIN_WIDTH);
        self.height = (self.height + dh).max(FLOATING_PANE_MIN_HEIGHT);
        self.clamp_to_screen(screen_w, screen_h, content_top);
        self.sync_uniform();
    }

    /// Updates appearance-specific properties (colors).
    pub fn update_appearance(&mut self, is_dark: bool, theme: &Theme) {
        self.uniform.set_colors(is_dark, theme);
        self.title_color = Self::title_color(theme);
    }

    /// Returns the physical center of the close button.
    pub fn close_button_center(&self, scale_factor: f32) -> (f32, f32) {
        let cx = (self.x + FLOATING_PANE_CLOSE_MARGIN + FLOATING_PANE_CLOSE_RADIUS) * scale_factor;
        let cy = (self.y + FLOATING_PANE_CLOSE_MARGIN + FLOATING_PANE_CLOSE_RADIUS) * scale_factor;
        (cx, cy)
    }

    /// Performs hit testing for the pane and its controls.
    pub fn hit_test(&self, logical_x: f32, logical_y: f32, scale_factor: f32) -> HitObject {
        if !self.is_visible {
            return HitObject::None;
        }
        if logical_x < self.x - FLOATING_PANE_RESIZE_BORDER
            || logical_x > self.x + self.width + FLOATING_PANE_RESIZE_BORDER
            || logical_y < self.y - FLOATING_PANE_RESIZE_BORDER
            || logical_y > self.y + self.height + FLOATING_PANE_RESIZE_BORDER
        {
            return HitObject::None;
        }
        let right_edge = self.x + self.width;
        let bottom_edge = self.y + self.height;
        let on_right_bottom = logical_x >= right_edge - FLOATING_PANE_RESIZE_BORDER
            && logical_x <= right_edge + FLOATING_PANE_RESIZE_BORDER
            && logical_y >= bottom_edge - FLOATING_PANE_RESIZE_BORDER
            && logical_y <= bottom_edge + FLOATING_PANE_RESIZE_BORDER;

        if on_right_bottom {
            return HitObject::FloatingPaneResize;
        }

        if logical_x < self.x || logical_x > self.x + self.width {
            return HitObject::None;
        }
        if logical_y < self.y || logical_y > self.y + self.height {
            return HitObject::None;
        }
        let top = self.y + FLOATING_PANE_TOP_BAR_HEIGHT;
        if logical_y >= self.y && logical_y <= top {
            let (cx, cy) = self.close_button_center(scale_factor);
            let cx_logical = cx / scale_factor;
            let cy_logical = cy / scale_factor;
            let r_logical = FLOATING_PANE_CLOSE_RADIUS;
            let dx = logical_x - cx_logical;
            let dy = logical_y - cy_logical;
            if dx * dx + dy * dy <= r_logical * r_logical {
                return HitObject::FloatingPaneClose;
            }
            return HitObject::FloatingPaneTopBar;
        }
        HitObject::FloatingPaneBody
    }

    /// Synchronizes the logical state with the GPU uniform buffer.
    pub fn sync_uniform(&mut self) {
        self.uniform.bounds = [self.x, self.y, self.width, self.height];
        self.uniform.is_visible = if self.is_visible { 1.0 } else { 0.0 };
        self.uniform.close_hovered = if self.close_hovered { 1.0 } else { 0.0 };
        self.uniform.close_pressed = if self.close_pressed { 1.0 } else { 0.0 };
    }

    fn title_color(theme: &Theme) -> [f32; 4] {
        primary_foreground_rgba(theme)
    }
}

#[cfg(test)]
mod tests {
    use super::{FloatingPane, FloatingPaneUniform};
    use crate::{color::Color, manifest::Theme};

    #[test]
    fn floating_pane_title_is_foreground_and_refreshes_with_theme() {
        let dark = Theme::default_dark();
        let mut pane = FloatingPane::new(true, &dark);
        let dark_fg: [f32; 4] = (&dark.surface.primary.foreground).into();
        assert_eq!(pane.title_color, dark_fg);

        let mut spec = (*dark).clone();
        spec.surface.primary.foreground = Color::new(12, 34, 56, 1.0);
        let custom = Theme::Owned(Box::new(spec));
        pane.update_appearance(false, &custom);
        let custom_fg: [f32; 4] = (&custom.surface.primary.foreground).into();
        assert_eq!(pane.title_color, custom_fg);
        let expected_resize: [f32; 4] = {
            let mut c = custom.surface.primary.foreground.clone();
            c.alpha *= 0.55;
            (&c).into()
        };
        let _ = FloatingPaneUniform::new(false, &custom);
        assert_eq!(pane.uniform.resize_icon_rgba, expected_resize);
    }
}
