use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    time::Duration,
};

use cosmic_text::{
    Attrs, Buffer, Fallback, Family, FontSystem, Metrics, PlatformFallback, Shaping, Weight, fontdb,
};
use duration_str::deserialize_duration;
use fontdb::Database;
use navix_macros::ConfigMeta;
use serde::Deserialize;
use unicode_script::Script;

use super::{QuickTerminal, QuickTerminalPosition, QuickTerminalScreen, QuickTerminalTabPosition};
use crate::{
    color::Color,
    manifest::{Keymap, Kind, Spec, Theme},
};

/// Root configuration structure.
#[derive(Deserialize, Debug, ConfigMeta)]
#[serde(default)]
pub struct Config {
    #[config(display_name = "Theme", description = "Dark and light color themes")]
    pub theme: ColorTheme,
    #[config(
        display_name = "Keymap",
        description = "Path to the keymap file or keymap settings"
    )]
    pub keymap: Keymap,
    #[config(
        display_name = "Appearance",
        description = "System-wide appearance mode"
    )]
    pub appearance: Appearance,
    #[config(
        display_name = "Scale factor",
        description = "Global UI scale multiplier",
        min = "0.5",
        max = "3.0"
    )]
    pub scale_factor: f64,
    #[config(
        display_name = "Window",
        description = "Window decoration and toolbar settings"
    )]
    pub window: Window,
    #[config(display_name = "Tabs", description = "Tab creation and behavior")]
    pub tab: Tab,
    #[config(
        display_name = "Quick Terminal",
        description = "Quake-style global overlay terminal"
    )]
    pub quick_terminal: QuickTerminal,
    #[config(
        display_name = "Panes",
        description = "Pane borders, padding and layout"
    )]
    pub pane: Pane,
    #[config(
        display_name = "Terminal",
        description = "Font, shell, cursor and scrollback"
    )]
    pub terminal: Terminal,
}

/// System-wide appearance mode.
#[derive(Deserialize, Debug, Clone, Copy, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Dark,
    Light,
    #[default]
    System,
}

/// Theme configuration for dark and light modes.
#[derive(Deserialize, Debug, PartialEq, ConfigMeta)]
#[serde(default)]
pub struct ColorTheme {
    #[config(
        display_name = "Dark theme",
        description = "Theme used in dark mode (builtin name or file path)"
    )]
    pub dark: Theme,
    #[config(
        display_name = "Light theme",
        description = "Theme used in light mode (builtin name or file path)"
    )]
    pub light: Theme,
}

/// Window-specific configuration.
#[derive(Deserialize, Debug, ConfigMeta)]
#[serde(default)]
pub struct Window {
    #[config(display_name = "Decorations", description = "Window decoration style")]
    pub decorations: Decorations,
    #[config(display_name = "Toolbar", description = "Show the top toolbar")]
    pub toolbar: bool,
    #[config(display_name = "Maximized", description = "Start maximized")]
    pub maximized: bool,
    #[config(
        display_name = "Context menu",
        description = "Right-click context menu style (native uses macOS NSMenu; Linux always uses custom)"
    )]
    pub context_menu: ContextMenuStyle,
}

/// Right-click context menu style (macOS supports native or custom; Linux always uses custom).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum ContextMenuStyle {
    Native,
    Custom,
}

impl Default for ContextMenuStyle {
    fn default() -> Self {
        if cfg!(target_os = "macos") {
            Self::Native
        } else {
            Self::Custom
        }
    }
}

/// Window decoration style.
#[derive(Deserialize, Debug, PartialEq, Default, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum Decorations {
    #[default]
    Custom,
    Hidden,
    Native,
}

/// Tab-specific configuration.
#[derive(Deserialize, Debug, Default, ConfigMeta)]
#[serde(default)]
pub struct Tab {
    #[config(
        display_name = "Tab bar position",
        description = "Position of the tab bar (top, bottom, left, or right)"
    )]
    pub position: TabBarPosition,
    #[config(
        display_name = "New tab position",
        description = "Where new tabs are created"
    )]
    pub new_position: TabPosition,
    #[config(
        display_name = "Restore history",
        description = "Restore scrollback history on startup (none, pinned, or all tabs)"
    )]
    pub restore_history: TabRestoreHistory,
}

/// Which tabs restore saved scrollback history on startup.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum TabRestoreHistory {
    None,
    #[default]
    Pinned,
    All,
}

impl TabRestoreHistory {
    /// Returns whether a tab's scrollback history should be saved/restored.
    pub fn includes(self, pinned: bool) -> bool {
        match self {
            Self::None => false,
            Self::Pinned => pinned,
            Self::All => true,
        }
    }
}

/// Position of the tab bar within the window.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum TabBarPosition {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl TabBarPosition {
    #[inline]
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    #[inline]
    pub fn as_shader_f32(self) -> f32 {
        match self {
            Self::Top => 0.0,
            Self::Left => 1.0,
            Self::Bottom => 2.0,
            Self::Right => 3.0,
        }
    }
}

