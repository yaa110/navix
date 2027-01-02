use std::{
    mem,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use navix_bsp_tree::{Direction, NodeId, Split};
use rustc_hash::FxHashMap;

use crate::{
    gui::{
        Screen,
        handlers::HitObject,
        uniforms::{BUTTON_MARGIN, BUTTON_RADIUS, BUTTON_SPACING, TOOLBAR_HEIGHT},
        widgets::{PaneCloseResult, PaneState},
    },
    manifest::{PaneBorderStyle, PaneEqualizeMode, TabBarPosition, TabPosition},
    term::pty::PtyHandle,
};

pub const TAB_CLOSE_BG_SIZE: f32 = 20.0;
pub const TAB_CLOSE_ICON_SIZE: f32 = 6.0;
pub const TAB_CLOSE_PADDING_RIGHT: f32 = 12.0;
pub const TAB_DRAG_AUTOSCROLL_MAX: f32 = 18.0;
pub const TAB_DRAG_EDGE_AUTOSCROLL: f32 = 24.0;
pub const TAB_FADE_WIDTH: f32 = 30.0;
pub const TAB_FONT_SIZE: f32 = 12.0;
pub const TAB_HEIGHT_INSET: f32 = 6.0;
pub const TAB_HEIGHT: f32 = TOOLBAR_HEIGHT - TAB_HEIGHT_INSET;
pub const TAB_MAX_WIDTH: f32 = 200.0 + TAB_PADDING_LEFT + TAB_PADDING_RIGHT;
pub const TAB_MIN_WIDTH: f32 = 100.0 + TAB_PADDING_LEFT + TAB_PADDING_RIGHT;
pub const TAB_PADDING_LEFT: f32 = 20.0;
pub const TAB_PADDING_RIGHT: f32 = 8.0;
pub const TAB_PINNED_ICON_FONT_SIZE: f32 = 16.0;
pub const TAB_PINNED_NUMBER_FONT_SIZE: f32 = 11.0;
pub const TAB_PINNED_OVERFLOW_GLYPH: &str = "\u{e345}";
/// Fixed Lucide `package` icon rendered before every Linux Machine tab title.
pub const TAB_LINUX_ICON_GLYPH: &str = "\u{e129}";
/// Default title for Linux Machine tabs before the guest shell sets an OSC title.
pub const TAB_LINUX_DEFAULT_TITLE: &str = "Linux Machine";
pub const TAB_PINNED_SCROLL_THRESHOLD_RATIO: f32 = 1.0 / 3.0;
pub const TAB_PINNED_WIDTH: f32 = 60.0;
pub const TAB_TITLE_CAP_HEIGHT: f32 = TAB_FONT_SIZE * 0.73;
pub const SIDEBAR_TAB_HEIGHT: f32 = 32.0;
pub const SIDEBAR_CATEGORY_HEIGHT: f32 = 24.0;
pub const SIDEBAR_OTHER_CATEGORY_HEIGHT: f32 = 30.0;
pub const SIDEBAR_TAB_PADDING_LEFT: f32 = 16.0;
pub const TABS_LEFT_INSET_HIDE_BUTTONS: f32 = BUTTON_MARGIN;
pub const TABS_LEFT_INSET_SHOW_BUTTONS: f32 =
    BUTTON_MARGIN + 2.0 * BUTTON_RADIUS + 2.0 * BUTTON_SPACING + TABS_LEFT_INSET_HIDE_BUTTONS;

pub type TabId = u64;

/// Render-time state for an active in-place tab title editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabRenameRender {
    pub tab_id: TabId,
    /// Cursor position in Unicode scalar (`char`) indices.
    pub cursor: usize,
    /// Selected character range `(start, end)`, if any.
    pub selection: Option<(usize, usize)>,
    pub cursor_visible: bool,
}

/// Logical state and layout manager for the tab bar.
#[derive(Debug)]
pub struct TabBar {
    pub bounds: TabBarBounds,
    pub position: TabBarPosition,
    pub tabs: Vec<Tab>,
    pub state: TabState,
    pub panes: FxHashMap<TabId, PaneState>,
    pub tab_width: f32,
    pub dirty: bool,
    /// Active in-place tab title editor state used to draw selection and caret.
    pub rename: Option<TabRenameRender>,
    /// Last frame timestamp used for exponential tab-reorder glide animations.
    last_anim_tick: Option<Instant>,
}

/// Dynamic state for the tab bar.
#[derive(Debug, Clone)]
pub struct TabState {
    pub selected: TabId,
    pub previous_selected: Option<TabId>,
    pub hover_id: Option<TabId>,
    pub close_hover_id: Option<TabId>,
    pub scroll_offset: f32,
    pub drag: Option<TabDrag>,
    pub pinned_count: usize,
    pub pinned_pending_close: Option<TabId>,
    next_id: TabId,
}

/// State for an ongoing tab drag interaction.
#[derive(Debug, Clone)]
pub struct TabDrag {
    pub id: TabId,
    pub grab_offset: f32,
    pub cursor_x: f32,
    pub pinned: bool,
}

/// Data for a single terminal tab.
#[derive(Debug, Clone)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub pinned: bool,
    /// True when the user explicitly renamed this tab; shell OSC 0/2 title
    /// updates will not overwrite it until cleared.
    pub custom_title: bool,
    /// Last observed `(pty_id, title_gen)` for this tab's active pane.
    pub last_shell_title_key: (u64, u64),
    /// Sum of `title_gen` across all panes in this tab (detects title changes
    /// in unfocused split/stacked panes so pane chrome re-renders).
    pub last_panes_title_gen_sum: u64,
    /// Sum of `bell_gen` across all panes in this tab.
    pub last_bell_gen_sum: u64,
    /// True when an inactive tab emitted BEL (`\x07`); cleared when selected.
    pub has_bell: bool,
    /// True for the singleton `Settings` tab running `navix config`.
    pub is_settings: bool,
    /// True for tabs backed by the built-in macOS Linux VM. All panes inside
    /// this tab attach to the single Linux VM and only close explicitly.
    pub is_linux: bool,
    /// Active background history-restore indicator: `(original_title, done_flag)`.
    pub history_loading: Option<(String, Arc<AtomicBool>)>,
    /// Temporary horizontal offset (logical px) for smooth Chrome-style tab
    /// swap and drop-settle glide animations. Always `0.0` when idle.
    pub visual_offset_x: f32,
}

