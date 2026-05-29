use std::{fs, path::Path};

use serde::Deserialize;
use serde_saphyr::DuplicateKeyPolicy;

use crate::manifest::Kind;

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct Manifest<T>
where
    T: Spec,
{
    pub version: String,
    pub kind: Kind,
    #[serde(bound = "")]
    pub spec: T,
}

/// Common trait for all versioned manifest files.
pub trait Spec: for<'a> Deserialize<'a> + Default {
    /// Returns the expected manifest kind.
    fn kind() -> Kind;

    /// Loads and validates a manifest file from the given path.
    fn new<P>(path: P) -> anyhow::Result<Self>
    where
        P: AsRef<Path>,
    {
        let content = fs::read_to_string(path)?;
        let mut manifest: Manifest<Self> = serde_saphyr::from_str_with_options(
            &content,
            serde_saphyr::options! {
                duplicate_keys: DuplicateKeyPolicy::LastWins,
                legacy_octal_numbers: false,
                strict_booleans: true,
            },
        )?;

        if manifest.kind == Self::kind() {
            manifest.spec.mutate();
            Ok(manifest.spec)
        } else {
            Err(anyhow::anyhow!("kind must be {:?}", Self::kind()))
        }
    }

    fn mutate(&mut self) {}
}
