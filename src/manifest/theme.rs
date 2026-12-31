use navix_macros::ConfigMeta;
use serde::Deserialize;

use crate::color::Color;

/// Represents a UI color scheme.
#[allow(dead_code)] // The build script compiles this module for ThemeSpec only.
#[derive(Debug, Clone, PartialEq)]
pub enum Theme {
    /// Statically-linked builtin theme.
    Builtin(&'static ThemeSpec),
    /// User-defined theme loaded from a file.
    Owned(Box<ThemeSpec>),
}

/// Theme selection: either inherit the smart default from the OS theme or
/// pin an explicit built-in theme name or theme file path.
#[allow(dead_code)] // The build script compiles this module for ThemeSpec only.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ThemeSetting {
    /// Follow the OS theme using the built-in adaptive default.
    #[default]
    Inherit,
    /// Use an explicitly selected theme.
    Theme(Theme),
}

/// Root specification of a theme.
#[derive(Deserialize, Clone, Debug, PartialEq, ConfigMeta)]
pub struct ThemeSpec {
    #[config(display_name = "Palettes", description = "Terminal color palettes")]
    pub palettes: Palettes,
    #[config(display_name = "Surface", description = "UI surface colors")]
    pub surface: Surface,
}

/// Color palettes for terminal content.
#[derive(Deserialize, Clone, Debug, PartialEq, ConfigMeta)]
pub struct Palettes {
    #[config(
        display_name = "Normal palette",
        description = "Normal intensity colors"
    )]
    pub normal: Palette,
    #[config(
        display_name = "Bright palette",
        description = "Bright intensity colors"
    )]
    pub bright: Palette,
}

/// Standard 8-color palette.
#[derive(Deserialize, Clone, Debug, PartialEq, ConfigMeta)]
pub struct Palette {
    #[config(display_name = "Black", description = "Black palette entry")]
    pub black: Color,
    #[config(display_name = "Red", description = "Red palette entry")]
    pub red: Color,
    #[config(display_name = "Green", description = "Green palette entry")]
    pub green: Color,
    #[config(display_name = "Yellow", description = "Yellow palette entry")]
    pub yellow: Color,
    #[config(display_name = "Blue", description = "Blue palette entry")]
    pub blue: Color,
    #[config(display_name = "Magenta", description = "Magenta palette entry")]
    pub magenta: Color,
    #[config(display_name = "Cyan", description = "Cyan palette entry")]
    pub cyan: Color,
    #[config(display_name = "White", description = "White palette entry")]
    pub white: Color,
}

/// Colors for main UI surfaces.
#[derive(Deserialize, Clone, Debug, PartialEq, ConfigMeta)]
pub struct Surface {
    #[config(display_name = "Primary", description = "Primary text colors")]
    pub primary: TextColor,
    #[config(display_name = "Selection", description = "Selection highlight colors")]
    pub selection: TextColor,
    #[config(display_name = "Cursor", description = "Cursor colors")]
    pub cursor: TextColor,
}

/// Foreground and background color pair.
#[derive(Deserialize, Clone, Debug, PartialEq, ConfigMeta)]
pub struct TextColor {
    #[config(display_name = "Background", description = "Background color")]
    pub background: Color,
    #[config(display_name = "Foreground", description = "Foreground color")]
    pub foreground: Color,
}
