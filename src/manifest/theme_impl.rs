use crate::manifest::{Color, Kind, Palette, Palettes, Spec, Surface, TextColor, Theme};
use std::ops::Deref;

include!(concat!(env!("OUT_DIR"), "/themes_generated.rs"));

#[derive(Debug, Clone)]
pub enum ThemeData {
    Builtin(&'static Theme),
    Custom(Theme),
}

impl Spec for Theme {
    fn kind() -> Kind {
        Kind::Theme
    }
}

impl Theme {
    pub fn load(name: &str) -> anyhow::Result<ThemeData> {
        load_theme(name)
            .map(ThemeData::Builtin)
            .ok_or_else(|| anyhow::anyhow!("builtin theme not found, name={name}"))
            .or_else(|_| Theme::new(name).map(ThemeData::Custom))
    }

    pub fn all() -> &'static [&'static str] {
        THEME_NAMES
    }
}

impl Deref for ThemeData {
    type Target = Theme;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Builtin(theme) => *theme,
            Self::Custom(theme) => theme,
        }
    }
}
