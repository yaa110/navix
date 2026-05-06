use crate::manifest::{Kind, Spec};
use directories::ProjectDirs;
use serde::Deserialize;
use std::env;

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    // one of: stderr, stdout, or a file path,
    // set it as empty or "-" to disable logging.
    pub log: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            log: Self::default_log(),
        }
    }
}

impl Spec for Config {
    fn kind() -> Kind {
        Kind::Config
    }
}

impl Config {
    fn default_log() -> String {
        ProjectDirs::from("org", "navixterm", env!("CARGO_PKG_NAME"))
            .map(|dirs| dirs.data_local_dir().to_path_buf())
            .unwrap_or_else(env::temp_dir)
            .join(concat!(env!("CARGO_PKG_NAME"), ".log"))
            .to_str()
            .map(String::from)
            .unwrap_or_default()
    }
}
