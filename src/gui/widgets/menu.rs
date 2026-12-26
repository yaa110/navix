use crate::gui::{
    Context,
    handlers::{Action, HitObject},
    uniforms::MenuUniform,
    widgets::TabId,
};

pub const MENU_WIDTH: f32 = 200.0;
pub const MENU_PADDING: f32 = 8.0;
pub const MENU_ITEM_HEIGHT: f32 = 24.0;
pub const MENU_SHORTCUT_HEIGHT: f32 = 34.0;
pub const MENU_SECTION_HEADER_HEIGHT: f32 = 30.0;
pub const MENU_SHORTCUTS_SEARCH_HEIGHT: f32 = 48.0;
pub const MENU_SHORTCUTS_FOOTER_HEIGHT: f32 = 36.0;
pub const MENU_SHORTCUTS_BODY_PADDING: f32 = 6.0;
pub const MENU_HEADER_HEIGHT: f32 = 20.0;
pub const MENU_GUTTER_WIDTH: f32 = 24.0;
pub const MENU_TEXT_PADDING_X: f32 = 16.0;
pub const MENU_SPLITTER_HEIGHT: f32 = 9.0;
pub const MENU_SPLITTER_LINE_THICKNESS: f32 = 1.0;
pub const MENU_FONT_SIZE: f32 = 13.0;
pub const MENU_ICON_SIZE: f32 = 14.0;
pub const MENU_LABEL_CAP_HEIGHT: f32 = MENU_FONT_SIZE * 0.73;

/// Label of the toast bar's default trailing action button.
pub const TOAST_ACTION_LABEL: &str = "Open";
/// Label of the toast bar's restart action button.
pub const TOAST_RESTART_LABEL: &str = "Restart";

/// Identifies the type of menu for caching purposes.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum MenuCacheKey {
    ContextMenu,
    FloatingPane,
    OverflowMenu,
    PinnedTabMenu,
    TabMenu,
    Shortcuts,
    /// Floating per-pane search input bar.
    Search,
    /// Single-line auto-hiding toast bar (screenshots, ...).
    Toast,
    None,
}

/// Logical state and layout manager for UI menus.
#[derive(Debug, Clone)]
pub struct Menu {
    pub items: Vec<MenuItem>,
    pub cache_key: MenuCacheKey,
    height: f32,
    pub visible_height: f32,
    pub width: f32,
    pub scroll: f32,
    pub is_visible: bool,
    pub x: f32,
    pub y: f32,
    /// Incremented whenever `items` is replaced; invalidates text caches.
    pub generation: u64,
    /// Blinking caret visibility for `MenuItem::SearchInput`.
    pub cursor_visible: bool,
    /// Label rendered inside the toast's trailing action pill button.
    pub toast_action_label: &'static str,
    hover_bounds: Option<[f32; 4]>,
    pub uniform: MenuUniform,
}

/// Enumerates possible menu items.
#[derive(Debug, Clone)]
pub enum MenuItem {
    /// Triggers an application action.
    Action {
        action: Action,
        label: &'static str,
        icon: &'static str,
    },
    /// A read-only section header (used by toasts and compact headers).
    Header { text: String },
    /// A styled category section header inside the shortcuts modal.
    SectionHeader { text: String },
    /// A single-line text input bar (used by the Find bar and Shortcuts modal).
    SearchInput {
        query: String,
        cursor: usize,
        selection: Option<(usize, usize)>,
        placeholder: String,
        badge: String,
        /// Optional case-sensitivity toggle button (`Some(active)` for Find bar).
        case_sensitive: Option<bool>,
    },
    /// An executable row in the keyboard shortcuts / command palette modal.
    Shortcut {
        action: Action,
        label: String,
        keys: String,
        selected: bool,
    },
    /// Pinned footer bar for the keyboard shortcuts modal.
    ShortcutsFooter { mode: String },
    /// Visual separator.
    Splitter,
}