impl Tab {
    /// Default fallback title for this tab when the shell has not set an OSC title.
    pub fn default_title(&self) -> &'static str {
        if self.is_linux {
            TAB_LINUX_DEFAULT_TITLE
        } else {
            env!("CARGO_PKG_NAME")
        }
    }
}

/// Layout bounds for the tab bar.
#[derive(Debug, Clone, Default)]
pub struct TabBarBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Outcome of a tab drag update.
#[derive(Debug, Clone, Copy)]
pub struct TabDragState {
    pub cursor_moved: bool,
    pub swapped: bool,
}

impl TabBar {
    /// Creates a new tab bar widget.
    pub fn new() -> Self {
        Self {
            bounds: TabBarBounds::default(),
            position: TabBarPosition::default(),
            tabs: Vec::new(),
            panes: FxHashMap::default(),
            tab_width: 0.0,
            state: TabState {
                selected: 0,
                previous_selected: None,
                hover_id: None,
                close_hover_id: None,
                scroll_offset: 0.0,
                drag: None,
                pinned_count: 0,
                pinned_pending_close: None,
                next_id: 1,
            },
            dirty: true,
            rename: None,
            last_anim_tick: None,
        }
    }

    pub fn active_ptys(&self) -> Vec<&PtyHandle> {
        let Some(pane_state) = self.panes.get(&self.state.selected) else {
            return Vec::new();
        };

        if !pane_state.broadcast {
            let Some(stack) = pane_state.stacks.get(&pane_state.focused) else {
                return Vec::new();
            };

            let Some(pane) = stack.panes.get(stack.active) else {
                return Vec::new();
            };

            if let Some(pty) = pane.pty.as_ref() {
                return vec![pty];
            }

            return Vec::new();
        }

        let mut ptys = Vec::new();
        for stack in pane_state.stacks.values() {
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };

            if let Some(pty) = pane.pty.as_ref() {
                ptys.push(pty);
            }
        }

