use anyhow::Result;
pub mod app;
pub mod filter;
pub(crate) mod format;
pub mod host;
pub mod keymap_editor;
pub(crate) mod mount_editor;
pub mod palette;
pub mod save;
pub(crate) mod theme_picker;
pub mod validate;
#[cfg(test)]
mod validate_tests;

pub use host::{ActionOutcome, CategoryAction, Host, KeymapData, KeymapEntry, ThemePreview};
use navix_schema::ConfigMeta;
pub use save::save_config;

/// Runs the fullscreen `navix config` settings TUI for the given config path,
/// using the schema metadata provided by `C` and the manifest lookups
/// provided by `H`.
pub fn run_config_tui<C: ConfigMeta, H: Host>(conf_path: &str) -> Result<()> {
    app::run::<H>(conf_path, &C::fields(), &H::categories())
}
