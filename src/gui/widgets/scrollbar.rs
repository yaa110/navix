use crate::{
    gui::{
        handlers::HitObject,
        uniforms::{SIDEBAR_WIDTH, ScrollbarUniform, TOOLBAR_HEIGHT},
        widgets::TabBar,
    },
    manifest::{TabBarPosition, Theme},
};

pub const SCROLLBAR_HEIGHT: f32 = 3.0;
pub const SCROLLBAR_THUMB_MIN: f32 = 24.0;
pub const SCROLLBAR_THUMB_RADIUS: f32 = 1.5;
pub const SCROLLBAR_HIT_TOP_SLOP: f32 = 3.0;
pub const SCROLLBAR_HIT_BOTTOM_SLOP: f32 = 12.0;
pub const SCROLLBAR_THUMB_HIT_SLOP_X: f32 = 6.0;
pub const SCROLLBAR_WHEEL_STEP: f32 = 40.0;

/// Logical state for a UI scrollbar (horizontal in top/bottom mode, vertical in left/right mode).
#[derive(Debug, Clone)]
pub struct Scrollbar {
    pub uniform: ScrollbarUniform,
    drag_anchor: Option<f32>,
    position: TabBarPosition,
    window_width: f32,
    window_height: f32,
}

impl Scrollbar {
    /// Creates a new scrollbar widget.
    pub fn new(is_dark: bool, theme: &Theme) -> Self {
        Self {
            uniform: ScrollbarUniform::new(is_dark, theme),
            drag_anchor: None,
            position: TabBarPosition::Top,
            window_width: 0.0,
            window_height: 0.0,
        }
    }

    /// Returns true if the scrollbar is currently being dragged.
    pub fn is_dragging(&self) -> bool {
        self.drag_anchor.is_some()
    }

    #[inline]
    pub fn is_vertical(&self) -> bool {
        self.uniform.is_vertical >= 0.5
    }