/// Position where new tabs are created.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum TabPosition {
    Last,
    #[default]
    Next,
    Previous,
    First,
}

/// Pane-specific configuration.
#[derive(Deserialize, Debug, ConfigMeta)]
#[serde(default)]
pub struct Pane {
    #[config(display_name = "Border style", description = "Style of pane borders")]
    pub border: PaneBorderStyle,
    #[config(
        display_name = "Focused color",
        description = "Tint for the focused pane border"
    )]
    pub focused_color: Tint,
    #[config(
        display_name = "Resize step",
        description = "Pane resize step in cells",
        min = "1",
        max = "100"
    )]
    pub resize_step: usize,
    #[config(
        display_name = "Padding",
        description = "Inner pane padding in logical pixels",
        min = "0.0",
        max = "64.0"
    )]
    pub padding: f32,
    #[config(
        display_name = "Equalize mode",
        description = "Mode for equalizing pane sizes"
    )]
    pub equalize_mode: PaneEqualizeMode,
}

/// Style of pane borders.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum PaneBorderStyle {
    /// Box border with title.
    Frame,
    /// Box border only.
    Outline,
    /// Line-based borders.
    #[default]
    Compact,
    /// No borders.
    Borderless,
}

/// Mode for equalizing pane sizes.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum PaneEqualizeMode {
    Area,
    #[default]
    Axis,
}

/// Snapshot of window decoration state.
pub struct DecorationsState {
    pub native: bool,
    /// Whether the window-control area is present and must be reserved in layout.
    pub custom_buttons: bool,
    /// Whether the control buttons are drawn by our GPU chrome instead of AppKit.
    pub draw_custom_buttons: bool,
    pub toolbar: bool,
}

/// Represents terminal related configs.
#[derive(Deserialize, Debug, ConfigMeta)]
#[serde(default)]
pub struct Terminal {
    /// The shell command to execute for each pane.
    #[config(
        display_name = "Shell",
        description = "Shell command for new panes (empty uses login shell)"
    )]
    pub shell: Option<Shell>,
    /// Size of scrollback buffer in bytes.
    #[config(
        display_name = "Scrollback size",
        description = "Scrollback buffer size in bytes",
        min = "65536"
    )]
    pub scrollback_size: u64,
    /// Scroll speed multiplier for wheel, trackpad, keyboard, and selection auto-scroll.
    #[config(
        display_name = "Scroll speed",
        description = "Scroll speed multiplier (wheel, trackpad, keyboard, and selection auto-scroll)",
        min = "0.1",
        max = "10.0"
    )]
    pub scroll_speed: f32,
    /// Monospace fonts for the terminal.
    #[config(
        display_name = "Font family",
        description = "Monospace fonts for the terminal"
    )]
    pub font_family: FontFamily,
    /// Base font size in logical pixels. Can be temporarily adjusted by
    /// keyboard shortcuts and resets to this value on config reload.
    #[config(
        display_name = "Font size",
        description = "Base font size in logical pixels",
        min = "6.0",
        max = "72.0"
    )]
    pub font_size: f32,
    /// Enable programming font ligatures (`calt`/`liga`, e.g. `->`, `=>`, `!=`).
    #[config(
        display_name = "Ligatures",
        description = "Enable programming font ligatures (e.g. ->, =>, !=)"
    )]
    pub ligatures: bool,
    /// Automatically copy mouse selections to the clipboard on release.
    #[config(
        display_name = "Copy on select",
        description = "Automatically copy selected text to clipboard on mouse release"
    )]
    pub copy_on_select: bool,
    /// Paste clipboard contents on middle-click when mouse tracking is inactive.
    #[config(
        display_name = "Middle-click paste",
        description = "Paste clipboard contents on middle mouse button click"
    )]
    pub middle_click_paste: bool,
    /// Confirm before closing busy panes, tabs, and windows.
    #[config(
        display_name = "Close confirmation",
        description = "Confirm before closing panes, tabs, and windows when a process or full-screen application is running"
    )]
    pub close_confirmation: bool,
    /// Determines cursor shape and settings.
    #[config(
        display_name = "Cursor",
        description = "Cursor shape and blink settings"
    )]
    pub cursor: Cursor,
}

