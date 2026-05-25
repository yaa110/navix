use crate::{
    color::Color,
    manifest::{Keymap, Kind, Spec, Theme},
};
use serde::Deserialize;

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub theme: ColorTheme,
    pub keymap: Keymap,
    pub appearance: Appearance,
    pub scale_factor: f64,
    pub window: Window,
    pub tab: Tab,
    pub pane: Pane,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Dark,
    Light,
    #[default]
    System,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct ColorTheme {
    // one of: builtin theme name or a file path.
    pub dark: Theme,
    pub light: Theme,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Window {
    pub decorations: Decorations,
    pub toolbar: bool,
    pub maximized: bool,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Decorations {
    #[default]
    Custom,
    Hidden,
    Native,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Tab {
    pub new_position: TabPosition,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TabPosition {
    Last,
    #[default]
    Next,
    Previous,
    First,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Pane {
    pub border: PaneBorderStyle,
    pub focused_color: Tint,
    pub resize_step: usize,
    pub padding: usize,
    pub equalize_mode: PaneEqualizeMode,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PaneBorderStyle {
    Frame,   // Box + Title.
    Outline, // Box only.
    #[default]
    Compact, // Lines only.
    Borderless, // No borders.
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PaneEqualizeMode {
    Area,
    #[default]
    Axis,
}

pub struct DecorationsState {
    pub native: bool,
    pub custom_buttons: bool,
    pub toolbar: bool,
}

impl Window {
    pub fn decorations_state(&self) -> DecorationsState {
        DecorationsState {
            native: matches!(self.decorations, Decorations::Native),
            custom_buttons: matches!(self.decorations, Decorations::Custom),
            toolbar: self.toolbar,
        }
    }
}

impl PaneBorderStyle {
    pub fn as_f32(self) -> f32 {
        match self {
            Self::Frame => 0.0,
            Self::Outline => 1.0,
            Self::Compact => 2.0,
            Self::Borderless => 3.0,
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Tint {
    Black,
    Red,
    Green,
    Yellow,
    #[default]
    Blue,
    Magenta,
    Cyan,
    White,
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
                decorations: Decorations::default(),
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
                padding: 16,
                equalize_mode: PaneEqualizeMode::default(),
            },
        }
    }
}

impl Spec for Config {
    fn kind() -> Kind {
        Kind::Config
    }
}

impl Config {
    pub fn theme(&self, is_dark: bool) -> &Theme {
        if is_dark {
            &self.theme.dark
        } else {
            &self.theme.light
        }
    }
}

impl Tint {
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
