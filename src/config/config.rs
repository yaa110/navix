use directories::ProjectDirs;
use serde::Deserialize;
use serde_saphyr::DuplicateKeyPolicy;
use std::{env, fs, path::Path};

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

impl Config {
    pub fn new<T>(path: T) -> anyhow::Result<Self>
    where
        T: AsRef<Path>,
    {
        let content = fs::read_to_string(path)?;
        Ok(serde_saphyr::from_str_with_options(
            content.as_str(),
            serde_saphyr::options! {
                duplicate_keys: DuplicateKeyPolicy::LastWins,
                legacy_octal_numbers: false,
                strict_booleans: true,
            },
        )?)
    }

    fn default_log() -> String {
        ProjectDirs::from("org", "navixterm", env!("CARGO_PKG_NAME"))
            .map(|dirs| dirs.data_local_dir().to_path_buf())
            .unwrap_or_else(|| env::temp_dir())
            .join(concat!(env!("CARGO_PKG_NAME"), ".log"))
            .to_str()
            .map(String::from)
            .unwrap_or_default()
    }
}
