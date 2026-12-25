use clap::{Parser, Subcommand};
use directories::ProjectDirs;

/// Command-line arguments for the terminal emulator.
#[derive(Parser)]
#[command(version, about, long_about = None)]
pub struct Args {
    /// Path to the configuration file.
    #[arg(short, long, value_name = "PATH", default_value_t = Self::default_config_path())]
    pub config: String,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Start the Navix terminal emulator.
    Run {
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
    },
    /// Edit the configuration in an interactive terminal UI.
    Config {
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
    },
    /// Print the Navix version.
    Version,
}

impl Args {
    /// Returns the default OS-specific configuration path.
    pub fn default_config_path() -> String {
        ProjectDirs::from("org", env!("CARGO_PKG_NAME"), "term")
            .and_then(|dirs| {
                dirs.config_dir()
                    .join(concat![env!("CARGO_PKG_NAME"), ".yaml"])
                    .to_str()
                    .map(String::from)
            })
            .unwrap_or_else(|| format!("{}.yaml", env!("CARGO_PKG_NAME")))
    }
}
