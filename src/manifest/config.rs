use crate::manifest::{Keymap, Kind, Spec, Theme};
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
    pub border: PaneBorder,
    pub focused_border: Option<PaneBorder>,
    pub resize_step: usize,
    pub padding: usize,
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PaneBorder {
    Frame,   // Box + Title.
    Outline, // Box only.
    #[default]
    Compact, // Lines only.
    Borderless, // No borders.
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
                border: PaneBorder::default(),
                focused_border: None,
                resize_step: 16,
                padding: 16,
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
