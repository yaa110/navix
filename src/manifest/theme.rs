#![allow(unused_variables, dead_code)]

use serde::Deserialize;

use crate::color::Color;

/// Represents a UI color scheme.
#[derive(Debug, Clone, PartialEq)]
pub enum Theme {
    /// Statically-linked builtin theme.
    Builtin(&'static ThemeSpec),
    /// User-defined theme loaded from a file.
    Owned(Box<ThemeSpec>),
}

/// Root specification of a theme.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct ThemeSpec {
    pub palettes: Palettes,
    pub surface: Surface,
}

/// Color palettes for terminal content.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Palettes {
    pub normal: Palette,
    pub bright: Palette,
}

/// Standard 8-color palette.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Palette {
    pub black: Color,
    pub red: Color,
    pub green: Color,
    pub yellow: Color,
    pub blue: Color,
    pub magenta: Color,
    pub cyan: Color,
    pub white: Color,
}

/// Colors for main UI surfaces.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Surface {
    pub primary: TextColor,
    pub selection: TextColor,
    pub cursor: TextColor,
}

/// Foreground and background color pair.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct TextColor {
    pub background: Color,
    pub foreground: Color,
}
