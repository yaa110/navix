use crate::{
    gui::{
        Context,
        handlers::{Action, HitObject, ShortcutTarget},
        uniforms::{
            MenuUniform, ToolbarUniform, context_menu_background_rgba, context_menu_border_rgba,
            foreground_rgba_with_opacity,
        },
        widgets::TabId,
    },
    manifest::{TabBarPosition, Theme},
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
pub const MENU_STEPPER_BUTTON_SIZE: f32 = 18.0;
pub const MENU_STEPPER_VALUE_WIDTH: f32 = 42.0;
pub const MENU_STEPPER_GAP: f32 = 4.0;
pub const MENU_STEPPER_RIGHT_PADDING: f32 = 10.0;

/// Close-confirmation dialog geometry (logical pixels).
pub const CLOSE_DIALOG_WIDTH: f32 = 260.0;
pub const CLOSE_DIALOG_HEIGHT: f32 = 152.0;
pub const CLOSE_DIALOG_BODY_LINE_HEIGHT: f32 = 18.0;
const CLOSE_DIALOG_SIDE_PADDING: f32 = 18.0;
const CLOSE_DIALOG_TITLE_BASELINE: f32 = 29.0;
const CLOSE_DIALOG_BODY_BASELINE: f32 = 50.0;
const CLOSE_DIALOG_CHECKBOX_ROW_TOP: f32 = 79.0;
const CLOSE_DIALOG_CHECKBOX_ROW_HEIGHT: f32 = 25.0;
const CLOSE_DIALOG_CHECKBOX_ROW_WIDTH: f32 = 146.0;
const CLOSE_DIALOG_CHECKBOX_SIZE: f32 = 14.0;
const CLOSE_DIALOG_CHECKBOX_GAP: f32 = 7.0;
const CLOSE_DIALOG_CHECKBOX_LABEL_WIDTH: f32 = 98.0;
const CLOSE_DIALOG_BUTTON_TOP: f32 = 112.0;
const CLOSE_DIALOG_BUTTON_HEIGHT: f32 = 28.0;
const CLOSE_DIALOG_BUTTON_GAP: f32 = 10.0;

/// Capture-choice dialog geometry (logical pixels).
pub const CAPTURE_DIALOG_WIDTH: f32 = 300.0;
pub const CAPTURE_DIALOG_HEIGHT: f32 = 64.0;
const CAPTURE_DIALOG_SIDE_PADDING: f32 = 18.0;
const CAPTURE_DIALOG_BUTTON_TOP: f32 = 18.0;
const CAPTURE_DIALOG_BUTTON_HEIGHT: f32 = 28.0;
const CAPTURE_DIALOG_BUTTON_GAP: f32 = 10.0;

/// Computed geometry for the close-confirmation dialog, shared by hit testing
/// and custom rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CloseConfirmLayout {
    pub title_baseline: f32,
    pub body_baseline: f32,
    pub checkbox_row: [f32; 4],
    pub checkbox_box: [f32; 4],
    pub checkbox_label_origin: [f32; 2],
    pub cancel: [f32; 4],
    pub confirm: [f32; 4],
}

/// Computed geometry for the capture-choice dialog, shared by hit testing and
/// custom rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CaptureDialogLayout {
    pub pane: [f32; 4],
    pub tab: [f32; 4],
}

/// Scale-factor stepper bounds and increment in the overflow menu.
pub const SCALE_FACTOR_MIN: f64 = 1.0;
pub const SCALE_FACTOR_MAX: f64 = 3.0;
pub const SCALE_FACTOR_STEP: f64 = 0.1;

/// Terminal font-size stepper bounds and increment in the overflow menu.
pub const FONT_SIZE_MIN: f32 = 6.0;
pub const FONT_SIZE_MAX: f32 = 72.0;
pub const FONT_SIZE_STEP: f32 = 1.0;

/// Editable numeric field shown as a `−  value  +` menu row.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum MenuStepperKind {
    ScaleFactor,
    FontSize,
}

/// Clamps a `delta` step of the scale factor to `[1.0, 3.0]`.
pub fn stepped_scale_factor(current: f64, delta: i8) -> f64 {
    let next = ((current + f64::from(delta) * SCALE_FACTOR_STEP) * 10.0).round() / 10.0;
    next.clamp(SCALE_FACTOR_MIN, SCALE_FACTOR_MAX)
}

/// Compact display label for a scale factor (e.g. `1.0x`, `1.25x`).
pub fn format_scale_factor(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if (value - rounded).abs() < 0.005 {
        format!("{rounded:.1}x")
    } else {
        format!("{value:.2}x")
    }
}

/// Clamps a `delta` step of the terminal font size to `[6.0, 72.0]`.
pub fn stepped_font_size(current: f32, delta: i8) -> f32 {
    (current + f32::from(delta) * FONT_SIZE_STEP).clamp(FONT_SIZE_MIN, FONT_SIZE_MAX)
}

/// Compact display label for the terminal font size (e.g. `15`, `15.5`).
pub fn format_font_size(value: f32) -> String {
    let rounded = value.round();
    if (value - rounded).abs() < 0.05 {
        format!("{rounded:.0}")
    } else {
        format!("{value:.1}")
    }
}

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
    TabBarMenu,
    Shortcuts,
    /// Read-only Helix mode shortcut reference dialog.
    HelixShortcuts,
    /// Busy-close confirmation dialog.
    CloseConfirm,
    /// Capture pane/tab choice dialog.
    CaptureDialog,
    /// Floating per-pane search input bar.
    Search,
    /// Single-line auto-hiding toast bar (screenshots, ...).
    Toast,
    None,
}

