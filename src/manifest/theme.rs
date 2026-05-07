#![allow(unused_variables, dead_code)]

use crate::color::Color;
use serde::Deserialize;
use std::ops::Deref;

#[derive(Debug, Clone)]
pub enum Theme {
    Builtin(&'static ThemeSpec),
    Owned(ThemeSpec),
}

#[derive(Deserialize, Clone, Debug)]
pub struct ThemeSpec {
    pub palettes: Palettes,
    pub surface: Surface,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Palettes {
    pub normal: Palette,
    pub bright: Palette,
}

#[derive(Deserialize, Clone, Debug)]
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

#[derive(Deserialize, Clone, Debug)]
pub struct Surface {
    pub primary: TextColor,
    pub selection: TextColor,
    pub cursor: TextColor,
}

#[derive(Deserialize, Clone, Debug)]
pub struct TextColor {
    pub background: Color,
    pub foreground: Color,
}

impl Default for ThemeSpec {
    fn default() -> Self {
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

impl Deref for Theme {
    type Target = ThemeSpec;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Builtin(theme) => *theme,
            Self::Owned(theme) => theme,
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::Owned(ThemeSpec::default())
    }
}
