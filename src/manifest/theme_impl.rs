use crate::color::Color;
use crate::manifest::{Kind, Palette, Palettes, Spec, Surface, TextColor, Theme, ThemeSpec};

include!(concat!(env!("OUT_DIR"), "/themes_generated.rs"));

impl Spec for ThemeSpec {
    fn kind() -> Kind {
        Kind::Theme
    }
}

impl Theme {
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

    pub fn all() -> &'static [&'static str] {
        THEME_NAMES
    }
}
