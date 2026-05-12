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
}

#[derive(Deserialize, Clone, Debug)]
pub struct Window {
    pub decorations: Decorations,
    pub toolbar: bool,
    pub maximized: bool,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub enum Appearance {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "light")]
    Light,
    #[serde(rename = "dark")]
    Dark,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub enum Decorations {
    #[default]
    #[serde(rename = "custom")]
    Custom,
    #[serde(rename = "native")]
    Native,
    #[serde(rename = "hidden")]
    Hidden,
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