#[derive(Deserialize, Debug, ConfigMeta)]
#[serde(default)]
pub struct Cursor {
    #[config(
        display_name = "Cursor shape",
        description = "Shape of the focused cursor"
    )]
    pub shape: CursorShape,
    #[config(display_name = "Blink", description = "Whether the cursor blinks")]
    pub blink: bool,
    #[serde(deserialize_with = "deserialize_duration")]
    #[config(
        display_name = "Blink interval",
        description = "Cursor blink interval (e.g. 530ms)"
    )]
    pub blink_interval: Duration,
    #[config(
        display_name = "Thickness",
        description = "Cursor thickness in logical pixels",
        min = "1.0",
        max = "8.0"
    )]
    pub thickness: f32,
    #[config(
        display_name = "Unfocused shape",
        description = "Cursor shape when pane is unfocused"
    )]
    pub unfocused: UnfocusedCursorShape,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum CursorShape {
    Block,
    #[default]
    Beam,
    Underline,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum UnfocusedCursorShape {
    Hidden,
    #[default]
    Hollow,
    Steady,
}

/// The font families for different languages.
#[derive(Deserialize, Debug, Default, ConfigMeta)]
#[serde(default)]
pub struct FontFamily {
    #[config(
        display_name = "Perso-Arabic font",
        description = "Font for Persian and Arabic glyphs"
    )]
    pub perso_arabic: Option<String>,
    #[config(
        display_name = "Latin font",
        description = "Primary monospace font (default JetBrains Mono)"
    )]
    pub latin: Option<String>,
    #[config(display_name = "CJK font", description = "Font for CJK glyphs")]
    pub cjk: Option<String>,
    #[config(skip)]
    #[serde(skip)]
    font_system: Option<RefCell<FontSystem>>,
}

/// Shell command and attributes to run on each pane.
#[derive(Deserialize, Debug, ConfigMeta)]
#[serde(default)]
pub struct Shell {
    /// The full path to the executable.
    #[config(
        display_name = "Command",
        description = "Full path to the shell executable"
    )]
    pub command: String,
    /// List of arguments to run the executable.
    #[config(
        display_name = "Arguments",
        description = "Arguments for the shell executable"
    )]
    pub args: Vec<String>,
    /// List of environmrnt variables to set in the shell.
    #[config(
        display_name = "Environment",
        description = "Extra environment variables for the shell"
    )]
    pub envs: HashMap<String, String>,
    /// The integration script to be injected in the command.
    #[config(
        display_name = "Integration",
        description = "Shell integration script to inject"
    )]
    pub integration: ShellIntegrationName,
    /// Determines whether to prefix the first argument (argv[0]) with a "-"
    /// when launching the executable. This is typically used to signal  to
    /// shells that they are being run as a "login shell."
    /// For example, If true, 'zsh' will be executed with an argv[0] of "-zsh".
    #[config(
        display_name = "Login shell",
        description = "Run the shell as a login shell"
    )]
    pub login: bool,
}

/// Integration scripts to be injected to the shell.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum ShellIntegrationName {
    Ash,
    Bash,
    Fish,
    Nushell,
    Posix,
    Zsh,
    #[default]
    None,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            decorations: if cfg!(target_os = "linux") {
                Decorations::Native
            } else {
                Decorations::Custom
            },
            toolbar: true,
            maximized: true,
            context_menu: ContextMenuStyle::default(),
        }
    }
}

impl Default for ColorTheme {
    fn default() -> Self {
        Self {
            dark: Theme::default_dark(),
            light: Theme::default_light(),
        }
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            command: String::new(),
            args: Vec::new(),
            envs: HashMap::new(),
            integration: ShellIntegrationName::default(),
            login: true,
        }
    }
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            border: PaneBorderStyle::default(),
            focused_color: Tint::default(),
            resize_step: 16,
            padding: 8.0,
            equalize_mode: PaneEqualizeMode::default(),
        }
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            shell: None,
            scrollback_size: 16 * 1024 * 1024,
            scroll_speed: 1.0,
            font_family: FontFamily::default(),
            font_size: 14.0,
            ligatures: true,
            copy_on_select: false,
            middle_click_paste: false,
            close_confirmation: true,
            cursor: Cursor::default(),
        }
    }
}

impl Window {
    /// Returns the current decoration visibility state.
    pub fn decorations_state(&self) -> DecorationsState {
        let (native, custom_buttons, draw_custom_buttons) = match self.decorations {
            Decorations::Native => (true, false, false),
            Decorations::Hidden => (false, false, false),
            Decorations::Custom => {
                if cfg!(target_os = "macos") {
                    // macOS uses AppKit's native traffic lights over the custom
                    // full-size transparent titlebar/tab bar.
                    (true, true, false)
                } else {
                    (false, true, true)
                }
            },
        };
        DecorationsState {
            native,
            // Custom window controls are part of the tab bar chrome; hiding
            // the bar hides them and releases their reserved layout area.
            custom_buttons: custom_buttons && self.toolbar,
            draw_custom_buttons: draw_custom_buttons && self.toolbar,
            toolbar: self.toolbar,
        }
    }
}

impl PaneBorderStyle {
    /// Returns a numeric representation of the border style for shaders.
    pub fn as_f32(self) -> f32 {
        match self {
            Self::Frame => 0.0,
            Self::Outline => 1.0,
            Self::Compact => 2.0,
            Self::Borderless => 3.0,
        }
    }
}

