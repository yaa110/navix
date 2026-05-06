use serde::de::Error;
use serde::{Deserialize, Serialize};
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
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Default for ThemeSpec {
    fn default() -> Self {
        Self {
            palettes: Palettes {
                normal: Palette {
                    black: Color {
                        red: 34,
                        green: 34,
                        blue: 34,
                    },
                    red: Color {
                        red: 252,
                        green: 97,
                        blue: 141,
                    },
                    green: Color {
                        red: 123,
                        green: 216,
                        blue: 143,
                    },
                    yellow: Color {
                        red: 252,
                        green: 229,
                        blue: 102,
                    },
                    blue: Color {
                        red: 253,
                        green: 147,
                        blue: 83,
                    },
                    magenta: Color {
                        red: 148,
                        green: 138,
                        blue: 227,
                    },
                    cyan: Color {
                        red: 90,
                        green: 212,
                        blue: 230,
                    },
                    white: Color {
                        red: 247,
                        green: 241,
                        blue: 255,
                    },
                },
                bright: Palette {
                    black: Color {
                        red: 105,
                        green: 103,
                        blue: 108,
                    },
                    red: Color {
                        red: 252,
                        green: 97,
                        blue: 141,
                    },
                    green: Color {
                        red: 123,
                        green: 216,
                        blue: 143,
                    },
                    yellow: Color {
                        red: 252,
                        green: 229,
                        blue: 102,
                    },
                    blue: Color {
                        red: 253,
                        green: 147,
                        blue: 83,
                    },
                    magenta: Color {
                        red: 148,
                        green: 138,
                        blue: 227,
                    },
                    cyan: Color {
                        red: 90,
                        green: 212,
                        blue: 230,
                    },
                    white: Color {
                        red: 247,
                        green: 241,
                        blue: 255,
                    },
                },
            },
            surface: Surface {
                primary: TextColor {
                    background: Color {
                        red: 34,
                        green: 34,
                        blue: 34,
                    },
                    foreground: Color {
                        red: 247,
                        green: 241,
                        blue: 255,
                    },
                },
                selection: TextColor {
                    background: Color {
                        red: 82,
                        green: 80,
                        blue: 83,
                    },
                    foreground: Color {
                        red: 247,
                        green: 241,
                        blue: 255,
                    },
                },
                cursor: TextColor {
                    background: Color {
                        red: 186,
                        green: 182,
                        blue: 192,
                    },
                    foreground: Color {
                        red: 250,
                        green: 246,
                        blue: 255,
                    },
                },
            },
        }
    }
}

impl Serialize for Color {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&format!(
            "#{:02x}{:02x}{:02x}",
            self.red, self.green, self.blue
        ))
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
            red: ((raw >> 16) & 0xFF) as u8,
            green: ((raw >> 8) & 0xFF) as u8,
            blue: (raw & 0xFF) as u8,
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