        ptys
    }

    pub fn set_pane_padding(&mut self, padding: f32) {
        for pane in self.panes.values_mut() {
            pane.set_padding(padding);
        }
    }

    /// Propagates the pane border style; framed multi-pane layouts double
    /// their inner padding, so PTY sizes must be re-derived.
    pub fn set_pane_border_style(&mut self, border: PaneBorderStyle) {
        for pane in self.panes.values_mut() {
            pane.set_border_style(border);
        }
    }

    /// Zooms to a pane selected by the mouse position.
    pub fn zoom_pane(&mut self, mouse_pos: Option<(usize, usize)>) -> bool {
        let Some(pane) = self.panes.get_mut(&self.state.selected) else {
            return false;
        };
        let id = mouse_pos.and_then(|(x, y)| pane.find(x as _, y as _));
        pane.zoom(id)
    }

    pub fn broadcast_panes(&mut self) {
        if let Some(pane) = self.panes.get_mut(&self.state.selected) {
            pane.broadcast();
        }
    }

    pub fn equalize_panes(&mut self, mode: PaneEqualizeMode) -> bool {
        self.panes
            .get_mut(&self.state.selected)
            .map(|pane| pane.equalize(mode))
            .unwrap_or(false)
    }

    pub fn pane_stack_add(&mut self, mouse_pos: Option<(usize, usize)>) -> bool {
        let Some(pane) = self.panes.get_mut(&self.state.selected) else {
            return false;
        };
        let id = mouse_pos.and_then(|(x, y)| pane.find(x as _, y as _));
        pane.stack_add(id)
    }

    pub fn pane_focus(&mut self, id: NodeId) -> bool {
        self.panes
            .get_mut(&self.state.selected)
            .map(|pane| pane.focus(id))
            .unwrap_or(false)
    }

    pub fn pane_stack_activate(&mut self, direction: Direction) -> bool {
        self.panes
            .get_mut(&self.state.selected)
            .map(|pane| pane.stack_activate(direction))
            .unwrap_or(false)
    }

    pub fn close_other_panes(&mut self, mouse_pos: Option<(usize, usize)>) -> bool {
        let Some(pane) = self.panes.get_mut(&self.state.selected) else {
            return false;
        };
        let id = mouse_pos.and_then(|(x, y)| pane.find(x as _, y as _));
        pane.close_others(id)
    }

    pub fn close_pane(&mut self, mouse_pos: Option<(usize, usize)>) -> PaneCloseResult {
        let Some(pane) = self.panes.get_mut(&self.state.selected) else {
            return PaneCloseResult::CloseTab;
        };
        let id = mouse_pos.and_then(|(x, y)| pane.find(x as _, y as _));
        pane.close(id)
    }

    pub fn close_pane_stack(&mut self, mouse_pos: Option<(usize, usize)>) -> PaneCloseResult {
        let Some(pane) = self.panes.get_mut(&self.state.selected) else {
            return PaneCloseResult::CloseTab;
        };
        let id = mouse_pos.and_then(|(x, y)| pane.find(x as _, y as _));
        pane.close_stack(id)
    }

    pub fn swap_pane(&mut self, direction: Direction) -> bool {
        self.panes
            .get_mut(&self.state.selected)
            .map(|pane| pane.swap(direction))
            .unwrap_or(false)
    }

    pub fn resize_pane(&mut self, direction: Direction, step_size: usize) -> bool {
        self.panes
            .get_mut(&self.state.selected)
            .map(|pane| pane.resize(direction, step_size))
            .unwrap_or(false)
    }

    pub fn goto_pane(&mut self, direction: Direction) -> bool {
        self.panes
            .get_mut(&self.state.selected)
            .map(|pane| pane.goto(direction))
            .unwrap_or(false)
    }

    pub fn update_panes(&mut self, screen: &Screen, show_toolbar: bool, custom_buttons: bool) {
        let pos = self.position;
        self.panes
            .values_mut()
            .for_each(|pane| pane.update(screen, show_toolbar, custom_buttons, pos));
    }

    pub fn split(&mut self, mouse_pos: Option<(usize, usize)>, split: Split) -> bool {
        let Some(pane) = self.panes.get_mut(&self.state.selected) else {
            return false;
        };
        let id = mouse_pos.and_then(|(x, y)| pane.find(x as _, y as _));
        pane.split(id, split);
        true
    }

    #[inline]
    pub fn is_vertical(&self) -> bool {
        self.position.is_vertical()
    }

    #[inline]
    pub fn has_categories(&self) -> bool {
        self.is_vertical() && self.state.pinned_count > 0
    }

    #[inline]
    pub fn pinned_header_height(&self) -> f32 {
        if self.has_categories() {
            SIDEBAR_CATEGORY_HEIGHT
        } else {
            0.0
        }
    }

    #[inline]
    pub fn other_header_height(&self) -> f32 {
        if self.has_categories() && self.unpinned_count() > 0 {
            SIDEBAR_OTHER_CATEGORY_HEIGHT
        } else {
            0.0
        }
    }

    /// Local Y offset of the `"OTHER TABS"` category header in vertical mode.
    pub fn other_header_local_y(&self) -> Option<f32> {
        if self.has_categories() && self.unpinned_count() > 0 {
            Some(self.pinned_region_extent())
        } else {
            None
        }
    }

    pub fn unpinned_count(&self) -> usize {
        self.tabs.len() - self.state.pinned_count
    }

    pub fn pinned_region_width(&self) -> f32 {
        self.state.pinned_count as f32 * TAB_PINNED_WIDTH
    }

    /// Primary-axis extent of the pinned region (width in top mode, height
    /// including `"PINNED"` header in left mode).
    pub fn pinned_region_extent(&self) -> f32 {
        if self.is_vertical() {
            self.pinned_header_height() + self.state.pinned_count as f32 * SIDEBAR_TAB_HEIGHT
        } else {
            self.pinned_region_width()
        }
    }

    pub fn pinned_scrolls(&self) -> bool {
        if self.is_vertical() {
            self.pinned_region_extent() > self.bounds.height * TAB_PINNED_SCROLL_THRESHOLD_RATIO
        } else {
            self.pinned_region_width() > self.bounds.width * TAB_PINNED_SCROLL_THRESHOLD_RATIO
        }
    }

    pub fn scroll_offset_for(&self, index: usize) -> f32 {
        if index < self.state.pinned_count && !self.pinned_scrolls() {
            0.0
        } else {
            self.state.scroll_offset
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn is_selected(&self, id: TabId) -> bool {
        self.state.selected == id
    }

    pub fn is_hovered(&self, id: TabId) -> bool {
        self.state.hover_id == Some(id)
    }

    pub fn is_close_hovered(&self, id: TabId) -> bool {
        self.state.close_hover_id == Some(id)
    }

    pub fn is_close_visible(&self, id: TabId) -> bool {
        self.is_selected(id) || self.is_hovered(id)
    }

    pub fn is_pinned(&self, id: TabId) -> bool {
        self.position(id)
            .map(|i| i < self.state.pinned_count)
            .unwrap_or(false)
    }

    pub fn position(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn is_dragging(&self) -> bool {
        self.state.drag.is_some()
    }

    pub fn dragging_id(&self) -> Option<TabId> {
        self.state.drag.as_ref().map(|d| d.id)
    }

    pub fn dragging_left_local(&self) -> Option<f32> {
        let drag = self.state.drag.as_ref()?;
        let index = self.position(drag.id)?;
        let origin = if self.is_vertical() {
            self.bounds.y
        } else {
            self.bounds.x
        };
        let cursor_local =
            (drag.cursor_x - origin) + self.scroll_offset_for(index) - drag.grab_offset;
        Some(cursor_local)
    }

    /// Initiates a tab drag interaction (`cursor_pos` is logical X in top mode,
    /// logical Y in left mode).
    pub fn begin_drag(&mut self, id: TabId, cursor_pos: f32) -> bool {
        let Some(index) = self.position(id) else {
            return false;
        };
        let extent = self.tab_extent_at(index);
        if extent <= 0.0 {
            return false;
        }

        let pinned = index < self.state.pinned_count;
        self.tabs[index].visual_offset_x = 0.0;
        let origin = if self.is_vertical() {
            self.bounds.y
        } else {
            self.bounds.x
        };
        let cursor_local = (cursor_pos - origin) + self.scroll_offset_for(index);
        let grab_offset = (cursor_local - self.tab_start_local(index)).clamp(0.0, extent);
        self.state.drag = Some(TabDrag {
            id,
            grab_offset,
            cursor_x: cursor_pos,
            pinned,
        });

        self.dirty = true;
        true
    }

    /// Ends the current tab drag interaction, smoothly gliding the released
    /// tab into its final slot.
    pub fn end_drag(&mut self) -> bool {
        let Some(drag) = self.state.drag.take() else {
            return false;
        };
        if let Some(index) = self.position(drag.id) {
            let origin = if self.is_vertical() {
                self.bounds.y
            } else {
                self.bounds.x
            };
            let drag_start_local =
                (drag.cursor_x - origin) + self.scroll_offset_for(index) - drag.grab_offset;
            let delta = drag_start_local - self.tab_start_local(index);
            if delta.abs() >= 0.25 {
                self.tabs[index].visual_offset_x = delta;
                self.last_anim_tick.get_or_insert_with(Instant::now);
            }
        }
        self.dirty = true;
        true
    }

    /// Advances active tab-swap / drop-settle glide animations. Returns `true`
    /// while at least one tab is still gliding (caller should re-render tabs
    /// and request the next VSync frame). Zero-cost when idle.
    pub fn tick_animations(&mut self, now: Instant) -> bool {
        let any_active = self.tabs.iter().any(|t| t.visual_offset_x != 0.0);
        if !any_active {
            self.last_anim_tick = None;
            return false;
        }
        let dt = self
            .last_anim_tick
            .map(|prev| now.duration_since(prev).as_secs_f32().clamp(0.001, 0.05))
            .unwrap_or(1.0 / 60.0);
        self.last_anim_tick = Some(now);

        // Frame-rate-independent exponential decay (~120ms Chrome-like glide).
        let decay = (-dt * 22.0).exp();
        let mut still_moving = false;
        for tab in &mut self.tabs {
            if tab.visual_offset_x != 0.0 {
                tab.visual_offset_x *= decay;
                if tab.visual_offset_x.abs() < 0.25 {
                    tab.visual_offset_x = 0.0;
                } else {
                    still_moving = true;
                }
            }
        }
        if !still_moving {
            self.last_anim_tick = None;
        }
        self.dirty = true;
        true
    }

    /// Updates the dragged tab's position and reorders tabs if necessary.
    pub fn drag_to(&mut self, cursor_pos: f32) -> TabDragState {
        let Some(drag) = self.state.drag.as_mut() else {
            return TabDragState {
                cursor_moved: false,
                swapped: false,
            };
        };

        let cursor_moved = (drag.cursor_x - cursor_pos).abs() > f32::EPSILON;
        drag.cursor_x = cursor_pos;
        let drag_id = drag.id;
        let grab_offset = drag.grab_offset;
        let drag_pinned = drag.pinned;

        let Some(cur_index) = self.position(drag_id) else {
            return TabDragState {
                cursor_moved,
                swapped: false,
            };
        };
        let extent = self.tab_extent_at(cur_index);
        if extent <= 0.0 {
            return TabDragState {
                cursor_moved,
                swapped: false,
            };
        }

        let origin = if self.is_vertical() {
            self.bounds.y
        } else {
            self.bounds.x
        };
        let tab_start_local =
            (cursor_pos - origin) + self.scroll_offset_for(cur_index) - grab_offset;
        let tab_end_local = tab_start_local + extent;

        let (lo, hi) = if drag_pinned {
            (0, self.state.pinned_count)
        } else {
            (self.state.pinned_count, self.tabs.len())
        };

        let mut swapped = false;
        while let Some(index) = self.position(drag_id) {
            if index + 1 < hi {
                let neighbor_start = self.tab_start_local(index + 1);
                let neighbor_ext = self.tab_extent_at(index + 1);
                if tab_end_local > neighbor_start + neighbor_ext * 0.5 {
                    let new_neighbor_start = self.tab_start_local(index);
                    self.tabs.swap(index, index + 1);
                    self.tabs[index].visual_offset_x += neighbor_start - new_neighbor_start;
                    swapped = true;
                    continue;
                }
            }
            if index > lo {
                let neighbor_start = self.tab_start_local(index - 1);
                let neighbor_ext = self.tab_extent_at(index - 1);
                if tab_start_local < neighbor_start + neighbor_ext * 0.5 {
                    let new_neighbor_start = self.tab_start_local(index);
                    self.tabs.swap(index, index - 1);
                    self.tabs[index].visual_offset_x += neighbor_start - new_neighbor_start;
                    swapped = true;
                    continue;
                }
            }
            break;
        }
        if swapped {
            self.last_anim_tick.get_or_insert_with(Instant::now);
            self.dirty = true;
        }

        TabDragState {
            cursor_moved,
            swapped,
        }
    }

    /// Spawns a new tab and its associated pane state.
    pub fn create<S>(
        &mut self,
        source_id: Option<TabId>,
        title: S,
        position: TabPosition,
        pane: PaneState,
    ) -> TabId
    where
        S: Into<String>,
    {
        self.create_with_flag(source_id, title, position, pane, false)
    }

    /// Spawns a new tab, marking settings tabs for singleton lookup.
    pub fn create_with_flag<S>(
        &mut self,
        source_id: Option<TabId>,
        title: S,
        position: TabPosition,
        pane: PaneState,
        is_settings: bool,
    ) -> TabId
    where
        S: Into<String>,
    {
        self.create_with_flags(source_id, title, position, pane, is_settings, false)
    }

    /// Spawns a new Linux Machine tab whose panes all attach to the single VM.
    pub fn create_linux<S>(
        &mut self,
        source_id: Option<TabId>,
        title: S,
        position: TabPosition,
        pane: PaneState,
    ) -> TabId
    where
        S: Into<String>,
    {
        self.create_with_flags(source_id, title, position, pane, false, true)
    }

    fn create_with_flags<S>(
        &mut self,
        source_id: Option<TabId>,
        title: S,
        position: TabPosition,
        pane: PaneState,
        is_settings: bool,
        is_linux: bool,
    ) -> TabId
    where
        S: Into<String>,
    {
        let id = self.state.next_id;
        self.state.next_id = self.state.next_id.wrapping_add(1);

        let pc = self.state.pinned_count;
        let index = match position {
            TabPosition::First => pc,
            TabPosition::Last => self.tabs.len(),
            TabPosition::Next => {
                let selected_index = self
                    .position(source_id.unwrap_or(self.state.selected))
                    .unwrap_or(self.tabs.len());
                (selected_index + 1).max(pc)
            },
            TabPosition::Previous => self
                .position(source_id.unwrap_or(self.state.selected))
                .map(|i| i.max(pc))
                .unwrap_or(self.tabs.len()),
        };

        if !self.is_empty() {
            self.state.previous_selected = Some(self.state.selected);
        }
        self.state.selected = id;

        self.tabs.insert(
            index,
            Tab {
                id,
                title: title.into(),
                pinned: false,
                custom_title: false,
                last_shell_title_key: (0, 0),
                last_panes_title_gen_sum: 0,
                last_bell_gen_sum: 0,
                has_bell: false,
                is_settings,
                is_linux,
                history_loading: None,
                visual_offset_x: 0.0,
            },
        );

        self.panes.insert(id, pane);

        self.dirty = true;
        id
    }

    /// Returns whether any open tab is a Linux Machine tab.
    pub fn has_linux_tabs(&self) -> bool {
        self.tabs.iter().any(|t| t.is_linux)
    }

    /// Returns the IDs of all open Linux Machine tabs.
    pub fn linux_tab_ids(&self) -> Vec<TabId> {
        self.tabs
            .iter()
            .filter(|t| t.is_linux)
            .map(|t| t.id)
            .collect()
    }

    /// Returns whether at least one regular (non-Linux, non-Settings) tab is open.
    pub fn has_non_linux_normal_tab(&self) -> bool {
        self.tabs.iter().any(|t| !t.is_linux && !t.is_settings)
    }

    /// Returns the singleton settings tab id, if open.
    pub fn find_settings(&self) -> Option<TabId> {
        self.tabs.iter().find(|t| t.is_settings).map(|t| t.id)
    }

    /// Marks a tab as loading restored scrollback history in the background,
    /// prefixing a loading spinner until `done` becomes `true`.
    pub fn set_tab_history_loading(&mut self, id: TabId, done: Arc<AtomicBool>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            let original = tab
                .history_loading
                .as_ref()
                .map(|(orig, _)| orig.clone())
                .unwrap_or_else(|| tab.title.clone());
            tab.title = format!("⟳ {original}");
            tab.history_loading = Some((original, done));
            self.dirty = true;
        }
    }

    /// Polls any tabs with active background history restores and clears their
    /// loading indicator once complete. Returns `true` if any tab title changed.
    pub fn poll_history_loading(&mut self) -> bool {
        let mut changed = false;
        for tab in &mut self.tabs {
            if let Some((_, done)) = &tab.history_loading
                && done.load(Ordering::Acquire)
                && let Some((original, _)) = tab.history_loading.take()
            {
                tab.title = original;
                self.dirty = true;
                changed = true;
            }
        }
        changed
    }

    /// Returns the latest non-empty OSC 0/2 shell title from the focused pane
    /// of `tab_id`, if any.
    pub fn current_shell_title(&self, tab_id: TabId) -> Option<String> {
        let pane_state = self.panes.get(&tab_id)?;
        let stack = pane_state.stacks.get(&pane_state.focused)?;
        let pane = stack.panes.get(stack.active)?;
        let pty = pane.pty.as_ref()?;
        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
        let title = sb.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if title.is_empty() { None } else { Some(title) }
    }

    /// Syncs shell OSC 0/2 titles to tabs that do NOT have a fixed custom
    /// title, and detects title changes in any pane of the selected tab.
    /// Returns `(tabs_changed, active_pane_titles_changed)`.
    pub fn sync_shell_titles(&mut self, renaming_tab_id: Option<TabId>) -> (bool, bool) {
        let selected_id = self.state.selected;
        let mut tabs_changed = false;
        let mut active_pane_titles_changed = false;

        for tab in &mut self.tabs {
            let Some(pane_state) = self.panes.get(&tab.id) else {
                continue;
            };

            // Detect OSC 0/2 title changes and BEL (`\x07`) in ANY pane of this tab.
            let mut gen_sum = 0u64;
            let mut bell_sum = 0u64;
            for stack in pane_state.stacks.values() {
                for pane in &stack.panes {
                    if let Some(pty) = pane.pty.as_ref() {
                        let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
                        gen_sum = gen_sum.wrapping_add(sb.title_gen.load(Ordering::Acquire));
                        bell_sum = bell_sum.wrapping_add(sb.bell_gen.load(Ordering::Acquire));
                    }
                }
            }
            if gen_sum != tab.last_panes_title_gen_sum {
                tab.last_panes_title_gen_sum = gen_sum;
                if tab.id == selected_id {
                    active_pane_titles_changed = true;
                }
            }
            if bell_sum != tab.last_bell_gen_sum {
                tab.last_bell_gen_sum = bell_sum;
                if !tab.has_bell {
                    tab.has_bell = true;
                    self.dirty = true;
                    tabs_changed = true;
                }
            }

            if tab.custom_title
                || tab.is_settings
                || tab.history_loading.is_some()
                || renaming_tab_id == Some(tab.id)
            {
                continue;
            }
            let Some(stack) = pane_state.stacks.get(&pane_state.focused) else {
                continue;
            };
            let Some(pane) = stack.panes.get(stack.active) else {
                continue;
            };
            let Some(pty) = pane.pty.as_ref() else {
                continue;
            };
            let sb = pty.scrollback.read().unwrap_or_else(|e| e.into_inner());
            let title_gen = sb.title_gen.load(Ordering::Acquire);
            let key = (pty.pty_id.0, title_gen);
            if key != tab.last_shell_title_key {
                tab.last_shell_title_key = key;
                let raw = sb.title.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let next = if raw.is_empty() {
                    tab.default_title().to_owned()
                } else {
                    raw
                };
                if tab.title != next {
                    tab.title = next;
                    self.dirty = true;
                    tabs_changed = true;
                }
            }
        }
        (tabs_changed, active_pane_titles_changed)
    }

    /// Toggles the pinned state of a tab.
    pub fn toggle_pin(&mut self, id: TabId) -> bool {
        let Some(index) = self.position(id) else {
            return false;
        };
        let pc = self.state.pinned_count;
        let was_pinned = index < pc;

        let mut tab = self.tabs.remove(index);
        let new_index = if was_pinned {
            self.state.pinned_count -= 1;
            self.state.pinned_count
        } else {
            self.state.pinned_count += 1;
            pc
        };
        tab.pinned = !was_pinned;
        self.tabs.insert(new_index, tab);

        if self.state.pinned_pending_close == Some(id) {
            self.state.pinned_pending_close = None;
        }
        if let Some(drag) = self.state.drag.as_mut()
            && drag.id == id
        {
            drag.pinned = !was_pinned;
        }

        self.dirty = true;
        true
    }

    /// Closes the specified tab.
    pub fn close(&mut self, id: TabId) {
        let Some(index) = self.position(id) else {
            return;
        };
        let was_pinned = index < self.state.pinned_count;
        self.tabs.remove(index);
        self.panes.remove(&id);
        if was_pinned {
            self.state.pinned_count -= 1;
        }

        if self.state.previous_selected == Some(id) {
            self.state.previous_selected = None;
        }
        if self.state.hover_id == Some(id) {
            self.state.hover_id = None;
        }
        if self.state.close_hover_id == Some(id) {
            self.state.close_hover_id = None;
        }
        if self.state.drag.as_ref().map(|d| d.id) == Some(id) {
            self.state.drag = None;
        }
        if self.state.pinned_pending_close == Some(id) {
            self.state.pinned_pending_close = None;
        }

        if self.is_selected(id) && !self.is_empty() {
            self.state.selected = self
                .state
                .previous_selected
                .filter(|pid| self.position(*pid).is_some())
                .or_else(|| self.tabs.get(index).map(|t| t.id))
                .or_else(|| self.tabs.get(index.saturating_sub(1)).map(|t| t.id))
                .unwrap_or(self.tabs[0].id);
            self.state.previous_selected = None;
        }

        self.dirty = true;
        self.clamp_scroll();
    }

    /// Closes all tabs except the specified one.
    pub fn close_others(&mut self, id: Option<TabId>) -> bool {
        let id = id.unwrap_or(self.state.selected);
        let pc = self.state.pinned_count;
        let original_len = self.tabs.len();
        let target_is_pinned = self.position(id).map(|i| i < pc).unwrap_or(false);

        let mut kept_pinned = 0usize;
        let drained: Vec<Tab> = mem::take(&mut self.tabs);
        let mut next = Vec::with_capacity(drained.len());
        for (i, tab) in drained.into_iter().enumerate() {
            let pinned = i < pc;
            let is_target = tab.id == id;
            let keep = is_target || (pinned && !target_is_pinned);
            if !keep {
                continue;
            }
            if pinned {
                kept_pinned += 1;
            }
            next.push(tab);
        }

        let dirty = next.len() != original_len;
        self.tabs = next;
        self.panes
            .retain(|id, _| self.tabs.iter().any(|t| t.id == *id));
        self.state.pinned_count = kept_pinned;

        if dirty {
            self.state.previous_selected = None;
            self.state.hover_id = None;
            self.state.close_hover_id = None;
            self.state.scroll_offset = 0.0;
            if self.position(self.state.selected).is_none()
                && let Some(first) = self.tabs.first()
            {
                self.state.selected = first.id;
            }
        }
        self.dirty |= dirty;
        dirty
    }

    /// Drops ordinary tabs except the currently selected one when the tab bar
    /// is hidden. Linux Machine tabs are retained because they are only ever
    /// closed by explicit user actions.
    pub fn drop_tabs(&mut self) -> bool {
        if self.is_empty() {
            return false;
        }
        let selected = self.state.selected;
        self.tabs.retain(|t| t.id == selected || t.is_linux);
        self.panes
            .retain(|id, _| self.tabs.iter().any(|tab| tab.id == *id));
        self.state.pinned_count = self.tabs.iter().filter(|t| t.pinned).count();
        self.state.previous_selected = None;
        self.state.hover_id = None;
        self.state.close_hover_id = None;
        self.state.pinned_pending_close = None;
        self.state.drag = None;
        self.state.scroll_offset = 0.0;
        self.dirty = true;
        true
    }

    /// Clears the bell indicator on the currently selected tab (called on key
    /// input). Returns `true` if a bell was active and cleared.
    pub fn clear_selected_bell(&mut self) -> bool {
        let selected = self.state.selected;
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == selected)
            && tab.has_bell
        {
            tab.has_bell = false;
            self.dirty = true;
            return true;
        }
        false
    }

    /// Sets the selected tab by ID.
    pub fn select(&mut self, id: TabId) -> bool {
        let Some(index) = self.position(id) else {
            return false;
        };
        if self.is_selected(id) {
            return false;
        }
        self.state.previous_selected = Some(self.state.selected);
        self.state.selected = id;
        self.tabs[index].has_bell = false;
        self.dirty = true;
        self.ensure_visible(index);
        true
    }

    /// Sets the selected tab by index.
    pub fn select_index(&mut self, index: usize) -> bool {
        self.tabs
            .get(index)
            .map(|t| t.id)
            .map(|id| self.select(id))
            .unwrap_or(false)
    }

    /// Sets the selected tab based on a relative position.
    pub fn select_position(&mut self, position: TabPosition) -> bool {
        if self.is_empty() {
            return false;
        }
        let n = self.tabs.len();
        let cur = self.position(self.state.selected).unwrap_or(0);
        match position {
            TabPosition::First => self.select_index(0),
            TabPosition::Last => self.select_index(n - 1),
            TabPosition::Next => self.select_index((cur + 1) % n),
            TabPosition::Previous => self.select_index((cur + n - 1) % n),
        }
    }

    /// Performs hit testing on the tab bar and its contents.
    pub fn hit_test(&self, x: f32, y: f32, show_toolbar: bool, _custom_buttons: bool) -> HitObject {
        use crate::gui::widgets::PANE_BORDER_HIT_AREA;

        if self.is_empty() {
            return if show_toolbar && self.in_zone(x, y) {
                HitObject::TabBarEmpty
            } else {
                HitObject::None
            };
        }

        if !show_toolbar || !self.in_zone(x, y) {
            return self
                .panes
                .get(&self.state.selected)
                .and_then(|pane| {
                    pane.find_border(x, y, PANE_BORDER_HIT_AREA)
                        .map(|(split_id, direction)| HitObject::PaneBorder(split_id, direction))
                        .or_else(|| pane.find(x, y).map(HitObject::Pane))
                })
                .unwrap_or(HitObject::None);
        }

        let pc = self.state.pinned_count;

        if self.is_vertical() {
            let local_y_raw = y - self.bounds.y;
            let pinned_ext = self.pinned_region_extent();
            let scroll_pinned = self.pinned_scrolls();

            let mut hit_index: Option<usize> = None;
            for index in 0..self.tabs.len() {
                let is_pinned = index < pc;
                if !is_pinned && !scroll_pinned && local_y_raw < pinned_ext {
                    continue;
                }
                let scroll = self.scroll_offset_for(index);
                let top = self.tab_start_local(index) - scroll;
                if local_y_raw >= top && local_y_raw < top + SIDEBAR_TAB_HEIGHT {
                    hit_index = Some(index);
                    break;
                }
            }
            let Some(index) = hit_index else {
                return HitObject::TabBarEmpty;
            };
            let id = self.tabs[index].id;
            let pinned = index < pc;
            let scroll = self.scroll_offset_for(index);
            let tab_top_screen = self.bounds.y + self.tab_start_local(index) - scroll;
            let cx = self.bounds.x + self.bounds.width
                - TAB_CLOSE_PADDING_RIGHT
                - TAB_CLOSE_BG_SIZE * 0.5;
            let cy = tab_top_screen + SIDEBAR_TAB_HEIGHT * 0.5;
            let half = TAB_CLOSE_BG_SIZE * 0.5;
            return if x >= cx - half && x <= cx + half && y >= cy - half && y <= cy + half {
                HitObject::TabCloseButton(id)
            } else {
                HitObject::Tab(id, pinned)
            };
        }

        let pinned_w = self.pinned_region_width();
        let local_x_raw = x - self.bounds.x;
        let scroll_pinned = self.pinned_scrolls();

        let index = if scroll_pinned {
            let scrolled = local_x_raw + self.state.scroll_offset;
            if scrolled < pinned_w {
                let i = (scrolled / TAB_PINNED_WIDTH) as usize;
                if i >= pc {
                    return HitObject::TabBarEmpty;
                }
                i
            } else {
                if self.tab_width <= 0.0 {
                    return HitObject::TabBarEmpty;
                }
                let off = scrolled - pinned_w;
                pc + (off / self.tab_width) as usize
            }
        } else if local_x_raw < pinned_w {
            let i = (local_x_raw / TAB_PINNED_WIDTH) as usize;
            if i >= pc {
                return HitObject::TabBarEmpty;
            }
            i
        } else {
            if self.tab_width <= 0.0 {
                return HitObject::TabBarEmpty;
            }
            let off = local_x_raw - pinned_w + self.state.scroll_offset;
            pc + (off / self.tab_width) as usize
        };

        if index >= self.tabs.len() {
            return HitObject::TabBarEmpty;
        }

        let id = self.tabs[index].id;
        let pinned = index < pc;
        if pinned {
            return HitObject::Tab(id, true);
        }

        let w = self.tab_width;
        let scroll = self.scroll_offset_for(index);
        let tab_left_screen = self.bounds.x + self.tab_left_local(index) - scroll;
        let cx = tab_left_screen + w - TAB_CLOSE_PADDING_RIGHT - TAB_CLOSE_BG_SIZE * 0.5;
        let cy = self.bounds.y + self.bounds.height * 0.5;
        let half = TAB_CLOSE_BG_SIZE * 0.5;

        if x >= cx - half && x <= cx + half && y >= cy - half && y <= cy + half {
            HitObject::TabCloseButton(id)
        } else {
            HitObject::Tab(id, false)
        }
    }

    /// Updates the hover state based on mouse coordinates.
    pub fn update_hover(&mut self, x: f32, y: f32) -> bool {
        let prev_hover = self.state.hover_id;
        let prev_close = self.state.close_hover_id;

        match self.hit_test(x, y, true, true) {
            HitObject::TabCloseButton(id) => {
                self.state.hover_id = Some(id);
                self.state.close_hover_id = Some(id);
            },
            HitObject::Tab(id, _) => {
                self.state.hover_id = Some(id);
                self.state.close_hover_id = None;
            },
            _ => {
                self.state.hover_id = None;
                self.state.close_hover_id = None;
            },
        };

        let changed = self.state.hover_id != prev_hover || self.state.close_hover_id != prev_close;
        self.dirty |= changed;
        changed
    }

    /// Returns true if a visual splitter should be drawn to the right of the tab.
    pub fn is_right_splitter_visible(&self, idx: usize) -> bool {
        if self.is_vertical() || idx >= self.tabs.len() {
            return false;
        }
        let this_id = self.tabs[idx].id;
        if idx + 1 >= self.tabs.len() {
            return !self.is_selected(this_id) && !self.is_hovered(this_id);
        }
        let next_id = self.tabs[idx + 1].id;
        !self.is_selected(this_id)
            && !self.is_selected(next_id)
            && !self.is_hovered(this_id)
            && !self.is_hovered(next_id)
    }

    /// Recalculates tab layout and width.
    pub fn relayout(&mut self, bounds: TabBarBounds) {
        self.bounds = bounds;
        self.dirty = true;

        if self.is_empty() {
            self.tab_width = 0.0;
            self.state.scroll_offset = 0.0;
            return;
        }

        if self.is_vertical() {
            self.tab_width = self.bounds.width;
            self.clamp_scroll();
            if let Some(index) = self.position(self.state.selected) {
                self.ensure_visible(index);
            }
            return;
        }

        let available_width = (self.bounds.width - self.pinned_region_width()).max(0.0);

        let n = self.unpinned_count();
        self.tab_width = if n == 0 {
            0.0
        } else {
            (available_width / n as f32)
                .clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
                .floor()
        };

        self.clamp_scroll();
        if let Some(index) = self.position(self.state.selected) {
            self.ensure_visible(index);
        }
    }

    /// Returns the total width required to draw all tabs (horizontal mode).
    pub fn content_width(&self) -> f32 {
        self.pinned_region_width() + self.unpinned_count() as f32 * self.tab_width
    }

    /// Returns the total primary-axis extent required to draw all tabs
    /// (width in top mode, height including category headers in left mode).
    pub fn content_extent(&self) -> f32 {
        if self.is_vertical() {
            self.pinned_region_extent()
                + self.other_header_height()
                + self.unpinned_count() as f32 * SIDEBAR_TAB_HEIGHT
        } else {
            self.content_width()
        }
    }

    /// Returns the viewport extent along the primary scroll axis.
    pub fn viewport_extent(&self) -> f32 {
        if self.is_vertical() {
            self.bounds.height
        } else {
            self.bounds.width
        }
    }

    /// Returns the maximum possible scroll offset.
    pub fn max_scroll(&self) -> f32 {
        (self.content_extent() - self.viewport_extent()).max(0.0)
    }

    /// Returns the logical X coordinate of a tab relative to the bar (top mode).
    pub fn tab_left_local(&self, index: usize) -> f32 {
        if index < self.state.pinned_count {
            index as f32 * TAB_PINNED_WIDTH
        } else {
            self.pinned_region_width() + (index - self.state.pinned_count) as f32 * self.tab_width
        }
    }

    /// Returns the primary-axis start coordinate of a tab relative to the bar
    /// (local X in top mode, local Y in left mode).
    pub fn tab_start_local(&self, index: usize) -> f32 {
        if self.is_vertical() {
            if index < self.state.pinned_count {
                self.pinned_header_height() + index as f32 * SIDEBAR_TAB_HEIGHT
            } else {
                self.pinned_region_extent()
                    + self.other_header_height()
                    + (index - self.state.pinned_count) as f32 * SIDEBAR_TAB_HEIGHT
            }
        } else {
            self.tab_left_local(index)
        }
    }

    /// Returns the logical width of a tab at the specified index (top mode).
    pub fn tab_width_at(&self, index: usize) -> f32 {
        if self.is_vertical() {
            self.bounds.width
        } else if index < self.state.pinned_count {
            TAB_PINNED_WIDTH
        } else {
            self.tab_width
        }
    }

    /// Returns the primary-axis size of a tab (width in top mode, height in left mode).
    pub fn tab_extent_at(&self, index: usize) -> f32 {
        if self.is_vertical() {
            SIDEBAR_TAB_HEIGHT
        } else {
            self.tab_width_at(index)
        }
    }

    /// Returns true if the tab bar has more content than can fit in its bounds.
    pub fn has_overflow(&self) -> bool {
        self.max_scroll() > 0.0
    }

    /// Scrolls the tab bar by the specified amount.
    pub fn scroll_by(&mut self, dx: f32) -> bool {
        let prev = self.state.scroll_offset;
        let next = (prev + dx).clamp(0.0, self.max_scroll());
        if (next - prev).abs() <= f32::EPSILON {
            return false;
        }
        self.state.scroll_offset = next;
        self.dirty = true;
        true
    }

    /// Directly sets the scroll offset.
    pub fn set_scroll_offset(&mut self, offset: f32) -> bool {
        let prev = self.state.scroll_offset;
        let next = offset.clamp(0.0, self.max_scroll());
        if (next - prev).abs() <= f32::EPSILON {
            return false;
        }

        self.state.scroll_offset = next;
        self.dirty = true;
        true
    }

    /// Ensures the tab at the specified index is visible.
    pub fn ensure_visible(&mut self, index: usize) {
        let vp = self.viewport_extent();
        if vp <= 0.0 || index >= self.tabs.len() {
            return;
        }

        if index < self.state.pinned_count && !self.pinned_scrolls() {
            return;
        }

        let ext = self.tab_extent_at(index);
        if ext <= 0.0 {
            return;
        }

        let viewport_start_local = if index < self.state.pinned_count || self.pinned_scrolls() {
            0.0
        } else {
            self.pinned_region_extent()
        };
        let viewport_size = vp - viewport_start_local;

        let start = self.tab_start_local(index);
        let end = start + ext;
        let viewport_start = viewport_start_local + self.state.scroll_offset;
        let viewport_end = viewport_start + viewport_size;
        let fade = if self.is_vertical() {
            16.0
        } else {
            TAB_FADE_WIDTH
        };

        if start < viewport_start {
            self.state.scroll_offset = (start - viewport_start_local - fade).max(0.0);
            self.dirty = true;
        } else if end > viewport_end {
            self.state.scroll_offset = end - viewport_start_local - viewport_size + fade;
            self.dirty = true;
        }

        self.clamp_scroll();
    }

    fn in_zone(&self, x: f32, y: f32) -> bool {
        x >= self.bounds.x
            && x <= self.bounds.x + self.bounds.width
            && y >= self.bounds.y
            && y <= self.bounds.y + self.bounds.height
    }

    fn clamp_scroll(&mut self) {
        let max = self.max_scroll();
        if self.state.scroll_offset > max {
            self.state.scroll_offset = max;
            self.dirty = true;
        } else if self.state.scroll_offset < 0.0 {
            self.state.scroll_offset = 0.0;
            self.dirty = true;
        }
    }
}