/// Named colors or direct RGB values for UI elements.
#[derive(Deserialize, Debug, Default, PartialEq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum Tint {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    #[default]
    Foreground,
    #[serde(untagged)]
    Color(Color),
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: ColorTheme {
                dark: Theme::default_dark(),
                light: Theme::default_light(),
            },
            keymap: Keymap::default(),
            appearance: Appearance::default(),
            scale_factor: 1.0,
            window: Window {
                decorations: if cfg!(target_os = "linux") {
                    Decorations::Native
                } else {
                    Decorations::Custom
                },
                toolbar: true,
                maximized: true,
                context_menu: ContextMenuStyle::default(),
            },
            tab: Tab {
                position: TabBarPosition::default(),
                new_position: TabPosition::default(),
                restore_history: TabRestoreHistory::default(),
            },
            quick_terminal: QuickTerminal::default(),
            pane: Pane {
                border: PaneBorderStyle::default(),
                focused_color: Tint::default(),
                resize_step: 16,
                padding: 8.0,
                equalize_mode: PaneEqualizeMode::default(),
            },
            terminal: Terminal {
                shell: None,
                scrollback_size: 16 * 1024 * 1024,
                scroll_speed: 1.0,
                font_family: FontFamily::default(),
                font_size: 14.0,
                ligatures: true,
                copy_on_select: false,
                middle_click_paste: false,
                close_confirmation: true,
                cursor: Cursor::default(),
            },
        }
    }
}

/// Single-select options for an enum-typed settings field.
///
/// `type_name` comes from [`FieldKind::Enum`](navix_schema::FieldKind).
/// New enum variants appear here automatically via the derive.
pub fn enum_variants(type_name: &str) -> Option<&'static [&'static str]> {
    use navix_schema::EnumMeta as _;
    Some(match type_name {
        "Appearance" => Appearance::VARIANTS,
        "ContextMenuStyle" => ContextMenuStyle::VARIANTS,
        "Decorations" => Decorations::VARIANTS,
        "TabBarPosition" => TabBarPosition::VARIANTS,
        "TabPosition" => TabPosition::VARIANTS,
        "TabRestoreHistory" => TabRestoreHistory::VARIANTS,
        "QuickTerminalPosition" => QuickTerminalPosition::VARIANTS,
        "QuickTerminalTabPosition" => QuickTerminalTabPosition::VARIANTS,
        "QuickTerminalScreen" => QuickTerminalScreen::VARIANTS,
        "PaneBorderStyle" => PaneBorderStyle::VARIANTS,
        "PaneEqualizeMode" => PaneEqualizeMode::VARIANTS,
        "CursorShape" => CursorShape::VARIANTS,
        "UnfocusedCursorShape" => UnfocusedCursorShape::VARIANTS,
        "ShellIntegrationName" => ShellIntegrationName::VARIANTS,
        "Tint" => Tint::VARIANTS,
        _ => return None,
    })
}

impl Config {
    /// Sidebar categories for the settings TUI: `(title, field paths)`.
    pub fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
        vec![
            ("Appearance", vec!["appearance", "scale_factor"]),
            (
                "Window",
                vec![
                    "window.decorations",
                    "window.toolbar",
                    "window.maximized",
                    "window.context_menu",
                ],
            ),
            (
                "Tabs",
                vec!["tab.position", "tab.new_position", "tab.restore_history"],
            ),
            (
                "Quick Terminal",
                vec![
                    "quick_terminal.enabled",
                    "quick_terminal.shortcut",
                    "quick_terminal.position",
                    "quick_terminal.tab_position",
                    "quick_terminal.screen",
                    "quick_terminal.animation",
                    "quick_terminal.hide_on_focus_loss",
                ],
            ),
            (
                "Panes",
                vec![
                    "pane.border",
                    "pane.focused_color",
                    "pane.resize_step",
                    "pane.padding",
                    "pane.equalize_mode",
                ],
            ),
            (
                "Terminal",
                vec![
                    "terminal.shell.command",
                    "terminal.shell.args",
                    "terminal.shell.envs",
                    "terminal.shell.integration",
                    "terminal.shell.login",
                    "terminal.scrollback_size",
                    "terminal.scroll_speed",
                    "terminal.font_family.perso_arabic",
                    "terminal.font_family.latin",
                    "terminal.font_family.cjk",
                    "terminal.font_size",
                    "terminal.ligatures",
                    "terminal.copy_on_select",
                    "terminal.middle_click_paste",
                    "terminal.close_confirmation",
                    "terminal.cursor.shape",
                    "terminal.cursor.blink",
                    "terminal.cursor.blink_interval",
                    "terminal.cursor.thickness",
                    "terminal.cursor.unfocused",
                ],
            ),
            ("Theme Dark", vec!["theme.dark"]),
            ("Theme Light", vec!["theme.light"]),
            ("Keymap", vec!["keymap"]),
        ]
    }
}

impl Spec for Config {
    fn kind() -> Kind {
        Kind::Config
    }

