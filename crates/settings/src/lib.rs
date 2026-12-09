pub mod app;
pub mod filter;
pub mod save;
pub mod validate;
#[cfg(test)]
mod validate_tests;

pub use save::save_config;
use zepix_schema::ConfigMeta;

/// Runs the fullscreen `zepix config` settings TUI for the given config path
/// using the schema metadata provided by `C`.
pub fn run_config_tui<C: ConfigMeta>(conf_path: &str) -> anyhow::Result<()> {
    app::run(conf_path, &C::fields(), &C::categories())
}
