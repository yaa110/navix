use std::{cell::RefCell, collections::HashMap, time::Duration};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight};
use duration_str::deserialize_duration;
use serde::Deserialize;

use crate::{
    color::Color,
    manifest::{Keymap, Kind, Spec, Theme},
};

/// Root configuration structure.
#[derive(Deserialize, Debug)]
#[serde(default)]
pub struct Config {
    pub theme: ColorTheme,
    pub keymap: Keymap,
    pub appearance: Appearance,
    pub scale_factor: f64,
    pub window: Window,
    pub tab: Tab,
    pub pane: Pane,
    pub terminal: Terminal,
}

/// System-wide appearance mode.
#[derive(Deserialize, Debug, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Dark,
    Light,
    #[default]
    System,
}

/// Theme configuration for dark and light modes.
#[derive(Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct ColorTheme {
    pub dark: Theme,
    pub light: Theme,
}

/// Window-specific configuration.
#[derive(Deserialize, Debug)]
#[serde(default)]
pub struct Window {
    pub decorations: Decorations,
    pub toolbar: bool,
    pub maximized: bool,
}

/// Window decoration style.
#[derive(Deserialize, Debug, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Decorations {
    #[default]
    Custom,
    Hidden,
    Native,
}

/// Tab-specific configuration.
#[derive(Deserialize, Debug, Default)]
#[serde(default)]
pub struct Tab {
    pub new_position: TabPosition,
}

/// Position where new tabs are created.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TabPosition {
    Last,
    #[default]
    Next,
    Previous,
    First,
}

/// Pane-specific configuration.
#[derive(Deserialize, Debug)]
#[serde(default)]
pub struct Pane {
    pub border: PaneBorderStyle,
    pub focused_color: Tint,
    pub resize_step: usize,
    pub padding: f32,
    pub equalize_mode: PaneEqualizeMode,
}

/// Style of pane borders.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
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
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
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
#[derive(Deserialize, Debug)]
#[serde(default)]
pub struct Terminal {
    /// The shell command to execute for each pane.
    pub shell: Option<Shell>,
    /// Size of scrollback buffer in bytes.
    pub scrollback_size: u64,
    /// Monospace fonts for the terminal.
    pub font_family: FontFamily,
    /// Base font size in logical pixels. Can be temporarily adjusted by
    /// keyboard shortcuts and resets to this value on config reload.
    pub font_size: f32,
    /// Determines cursor shape and settings.
    pub cursor: Cursor,
}

#[derive(Deserialize, Debug)]
#[serde(default)]
pub struct Cursor {
    pub shape: CursorShape,
    pub blink: bool,
    #[serde(deserialize_with = "deserialize_duration")]
    pub blink_interval: Duration,
    pub thickness: f32,
    pub unfocused: UnfocusedCursorShape,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CursorShape {
    Block,
    #[default]
    Beam,
    Underline,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum UnfocusedCursorShape {
    Hidden,
    #[default]
    Hollow,
    Steady,
}

/// The font families for different languages.
#[derive(Deserialize, Debug, Default)]
#[serde(default)]
pub struct FontFamily {
    pub perso_arabic: Option<String>,
    pub latin: Option<String>,
    pub cjk: Option<String>,
    #[serde(skip)]
    font_system: Option<RefCell<FontSystem>>,
}

/// Shell command and attributes to run on each pane.
#[derive(Deserialize, Debug)]
#[serde(default)]
pub struct Shell {
    /// The full path to the executable.
    pub command: String,
    /// List of arguments to run the executable.
    pub args: Vec<String>,
    /// List of environmrnt variables to set in the shell.
    pub envs: HashMap<String, String>,
    /// The integration script to be injected in the command.
    pub integration: ShellIntegrationName,
    /// Determines whether to prefix the first argument (argv[0]) with a "-"
    /// when launching the executable. This is typically used to signal  to
    /// shells that they are being run as a "login shell."
    /// For example, If true, 'zsh' will be executed with an argv[0] of "-zsh".
    pub login: bool,
}

/// Integration scripts to be injected to the shell.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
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
            font_family: FontFamily::default(),
            font_size: 14.0,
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
#[derive(Deserialize, Debug, Default, PartialEq)]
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
            },
            tab: Tab {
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
                font_family: FontFamily::default(),
                font_size: 14.0,
                cursor: Cursor::default(),
            },
        }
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
