pub mod app;
pub mod filter;
#[cfg(test)]
mod filter_tests;
pub mod save;
#[cfg(test)]
pub mod tests;
pub mod validate;
#[cfg(test)]
mod validate_tests;

pub use save::save_config;

use zepix_schema::ConfigMeta as _;

use crate::manifest::Config;

/// Runs the `zepix config` settings TUI for the given config path.
pub fn run_config_tui(conf_path: &str) -> anyhow::Result<()> {
    app::run(conf_path, &Config::fields(), &Config::categories())
}