impl MenuCacheKey {
    /// Whether this menu is a modal dialog with button hit testing.
    pub fn is_dialog(self) -> bool {
        matches!(self, Self::CloseConfirm | Self::CaptureDialog)
    }

    /// Whether this menu is a custom context menu that mirrors native menus.
    pub fn is_context_menu(self) -> bool {
        matches!(
            self,
            Self::ContextMenu
                | Self::FloatingPane
                | Self::OverflowMenu
                | Self::PinnedTabMenu
                | Self::TabMenu
                | Self::TabBarMenu
        )
    }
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
    /// Background fill for menus, modals, search bars, and toasts.
    pub panel_background_rgba: [f32; 4],
    /// Background fill for custom context menus, matching native menus.
    pub context_background_rgba: [f32; 4],
    /// Border color for menus, modals, search bars, and toasts.
    pub panel_border_rgba: [f32; 4],
    /// Border color for custom context menus.
    pub context_border_rgba: [f32; 4],
    /// Theme error accent used by search no-match indicators.
    pub error_rgba: [f32; 4],
}

/// Button rendered inside a modal dialog menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogButton {
    Cancel,
    Confirm,
    CapturePane,
    CaptureTab,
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
    /// Title row of a modal dialog.
    DialogTitle { text: String },
    /// Supporting message text of a modal dialog.
    DialogMessage { text: String },
    /// A button belonging to a modal dialog.
    DialogButton {
        button: DialogButton,
        label: &'static str,
        icon: &'static str,
    },
    /// A clickable checkbox row inside a modal dialog.
    Checkbox { label: &'static str, checked: bool },
    /// Inline numeric stepper with `−` / `+` buttons and current value.
    Stepper {
        kind: MenuStepperKind,
        label: &'static str,
        value: String,
        can_dec: bool,
        can_inc: bool,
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
        target: ShortcutTarget,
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
    /// Creates a new menu widget for the default appearance theme.
    pub fn new(is_dark: bool) -> Self {
        let theme = if is_dark {
            Theme::default_dark()
        } else {
            Theme::default_light()
        };
        Self::new_with_theme(is_dark, &theme)
    }

    /// Creates a new menu widget with colors derived from an explicit theme.
    pub fn new_with_theme(is_dark: bool, theme: &Theme) -> Self {
        let mut menu = Self {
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
            uniform: MenuUniform::with_theme(is_dark, theme),
            panel_background_rgba: [0.0; 4],
            context_background_rgba: [0.0; 4],
            panel_border_rgba: [0.0; 4],
            context_border_rgba: [0.0; 4],
            error_rgba: [0.0; 4],
        };
        menu.set_theme(is_dark, theme);
        menu
    }

    /// Refreshes theme-derived menu colors.
    pub fn set_theme(&mut self, is_dark: bool, theme: &Theme) {
        self.panel_background_rgba = ToolbarUniform::color(is_dark, theme);
        self.context_background_rgba = context_menu_background_rgba(theme);
        self.panel_border_rgba = foreground_rgba_with_opacity(theme, 0.14);
        self.context_border_rgba = context_menu_border_rgba(theme);
        self.error_rgba = (&theme.palettes.normal.red).into();
        self.uniform.set_color(is_dark, theme);
        self.uniform
            .set_background_rgba(self.background_rgba_for(self.cache_key));
        self.uniform.border_rgba = self.border_rgba_for(self.cache_key);
    }

    /// Background fill used by the given menu kind.
    pub fn background_rgba_for(&self, cache_key: MenuCacheKey) -> [f32; 4] {
        if cache_key.is_context_menu() {
            self.context_background_rgba
        } else {
            self.panel_background_rgba
        }
    }

    /// Border color used by the given menu kind.
    pub fn border_rgba_for(&self, cache_key: MenuCacheKey) -> [f32; 4] {
        if cache_key.is_context_menu() {
            self.context_border_rgba
        } else {
            self.panel_border_rgba
        }
    }

    /// Sets the current menu items and recomputes the menu height.
    pub fn set_items(&mut self, cache_key: MenuCacheKey, items: Vec<MenuItem>) -> &mut Self {
        self.cache_key = cache_key;
        self.height = match cache_key {
            MenuCacheKey::CloseConfirm => CLOSE_DIALOG_HEIGHT,
            MenuCacheKey::CaptureDialog => CAPTURE_DIALOG_HEIGHT,
            MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts => items
                .iter()
                .fold(MENU_SHORTCUTS_BODY_PADDING * 2.0, |acc, item| {
                    acc + item.height_for(cache_key)
                }),
            _ => items.iter().fold(MENU_PADDING * 2.0, |acc, item| {
                acc + item.height_for(cache_key)
            }),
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

        let max_height = if matches!(
            self.cache_key,
            MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts
        ) {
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
        self.hover_bounds = None;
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

    /// Returns the currently hovered control rectangle, if any.
    pub fn hover_bounds(&self) -> Option<[f32; 4]> {
        self.hover_bounds
    }

    /// Computes the close-confirmation dialog layout when this menu is that dialog.
    pub(crate) fn close_confirm_layout(&self) -> Option<CloseConfirmLayout> {
        if self.cache_key != MenuCacheKey::CloseConfirm {
            return None;
        }
        let x = self.x;
        let y = self.y;
        let width = self.width;
        let checkbox_row = [
            x + (width - CLOSE_DIALOG_CHECKBOX_ROW_WIDTH) * 0.5,
            y + CLOSE_DIALOG_CHECKBOX_ROW_TOP,
            CLOSE_DIALOG_CHECKBOX_ROW_WIDTH,
            CLOSE_DIALOG_CHECKBOX_ROW_HEIGHT,
        ];
        let checkbox_content_width = CLOSE_DIALOG_CHECKBOX_SIZE
            + CLOSE_DIALOG_CHECKBOX_GAP
            + CLOSE_DIALOG_CHECKBOX_LABEL_WIDTH;
        let checkbox_box = [
            checkbox_row[0] + (CLOSE_DIALOG_CHECKBOX_ROW_WIDTH - checkbox_content_width) * 0.5,
            checkbox_row[1] + (CLOSE_DIALOG_CHECKBOX_ROW_HEIGHT - CLOSE_DIALOG_CHECKBOX_SIZE) * 0.5,
            CLOSE_DIALOG_CHECKBOX_SIZE,
            CLOSE_DIALOG_CHECKBOX_SIZE,
        ];
        let button_width =
            (width - CLOSE_DIALOG_SIDE_PADDING * 2.0 - CLOSE_DIALOG_BUTTON_GAP) * 0.5;
        let cancel_x = x + CLOSE_DIALOG_SIDE_PADDING;
        let confirm_x = cancel_x + button_width + CLOSE_DIALOG_BUTTON_GAP;
        let button_y = y + CLOSE_DIALOG_BUTTON_TOP;
        Some(CloseConfirmLayout {
            title_baseline: y + CLOSE_DIALOG_TITLE_BASELINE,
            body_baseline: y + CLOSE_DIALOG_BODY_BASELINE,
            checkbox_row,
            checkbox_box,
            checkbox_label_origin: [
                checkbox_box[0] + CLOSE_DIALOG_CHECKBOX_SIZE + CLOSE_DIALOG_CHECKBOX_GAP,
                checkbox_row[1] + (CLOSE_DIALOG_CHECKBOX_ROW_HEIGHT + MENU_LABEL_CAP_HEIGHT) * 0.5,
            ],
            cancel: [cancel_x, button_y, button_width, CLOSE_DIALOG_BUTTON_HEIGHT],
            confirm: [
                confirm_x,
                button_y,
                button_width,
                CLOSE_DIALOG_BUTTON_HEIGHT,
            ],
        })
    }

    /// Computes the geometry of the capture-choice dialog.
    pub(crate) fn capture_dialog_layout(&self) -> Option<CaptureDialogLayout> {
        if self.cache_key != MenuCacheKey::CaptureDialog {
            return None;
        }
        let x = self.x;
        let y = self.y;
        let width = self.width;
        let button_width =
            (width - CAPTURE_DIALOG_SIDE_PADDING * 2.0 - CAPTURE_DIALOG_BUTTON_GAP) * 0.5;
        let button_y = y + CAPTURE_DIALOG_BUTTON_TOP;
        let pane_x = x + CAPTURE_DIALOG_SIDE_PADDING;
        let tab_x = pane_x + button_width + CAPTURE_DIALOG_BUTTON_GAP;
        Some(CaptureDialogLayout {
            pane: [pane_x, button_y, button_width, CAPTURE_DIALOG_BUTTON_HEIGHT],
            tab: [tab_x, button_y, button_width, CAPTURE_DIALOG_BUTTON_HEIGHT],
        })
    }

    /// Updates the hover state based on mouse coordinates.
    pub fn update_hover(&mut self, logical_mouse_x: f32, logical_mouse_y: f32) -> bool {
        let old = self.hover_bounds;
        if self.cache_key == MenuCacheKey::CloseConfirm {
            self.hover_bounds = self.close_confirm_layout().and_then(|layout| {
                if point_in_rect(layout.cancel, logical_mouse_x, logical_mouse_y) {
                    Some(layout.cancel)
                } else if point_in_rect(layout.confirm, logical_mouse_x, logical_mouse_y) {
                    Some(layout.confirm)
                } else {
                    None
                }
            });
            self.uniform.hover_bounds = [0.0; 4];
            return self.hover_bounds != old;
        }
        if self.cache_key == MenuCacheKey::CaptureDialog {
            self.hover_bounds = self.capture_dialog_layout().and_then(|layout| {
                if point_in_rect(layout.pane, logical_mouse_x, logical_mouse_y) {
                    Some(layout.pane)
                } else if point_in_rect(layout.tab, logical_mouse_x, logical_mouse_y) {
                    Some(layout.tab)
                } else {
                    None
                }
            });
            self.uniform.hover_bounds = [0.0; 4];
            return self.hover_bounds != old;
        }
        self.hover_bounds = self
            .find_hit_item(logical_mouse_x, logical_mouse_y)
            .and_then(|(item, (top, bottom))| match item {
                MenuItem::Action { .. }
                | MenuItem::DialogButton { .. }
                | MenuItem::Checkbox { .. } => Some([
                    self.x + MENU_PADDING,
                    top,
                    self.width - MENU_PADDING * 2.0,
                    bottom - top,
                ]),
                MenuItem::Stepper {
                    can_dec, can_inc, ..
                } => {
                    let (dec, _, inc) = self.stepper_button_rects(top);
                    if *can_dec && point_in_rect(dec, logical_mouse_x, logical_mouse_y) {
                        Some(dec)
                    } else if *can_inc && point_in_rect(inc, logical_mouse_x, logical_mouse_y) {
                        Some(inc)
                    } else {
                        None
                    }
                },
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
                MenuItem::DialogTitle { .. }
                | MenuItem::DialogMessage { .. }
                | MenuItem::Header { .. }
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

        if self.cache_key == MenuCacheKey::CloseConfirm {
            if let Some(layout) = self.close_confirm_layout() {
                if point_in_rect(layout.checkbox_row, logical_mouse_x, logical_mouse_y) {
                    return HitObject::MenuCheckbox;
                }
                if point_in_rect(layout.cancel, logical_mouse_x, logical_mouse_y) {
                    return HitObject::MenuDialogButton(DialogButton::Cancel);
                }
                if point_in_rect(layout.confirm, logical_mouse_x, logical_mouse_y) {
                    return HitObject::MenuDialogButton(DialogButton::Confirm);
                }
            }
            return HitObject::MenuOutside;
        }
        if self.cache_key == MenuCacheKey::CaptureDialog {
            if let Some(layout) = self.capture_dialog_layout() {
                if point_in_rect(layout.pane, logical_mouse_x, logical_mouse_y) {
                    return HitObject::MenuDialogButton(DialogButton::CapturePane);
                }
                if point_in_rect(layout.tab, logical_mouse_x, logical_mouse_y) {
                    return HitObject::MenuDialogButton(DialogButton::CaptureTab);
                }
            }
            return HitObject::MenuOutside;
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
                MenuItem::Action { action, .. } => HitObject::MenuAction(*action),
                MenuItem::DialogButton { button, .. } => HitObject::MenuDialogButton(*button),
                MenuItem::Checkbox { .. } => HitObject::MenuCheckbox,
                MenuItem::Shortcut { target, .. } => HitObject::MenuShortcut(*target),
                MenuItem::Stepper {
                    kind,
                    can_dec,
                    can_inc,
                    ..
                } => {
                    let (dec, _, inc) = self.stepper_button_rects(top);
                    if *can_dec && point_in_rect(dec, logical_mouse_x, logical_mouse_y) {
                        HitObject::MenuStep(*kind, -1)
                    } else if *can_inc && point_in_rect(inc, logical_mouse_x, logical_mouse_y) {
                        HitObject::MenuStep(*kind, 1)
                    } else {
                        HitObject::MenuSplitter
                    }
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
                MenuItem::DialogTitle { .. }
                | MenuItem::DialogMessage { .. }
                | MenuItem::Header { .. }
                | MenuItem::SectionHeader { .. }
                | MenuItem::SearchInput { .. }
                | MenuItem::ShortcutsFooter { .. } => HitObject::MenuSplitter,
                MenuItem::Splitter => HitObject::MenuSplitter,
            })
            .unwrap_or(HitObject::MenuOutside)
    }

    /// Logical `[x, y, w, h]` rectangles for a stepper's `−`, value, and `+`
    /// controls. Shared by text rendering and hit testing.
    pub fn stepper_button_rects(&self, item_top: f32) -> ([f32; 4], [f32; 4], [f32; 4]) {
        let size = MENU_STEPPER_BUTTON_SIZE;
        let right = self.x + self.width - MENU_STEPPER_RIGHT_PADDING;
        let plus_x = right - size;
        let value_x = plus_x - MENU_STEPPER_GAP - MENU_STEPPER_VALUE_WIDTH;
        let minus_x = value_x - MENU_STEPPER_GAP - size;
        let y = item_top + (MENU_ITEM_HEIGHT - size) * 0.5;
        (
            [minus_x, y, size, size],
            [value_x, y, MENU_STEPPER_VALUE_WIDTH, size],
            [plus_x, y, size, size],
        )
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

        if matches!(
            self.cache_key,
            MenuCacheKey::Shortcuts | MenuCacheKey::HelixShortcuts
        ) {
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
            MenuItem::Action { .. }
            | MenuItem::DialogButton { .. }
            | MenuItem::Checkbox { .. }
            | MenuItem::Stepper { .. } => MENU_ITEM_HEIGHT,
            MenuItem::Shortcut { .. } => MENU_SHORTCUT_HEIGHT,
            MenuItem::DialogTitle { .. }
            | MenuItem::DialogMessage { .. }
            | MenuItem::Header { .. } => MENU_HEADER_HEIGHT,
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

    /// Generates context menu items for empty tab bar space.
    pub fn tab_bar_context_items(current_position: TabBarPosition) -> Vec<Self> {
        let mut items = Vec::new();
        for (position, action, label, icon) in [
            (
                TabBarPosition::Top,
                Action::MoveTabBarTop,
                "Move to Top",
                "\u{e070}",
            ),
            (
                TabBarPosition::Left,
                Action::MoveTabBarLeft,
                "Move to Left",
                "\u{e06e}",
            ),
            (
                TabBarPosition::Right,
                Action::MoveTabBarRight,
                "Move to Right",
                "\u{e06f}",
            ),
            (
                TabBarPosition::Bottom,
                Action::MoveTabBarBottom,
                "Move to Bottom",
                "\u{e06d}",
            ),
        ] {
            if position != current_position {
                items.push(MenuItem::Action {
                    action,
                    label,
                    icon,
                });
            }
        }
        items.push(MenuItem::Splitter);
        items.push(MenuItem::Action {
            action: Action::ToggleTabBar,
            label: "Hide Tab Bar",
            icon: "\u{e0bb}",
        });
        items
    }

    /// Generates items for the toolbar overflow menu.
    pub fn overflow_items(scale_factor: f64, font_size: f32) -> Vec<Self> {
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
            MenuItem::Stepper {
                kind: MenuStepperKind::ScaleFactor,
                label: "Scale Factor",
                value: format_scale_factor(scale_factor),
                can_dec: scale_factor > SCALE_FACTOR_MIN + f64::EPSILON,
                can_inc: scale_factor < SCALE_FACTOR_MAX - f64::EPSILON,
            },
            MenuItem::Stepper {
                kind: MenuStepperKind::FontSize,
                label: "Font Size",
                value: format_font_size(font_size),
                can_dec: font_size > FONT_SIZE_MIN + f32::EPSILON,
                can_inc: font_size < FONT_SIZE_MAX - f32::EPSILON,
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
            MenuItem::Action {
                action: Action::SetDefaultTerminal,
                label: "Set as Default Terminal",
                icon: "\u{e181}",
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
                icon: "\u{e140}",
            },
        ]
    }

    /// Generates the busy-close confirmation dialog items.
    pub fn close_confirm_items(noun: &str, never_ask_again: bool) -> Vec<Self> {
        let (title, message) = match noun {
            "window" => (
                "Close Window?",
                "All terminal sessions in this\nwindow will be terminated.",
            ),
            "tab" => (
                "Close Tab?",
                "All terminal sessions in this tab\nwill be terminated.",
            ),
            _ => (
                "Close Pane?",
                "The terminal session in this pane\nwill be terminated.",
            ),
        };
        vec![
            MenuItem::DialogTitle {
                text: title.to_owned(),
            },
            MenuItem::DialogMessage {
                text: message.to_owned(),
            },
            MenuItem::Checkbox {
                label: "Never ask again",
                checked: never_ask_again,
            },
            MenuItem::DialogButton {
                button: DialogButton::Cancel,
                label: "Cancel",
                icon: "",
            },
            MenuItem::DialogButton {
                button: DialogButton::Confirm,
                label: "Close",
                icon: "",
            },
        ]
    }

    /// Generates the capture pane/tab choice dialog items.
    pub fn capture_dialog_items() -> Vec<Self> {
        vec![
            MenuItem::DialogButton {
                button: DialogButton::CapturePane,
                label: "Capture Pane",
                icon: "\u{e727}",
            },
            MenuItem::DialogButton {
                button: DialogButton::CaptureTab,
                label: "Capture Tab",
                icon: "\u{e720}",
            },
        ]
    }

    /// Generates the restricted overflow menu for Quick Terminal.
    pub fn quick_overflow_items() -> Vec<Self> {
        vec![
            MenuItem::Action {
                action: Action::CaptureScreenshot,
                label: "Capture Screen",
                icon: "\u{e064}",
            },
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
        ]
    }

    /// Generates context menu items for the main viewport.
    pub fn context_items(logical_x: f32, logical_y: f32, show_toggle_tab_bar: bool) -> Vec<Self> {
        let mut items = vec![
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
        ];
        if show_toggle_tab_bar {
            items.push(MenuItem::Action {
                action: Action::ToggleTabBar,
                label: "Toggle Tab Bar",
                icon: "\u{e8a2}",
            });
        }
        items.push(MenuItem::Action {
            action: Action::Reset,
            label: "Reset Terminal",
            icon: "\u{e148}",
        });
        items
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

fn point_in_rect(rect: [f32; 4], x: f32, y: f32) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_context_menus_match_native_menu_surface() {
        use crate::{
            gui::uniforms::{
                ToolbarUniform, context_menu_background_rgba, context_menu_border_rgba,
                foreground_rgba_with_opacity,
            },
            manifest::Theme,
        };
        for (is_dark, theme) in [
            (true, Theme::default_dark()),
            (false, Theme::default_light()),
        ] {
            let menu = Menu::new_with_theme(is_dark, &theme);
            let expected_context = context_menu_background_rgba(&theme);
            let expected_context_border = context_menu_border_rgba(&theme);
            let expected_panel = ToolbarUniform::color(is_dark, &theme);
            let expected_panel_border = foreground_rgba_with_opacity(&theme, 0.14);
            let expected_error: [f32; 4] = (&theme.palettes.normal.red).into();
            assert_eq!(menu.error_rgba, expected_error);
            for cache_key in [
                MenuCacheKey::ContextMenu,
                MenuCacheKey::FloatingPane,
                MenuCacheKey::OverflowMenu,
                MenuCacheKey::PinnedTabMenu,
                MenuCacheKey::TabMenu,
                MenuCacheKey::TabBarMenu,
            ] {
                assert_eq!(menu.background_rgba_for(cache_key), expected_context);
                assert_eq!(menu.border_rgba_for(cache_key), expected_context_border);
            }
            for cache_key in [
                MenuCacheKey::Shortcuts,
                MenuCacheKey::HelixShortcuts,
                MenuCacheKey::Search,
                MenuCacheKey::Toast,
                MenuCacheKey::CloseConfirm,
                MenuCacheKey::CaptureDialog,
            ] {
                assert_eq!(menu.background_rgba_for(cache_key), expected_panel);
                assert_eq!(menu.border_rgba_for(cache_key), expected_panel_border);
            }
        }
    }

    #[test]
    fn menu_context_surface_refreshes_with_theme() {
        use crate::{
            color::Color,
            gui::uniforms::{context_menu_background_rgba, context_menu_border_rgba},
            manifest::Theme,
        };
        let mut spec = (*Theme::default_dark()).clone();
        spec.surface.primary.background = Color::new(10, 20, 30, 1.0);
        let custom = Theme::Owned(Box::new(spec));
        let mut menu = Menu::new_with_theme(true, &Theme::default_dark());
        menu.set_theme(true, &custom);
        assert_eq!(
            menu.background_rgba_for(MenuCacheKey::ContextMenu),
            context_menu_background_rgba(&custom)
        );
        assert_eq!(
            menu.border_rgba_for(MenuCacheKey::ContextMenu),
            context_menu_border_rgba(&custom)
        );
    }

    #[test]
    fn tab_bar_context_menus_use_requested_lucide_icons() {
        use crate::manifest::TabBarPosition;
        let items = MenuItem::context_items(0.0, 0.0, true);
        let toggle = items
            .iter()
            .find_map(|item| match item {
                MenuItem::Action {
                    action: Action::ToggleTabBar,
                    icon,
                    ..
                } => Some(*icon),
                _ => None,
            })
            .expect("Toggle Tab Bar item");
        assert_eq!(toggle, "\u{e8a2}");

        let expected = [
            (
                TabBarPosition::Left,
                Action::MoveTabBarTop,
                "Move to Top",
                "\u{e070}",
            ),
            (
                TabBarPosition::Top,
                Action::MoveTabBarLeft,
                "Move to Left",
                "\u{e06e}",
            ),
            (
                TabBarPosition::Top,
                Action::MoveTabBarRight,
                "Move to Right",
                "\u{e06f}",
            ),
            (
                TabBarPosition::Top,
                Action::MoveTabBarBottom,
                "Move to Bottom",
                "\u{e06d}",
            ),
        ];
        for (current, action, label, icon) in expected {
            let found = MenuItem::tab_bar_context_items(current)
                .into_iter()
                .find_map(|item| match item {
                    MenuItem::Action {
                        action: item_action,
                        label: item_label,
                        icon: item_icon,
                    } if item_action == action && item_label == label => Some(item_icon),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            assert_eq!(found, icon, "icon mismatch for {label}");
        }

        let hide = MenuItem::tab_bar_context_items(TabBarPosition::Top)
            .into_iter()
            .find_map(|item| match item {
                MenuItem::Action {
                    action: Action::ToggleTabBar,
                    label: "Hide Tab Bar",
                    icon,
                } => Some(icon),
                _ => None,
            })
            .expect("Hide Tab Bar item");
        assert_eq!(hide, "\u{e0bb}");
    }

    #[test]
    fn scale_factor_stepper_clamps_and_formats_values() {
        assert_eq!(stepped_scale_factor(1.0, -1), SCALE_FACTOR_MIN);
        assert!((stepped_scale_factor(1.0, 1) - 1.1).abs() < 1e-9);
        assert!((stepped_scale_factor(2.94, 1) - 3.0).abs() < 1e-9);
        assert_eq!(stepped_scale_factor(3.0, 1), SCALE_FACTOR_MAX);
        assert_eq!(format_scale_factor(1.0), "1.0x");
        assert_eq!(format_scale_factor(1.25), "1.25x");
    }

    #[test]
    fn font_size_stepper_clamps_and_formats_values() {
        assert_eq!(stepped_font_size(6.0, -1), FONT_SIZE_MIN);
        assert_eq!(stepped_font_size(15.0, 1), 16.0);
        assert_eq!(stepped_font_size(72.0, 1), FONT_SIZE_MAX);
        assert_eq!(format_font_size(15.0), "15");
        assert_eq!(format_font_size(15.5), "15.5");
    }

    #[test]
    fn close_confirm_menu_exposes_checkbox_and_buttons() {
        let items = MenuItem::close_confirm_items("tab", false);
        assert!(matches!(
            items.first(),
            Some(MenuItem::DialogTitle { text }) if text == "Close Tab?"
        ));
        assert!(items.iter().any(|item| matches!(
            item,
            MenuItem::DialogMessage { text }
                if text == "All terminal sessions in this tab\nwill be terminated."
        )));
        assert!(items.iter().any(|item| matches!(
            item,
            MenuItem::Checkbox {
                label: "Never ask again",
                checked: false
            }
        )));
        let buttons: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                MenuItem::DialogButton { button, label, .. } => Some((*button, *label)),
                _ => None,
            })
            .collect();
        assert_eq!(
            buttons,
            vec![
                (DialogButton::Cancel, "Cancel"),
                (DialogButton::Confirm, "Close")
            ]
        );

        let checked = MenuItem::close_confirm_items("pane", true);
        assert!(
            checked
                .iter()
                .any(|item| matches!(item, MenuItem::Checkbox { checked: true, .. }))
        );

        let mut menu = Menu::new(true);
        menu.set_items(
            MenuCacheKey::CloseConfirm,
            MenuItem::close_confirm_items("tab", false),
        );
        menu.set_width(CLOSE_DIALOG_WIDTH);
        menu.x = 20.0;
        menu.y = 30.0;
        menu.visible_height = menu.height();
        menu.is_visible = true;
        let layout = menu.close_confirm_layout().expect("close dialog layout");
        assert!((layout.cancel[2] - layout.confirm[2]).abs() < f32::EPSILON);
        assert!(layout.cancel[0] + layout.cancel[2] < layout.confirm[0]);
        let left_margin = layout.cancel[0] - menu.x;
        let right_margin = menu.x + menu.width - (layout.confirm[0] + layout.confirm[2]);
        assert!((left_margin - right_margin).abs() < f32::EPSILON);
        assert!((layout.cancel[1] - layout.confirm[1]).abs() < f32::EPSILON);
        let center = |rect: [f32; 4]| (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
        let (cx, cy) = center(layout.checkbox_row);
        assert!(matches!(menu.hit_test(cx, cy), HitObject::MenuCheckbox));
        let (cx, cy) = center(layout.cancel);
        assert!(matches!(
            menu.hit_test(cx, cy),
            HitObject::MenuDialogButton(DialogButton::Cancel)
        ));
        let (cx, cy) = center(layout.confirm);
        assert!(matches!(
            menu.hit_test(cx, cy),
            HitObject::MenuDialogButton(DialogButton::Confirm)
        ));

        // Checking "Never ask again" keeps both buttons active.
        menu.set_items(
            MenuCacheKey::CloseConfirm,
            MenuItem::close_confirm_items("tab", true),
        );
        menu.set_width(CLOSE_DIALOG_WIDTH);
        menu.x = 20.0;
        menu.y = 30.0;
        menu.visible_height = menu.height();
        menu.is_visible = true;
        let layout = menu
            .close_confirm_layout()
            .expect("checked close dialog layout");
        let (cx, cy) = center(layout.cancel);
        assert!(matches!(
            menu.hit_test(cx, cy),
            HitObject::MenuDialogButton(DialogButton::Cancel)
        ));
        assert!(menu.update_hover(cx, cy));
        assert_eq!(menu.hover_bounds(), Some(layout.cancel));
        let (cx, cy) = center(layout.confirm);
        assert!(matches!(
            menu.hit_test(cx, cy),
            HitObject::MenuDialogButton(DialogButton::Confirm)
        ));

        // The checkbox keeps the pointer cursor but has no visual hover state.
        let (bx, by) = center(layout.checkbox_row);
        assert!(matches!(menu.hit_test(bx, by), HitObject::MenuCheckbox));
        assert!(menu.update_hover(bx, by));
        assert_eq!(menu.hover_bounds(), None);
    }

    #[test]
    fn capture_dialog_exposes_two_buttons_and_hits_them() {
        let items = MenuItem::capture_dialog_items();
        let buttons: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                MenuItem::DialogButton {
                    button,
                    label,
                    icon,
                    ..
                } => Some((*button, *label, *icon)),
                _ => None,
            })
            .collect();
        assert_eq!(
            buttons,
            vec![
                (DialogButton::CapturePane, "Capture Pane", "\u{e727}"),
                (DialogButton::CaptureTab, "Capture Tab", "\u{e720}"),
            ]
        );

        let mut menu = Menu::new(true);
        menu.set_items(MenuCacheKey::CaptureDialog, items);
        menu.set_width(CAPTURE_DIALOG_WIDTH);
        menu.x = 20.0;
        menu.y = 30.0;
        menu.visible_height = menu.height();
        menu.is_visible = true;
        assert_eq!(menu.height(), CAPTURE_DIALOG_HEIGHT);
        let layout = menu.capture_dialog_layout().expect("capture dialog layout");
        assert!((layout.pane[2] - layout.tab[2]).abs() < f32::EPSILON);
        assert!(layout.pane[0] + layout.pane[2] < layout.tab[0]);
        let center = |rect: [f32; 4]| (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
        let (px, py) = center(layout.pane);
        assert!(matches!(
            menu.hit_test(px, py),
            HitObject::MenuDialogButton(DialogButton::CapturePane)
        ));
        assert!(menu.update_hover(px, py));
        assert_eq!(menu.hover_bounds(), Some(layout.pane));
        let (tx, ty) = center(layout.tab);
        assert!(matches!(
            menu.hit_test(tx, ty),
            HitObject::MenuDialogButton(DialogButton::CaptureTab)
        ));
        assert!(menu.update_hover(tx, ty));
        assert_eq!(menu.hover_bounds(), Some(layout.tab));
        assert!(matches!(
            menu.hit_test(menu.x + 2.0, menu.y + 2.0),
            HitObject::MenuOutside
        ));
    }

    #[test]
    fn context_menu_places_toggle_tab_bar_before_reset_terminal() {
        let items = MenuItem::context_items(0.0, 0.0, true);
        let labels: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { label, .. } => Some(*label),
                _ => None,
            })
            .collect();
        let toggle = labels
            .iter()
            .position(|label| *label == "Toggle Tab Bar")
            .expect("Toggle Tab Bar context item");
        let reset = labels
            .iter()
            .position(|label| *label == "Reset Terminal")
            .expect("Reset Terminal context item");
        assert_eq!(toggle + 1, reset);
        assert!(items.iter().any(|item| matches!(
            item,
            MenuItem::Action {
                action: Action::ToggleTabBar,
                icon,
                ..
            } if !icon.is_empty()
        )));
    }

    #[test]
    fn tab_bar_context_menu_omits_current_position_and_orders_items() {
        use crate::manifest::TabBarPosition;

        for (current, expected_moves) in [
            (
                TabBarPosition::Top,
                [
                    (Action::MoveTabBarLeft, "Move to Left"),
                    (Action::MoveTabBarRight, "Move to Right"),
                    (Action::MoveTabBarBottom, "Move to Bottom"),
                ],
            ),
            (
                TabBarPosition::Left,
                [
                    (Action::MoveTabBarTop, "Move to Top"),
                    (Action::MoveTabBarRight, "Move to Right"),
                    (Action::MoveTabBarBottom, "Move to Bottom"),
                ],
            ),
            (
                TabBarPosition::Right,
                [
                    (Action::MoveTabBarTop, "Move to Top"),
                    (Action::MoveTabBarLeft, "Move to Left"),
                    (Action::MoveTabBarBottom, "Move to Bottom"),
                ],
            ),
            (
                TabBarPosition::Bottom,
                [
                    (Action::MoveTabBarTop, "Move to Top"),
                    (Action::MoveTabBarLeft, "Move to Left"),
                    (Action::MoveTabBarRight, "Move to Right"),
                ],
            ),
        ] {
            let items = MenuItem::tab_bar_context_items(current);
            let mut actual = Vec::new();
            for item in &items {
                match item {
                    MenuItem::Action {
                        action,
                        label,
                        icon,
                    } => {
                        assert!(!icon.is_empty());
                        actual.push((*action, *label));
                    },
                    MenuItem::Splitter => actual.push((Action::Escape, "DIVIDER")),
                    other => panic!("unexpected tab bar menu item: {other:?}"),
                }
            }
            let mut expected = expected_moves.to_vec();
            expected.push((Action::Escape, "DIVIDER"));
            expected.push((Action::ToggleTabBar, "Hide Tab Bar"));
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn context_menu_omits_toggle_tab_bar_when_config_disallows_tab_bar() {
        let items = MenuItem::context_items(0.0, 0.0, false);
        assert!(!items.iter().any(|item| matches!(
            item,
            MenuItem::Action {
                action: Action::ToggleTabBar,
                ..
            }
        )));
        assert!(items.iter().any(|item| matches!(
            item,
            MenuItem::Action {
                action: Action::Reset,
                ..
            }
        )));
    }

    #[test]
    fn overflow_menu_uses_power_icon_for_quit() {
        let quit = MenuItem::overflow_items(1.0, 15.0)
            .into_iter()
            .find_map(|item| match item {
                MenuItem::Action {
                    action: Action::Quit,
                    icon,
                    ..
                } => Some(icon),
                _ => None,
            })
            .expect("Quit action");
        assert_eq!(quit, "\u{e140}");
    }

    #[test]
    fn normal_overflow_menu_contains_set_as_default_terminal() {
        let items = MenuItem::overflow_items(1.0, 15.0);
        let item = items
            .iter()
            .find_map(|item| match item {
                MenuItem::Action { action, label, .. } if *action == Action::SetDefaultTerminal => {
                    Some(*label)
                },
                _ => None,
            })
            .expect("Set as Default Terminal action");
        assert_eq!(item, "Set as Default Terminal");

        assert!(
            !MenuItem::quick_overflow_items().iter().any(|item| matches!(
                item,
                MenuItem::Action {
                    action: Action::SetDefaultTerminal,
                    ..
                }
            )),
            "Quick Terminal overflow menu must not expose set-default-terminal"
        );
    }

    #[test]
    fn overflow_menu_contains_scale_factor_stepper() {
        let items = MenuItem::overflow_items(1.0, 15.0);
        let stepper = items
            .iter()
            .find_map(|item| match item {
                MenuItem::Stepper {
                    kind: MenuStepperKind::ScaleFactor,
                    label,
                    value,
                    can_dec,
                    can_inc,
                } => Some((label, value, *can_dec, *can_inc)),
                _ => None,
            })
            .expect("Scale Factor stepper");
        assert_eq!(stepper, (&"Scale Factor", &"1.0x".to_owned(), false, true));
        let font = items
            .iter()
            .find_map(|item| match item {
                MenuItem::Stepper {
                    kind: MenuStepperKind::FontSize,
                    label,
                    value,
                    can_dec,
                    can_inc,
                } => Some((label, value, *can_dec, *can_inc)),
                _ => None,
            })
            .expect("Font Size stepper");
        assert_eq!(font, (&"Font Size", &"15".to_owned(), true, true));

        let menu = Menu {
            x: 0.0,
            y: 0.0,
            width: MENU_WIDTH,
            ..Menu::new(true)
        };
        let (dec, value, inc) = menu.stepper_button_rects(0.0);
        assert!(dec[0] + dec[2] < inc[0], "- must sit left of +");
        assert!(dec[0] + dec[2] < value[0]);
        assert!(value[0] + value[2] < inc[0]);

        let mut menu = Menu::new(true);
        menu.set_items(
            MenuCacheKey::OverflowMenu,
            MenuItem::overflow_items(1.1, 15.0),
        );
        menu.x = 20.0;
        menu.y = 40.0;
        menu.visible_height = menu.height();
        menu.is_visible = true;
        let idx = menu
            .items
            .iter()
            .position(|item| matches!(item, MenuItem::Stepper { .. }))
            .unwrap();
        let top = menu.y
            + MENU_PADDING
            + menu.items[..idx]
                .iter()
                .map(|item| item.height_for(menu.cache_key))
                .sum::<f32>();
        let (dec, _, inc) = menu.stepper_button_rects(top);
        assert!(matches!(
            menu.hit_test(dec[0] + dec[2] * 0.5, dec[1] + dec[3] * 0.5),
            HitObject::MenuStep(MenuStepperKind::ScaleFactor, -1)
        ));
        assert!(matches!(
            menu.hit_test(inc[0] + inc[2] * 0.5, inc[1] + inc[3] * 0.5),
            HitObject::MenuStep(MenuStepperKind::ScaleFactor, 1)
        ));

        // At the lower bound the minus button is disabled.
        menu.set_items(
            MenuCacheKey::OverflowMenu,
            MenuItem::overflow_items(1.0, 15.0),
        );
        menu.visible_height = menu.height();
        let (dec, _, _) = menu.stepper_button_rects(top);
        assert!(matches!(
            menu.hit_test(dec[0] + dec[2] * 0.5, dec[1] + dec[3] * 0.5),
            HitObject::MenuSplitter
        ));
    }
}
