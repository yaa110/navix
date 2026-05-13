use crate::gui::{
    uniforms::{BUTTON_MARGIN, BUTTON_RADIUS, BUTTON_SPACING, TOOLBAR_HEIGHT},
    widgets::Pane,
};

pub const TAB_FONT_SIZE: f32 = 12.0;
pub const TAB_HEIGHT_INSET: f32 = 8.0;
pub const TAB_HEIGHT: f32 = TOOLBAR_HEIGHT - TAB_HEIGHT_INSET;
pub const TAB_TITLE_CAP_HEIGHT: f32 = TAB_FONT_SIZE * 0.73;
pub const TAB_MAX_WIDTH: f32 = 200.0 + TAB_PADDING_LEFT + TAB_PADDING_RIGHT;
pub const TAB_MIN_WIDTH: f32 = 60.0 + TAB_PADDING_LEFT + TAB_PADDING_RIGHT;
pub const TAB_PADDING_LEFT: f32 = 20.0;
pub const TAB_PADDING_RIGHT: f32 = 8.0;
pub const TABS_LEFT_INSET_HIDE_BUTTONS: f32 = BUTTON_MARGIN;
pub const TABS_LEFT_INSET_SHOW_BUTTONS: f32 =
    BUTTON_MARGIN + 2.0 * BUTTON_RADIUS + 2.0 * BUTTON_SPACING + TABS_LEFT_INSET_HIDE_BUTTONS;

pub type TabId = u64;

#[derive(Debug, Clone)]
pub struct TabBar {
    pub bounds: TabBarBounds,
    pub tabs: Vec<Tab>,
    pub layout: Vec<TabLayout>,
    pub selected: TabId,
    pub dirty: bool,
    next_id: TabId,
}

#[derive(Debug, Clone)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub panes: Vec<Pane>, // TODO use a correct data structure for managing panes
}

#[derive(Debug, Clone)]
pub struct TabLayout {
    pub id: TabId,
    pub x: f32,
    pub width: f32,
}

#[derive(Debug, Clone, Default)]
pub struct TabBarBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl TabBar {
    pub fn new() -> Self {
        Self {
            bounds: TabBarBounds::default(),
            tabs: Vec::new(),
            layout: Vec::new(),
            selected: 0,
            dirty: true,
            next_id: 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn is_selected(&self, id: TabId) -> bool {
        self.selected == id
    }

    pub fn create<S>(&mut self, title: S) -> TabId
    where
        S: Into<String>,
    {
        let id = self.next_id;
        self.next_id += 1;
        self.selected = id;
        self.dirty = true;

        self.tabs.push(Tab {
            id,
            title: title.into(),
            panes: Vec::new(), // TODO first pane must be added by default.
        });

        id
    }

    pub fn relayout(&mut self, bounds: TabBarBounds) {
        self.bounds = bounds;
        self.layout.clear();
        self.dirty = true;

        if self.is_empty() {
            return;
        }

        let tab_width = (self.bounds.width / self.tabs.len() as f32)
            .clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
            .floor();
        self.layout.extend(self.tabs.iter().scan(0.0, |offset, t| {
            let x = *offset;
            *offset += tab_width;
            Some(TabLayout {
                id: t.id,
                width: tab_width,
                x,
            })
        }));
    }
}
