use serde::Deserialize;

/// Enumerates the different types of manifest files.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    /// Main application configuration.
    #[default]
    Config,
    /// Keyboard shortcut mapping.
    Keymap,
    /// UI color scheme.
    Theme,
}
