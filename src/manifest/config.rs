use std::path::Path;

use crate::manifest::{Kind, Spec, Theme};
use serde::{Deserialize, Deserializer};

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    // one of: builtin theme name or a file path.
    #[serde(deserialize_with = "Config::deserialize_theme")]
    pub theme: Theme,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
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
