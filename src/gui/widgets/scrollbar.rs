use crate::gui::{
    handlers::HitObject,
    uniforms::{ScrollbarUniform, TOOLBAR_HEIGHT},
    widgets::TabBar,
};

pub const SCROLLBAR_HEIGHT: f32 = 3.0;
pub const SCROLLBAR_THUMB_MIN: f32 = 24.0;
pub const SCROLLBAR_THUMB_RADIUS: f32 = 1.5;
pub const SCROLLBAR_HIT_TOP_SLOP: f32 = 3.0;
pub const SCROLLBAR_HIT_BOTTOM_SLOP: f32 = 12.0;
pub const SCROLLBAR_THUMB_HIT_SLOP_X: f32 = 6.0;
pub const SCROLLBAR_WHEEL_STEP: f32 = 40.0;

/// Logical state for a UI scrollbar.
#[derive(Debug, Clone)]
pub struct Scrollbar {
    pub uniform: ScrollbarUniform,
    drag_anchor: Option<f32>,
}

impl Scrollbar {
    /// Creates a new scrollbar widget.
    pub fn new(is_dark: bool) -> Self {
        Self {
            uniform: ScrollbarUniform::new(is_dark),
            drag_anchor: None,
        }
    }

    /// Returns true if the scrollbar is currently being dragged.
    pub fn is_dragging(&self) -> bool {
        self.drag_anchor.is_some()
    }

    /// Performs hit testing for the scrollbar and its thumb.
    pub fn hit_test(&self, logical_mouse_x: f32, logical_mouse_y: f32) -> HitObject {
        if self.uniform.is_visible < 0.5 || self.uniform.thumb_width <= 0.0 {
            return HitObject::None;
        }

        let top = TOOLBAR_HEIGHT - SCROLLBAR_HIT_TOP_SLOP;
        let bottom = TOOLBAR_HEIGHT + self.uniform.height + SCROLLBAR_HIT_BOTTOM_SLOP;

        if logical_mouse_y < top || logical_mouse_y > bottom {
            return HitObject::None;
        }

        let thumb_left = self.uniform.track_x + self.uniform.thumb_x - SCROLLBAR_THUMB_HIT_SLOP_X;
        let thumb_right = self.uniform.track_x
            + self.uniform.thumb_x
            + self.uniform.thumb_width
            + SCROLLBAR_THUMB_HIT_SLOP_X;
        if logical_mouse_x >= thumb_left && logical_mouse_x <= thumb_right {
            return HitObject::TabsScrollbarThumb;
        }

        let track_left = self.uniform.track_x;
        let track_right = track_left + self.uniform.track_width;
        if logical_mouse_x >= track_left && logical_mouse_x <= track_right {
            return HitObject::TabsScrollbarTrack;
        }

        HitObject::None
    }

    /// Begins a drag operation.
    pub fn begin_drag(&mut self, logical_mouse_x: f32) {
        self.drag_anchor = Some(logical_mouse_x - self.uniform.track_x - self.uniform.thumb_x);
    }

    /// Ends the current drag operation.
    pub fn end_drag(&mut self) {
        self.drag_anchor = None;
    }

    /// Updates the normalized scroll position based on a drag interaction.
    pub fn drag_to(&self, logical_mouse_x: f32) -> Option<f32> {
        let anchor = self.drag_anchor?;

        let max_thumb_x = (self.uniform.track_width - self.uniform.thumb_width).max(0.0);
        if max_thumb_x <= 0.0 {
            return None;
        }

        let tx = (logical_mouse_x - self.uniform.track_x - anchor).clamp(0.0, max_thumb_x);
        Some(tx / max_thumb_x)
    }

    /// Returns a normalized scroll position for centering the thumb on mouse_x.
    pub fn jump_to(&self, logical_mouse_x: f32) -> Option<f32> {
        let max_thumb_x = (self.uniform.track_width - self.uniform.thumb_width).max(0.0);
        if max_thumb_x <= 0.0 {
            return None;
        }

        let desired = logical_mouse_x - self.uniform.track_x - self.uniform.thumb_width * 0.5;
        Some(desired.clamp(0.0, max_thumb_x) / max_thumb_x)
    }

    /// Updates the scrollbar logical state based on the associated tab bar.
    pub fn update(
        &mut self,
        window_width: f32,
        tab_bar: &TabBar,
        show_toolbar: bool,
        logical_mouse_y: f32,
    ) -> bool {
        let (tab_viewport, tab_content) = if tab_bar.pinned_scrolls() {
            (tab_bar.bounds.width, tab_bar.content_width())
        } else {
            let pinned_w = tab_bar.pinned_region_width();
            (
                (tab_bar.bounds.width - pinned_w).max(0.0),
                tab_bar.unpinned_count() as f32 * tab_bar.tab_width,
            )
        };
        let scroll_offset = tab_bar.state.scroll_offset;
        let max_scroll = tab_bar.max_scroll();
        let has_overflow = max_scroll > 0.0;

        let track = window_width.max(0.0);
        self.uniform.track_x = 0.0;
        self.uniform.track_width = track;

        let thumb_w = if tab_content > 0.0 && tab_viewport > 0.0 {
            ((tab_viewport / tab_content) * track)
                .max(SCROLLBAR_THUMB_MIN)
                .min(track)
        } else {
            0.0
        };
        let thumb_x = if max_scroll > 0.0 {
            (scroll_offset / max_scroll) * (track - thumb_w)
        } else {
            0.0
        };
        self.uniform.thumb_width = thumb_w;
        self.uniform.thumb_x = thumb_x;

        let in_zone =
            logical_mouse_y <= TOOLBAR_HEIGHT + SCROLLBAR_HEIGHT + SCROLLBAR_HIT_BOTTOM_SLOP + 2.0;
        let was_visible = self.uniform.is_visible;
        self.uniform.is_visible =
            (show_toolbar && has_overflow && (in_zone || self.is_dragging())).into();

        (was_visible - self.uniform.is_visible).abs() > f32::EPSILON
    }
}