    /// Performs hit testing for the scrollbar and its thumb.
    pub fn hit_test(&self, logical_mouse_x: f32, logical_mouse_y: f32) -> HitObject {
        if self.uniform.is_visible < 0.5 || self.uniform.thumb_width <= 0.0 {
            return HitObject::None;
        }

        if self.is_vertical() {
            let right_edge = match self.position {
                TabBarPosition::Right => self.window_width,
                _ => SIDEBAR_WIDTH,
            };
            let right = right_edge + SCROLLBAR_HIT_TOP_SLOP;
            let left = right_edge - self.uniform.height - SCROLLBAR_HIT_BOTTOM_SLOP;
            if logical_mouse_x < left || logical_mouse_x > right {
                return HitObject::None;
            }
            let thumb_top =
                self.uniform.track_x + self.uniform.thumb_x - SCROLLBAR_THUMB_HIT_SLOP_X;
            let thumb_bottom = self.uniform.track_x
                + self.uniform.thumb_x
                + self.uniform.thumb_width
                + SCROLLBAR_THUMB_HIT_SLOP_X;
            if logical_mouse_y >= thumb_top && logical_mouse_y <= thumb_bottom {
                return HitObject::TabsScrollbarThumb;
            }
            let track_top = self.uniform.track_x;
            let track_bottom = track_top + self.uniform.track_width;
            if logical_mouse_y >= track_top && logical_mouse_y <= track_bottom {
                return HitObject::TabsScrollbarTrack;
            }
            return HitObject::None;
        }

        let (top, bottom) = match self.position {
            TabBarPosition::Bottom => {
                let bar_top = self.window_height - TOOLBAR_HEIGHT - self.uniform.height;
                (
                    bar_top - SCROLLBAR_HIT_BOTTOM_SLOP,
                    bar_top + self.uniform.height + SCROLLBAR_HIT_TOP_SLOP,
                )
            },
            _ => (
                TOOLBAR_HEIGHT - SCROLLBAR_HIT_TOP_SLOP,
                TOOLBAR_HEIGHT + self.uniform.height + SCROLLBAR_HIT_BOTTOM_SLOP,
            ),
        };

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

    /// Begins a drag operation (`pos` is logical X in horizontal mode, logical Y in vertical mode).
    pub fn begin_drag(&mut self, pos: f32) {
        self.drag_anchor = Some(pos - self.uniform.track_x - self.uniform.thumb_x);
    }

    /// Ends the current drag operation.
    pub fn end_drag(&mut self) {
        self.drag_anchor = None;
    }

    /// Updates the normalized scroll position based on a drag interaction.
    pub fn drag_to(&self, pos: f32) -> Option<f32> {
        let anchor = self.drag_anchor?;

        let max_thumb = (self.uniform.track_width - self.uniform.thumb_width).max(0.0);
        if max_thumb <= 0.0 {
            return None;
        }

        let t = (pos - self.uniform.track_x - anchor).clamp(0.0, max_thumb);
        Some(t / max_thumb)
    }

    /// Returns a normalized scroll position for centering the thumb on `pos`.
    pub fn jump_to(&self, pos: f32) -> Option<f32> {
        let max_thumb = (self.uniform.track_width - self.uniform.thumb_width).max(0.0);
        if max_thumb <= 0.0 {
            return None;
        }

        let desired = pos - self.uniform.track_x - self.uniform.thumb_width * 0.5;
        Some(desired.clamp(0.0, max_thumb) / max_thumb)
    }

    /// Updates the scrollbar logical state based on the associated tab bar.
    pub fn update(
        &mut self,
        window_width: f32,
        window_height: f32,
        tab_bar: &TabBar,
        show_toolbar: bool,
        logical_mouse_x: f32,
        logical_mouse_y: f32,
    ) -> bool {
        self.position = tab_bar.position;
        self.window_width = window_width;
        self.window_height = window_height;
        let is_vertical = tab_bar.is_vertical();
        self.uniform.is_vertical = is_vertical.into();

        let (tab_viewport, tab_content) = if tab_bar.pinned_scrolls() {
            (tab_bar.viewport_extent(), tab_bar.content_extent())
        } else {
            let pinned_ext = tab_bar.pinned_region_extent();
            (
                (tab_bar.viewport_extent() - pinned_ext).max(0.0),
                (tab_bar.content_extent() - pinned_ext).max(0.0),
            )
        };
        let scroll_offset = tab_bar.state.scroll_offset;
        let max_scroll = tab_bar.max_scroll();
        let has_overflow = max_scroll > 0.0;

        let (track_start, track_len) = if is_vertical {
            let start = if tab_bar.pinned_scrolls() {
                tab_bar.bounds.y
            } else {
                tab_bar.bounds.y + tab_bar.pinned_region_extent()
            };
            let len = (tab_bar.bounds.y + tab_bar.bounds.height - start).max(0.0);
            (start, len)
        } else {
            (0.0, window_width.max(0.0))
        };
        self.uniform.track_x = track_start;
        self.uniform.track_width = track_len;

        let thumb_len = if tab_content > 0.0 && tab_viewport > 0.0 {
            ((tab_viewport / tab_content) * track_len)
                .max(SCROLLBAR_THUMB_MIN)
                .min(track_len)
        } else {
            0.0
        };
        let thumb_pos = if max_scroll > 0.0 {
            (scroll_offset / max_scroll) * (track_len - thumb_len)
        } else {
            0.0
        };
        self.uniform.thumb_width = thumb_len;
        self.uniform.thumb_x = thumb_pos;

        let in_zone = match tab_bar.position {
            TabBarPosition::Top => {
                logical_mouse_y
                    <= TOOLBAR_HEIGHT + SCROLLBAR_HEIGHT + SCROLLBAR_HIT_BOTTOM_SLOP + 2.0
            },
            TabBarPosition::Bottom => {
                logical_mouse_y
                    >= window_height
                        - TOOLBAR_HEIGHT
                        - SCROLLBAR_HEIGHT
                        - SCROLLBAR_HIT_BOTTOM_SLOP
                        - 2.0
                    && logical_mouse_y <= window_height
            },
            TabBarPosition::Left => {
                (0.0..=SIDEBAR_WIDTH + SCROLLBAR_HIT_TOP_SLOP).contains(&logical_mouse_x)
                    && logical_mouse_y >= tab_bar.bounds.y - 4.0
            },
            TabBarPosition::Right => {
                (window_width - SIDEBAR_WIDTH - SCROLLBAR_HIT_TOP_SLOP..=window_width)
                    .contains(&logical_mouse_x)
                    && logical_mouse_y >= tab_bar.bounds.y - 4.0
            },
        };
        let was_visible = self.uniform.is_visible;
        self.uniform.is_visible =
            (show_toolbar && has_overflow && (in_zone || self.is_dragging())).into();

        (was_visible - self.uniform.is_visible).abs() > f32::EPSILON
    }
}