    fn mutate(&mut self) {
        let font_system = FontSystem::new();
        let (locale, mut db) = font_system.into_locale_and_db();

        if self.terminal.font_family.perso_arabic.is_none() {
            // Default fonts must come from the bundled binaries, never from
            // same-family faces installed in the OS.
            remove_family_faces(&mut db, "Noto Sans Arabic");
            db.load_font_data(
                include_bytes!("../../fonts/noto-sans-arabic/NotoSansArabic-Bold.ttf").into(),
            );
            db.load_font_data(
                include_bytes!("../../fonts/noto-sans-arabic/NotoSansArabic-Regular.ttf").into(),
            );
        }

        if self.terminal.font_family.latin.is_none() {
            remove_family_faces(&mut db, "JetBrains Mono");
            db.load_font_data(
                include_bytes!("../../fonts/jetbrain-mono/JetBrainsMono-BoldItalic.ttf").into(),
            );
            db.load_font_data(
                include_bytes!("../../fonts/jetbrain-mono/JetBrainsMono-Bold.ttf").into(),
            );
            db.load_font_data(
                include_bytes!("../../fonts/jetbrain-mono/JetBrainsMono-Italic.ttf").into(),
            );
            db.load_font_data(
                include_bytes!("../../fonts/jetbrain-mono/JetBrainsMono-Regular.ttf").into(),
            );
        }

        // Always provide bundled Nerd Font symbols as a fallback so icons work
        // without any Nerd Font installed on the system.
        load_bundled_symbols_nerd_font(&mut db);

        let fallback = NerdFontFallback::from_db(&db);
        let font_system = FontSystem::new_with_locale_and_db_and_fallback(locale, db, fallback);
        self.terminal.font_family.font_system = Some(RefCell::new(font_system));
    }
}

fn remove_family_faces(db: &mut Database, family: &str) {
    let ids: Vec<_> = db
        .faces()
        .filter(|face| {
            face.families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
        .map(|face| face.id)
        .collect();
    for id in ids {
        db.remove_face(id);
    }
}

const SYMBOLS_NERD_FONT_FAMILY: &str = "Symbols Nerd Font Mono";

fn load_bundled_symbols_nerd_font(db: &mut Database) {
    remove_family_faces(db, SYMBOLS_NERD_FONT_FAMILY);
    db.load_font_data(
        include_bytes!("../../fonts/nerd-font-symbols/SymbolsNerdFontMono-Regular.ttf").into(),
    );
    let regular_id = db
        .faces()
        .find(|face| {
            matches!(face.source, fontdb::Source::Binary(_))
                && face
                    .families
                    .iter()
                    .any(|(name, _)| name == SYMBOLS_NERD_FONT_FAMILY)
        })
        .map(|face| face.id)
        .expect("bundled Symbols Nerd Font Mono must load");
    // The symbols font ships only a Regular face. Register a Bold metadata
    // variant backed by the same embedded bytes so cosmic-text's fallback
    // weight filter still selects it for bold and bold-italic terminal cells.
    let mut bold = db
        .face(regular_id)
        .cloned()
        .expect("bundled Symbols Nerd Font Mono face");
    bold.id = fontdb::ID::dummy();
    bold.weight = Weight::BOLD;
    db.push_face_info(bold);
}

fn nerd_font_rank(name: &str) -> Option<u8> {
    let lower = name.to_ascii_lowercase();
    let (_, variant) = lower.split_once("nerd font")?;
    if variant.contains("propo") {
        Some(2)
    } else if variant.contains("mono") {
        Some(1)
    } else {
        Some(0)
    }
}

fn rank_nerd_font_families<'a>(families: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut ranked: Vec<(u8, &'a str)> = families
        .into_iter()
        .filter_map(|name| nerd_font_rank(name).map(|rank| (rank, name)))
        .collect();
    ranked.sort_by(|(rank_a, name_a), (rank_b, name_b)| {
        rank_a
            .cmp(rank_b)
            .then_with(|| {
                name_a
                    .to_ascii_lowercase()
                    .cmp(&name_b.to_ascii_lowercase())
            })
            .then_with(|| name_a.cmp(name_b))
    });

    let mut seen = HashSet::new();
    ranked
        .into_iter()
        .filter_map(|(_, name)| seen.insert(name.to_ascii_lowercase()).then_some(name))
        .collect()
}

static PLATFORM_FALLBACK: PlatformFallback = PlatformFallback;

struct NerdFontFallback {
    common: Vec<&'static str>,
}

impl NerdFontFallback {
    fn from_db(db: &Database) -> Self {
        let discovered = db
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.as_str()));
        let mut common: Vec<&'static str> = rank_nerd_font_families(discovered)
            .into_iter()
            .map(|name| &*Box::leak(name.to_owned().into_boxed_str()))
            .collect();
        for &family in PLATFORM_FALLBACK.common_fallback() {
            if !common
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(family))
            {
                common.push(family);
            }
        }
        Self { common }
    }
}

impl Fallback for NerdFontFallback {
    fn common_fallback(&self) -> &[&'static str] {
        &self.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PLATFORM_FALLBACK.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        PLATFORM_FALLBACK.script_fallback(script, locale)
    }
}

