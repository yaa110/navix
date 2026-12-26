use std::{cell::RefCell, collections::HashMap, time::Duration};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight};
use duration_str::deserialize_duration;
use navix_macros::ConfigMeta;
use serde::Deserialize;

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
    pub custom_buttons: bool,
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
        description = "Primary monospace font (default Source Code Pro)"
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
            scrollback_size: 2 * 1024 * 1024,
            scroll_speed: 1.0,
            font_family: FontFamily::default(),
            font_size: 15.0,
            ligatures: true,
            copy_on_select: false,
            middle_click_paste: false,
            cursor: Cursor::default(),
        }
    }
}

impl Window {
    /// Returns the current decoration visibility state.
    pub fn decorations_state(&self) -> DecorationsState {
        DecorationsState {
            native: matches!(self.decorations, Decorations::Native),
            custom_buttons: matches!(self.decorations, Decorations::Custom),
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
            },
            pane: Pane {
                border: PaneBorderStyle::default(),
                focused_color: Tint::default(),
                resize_step: 16,
                padding: 8.0,
                equalize_mode: PaneEqualizeMode::default(),
            },
            terminal: Terminal {
                shell: None,
                scrollback_size: 2 * 1024 * 1024,
                scroll_speed: 1.0,
                font_family: FontFamily::default(),
                font_size: 15.0,
                ligatures: true,
                copy_on_select: false,
                middle_click_paste: false,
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
            ("Tabs", vec!["tab.position", "tab.new_position"]),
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
        let mut font_system = FontSystem::new();
        let db = font_system.db_mut();
        db.load_system_fonts();

        if self.terminal.font_family.perso_arabic.is_none() {
            db.load_font_data(include_bytes!("../../fonts/vazir-code/normal.ttf").into());
        }

        if self.terminal.font_family.latin.is_none() {
            db.load_font_data(include_bytes!("../../fonts/source-code-pro/bold-italic.ttf").into());
            db.load_font_data(include_bytes!("../../fonts/source-code-pro/bold.ttf").into());
            db.load_font_data(include_bytes!("../../fonts/source-code-pro/italic.ttf").into());
            db.load_font_data(include_bytes!("../../fonts/source-code-pro/normal.ttf").into());
        }

        self.terminal.font_family.font_system = Some(RefCell::new(font_system));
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
    /// glyph and uses that. Both vazir-code (Persian/Arabic) and source-code-pro
    /// (Latin) are loaded into the database in `Config::mutate()`, so Persian
    /// text in a primarily-latin run will automatically use Vazir Code without
    /// us needing to specify it here.
    pub fn attrs(&self) -> Attrs<'_> {
        Attrs::new().family(Family::Name(
            self.latin.as_deref().unwrap_or("Source Code Pro"),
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
