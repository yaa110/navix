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
        const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
        let path = path.as_ref();
        let meta = fs::metadata(path).map_err(|err| {
            anyhow::anyhow!("failed to read manifest metadata {}: {err}", path.display())
        })?;
        if !meta.is_file() {
            return Err(anyhow::anyhow!(
                "manifest path must be a regular file: {}",
                path.display()
            ));
        }
        if meta.len() > MAX_MANIFEST_BYTES {
            return Err(anyhow::anyhow!(
                "manifest file is too large ({} bytes, max {}): {}",
                meta.len(),
                MAX_MANIFEST_BYTES,
                path.display()
            ));
        }

        let content = fs::read_to_string(path)
            .map_err(|err| anyhow::anyhow!("failed to read manifest {}: {err}", path.display()))?;
        let mut manifest: Manifest<Self> = serde_saphyr::from_str_with_options(
            &content,
            serde_saphyr::options! {
                duplicate_keys: DuplicateKeyPolicy::LastWins,
                legacy_octal_numbers: false,
                strict_booleans: true,
            },
        )
        .map_err(|err| anyhow::anyhow!("failed to parse manifest {}: {err}", path.display()))?;

        if manifest.kind == Self::kind() {
            manifest.spec.mutate();
            Ok(manifest.spec)
        } else {
            Err(anyhow::anyhow!(
                "manifest kind mismatch in {}: expected {:?}, found {:?}",
                path.display(),
                Self::kind(),
                manifest.kind
            ))
        }
    }

    fn mutate(&mut self) {}
}
