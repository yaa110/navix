#![allow(unused_variables, dead_code)]

use crate::color::Color;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub enum Theme {
    Builtin(&'static ThemeSpec),
    Owned(Box<ThemeSpec>),
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct ThemeSpec {
    pub palettes: Palettes,
    pub surface: Surface,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Palettes {
    pub normal: Palette,
    pub bright: Palette,
}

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

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Surface {
    pub primary: TextColor,
    pub selection: TextColor,
    pub cursor: TextColor,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct TextColor {
    pub background: Color,
    pub foreground: Color,
}
