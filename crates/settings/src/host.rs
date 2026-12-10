//! Host-provided lookups for the settings TUI.
//!
//! The editor is generic over the schema (`ConfigMeta`) but must not depend
//! on the host application's manifest, so everything it cannot own — the enum
//! option registry, the sidebar categories, and the theme list/preview — is
//! supplied through [`Host`].

/// Colors a theme exposes to the preview pane, as 0–255 RGB triples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThemePreview {
    pub background: [u8; 3],
    pub foreground: [u8; 3],
    pub selection_background: [u8; 3],
    pub selection_foreground: [u8; 3],
    pub cursor_background: [u8; 3],
    pub cursor_foreground: [u8; 3],
    /// Normal-intensity palette: black, red, green, yellow, blue, magenta,
    /// cyan, white.
    pub normal: [[u8; 3]; 8],
    /// Bright-intensity palette, in the same order as [`Self::normal`].
    pub bright: [[u8; 3]; 8],
}

/// Application data the settings editor reads but does not own.
pub trait Host {
    /// Option list for a named enum type (`None` when the type is unknown).
    fn enum_variants(type_name: &str) -> Option<&'static [&'static str]>;

    /// Sidebar categories as `(title, dotted field paths)`.
    fn categories() -> Vec<(&'static str, Vec<&'static str>)>;

    /// Built-in theme names, in display order.
    fn theme_names() -> &'static [&'static str];

    /// Preview colors for `name`; hosts fall back to their default theme
    /// when the name is unknown.
    fn theme_preview(name: &str) -> ThemePreview;
}