impl Menu {
    /// Creates a new menu widget.
    pub fn new(is_dark: bool) -> Self {
        Self {
            items: Vec::new(),
            cache_key: MenuCacheKey::None,
            height: 0.0,
            visible_height: 0.0,
            width: MENU_WIDTH,
            scroll: 0.0,
            is_visible: false,
            x: 0.0,
            y: 0.0,
            generation: 0,
            cursor_visible: true,
            toast_action_label: TOAST_ACTION_LABEL,
            hover_bounds: None,
            uniform: MenuUniform::new(is_dark),
        }
    }

    /// Sets the current menu items and recomputes the menu height.
    pub fn set_items(&mut self, cache_key: MenuCacheKey, items: Vec<MenuItem>) -> &mut Self {
        self.cache_key = cache_key;
        self.height = if cache_key == MenuCacheKey::Shortcuts {
            items
                .iter()
                .fold(MENU_SHORTCUTS_BODY_PADDING * 2.0, |acc, item| {
                    acc + item.height_for(cache_key)
                })
        } else {
            items.iter().fold(MENU_PADDING * 2.0, |acc, item| {
                acc + item.height_for(cache_key)
            })
        };
        self.items = items;
        self.width = MENU_WIDTH;
        self.scroll = 0.0;
        self.uniform.button_bounds = [0.0; 4];
        self.uniform.button_rgba = [0.0; 4];
        self.generation = self.generation.wrapping_add(1);
        self
    }

    /// Logical height of the pinned top header region (non-zero for Shortcuts modal).
    pub fn pinned_top_height(&self) -> f32 {
        if self.cache_key == MenuCacheKey::Shortcuts
            && matches!(self.items.first(), Some(MenuItem::SearchInput { .. }))
        {
            MENU_SHORTCUTS_SEARCH_HEIGHT
        } else {
            0.0
        }
    }

    /// Logical height of the pinned bottom footer region (non-zero for Shortcuts modal).
    pub fn pinned_bottom_height(&self) -> f32 {
        if self.cache_key == MenuCacheKey::Shortcuts
            && matches!(self.items.last(), Some(MenuItem::ShortcutsFooter { .. }))
        {
            MENU_SHORTCUTS_FOOTER_HEIGHT
        } else {
            0.0
        }
    }

    /// Sets a custom width (used by the shortcuts table).
    pub fn set_width(&mut self, width: f32) -> &mut Self {
        self.width = width.max(MENU_WIDTH);
        self
    }

    /// Returns the total logical height of the menu.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Maximum scroll offset for the current menu.
    pub fn max_scroll(&self) -> f32 {
        (self.height - self.visible_height).max(0.0)
    }

