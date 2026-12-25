//! Bridge between the `navix-settings` TUI crate and this application.
//!
//! The settings editor is generic over the schema (`ConfigMeta`) and reads
//! every manifest-owned lookup — the enum option registry, the sidebar
//! categories, and the theme list/preview — through [`navix_settings::Host`],
//! so the crate never depends on `navix` itself.

use navix_settings::{Host, ThemePreview};

use crate::{
    color::Color,
    manifest::{Config, Theme, enum_variants},
};

/// Manifest-backed lookups for the `navix config` editor.
pub struct NavixHost;

impl Host for NavixHost {
    fn enum_variants(type_name: &str) -> Option<&'static [&'static str]> {
        enum_variants(type_name)
    }

    fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
        Config::categories()
    }

    fn theme_names() -> &'static [&'static str] {
        Theme::all()
    }

    fn theme_preview(name: &str) -> ThemePreview {
        let theme = Theme::load(name);
        let n = &theme.palettes.normal;
        let b = &theme.palettes.bright;
        ThemePreview {
            background: to_rgb(&theme.surface.primary.background),
            foreground: to_rgb(&theme.surface.primary.foreground),
            selection_background: to_rgb(&theme.surface.selection.background),
            selection_foreground: to_rgb(&theme.surface.selection.foreground),
            cursor_background: to_rgb(&theme.surface.cursor.background),
            cursor_foreground: to_rgb(&theme.surface.cursor.foreground),
            normal: [
                to_rgb(&n.black),
                to_rgb(&n.red),
                to_rgb(&n.green),
                to_rgb(&n.yellow),
                to_rgb(&n.blue),
                to_rgb(&n.magenta),
                to_rgb(&n.cyan),
                to_rgb(&n.white),
            ],
            bright: [
                to_rgb(&b.black),
                to_rgb(&b.red),
                to_rgb(&b.green),
                to_rgb(&b.yellow),
                to_rgb(&b.blue),
                to_rgb(&b.magenta),
                to_rgb(&b.cyan),
                to_rgb(&b.white),
            ],
        }
    }
}

/// Converts a manifest color to 0–255 RGB components.
fn to_rgb(c: &Color) -> [u8; 3] {
    [
        (c.red.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.green.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}
