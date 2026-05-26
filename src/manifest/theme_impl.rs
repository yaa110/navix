use crate::color::Color;
use crate::manifest::{Kind, Palette, Palettes, Spec, Surface, TextColor, Theme, ThemeSpec};
use serde::Deserialize;
use std::ops::Deref;

include!(concat!(env!("OUT_DIR"), "/themes_generated.rs"));

impl Spec for ThemeSpec {
    fn kind() -> Kind {
        Kind::Theme
    }
}

impl Default for ThemeSpec {
    fn default() -> Self {
        Self::default_dark()
    }
}

impl ThemeSpec {
    /// Returns the default light theme specification.
    pub fn default_light() -> Self {
        Self {
            palettes: Palettes {
                normal: Palette {
                    black: Color::new(250, 244, 242, 1.0),
                    red: Color::new(225, 71, 117, 1.0),
                    green: Color::new(38, 157, 105, 1.0),
                    yellow: Color::new(204, 122, 10, 1.0),
                    blue: Color::new(225, 96, 50, 1.0),
                    magenta: Color::new(112, 88, 190, 1.0),
                    cyan: Color::new(28, 140, 168, 1.0),
                    white: Color::new(41, 36, 42, 1.0),
                },
                bright: Palette {
                    black: Color::new(165, 159, 160, 1.0),
                    red: Color::new(225, 71, 117, 1.0),
                    green: Color::new(38, 157, 105, 1.0),
                    yellow: Color::new(204, 122, 10, 1.0),
                    blue: Color::new(225, 96, 50, 1.0),
                    magenta: Color::new(112, 88, 190, 1.0),
                    cyan: Color::new(28, 140, 168, 1.0),
                    white: Color::new(41, 36, 42, 1.0),
                },
            },
            surface: Surface {
                primary: TextColor {
                    background: Color::new(250, 244, 242, 1.0),
                    foreground: Color::new(41, 36, 42, 1.0),
                },
                selection: TextColor {
                    background: Color::new(191, 185, 186, 1.0),
                    foreground: Color::new(41, 36, 42, 1.0),
                },
                cursor: TextColor {
                    background: Color::new(112, 107, 110, 1.0),
                    foreground: Color::new(163, 158, 161, 1.0),
                },
            },
        }
    }

    /// Returns the default dark theme specification.
    pub fn default_dark() -> Self {
        Self {
            palettes: Palettes {
                normal: Palette {
                    black: Color::new(34, 34, 34, 1.0),
                    red: Color::new(252, 97, 141, 1.0),
                    green: Color::new(123, 216, 143, 1.0),
                    yellow: Color::new(252, 229, 102, 1.0),
                    blue: Color::new(253, 147, 83, 1.0),
                    magenta: Color::new(148, 138, 227, 1.0),
                    cyan: Color::new(90, 212, 230, 1.0),
                    white: Color::new(247, 241, 255, 1.0),
                },
                bright: Palette {
                    black: Color::new(105, 103, 108, 1.0),
                    red: Color::new(252, 97, 141, 1.0),
                    green: Color::new(123, 216, 143, 1.0),
                    yellow: Color::new(252, 229, 102, 1.0),
                    blue: Color::new(253, 147, 83, 1.0),
                    magenta: Color::new(148, 138, 227, 1.0),
                    cyan: Color::new(90, 212, 230, 1.0),
                    white: Color::new(247, 241, 255, 1.0),
                },
            },
            surface: Surface {
                primary: TextColor {
                    background: Color::new(34, 34, 34, 1.0),
                    foreground: Color::new(247, 241, 255, 1.0),
                },
                selection: TextColor {
                    background: Color::new(82, 80, 83, 1.0),
                    foreground: Color::new(247, 241, 255, 1.0),
                },
                cursor: TextColor {
                    background: Color::new(186, 182, 192, 1.0),
                    foreground: Color::new(250, 246, 255, 1.0),
                },
            },
        }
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
        Self::Owned(Box::new(ThemeSpec::default_light()))
    }

    /// Returns the default dark theme.
    pub fn default_dark() -> Self {
        Self::Owned(Box::default())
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
