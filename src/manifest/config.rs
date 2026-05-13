use std::path::Path;

use crate::manifest::{Kind, Spec, Theme};
use serde::{Deserialize, Deserializer};

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    // one of: builtin theme name or a file path.
    #[serde(deserialize_with = "Config::deserialize_theme")]
    pub theme: Theme,
    pub appearance: Appearance,
    pub scale_factor: f64,
    pub window: Window,
    pub tab: Tab,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Dark,
    Light,
    #[default]
    System,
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
    pub new_position: TabNewPosition,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TabNewPosition {
    End,
    #[default]
    Next,
    Previous,
    Start,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            appearance: Appearance::default(),
            scale_factor: 1.0,
            window: Window {
                decorations: Decorations::default(),
                toolbar: true,
                maximized: true,
            },
            tab: Tab {
                new_position: TabNewPosition::default(),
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
    fn deserialize_theme<'de, D>(deserializer: D) -> Result<Theme, D::Error>
    where
        D: Deserializer<'de>,
    {
        let name = String::deserialize(deserializer)?;
        Ok(Theme::load(name.as_str()))
    }

    pub fn reload<P>(&mut self, path: P) -> anyhow::Result<()>
    where
        P: AsRef<Path>,
    {
        let conf = Self::new(path)?;
        *self = conf;
        Ok(())
    }
}
