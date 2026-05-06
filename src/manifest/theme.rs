use serde::Deserialize;
use serde::de::Error;
use std::ops::Deref;
use std::str::FromStr;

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

#[derive(Clone, Debug)]
pub struct Color {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
}

impl Default for ThemeSpec {
    fn default() -> Self {
        Self {
            palettes: Palettes {
                normal: Palette {
                    black: Color {
                        red: 34 as f32 / 255.0,
                        green: 34 as f32 / 255.0,
                        blue: 34 as f32 / 255.0,
                    },
                    red: Color {
                        red: 252 as f32 / 255.0,
                        green: 97 as f32 / 255.0,
                        blue: 141 as f32 / 255.0,
                    },
                    green: Color {
                        red: 123 as f32 / 255.0,
                        green: 216 as f32 / 255.0,
                        blue: 143 as f32 / 255.0,
                    },
                    yellow: Color {
                        red: 252 as f32 / 255.0,
                        green: 229 as f32 / 255.0,
                        blue: 102 as f32 / 255.0,
                    },
                    blue: Color {
                        red: 253 as f32 / 255.0,
                        green: 147 as f32 / 255.0,
                        blue: 83 as f32 / 255.0,
                    },
                    magenta: Color {
                        red: 148 as f32 / 255.0,
                        green: 138 as f32 / 255.0,
                        blue: 227 as f32 / 255.0,
                    },
                    cyan: Color {
                        red: 90 as f32 / 255.0,
                        green: 212 as f32 / 255.0,
                        blue: 230 as f32 / 255.0,
                    },
                    white: Color {
                        red: 247 as f32 / 255.0,
                        green: 241 as f32 / 255.0,
                        blue: 255 as f32 / 255.0,
                    },
                },
                bright: Palette {
                    black: Color {
                        red: 105 as f32 / 255.0,
                        green: 103 as f32 / 255.0,
                        blue: 108 as f32 / 255.0,
                    },
                    red: Color {
                        red: 252 as f32 / 255.0,
                        green: 97 as f32 / 255.0,
                        blue: 141 as f32 / 255.0,
                    },
                    green: Color {
                        red: 123 as f32 / 255.0,
                        green: 216 as f32 / 255.0,
                        blue: 143 as f32 / 255.0,
                    },
                    yellow: Color {
                        red: 252 as f32 / 255.0,
                        green: 229 as f32 / 255.0,
                        blue: 102 as f32 / 255.0,
                    },
                    blue: Color {
                        red: 253 as f32 / 255.0,
                        green: 147 as f32 / 255.0,
                        blue: 83 as f32 / 255.0,
                    },
                    magenta: Color {
                        red: 148 as f32 / 255.0,
                        green: 138 as f32 / 255.0,
                        blue: 227 as f32 / 255.0,
                    },
                    cyan: Color {
                        red: 90 as f32 / 255.0,
                        green: 212 as f32 / 255.0,
                        blue: 230 as f32 / 255.0,
                    },
                    white: Color {
                        red: 247 as f32 / 255.0,
                        green: 241 as f32 / 255.0,
                        blue: 255 as f32 / 255.0,
                    },
                },
            },
            surface: Surface {
                primary: TextColor {
                    background: Color {
                        red: 34 as f32 / 255.0,
                        green: 34 as f32 / 255.0,
                        blue: 34 as f32 / 255.0,
                    },
                    foreground: Color {
                        red: 247 as f32 / 255.0,
                        green: 241 as f32 / 255.0,
                        blue: 255 as f32 / 255.0,
                    },
                },
                selection: TextColor {
                    background: Color {
                        red: 82 as f32 / 255.0,
                        green: 80 as f32 / 255.0,
                        blue: 83 as f32 / 255.0,
                    },
                    foreground: Color {
                        red: 247 as f32 / 255.0,
                        green: 241 as f32 / 255.0,
                        blue: 255 as f32 / 255.0,
                    },
                },
                cursor: TextColor {
                    background: Color {
                        red: 186 as f32 / 255.0,
                        green: 182 as f32 / 255.0,
                        blue: 192 as f32 / 255.0,
                    },
                    foreground: Color {
                        red: 250 as f32 / 255.0,
                        green: 246 as f32 / 255.0,
                        blue: 255 as f32 / 255.0,
                    },
                },
            },
        }
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(String::deserialize(deserializer)?
            .as_str()
            .parse()
            .map_err(|err: anyhow::Error| D::Error::custom(err.to_string()))?)
    }
}

impl FromStr for Color {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let hex = s.trim_start_matches('#');
        if hex.len() != 6 {
            return Err(anyhow::anyhow!("hex color must be 6 characters long"));
        }

        let raw =
            u32::from_str_radix(hex, 16).map_err(|_| anyhow::anyhow!("invalid hex string"))?;
        Ok(Color {
            red: (((raw >> 16) & 0xFF) as u8) as f32 / 255.0,
            green: (((raw >> 8) & 0xFF) as u8) as f32 / 255.0,
            blue: ((raw & 0xFF) as u8) as f32 / 255.0,
        })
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
