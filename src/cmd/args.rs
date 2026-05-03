use clap::{Parser, Subcommand};
use directories::ProjectDirs;

#[derive(Parser)]
#[command(version, about, long_about = None)]
pub struct Args {
    #[arg(short, long, value_name = "PATH", default_value_t = Self::default_config_path())]
    pub config: String,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    // TODO
}

impl Args {
    fn default_config_path() -> String {
        ProjectDirs::from("org", "navixterm", env!("CARGO_PKG_NAME"))
            .and_then(|dirs| dirs.config_dir().to_str().map(String::from))
            .unwrap_or_default()
    }
}