impl Default for TabBar {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod empty_area_tests {
    use super::*;

    fn single_tab_bar(position: TabBarPosition) -> TabBar {
        let mut bar = TabBar::new();
        bar.position = position;
        bar.tab_width = 100.0;
        bar.bounds = match position {
            TabBarPosition::Left | TabBarPosition::Right => TabBarBounds {
                x: 0.0,
                y: 30.0,
                width: 200.0,
                height: 300.0,
            },
            TabBarPosition::Top | TabBarPosition::Bottom => TabBarBounds {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: TAB_HEIGHT,
            },
        };
        bar.tabs.push(Tab {
            id: 1,
            title: "one".to_owned(),
            pinned: false,
            custom_title: false,
            last_shell_title_key: (0, 0),
            last_panes_title_gen_sum: 0,
            last_bell_gen_sum: 0,
            has_bell: false,
            is_settings: false,
            is_linux: false,
            history_loading: None,
            visual_offset_x: 0.0,
        });
        bar.state.selected = 1;
        bar
    }

    #[test]
    fn empty_tab_bar_space_reports_tab_bar_empty() {
        let top = single_tab_bar(TabBarPosition::Top);
        assert!(matches!(
            top.hit_test(250.0, 10.0, true, false),
            HitObject::TabBarEmpty
        ));
        assert!(matches!(
            top.hit_test(50.0, 10.0, true, false),
            HitObject::Tab(1, false)
        ));

        let left = single_tab_bar(TabBarPosition::Left);
        assert!(matches!(
            left.hit_test(50.0, 200.0, true, false),
            HitObject::TabBarEmpty
        ));
        assert!(matches!(
            left.hit_test(50.0, 45.0, true, false),
            HitObject::Tab(1, false)
        ));
    }

    #[test]
    fn linux_tab_default_title_is_linux_machine() {
        let mut bar = single_tab_bar(TabBarPosition::Top);
        assert_eq!(bar.tabs[0].default_title(), env!("CARGO_PKG_NAME"));
        bar.tabs[0].is_linux = true;
        assert_eq!(bar.tabs[0].default_title(), "Linux Machine");
    }
}
