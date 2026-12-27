use crate::{
    cmd::Terminal,
    manifest::{Config, Spec as _},
};

/// Entry point for `navix quick-terminal`.
///
/// Refuses to start a GUI event loop when Quick Terminal is disabled or the
/// configuration cannot be read. Lifecycle management is layered on later.
pub fn run_helper(config_path: String) -> anyhow::Result<()> {
    let conf = Config::new(&config_path)?;
    if !conf.quick_terminal.enabled {
        return Ok(());
    }
    Terminal::run_quick(config_path)
}