impl Config {
    /// Returns the active theme based on the current appearance mode.
    pub fn theme(&self, is_dark: bool) -> &Theme {
        if is_dark {
            &self.theme.dark
        } else {
            &self.theme.light
        }
    }

    /// Measures a single monospace character cell in logical pixels.
    ///
    /// Uses the configured terminal font family at the given font size.
    /// Returns `(advance_width, line_height)`.
    pub fn glyph_size(
        font_system: &mut FontSystem,
        font_family: &FontFamily,
        font_size: f32,
    ) -> (f32, f32) {
        let attrs = font_family.attrs().weight(Weight::NORMAL);
        let metrics = Metrics::new(font_size, font_size * 1.2);
        let mut buf = Buffer::new(font_system, metrics);
        buf.set_text("M", &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(font_system, false);
        let w = buf
            .layout_runs()
            .flat_map(|r| r.glyphs.iter())
            .map(|g| g.w)
            .next()
            .unwrap_or(font_size);
        (w, buf.metrics().line_height)
    }
}

impl FontFamily {
    pub fn font_system(&self) -> &RefCell<FontSystem> {
        self.font_system
            .as_ref()
            .expect("font_system not initialized. mutate() must be called first.")
    }

    /// Returns the base attributes for the primary (latin) font.
    ///
    /// `Attrs::family()` REPLACES the family on each call rather than chaining.
    /// So chaining multiple `.family(...)` calls would only set the last one.
    ///
    /// Instead, we set ONLY the primary (latin) family here. cosmic-text's
    /// font-database performs automatic per-glyph fallback: when shaping a
    /// character the primary font lacks (e.g. Persian, Arabic, CJK), it
    /// searches all loaded fonts in the database for one that contains the
    /// glyph and uses that. Both noto-sans-arabic (Persian/Arabic) and
    /// jetbrain-mono (Latin) are loaded into the database in `Config::mutate()`,
    /// so Persian text in a primarily-latin run will automatically use Noto
    /// Sans Arabic without us needing to specify it here.
    pub fn attrs(&self) -> Attrs<'_> {
        Attrs::new().family(Family::Name(
            self.latin.as_deref().unwrap_or("JetBrains Mono"),
        ))
    }
}

impl Tint {
    /// Resolves the tint into a concrete color using the provided theme.
    pub fn to_color(&self, theme: &Theme) -> Color {
        match self {
            Self::Black => theme.palettes.normal.black.clone(),
            Self::Red => theme.palettes.normal.red.clone(),
            Self::Green => theme.palettes.normal.green.clone(),
            Self::Yellow => theme.palettes.normal.yellow.clone(),
            Self::Blue => theme.palettes.normal.blue.clone(),
            Self::Magenta => theme.palettes.normal.magenta.clone(),
            Self::Cyan => theme.palettes.normal.cyan.clone(),
            Self::White => theme.palettes.normal.white.clone(),
            Self::Foreground => theme.surface.primary.foreground.clone(),
            Self::Color(color) => color.clone(),
        }
    }
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            shape: CursorShape::default(),
            blink: true,
            blink_interval: Duration::from_millis(530),
            thickness: 2.0,
            unfocused: UnfocusedCursorShape::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use cosmic_text::{Buffer, Metrics, Shaping};

    use super::*;

    fn is_plain_nerd_font(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower
            .split_once("nerd font")
            .is_some_and(|(_, suffix)| !suffix.contains("mono") && !suffix.contains("propo"))
    }

