use anyhow::{Context, Result, anyhow};
use serde_json::Value;

pub const UBUNTU_STREAMS_URL: &str =
    "https://cloud-images.ubuntu.com/releases/streams/v1/com.ubuntu.cloud:released:download.json";
pub const UBUNTU_BASE_URL: &str = "https://cloud-images.ubuntu.com/releases/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageDescriptor {
    pub version: String,
    pub arch: String,
    pub url: String,
    pub expected_sha256: Option<String>,
}

/// Resolves the latest supported Ubuntu Server LTS image for `arch` (`"arm64"` or `"amd64"`)
/// from official Ubuntu SimpleStreams JSON.
pub fn parse_ubuntu_latest_lts(streams_json: &str, arch: &str) -> Result<ImageDescriptor> {
    let root: Value =
        serde_json::from_str(streams_json).context("invalid Ubuntu SimpleStreams JSON")?;
    let products = root
        .get("products")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("Ubuntu SimpleStreams JSON missing `products`"))?;

    let mut best: Option<((u32, u32), String, ImageDescriptor)> = None;
    for product in products.values() {
        let p_arch = product.get("arch").and_then(Value::as_str).unwrap_or("");
        if p_arch != arch {
            continue;
        }
        let supported = product
            .get("supported")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !supported {
            continue;
        }
        let title = product
            .get("release_title")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !title.contains("LTS") {
            continue;
        }
        let version_str = product.get("version").and_then(Value::as_str).unwrap_or("");
        let Some(ver_key) = parse_version_pair(version_str) else {
            continue;
        };
        let Some(versions) = product.get("versions").and_then(Value::as_object) else {
            continue;
        };
        let Some((build_id, disk)) = versions
            .iter()
            .filter_map(|(id, build)| {
                let items = build.get("items").and_then(Value::as_object)?;
                let disk = items.get("disk1.img").or_else(|| items.get("disk.img"))?;
                disk.get("path").and_then(Value::as_str)?;
                disk.get("sha256").and_then(Value::as_str)?;
                Some((id, disk))
            })
            .max_by(|a, b| a.0.cmp(b.0))
        else {
            continue;
        };
        let Some(rel_path) = disk.get("path").and_then(Value::as_str) else {
            continue;
        };
        let Some(sha256) = disk.get("sha256").and_then(Value::as_str) else {
            continue;
        };

        let url = format!("{UBUNTU_BASE_URL}{}", rel_path.trim_start_matches('/'));
        let desc = ImageDescriptor {
            version: version_str.to_owned(),
            arch: arch.to_owned(),
            url,
            expected_sha256: Some(sha256.to_ascii_lowercase()),
        };

        let replace = match &best {
            None => true,
            Some((best_ver, best_build, _)) => {
                ver_key > *best_ver || (ver_key == *best_ver && *build_id > *best_build)
            },
        };
        if replace {
            best = Some((ver_key, build_id.clone(), desc));
        }
    }

    best.map(|(_, _, desc)| desc)
        .ok_or_else(|| anyhow!("no Ubuntu LTS cloud image found for architecture `{arch}`"))
}

/// Builds a direct-download descriptor for a user-configured `download_url`.
pub fn descriptor_for_direct_url(url: &str, arch: &str) -> ImageDescriptor {
    let version = extract_ubuntu_version_from_url(url).unwrap_or_else(|| "custom-url".to_owned());
    ImageDescriptor {
        version,
        arch: arch.to_owned(),
        url: url.trim().to_owned(),
        expected_sha256: None,
    }
}

fn extract_ubuntu_version_from_url(url: &str) -> Option<String> {
    let file = url.rsplit('/').next()?;
    let bytes = file.as_bytes();
    for i in 0..bytes.len().saturating_sub(4) {
        if bytes[i].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2] == b'.'
            && bytes[i + 3].is_ascii_digit()
            && bytes[i + 4].is_ascii_digit()
        {
            return Some(file[i..i + 5].to_owned());
        }
    }
    None
}

fn parse_version_pair(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}