    /// Scrolls the menu by `delta` logical pixels. Returns true if it moved.
    pub fn scroll_by(&mut self, delta: f32) -> bool {
        let old = self.scroll;
        self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll());
        let moved = (self.scroll - old).abs() > f32::EPSILON;
        if moved {
            self.hover_bounds = None;
            self.uniform.hover_bounds = [0.0; 4];
        }
        moved
    }

    /// Displays the menu at the specified coordinates, clamping to screen bounds.
    pub fn show(&mut self, ctx: &Context, mut x: f32, mut y: f32) {
        let w = ctx.screen.logical_width();
        let h = ctx.screen.logical_height();

        let max_height = if self.cache_key == MenuCacheKey::Shortcuts {
            (h * 0.74)
                .clamp(240.0, 620.0)
                .min((h - 32.0).max(MENU_ITEM_HEIGHT))
        } else {
            (h - 2.0 * MENU_PADDING).max(MENU_ITEM_HEIGHT)
        };
        self.visible_height = self.height.min(max_height);
        self.scroll = self.scroll.min(self.max_scroll());

        if x + self.width > w {
            x = (x - self.width).max(0.0);
        }
        if y + self.visible_height > h {
            y = (h - self.visible_height - MENU_PADDING).max(0.0);
        }

        self.x = x;
        self.y = y;
        self.is_visible = true;
        self.uniform.is_visible = 1.0;
        self.uniform.bounds = [x, y, self.width, self.visible_height];
        self.uniform.hover_bounds = [0.0; 4];

        if !ctx.window.has_focus() {
            ctx.window.focus_window();
        }
    }

    /// Hides the menu.
    pub fn hide(&mut self) {
        self.is_visible = false;
        self.uniform.is_visible = 0.0;
        self.scroll = 0.0;
    }

    /// Updates the hover state based on mouse coordinates.
    pub fn update_hover(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) -> bool {
        let old = self.hover_bounds;
        self.hover_bounds = self
            .find_hit_item(logical_mouse_x, logical_mouse_y)
            .and_then(|(item, (top, bottom))| match item {
                MenuItem::Action { .. } => Some([
                    self.x + MENU_PADDING,
                    top,
                    self.width - MENU_PADDING * 2.0,
                    bottom - top,
                ]),
                MenuItem::SearchInput {
                    case_sensitive: Some(_),
                    ..
                } => {
                    let rect = self.search_case_toggle_rect(top, bottom);
                    let [bx, by, bw, bh] = rect;
                    (logical_mouse_x >= bx
                        && logical_mouse_x <= bx + bw
                        && logical_mouse_y >= by
                        && logical_mouse_y <= by + bh)
                        .then_some(rect)
                },
                MenuItem::Shortcut { .. } => Some([
                    self.x + 8.0,
                    top + 1.0,
                    self.width - 16.0,
                    (bottom - top - 2.0).max(1.0),
                ]),
                MenuItem::Header { .. }
                | MenuItem::SectionHeader { .. }
                | MenuItem::SearchInput { .. }
                | MenuItem::ShortcutsFooter { .. }
                | MenuItem::Splitter => None,
            });
        self.uniform.hover_bounds = self.hover_bounds.unwrap_or_default();
        self.hover_bounds != old
    }

    /// Performs hit testing on menu items.
    pub fn hit_test(&self, logical_mouse_x: f32, logical_mouse_y: f32) -> HitObject {
        if !self.is_visible {
            return HitObject::None;
        }

        // Toasts are clickable: hits on the trailing action pill return
        // `ToastAction`; hits elsewhere on the bar return `Toast`.
        if self.cache_key == MenuCacheKey::Toast && self.in_zone(logical_mouse_x, logical_mouse_y) {
            let [bx, by, bw, bh] = self.uniform.button_bounds;
            if self.uniform.button_rgba[3] > 0.0
                && logical_mouse_x >= bx
                && logical_mouse_x <= bx + bw
                && logical_mouse_y >= by
                && logical_mouse_y <= by + bh
            {
                return HitObject::ToastAction;
            }
            return HitObject::Toast;
        }

        self.find_hit_item(logical_mouse_x, logical_mouse_y)
            .map(|(item, (top, bottom))| match item {
                MenuItem::Action { action, .. } | MenuItem::Shortcut { action, .. } => {
                    HitObject::MenuAction(*action)
                },
                MenuItem::SearchInput {
                    case_sensitive: Some(_),
                    ..
                } => {
                    let [bx, by, bw, bh] = self.search_case_toggle_rect(top, bottom);
                    if logical_mouse_x >= bx
                        && logical_mouse_x <= bx + bw
                        && logical_mouse_y >= by
                        && logical_mouse_y <= by + bh
                    {
                        HitObject::SearchToggleCase
                    } else {
                        HitObject::MenuSplitter
                    }
                },
                MenuItem::Header { .. }
                | MenuItem::SectionHeader { .. }
                | MenuItem::SearchInput { .. }
                | MenuItem::ShortcutsFooter { .. } => HitObject::MenuSplitter,
                MenuItem::Splitter => HitObject::MenuSplitter,
            })
            .unwrap_or(HitObject::MenuOutside)
    }

    /// Logical `[x, y, w, h]` rectangle for the `Aa` case-sensitivity toggle
    /// button inside a `MenuItem::SearchInput` row.
    pub fn search_case_toggle_rect(&self, item_top: f32, item_bottom: f32) -> [f32; 4] {
        const BTN_W: f32 = 28.0;
        const BTN_H: f32 = 24.0;
        let x = self.x + self.width - MENU_PADDING - 4.0 - BTN_W;
        let y = item_top + ((item_bottom - item_top) - BTN_H) * 0.5;
        [x, y, BTN_W, BTN_H]
    }

    fn find_hit_item(&self, mouse_x: f32, mouse_y: f32) -> Option<(&MenuItem, (f32, f32))> {
        if !self.in_zone(mouse_x, mouse_y) {
            return None;
        }

        if self.cache_key == MenuCacheKey::Shortcuts {
            let top_h = self.pinned_top_height();
            let bottom_h = self.pinned_bottom_height();
            if top_h > 0.0
                && mouse_y >= self.y
                && mouse_y <= self.y + top_h
                && let Some(first) = self.items.first()
            {
                return Some((first, (self.y, self.y + top_h)));
            }
            if bottom_h > 0.0
                && mouse_y >= self.y + self.visible_height - bottom_h
                && mouse_y <= self.y + self.visible_height
                && let Some(last) = self.items.last()
            {
                return Some((
                    last,
                    (
                        self.y + self.visible_height - bottom_h,
                        self.y + self.visible_height,
                    ),
                ));
            }

            let scroll_top = self.y + top_h;
            let scroll_bottom = self.y + self.visible_height - bottom_h;
            let start_idx = usize::from(top_h > 0.0);
            let end_idx = self.items.len().saturating_sub(usize::from(bottom_h > 0.0));
            return self.items[start_idx..end_idx]
                .iter()
                .scan(
                    scroll_top + MENU_SHORTCUTS_BODY_PADDING - self.scroll,
                    |offset, item| {
                        let item_h = item.height_for(self.cache_key);
                        let bounds = (*offset, *offset + item_h);
                        *offset += item_h;
                        Some((item, bounds))
                    },
                )
                .find(|(_, (top, bottom))| {
                    mouse_y >= *top
                        && mouse_y <= *bottom
                        && *top >= scroll_top
                        && *bottom <= scroll_bottom
                });
        }

        self.items
            .iter()
            .scan(self.y + MENU_PADDING - self.scroll, |offset, item| {
                let item_h = item.height_for(self.cache_key);
                let bounds = (*offset, *offset + item_h);
                *offset += item_h;
                Some((item, bounds))
            })
            .find(|(_, (top, bottom))| {
                mouse_y >= *top
                    && mouse_y <= *bottom
                    && *top >= self.y
                    && *bottom <= self.y + self.visible_height
            })
    }

    fn in_zone(&self, px: f32, py: f32) -> bool {
        if !self.is_visible {
            return false;
        }

        px >= self.x
            && px <= self.x + self.width
            && py >= self.y
            && py <= self.y + self.visible_height
    }
}

