use crate::gui::{
    Context,
    handlers::{Action, HitObject},
    uniforms::MenuUniform,
    widgets::TabId,
};

pub const MENU_WIDTH: f32 = 200.0;
pub const MENU_PADDING: f32 = 8.0;
pub const MENU_ITEM_HEIGHT: f32 = 24.0;
pub const MENU_GUTTER_WIDTH: f32 = 24.0;
pub const MENU_TEXT_PADDING_X: f32 = 16.0;
pub const MENU_SPLITTER_HEIGHT: f32 = 9.0;
pub const MENU_SPLITTER_LINE_THICKNESS: f32 = 1.0;
pub const MENU_FONT_SIZE: f32 = 13.0;
pub const MENU_ICON_SIZE: f32 = 14.0;
pub const MENU_LABEL_CAP_HEIGHT: f32 = MENU_FONT_SIZE * 0.73; // Inter cap-height ratio

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum MenuCacheKey {
    ContextMenu,
    FloatingPane,
    OverflowMenu,
    PinnedTabMenu,
    TabMenu,
    None,
}

#[derive(Debug, Clone)]
pub struct Menu {
    pub items: Vec<MenuItem>,
    pub cache_key: MenuCacheKey,
    height: f32,
    pub is_visible: bool,
    pub x: f32,
    pub y: f32,
    hover_bounds: Option<[f32; 4]>, // (x, y, w, h)
    pub uniform: MenuUniform,
}

#[derive(Debug, Clone)]
pub enum MenuItem {
    Action {
        action: Action,
        label: &'static str,
        // icons from Lucide font: https://unpkg.com/lucide-static@1.14.0/font/info.json
        icon: &'static str,
    },
    Splitter,
}

impl Menu {
    pub fn new(is_dark: bool) -> Self {
        Self {
            items: Vec::new(),
            cache_key: MenuCacheKey::None,
            height: 0.0,
            is_visible: false,
            x: 0.0,
            y: 0.0,
            hover_bounds: None,
            uniform: MenuUniform::new(is_dark),
        }
    }

    pub fn set_items(&mut self, cache_key: MenuCacheKey, items: Vec<MenuItem>) -> &mut Self {
        self.cache_key = cache_key;
        self.height = items
            .iter()
            .fold(MENU_PADDING * 2.0, |acc, item| acc + item.height());
        self.items = items;
        self
    }

    pub fn show(&mut self, ctx: &Context, mut x: f32, mut y: f32) {
        let w = ctx.screen.logical_width();
        let h = ctx.screen.logical_height();

        if x + MENU_WIDTH > w {
            x = (x - MENU_WIDTH).max(0.0);
        }
        if y + self.height > h {
            y = (h - self.height - MENU_PADDING).max(0.0);
        }

        self.x = x;
        self.y = y;
        self.is_visible = true;
        self.uniform.is_visible = 1.0;
        self.uniform.bounds = [x, y, MENU_WIDTH, self.height];
        self.uniform.hover_bounds = [0.0; 4];

        if !ctx.window.has_focus() {
            ctx.window.focus_window();
        }
    }

    pub fn hide(&mut self) {
        self.is_visible = false;
        self.uniform.is_visible = 0.0;
    }

    pub fn update_hover(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) -> bool {
        let old = self.hover_bounds;
        self.hover_bounds = self
            .find_hit_item(logical_mouse_x, logical_mouse_y)
            .and_then(|(item, (top, bottom))| match item {
                MenuItem::Action { .. } => Some([
                    self.x + MENU_PADDING,
                    top,
                    MENU_WIDTH - MENU_PADDING * 2.0,
                    bottom - top,
                ]),
                MenuItem::Splitter => None,
            });
        self.uniform.hover_bounds = self.hover_bounds.unwrap_or_default();
        self.hover_bounds != old
    }

    pub fn hit_test(&self, logical_mouse_x: f32, logical_mouse_y: f32) -> HitObject {
        if !self.is_visible {
            return HitObject::None;
        }

        self.find_hit_item(logical_mouse_x, logical_mouse_y)
            .map(|(item, _)| match item {
                MenuItem::Action { action, .. } => HitObject::MenuAction(*action),
                MenuItem::Splitter => HitObject::MenuSplitter,
            })
            .unwrap_or(HitObject::MenuOutside)
    }

    fn find_hit_item(&self, mouse_x: f32, mouse_y: f32) -> Option<(&MenuItem, (f32, f32))> {
        if !self.in_zone(mouse_x, mouse_y) {
            return None;
        }

        self.items
            .iter()
            .scan(self.y + MENU_PADDING, |offset, item| {
                let item_h = item.height();
                let bounds = (*offset, *offset + item_h);
                *offset += item_h;
                Some((item, bounds))
            })
            .find(|(_, (top, bottom))| mouse_y >= *top && mouse_y <= *bottom)
    }

    fn in_zone(&self, px: f32, py: f32) -> bool {
        if !self.is_visible {
            return false;
        }

        px >= self.x && px <= self.x + MENU_WIDTH && py >= self.y && py <= self.y + self.height
    }
}

impl MenuItem {
    pub fn height(&self) -> f32 {
        match self {
            MenuItem::Action { .. } => MENU_ITEM_HEIGHT,
            MenuItem::Splitter => MENU_SPLITTER_HEIGHT,
        }
    }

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
                label: concat!["About ", env!("CARGO_PKG_NAME")],
                icon: "\u{e0f9}",
            },
            MenuItem::Splitter,
            MenuItem::Action {
                action: Action::Quit,
                label: "Quit",
                icon: "\u{e175}",
            },
        ]
    }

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
