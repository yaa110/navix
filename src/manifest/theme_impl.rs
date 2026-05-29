use std::ops::Deref;

use serde::Deserialize;

use crate::{
    color::Color,
    manifest::{Kind, Palette, Palettes, Spec, Surface, TextColor, Theme, ThemeSpec},
};

include!(concat!(env!("OUT_DIR"), "/themes_generated.rs"));

impl Spec for ThemeSpec {
    fn kind() -> Kind {
        Kind::Theme
    }
}

impl Default for ThemeSpec {
    fn default() -> Self {
        THEME_0X96F.clone()
    }
}

impl<'de> Deserialize<'de> for Theme {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let name = String::deserialize(deserializer)?;
        Ok(Self::load(name.as_str()))
    }
}

impl Theme {
    /// Loads a theme by name (builtin) or file path.
    pub fn load(name: &str) -> Theme {
        load_theme(name)
            .map(Theme::Builtin)
            .ok_or(())
            .or_else(|_| ThemeSpec::new(name).map(|s| Theme::Owned(Box::new(s))))
            .map_err(|err| {
                tracing::warn!(
                    error = %err, name,
                    "failed to load theme, falling back to the default theme"
                );
            })
            .unwrap_or_else(|_| Theme::Owned(Box::default()))
    }

    /// Returns a list of all builtin theme names.
    pub fn all() -> &'static [&'static str] {
        THEME_NAMES
    }

    /// Returns the default light theme.
    pub fn default_light() -> Self {
        Theme::Builtin(&THEME_GITHUB_LIGHT_DEFAULT)
    }

    /// Returns the default dark theme.
    pub fn default_dark() -> Self {
        Theme::Builtin(&THEME_MONOKAI_CE_SPECTRUM)
    }
}

impl Deref for Theme {
    type Target = ThemeSpec;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Builtin(theme) => theme,
            Self::Owned(theme) => theme,
        }
    }
}