    #[test]
    fn mutate_loads_each_system_font_once_and_bundles_defaults() {
        let baseline = FontSystem::new();
        let baseline_faces = baseline.db().faces().count();
        let replaced = baseline
            .db()
            .faces()
            .filter(|face| {
                face.families.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("JetBrains Mono")
                        || name.eq_ignore_ascii_case("Noto Sans Arabic")
                        || name.eq_ignore_ascii_case("Symbols Nerd Font Mono")
                })
            })
            .count();
        let mut config = Config::default();
        config.mutate();
        let font_system = config.terminal.font_family.font_system().borrow();
        assert_eq!(
            font_system.db().faces().count(),
            baseline_faces - replaced + 8,
            "mutate must replace same-family system faces with 2 Noto Sans Arabic + 4 JetBrains Mono + 2 Symbols Nerd Font Mono bundled faces"
        );
    }

    #[test]
    fn bundled_symbols_nerd_font_is_loaded_from_embedded_bytes() {
        let mut config = Config::default();
        config.mutate();
        let font_system = config.terminal.font_family.font_system().borrow();
        let face = font_system
            .db()
            .faces()
            .find(|face| {
                face.families
                    .iter()
                    .any(|(name, _)| name == "Symbols Nerd Font Mono")
            })
            .expect("bundled Symbols Nerd Font Mono face must be loaded");
        assert!(
            matches!(face.source, fontdb::Source::Binary(_)),
            "Symbols Nerd Font Mono must come from embedded bytes, got {:?}",
            face.source
        );
    }

    #[test]
    fn embedded_symbols_nerd_font_resolves_icons_without_system_nerd_fonts() {
        let baseline = FontSystem::new();
        let (locale, mut db) = baseline.into_locale_and_db();
        let system_nerd_faces: Vec<_> = db
            .faces()
            .filter(|face| {
                face.families
                    .iter()
                    .any(|(name, _)| name.to_ascii_lowercase().contains("nerd font"))
            })
            .map(|face| face.id)
            .collect();
        for id in system_nerd_faces {
            db.remove_face(id);
        }

        remove_family_faces(&mut db, "JetBrains Mono");
        db.load_font_data(
            include_bytes!("../../fonts/jetbrain-mono/JetBrainsMono-Regular.ttf").into(),
        );
        load_bundled_symbols_nerd_font(&mut db);
        let fallback = NerdFontFallback::from_db(&db);
        let mut font_system = FontSystem::new_with_locale_and_db_and_fallback(locale, db, fallback);

        let base_attrs = Attrs::new().family(Family::Name("JetBrains Mono"));
        let icon_codepoints = ['\u{f09b}', '\u{e73c}', '\u{e7a8}', '\u{f179}'];
        let styles = [
            (Weight::NORMAL, cosmic_text::Style::Normal),
            (Weight::BOLD, cosmic_text::Style::Normal),
            (Weight::NORMAL, cosmic_text::Style::Italic),
            (Weight::BOLD, cosmic_text::Style::Italic),
        ];

        for (weight, style) in styles {
            for ch in icon_codepoints {
                let attrs = base_attrs.clone().weight(weight).style(style);
                let text = ch.to_string();
                let mut buffer = Buffer::new(&mut font_system, Metrics::new(15.0, 18.0));
                buffer.set_text(&text, &attrs, Shaping::Advanced, None);
                buffer.shape_until_scroll(&mut font_system, false);
                let glyph = buffer
                    .layout_runs()
                    .next()
                    .and_then(|run| run.glyphs.first())
                    .expect("embedded Nerd Font icon must shape to a glyph");
                assert_ne!(
                    glyph.glyph_id, 0,
                    "U+{:04X} ({weight:?}, {style:?}) must resolve to a real glyph",
                    ch as u32
                );
                let face = font_system
                    .db()
                    .face(glyph.font_id)
                    .expect("shaped glyph face must exist in db");
                assert!(
                    face.families
                        .iter()
                        .any(|(name, _)| name == "Symbols Nerd Font Mono"),
                    "U+{:04X} resolved to {:?}, expected embedded Symbols Nerd Font Mono",
                    ch as u32,
                    face.families
                );
                assert!(
                    matches!(face.source, fontdb::Source::Binary(_)),
                    "U+{:04X} must use embedded bytes, got {:?}",
                    ch as u32,
                    face.source
                );
            }
        }
    }

    #[test]
    fn bundled_noto_sans_arabic_exposes_regular_and_bold() {
        let mut config = Config::default();
        config.mutate();
        let mut font_system = config.terminal.font_family.font_system().borrow_mut();
        let metrics = Metrics::new(15.0, 18.0);
        let perso_family = config
            .terminal
            .font_family
            .perso_arabic
            .as_deref()
            .unwrap_or("Noto Sans Arabic");
        assert_eq!(perso_family, "Noto Sans Arabic");
        let base = cosmic_text::Attrs::new().family(cosmic_text::Family::Name(perso_family));
        for (weight, expected_ps_name) in [
            (cosmic_text::Weight::NORMAL, "NotoSansArabic-Regular"),
            (cosmic_text::Weight::BOLD, "NotoSansArabic-Bold"),
        ] {
            let mut buffer = Buffer::new(&mut font_system, metrics);
            buffer.set_text("سلام", &base.clone().weight(weight), Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut font_system, false);
            let glyph = &buffer.layout_runs().next().expect("Arabic run").glyphs[0];
            let face = font_system
                .db()
                .face(glyph.font_id)
                .expect("glyph face must exist");
            assert!(
                face.families
                    .iter()
                    .any(|(name, _)| name == "Noto Sans Arabic"),
                "default Persian/Arabic fallback must use Noto Sans Arabic, got {:?}",
                face.families
            );
            assert_eq!(face.post_script_name, expected_ps_name);
            assert!(matches!(face.source, fontdb::Source::Binary(_)));
        }
    }

    #[test]
    fn bundled_jetbrains_mono_exposes_all_four_styles() {
        let mut config = Config::default();
        config.mutate();
        let mut font_system = config.terminal.font_family.font_system().borrow_mut();
        let base_attrs = config.terminal.font_family.attrs();
        let metrics = Metrics::new(15.0, 18.0);
        let cases = [
            (
                false,
                false,
                cosmic_text::Style::Normal,
                cosmic_text::Weight::NORMAL,
            ),
            (
                true,
                false,
                cosmic_text::Style::Normal,
                cosmic_text::Weight::BOLD,
            ),
            (
                false,
                true,
                cosmic_text::Style::Italic,
                cosmic_text::Weight::NORMAL,
            ),
            (
                true,
                true,
                cosmic_text::Style::Italic,
                cosmic_text::Weight::BOLD,
            ),
        ];
        for (bold, italic, expected_style, expected_weight) in cases {
            let mut attrs = base_attrs.clone();
            if bold {
                attrs = attrs.weight(cosmic_text::Weight::BOLD);
            }
            if italic {
                attrs = attrs.style(cosmic_text::Style::Italic);
            }
            let mut buffer = Buffer::new(&mut font_system, metrics);
            buffer.set_text("M", &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut font_system, false);
            let glyph = &buffer.layout_runs().next().expect("shaped run").glyphs[0];
            let face = font_system
                .db()
                .face(glyph.font_id)
                .expect("glyph face must exist");
            assert_eq!(face.style, expected_style);
            assert_eq!(face.weight, expected_weight);
            assert!(
                face.families
                    .iter()
                    .any(|(name, _)| name == "JetBrains Mono"),
                "expected JetBrains Mono face, got {:?}",
                face.families
            );
            assert!(
                matches!(face.source, fontdb::Source::Binary(_)),
                "default font must come from embedded bytes, not a system file"
            );
        }
    }

    #[test]
    fn mutate_shapes_nerd_font_icons_with_preferred_non_mono_face() {
        let mut config = Config::default();
        config.mutate();
        let attrs = config.terminal.font_family.attrs();
        let mut font_system = config.terminal.font_family.font_system().borrow_mut();

        let nerd_families: HashSet<String> = font_system
            .db()
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .filter(|name| name.to_ascii_lowercase().contains("nerd font"))
            .collect();
        if nerd_families.is_empty() {
            return;
        }

        let has_non_mono = nerd_families.iter().any(|name| is_plain_nerd_font(name));
        let icon_codepoints = ['\u{f09b}', '\u{e73c}', '\u{e7a8}', '\u{f179}'];

        for ch in icon_codepoints {
            let text = ch.to_string();
            let mut buffer = Buffer::new(&mut font_system, Metrics::new(15.0, 18.0));
            buffer.set_text(&text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut font_system, false);
            let glyph = buffer
                .layout_runs()
                .next()
                .and_then(|run| run.glyphs.first())
                .expect("Nerd Font icon must shape to a glyph");
            assert_ne!(
                glyph.glyph_id, 0,
                "U+{:04X} must resolve to a real glyph, not .notdef",
                ch as u32
            );
            let face = font_system
                .db()
                .face(glyph.font_id)
                .expect("shaped glyph font id must exist in db");
            let family = &face.families[0].0;
            assert!(
                nerd_families.contains(family),
                "U+{:04X} resolved to {family:?}, expected a Nerd Font family",
                ch as u32
            );
            if has_non_mono {
                assert!(
                    is_plain_nerd_font(family),
                    "U+{:04X} must prefer the non-Mono Nerd Font face, got {family:?}",
                    ch as u32
                );
            }
        }
    }

    #[test]
    fn tab_restore_history_defaults_and_parses_none_pinned_all() {
        assert_eq!(TabRestoreHistory::default(), TabRestoreHistory::Pinned);
        assert_eq!(Tab::default().restore_history, TabRestoreHistory::Pinned);

        assert!(!TabRestoreHistory::None.includes(true));
        assert!(!TabRestoreHistory::None.includes(false));
        assert!(TabRestoreHistory::Pinned.includes(true));
        assert!(!TabRestoreHistory::Pinned.includes(false));
        assert!(TabRestoreHistory::All.includes(true));
        assert!(TabRestoreHistory::All.includes(false));

        for (yaml, expected) in [
            ("restore_history: none\n", TabRestoreHistory::None),
            ("restore_history: pinned\n", TabRestoreHistory::Pinned),
            ("restore_history: all\n", TabRestoreHistory::All),
            ("position: bottom\n", TabRestoreHistory::Pinned),
        ] {
            let tab: Tab = serde_saphyr::from_str(yaml).unwrap();
            assert_eq!(tab.restore_history, expected, "yaml: {yaml:?}");
        }
    }

    #[test]
    fn nerd_font_fallback_ranks_plain_then_mono_then_propo_and_dedups() {
        let families = [
            "Hack Nerd Font Propo",
            "Menlo",
            "Hack Nerd Font",
            "Hack Nerd Font Mono",
            "Hack Nerd Font Mono",
            "JetBrainsMono Nerd Font",
        ];
        assert_eq!(
            rank_nerd_font_families(families),
            [
                "Hack Nerd Font",
                "JetBrainsMono Nerd Font",
                "Hack Nerd Font Mono",
                "Hack Nerd Font Propo",
            ]
        );
    }
}