impl Menu {
    /// Returns true when the point is inside the visible menu rectangle.
    pub fn contains(&self, px: f32, py: f32) -> bool {
        self.in_zone(px, py)
    }
}

impl MenuItem {
    /// Returns the logical height of the menu item for a given menu type.
    pub fn height_for(&self, cache_key: MenuCacheKey) -> f32 {
        match self {
            MenuItem::Action { .. } => MENU_ITEM_HEIGHT,
            MenuItem::Shortcut { .. } => MENU_SHORTCUT_HEIGHT,
            MenuItem::Header { .. } => MENU_HEADER_HEIGHT,
            MenuItem::SectionHeader { .. } => MENU_SECTION_HEADER_HEIGHT,
            MenuItem::SearchInput { .. } => {
                if cache_key == MenuCacheKey::Shortcuts {
                    MENU_SHORTCUTS_SEARCH_HEIGHT
                } else {
                    38.0
                }
            },
            MenuItem::ShortcutsFooter { .. } => MENU_SHORTCUTS_FOOTER_HEIGHT,
            MenuItem::Splitter => MENU_SPLITTER_HEIGHT,
        }
    }

    /// Returns the logical height of the menu item.
    pub fn height(&self) -> f32 {
        self.height_for(MenuCacheKey::None)
    }

