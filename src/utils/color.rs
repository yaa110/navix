#![allow(unused_variables, dead_code)]

use std::{
    str::FromStr,
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Deserializer, de::Error};

/// Whether the active render surface uses an sRGB format.
///
/// Written once during WGPU surface/engine initialization, read by color conversion
/// and texture format selection. Uses atomics to avoid `static mut` UB.
pub static SRGB_SUPPORTED: AtomicBool = AtomicBool::new(true);

/// Represents an RGBA color with sRGB components in `[0.0, 1.0]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Color {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

impl Color {
    /// Creates a new color from 8-bit sRGB components.
    pub fn new(red: u8, green: u8, blue: u8, alpha: f32) -> Self {
        Self {
            red: red as f32 / 255.0,
            green: green as f32 / 255.0,
            blue: blue as f32 / 255.0,
            alpha,
        }
    }

    fn srgb_to_linear_f32(s: f32) -> f32 {
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
}

impl FromStr for Color {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let hex = s.strip_prefix('#').unwrap_or(s);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(anyhow::anyhow!("hex color must be 6 hex characters long"));
        }

        let raw =
            u32::from_str_radix(hex, 16).map_err(|_| anyhow::anyhow!("invalid hex string"))?;
        Ok(Color::new(
            ((raw >> 16) & 0xff) as u8,
            ((raw >> 8) & 0xff) as u8,
            (raw & 0xff) as u8,
            1.0,
        ))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .as_str()
            .parse()
            .map_err(D::Error::custom)
    }
}

impl From<Color> for [f32; 4] {
    fn from(c: Color) -> Self {
        if SRGB_SUPPORTED.load(Ordering::Relaxed) {
            [
                Color::srgb_to_linear_f32(c.red),
                Color::srgb_to_linear_f32(c.green),
                Color::srgb_to_linear_f32(c.blue),
                c.alpha,
            ]
        } else {
            [c.red, c.green, c.blue, c.alpha]
        }
    }
}

impl From<&Color> for [f32; 4] {
    fn from(c: &Color) -> Self {
        if SRGB_SUPPORTED.load(Ordering::Relaxed) {
            [
                Color::srgb_to_linear_f32(c.red),
                Color::srgb_to_linear_f32(c.green),
                Color::srgb_to_linear_f32(c.blue),
                c.alpha,
            ]
        } else {
            [c.red, c.green, c.blue, c.alpha]
        }
    }
}
