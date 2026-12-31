use std::ops::Deref;

use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, Visitor},
};
use tracing::warn;

use crate::{
    color::Color,
    manifest::{Kind, Palette, Palettes, Spec, Surface, TextColor, Theme, ThemeSetting, ThemeSpec},
};

include!(concat!(env!("OUT_DIR"), "/themes_generated.rs"));

impl Spec for ThemeSpec {
    fn kind() -> Kind {
        Kind::Theme
    }
}

impl ThemeSetting {
    /// Whether this setting follows OS theme.
    pub fn is_inherit(&self) -> bool {
        matches!(self, Self::Inherit)
    }

    /// Resolves the active theme for the current OS theme.
    pub fn resolve(&self, os_dark: bool) -> Theme {
        match self {
            Self::Inherit => Theme::default_for_os(os_dark),
            Self::Theme(theme) => theme.clone(),
        }
    }
}

impl<'de> Deserialize<'de> for ThemeSetting {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ThemeSettingVisitor;

        impl<'de> Visitor<'de> for ThemeSettingVisitor {
            type Value = ThemeSetting;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a theme name, theme path, or Inherit")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                let value = value.trim();
                if value.eq_ignore_ascii_case("inherit") {
                    Ok(ThemeSetting::Inherit)
                } else {
                    Ok(ThemeSetting::Theme(Theme::load(value)))
                }
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                self.visit_str(&value)
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                while map.next_key::<IgnoredAny>()?.is_some() {
                    let _: IgnoredAny = map.next_value()?;
                }
                Ok(ThemeSetting::Inherit)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(ThemeSetting::Inherit)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(ThemeSetting::Inherit)
            }
        }

        deserializer.deserialize_any(ThemeSettingVisitor)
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
        D: Deserializer<'de>,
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
                warn!(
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

    /// Built-in name of the default light theme.
    pub fn default_light_name() -> &'static str {
        "GitHub Light Default"
    }

    /// Returns the adaptive default theme for the OS theme.
    pub fn default_for_os(os_dark: bool) -> Self {
        if os_dark {
            Self::default_dark()
        } else {
            Self::default_light()
        }
    }

    /// Built-in name of the adaptive default theme for the OS theme.
    pub fn default_name_for_os(os_dark: bool) -> &'static str {
        if os_dark {
            Self::default_dark_name()
        } else {
            Self::default_light_name()
        }
    }

    /// Returns the default dark theme.
    pub fn default_dark() -> Self {
        Theme::Builtin(&THEME_ONE_DARK_TWO)
    }

    /// Built-in name of the default dark theme.
    pub fn default_dark_name() -> &'static str {
        "One Dark Two"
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

impl Palettes {
    pub fn from_index(&self, index: u32) -> Option<&Color> {
        Some(match index {
            0 => &self.normal.black,
            1 => &self.normal.red,
            2 => &self.normal.green,
            3 => &self.normal.yellow,
            4 => &self.normal.blue,
            5 => &self.normal.magenta,
            6 => &self.normal.cyan,
            7 => &self.normal.white,
            8 => &self.bright.black,
            9 => &self.bright.red,
            10 => &self.bright.green,
            11 => &self.bright.yellow,
            12 => &self.bright.blue,
            13 => &self.bright.magenta,
            14 => &self.bright.cyan,
            15 => &self.bright.white,
            _ => return None,
        })
    }
}