    /// Generates context menu items for a tab.
    pub fn tab_items(id: TabId, pinned: bool) -> Vec<Self> {
        vec![
            MenuItem::Action {
                action: Action::TabNew(Some(id)),
                label: "New Tab",
                icon: "\u{e334}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::TabPin(Some(id)),
                label: if pinned { "Unpin" } else { "Pin" },
                icon: if pinned { "\u{e2b6}" } else { "\u{e259}" },
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::TabClose(Some(id)),
                label: "Close",
                icon: "\u{e33e}",
            },
            MenuItem::Action {
                action: Action::TabCloseOthers(Some(id)),
                label: "Close Other Tabs",
                icon: "\u{e5e5}",
            },
        ]
    }

    /// Generates items for the toolbar overflow menu.
    pub fn overflow_items() -> Vec<Self> {
        vec![
            MenuItem::Action {
                action: Action::WindowFullscreen,
                label: "Toggle Fullscreen",
                icon: "\u{e534}",
            },
            MenuItem::Action {
                action: Action::CaptureScreenshot,
                label: "Capture Screen",
                icon: "\u{e064}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::ConfigReload,
                label: "Reload Config",
                icon: "\u{e144}",
            },
            MenuItem::Action {
                action: Action::SettingsOpen,
                label: "Settings",
                icon: "\u{e245}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::KeyboardShortcuts,
                label: "Keyboard Shortcuts",
                icon: "\u{e284}",
            },
            MenuItem::Action {
                action: Action::About,
                label: "GitHub Repository",
                icon: "\u{e0e2}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::Quit,
                label: "Quit",
                icon: "\u{e175}",
            },
        ]
    }

    /// Generates context menu items for the main viewport.
    pub fn context_items(logical_x: f32, logical_y: f32) -> Vec<Self> {
        vec![
            MenuItem::Action {
                action: Action::Copy,
                label: "Copy",
                icon: "\u{e225}",
            },
            MenuItem::Action {
                action: Action::Paste,
                label: "Paste",
                icon: "\u{e3e8}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::PaneSplitHorizontal(Some((
                    logical_x.round() as _,
                    logical_y.round() as _,
                ))),
                label: "Split Horizontally",
                icon: "\u{e3b7}",
            },
            MenuItem::Action {
                action: Action::PaneSplitVertical(Some((
                    logical_x.round() as _,
                    logical_y.round() as _,
                ))),
                label: "Split Vertically",
                icon: "\u{e3b6}",
            },
            MenuItem::Action {
                action: Action::PaneStackAdd(Some((
                    logical_x.round() as _,
                    logical_y.round() as _,
                ))),
                label: "New Stack Pane",
                icon: "\u{e529}",
            },
            MenuItem::Action {
                action: Action::PaneResizeEqualize,
                label: "Equalize Panes",
                icon: "\u{e662}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::PaneZoom(Some((logical_x.round() as _, logical_y.round() as _))),
                label: "Zoom Pane",
                icon: "\u{e29e}",
            },
            MenuItem::Action {
                action: Action::PaneOpenFloating,
                label: "Floating Pane",
                icon: "\u{e60e}",
            },
            MenuItem::Action {
                action: Action::PaneBroadcast,
                label: "Broadcast Panes",
                icon: "\u{e142}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::PaneClose(Some((logical_x.round() as _, logical_y.round() as _))),
                label: "Close Pane",
                icon: "\u{e175}",
            },
            MenuItem::Action {
                action: Action::PaneCloseOthers(Some((
                    logical_x.round() as _,
                    logical_y.round() as _,
                ))),
                label: "Close Other Panes",
                icon: "\u{e3ff}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::Reset,
                label: "Reset Terminal",
                icon: "\u{e148}",
            },
        ]
    }

    /// Generates context menu items for the floating pane.
    pub fn floating_pane_items() -> Vec<Self> {
        vec![
            MenuItem::Action {
                action: Action::Copy,
                label: "Copy",
                icon: "\u{e225}",
            },
            MenuItem::Action {
                action: Action::Paste,
                label: "Paste",
                icon: "\u{e3e8}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::PaneOpenFloating,
                label: "Close Floating Pane",
                icon: "\u{e175}",
            },
        ]
    }
}
