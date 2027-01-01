use anyhow::{Context, Result, anyhow};
use serde_json::Value;

use crate::manifest::LinuxDistro;

pub const UBUNTU_STREAMS_URL: &str =
    "https://cloud-images.ubuntu.com/releases/streams/v1/com.ubuntu.cloud:released:download.json";
pub const UBUNTU_BASE_URL: &str = "https://cloud-images.ubuntu.com/releases/";
pub const ALPINE_RELEASES_YAML_URL: &str =
    "https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/cloud/latest-releases.yaml";
pub const ALPINE_CLOUD_BASE_URL: &str =
    "https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/cloud/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChecksumAlgo {
    Sha256,
    Sha512,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageDescriptor {
    pub distro: LinuxDistro,
    pub version: String,
    pub arch: String,
    pub url: String,
    pub checksum_algo: ChecksumAlgo,
    pub checksum_hex: String,
}

/// Resolves the latest Ubuntu Server LTS image for `arch` (`"arm64"` or `"amd64"`)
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
        let Some((build_id, latest_build)) = versions.iter().max_by(|a, b| a.0.cmp(b.0)) else {
            continue;
        };
        let Some(items) = latest_build.get("items").and_then(Value::as_object) else {
            continue;
        };
        let Some(disk) = items.get("disk1.img").or_else(|| items.get("disk.img")) else {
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
            distro: LinuxDistro::Ubuntu,
            version: version_str.to_owned(),
            arch: arch.to_owned(),
            url,
            checksum_algo: ChecksumAlgo::Sha256,
            checksum_hex: sha256.to_ascii_lowercase(),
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

/// Resolves the latest stable Alpine Linux `nocloud` UEFI `cloudinit` QCOW2 image
/// for `arch` (`"arm64"` -> `"aarch64"`, `"amd64"` -> `"x86_64"`).
pub fn parse_alpine_latest_cloud(releases_yaml: &str, arch: &str) -> Result<ImageDescriptor> {
    let alpine_arch = match arch {
        "arm64" | "aarch64" => "aarch64",
        "amd64" | "x86_64" => "x86_64",
        other => other,
    };
    let entries: Vec<Value> =
        serde_saphyr::from_str(releases_yaml).context("invalid Alpine cloud releases YAML")?;

    let mut best: Option<((u32, u32, u32), ImageDescriptor)> = None;
    for entry in &entries {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let file = obj
            .get("file")
            .or_else(|| obj.get("image"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !file.ends_with(".qcow2") {
            continue;
        }
        let e_arch = obj.get("arch").and_then(Value::as_str).unwrap_or("");
        let matches_arch = e_arch == alpine_arch || file.contains(alpine_arch);
        if !matches_arch {
            continue;
        }
        let is_nocloud = obj
            .get("cloud")
            .and_then(Value::as_str)
            .is_some_and(|c| c.eq_ignore_ascii_case("nocloud"))
            || file.contains("nocloud");
        let is_uefi = obj
            .get("firmware")
            .and_then(Value::as_str)
            .is_some_and(|f| f.eq_ignore_ascii_case("uefi"))
            || file.contains("uefi");
        let is_cloudinit = obj
            .get("bootstrap")
            .and_then(Value::as_str)
            .is_some_and(|b| b.eq_ignore_ascii_case("cloudinit"))
            || file.contains("cloudinit");
        if !(is_nocloud && is_uefi && is_cloudinit) {
            continue;
        }

        let version = obj
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| extract_alpine_version_from_filename(file))
            .unwrap_or_else(|| "latest".to_owned());
        let (checksum_algo, checksum_hex) =
            if let Some(s) = obj.get("sha512").and_then(Value::as_str) {
                (ChecksumAlgo::Sha512, s.to_ascii_lowercase())
            } else if let Some(s) = obj.get("sha256").and_then(Value::as_str) {
                (ChecksumAlgo::Sha256, s.to_ascii_lowercase())
            } else {
                continue;
            };
        let url = if file.starts_with("http://") || file.starts_with("https://") {
            file.to_owned()
        } else {
            format!("{ALPINE_CLOUD_BASE_URL}{}", file.trim_start_matches('/'))
        };
        let ver_key = parse_version_triple(&version).unwrap_or((0, 0, 0));
        let desc = ImageDescriptor {
            distro: LinuxDistro::Alpine,
            version,
            arch: arch.to_owned(),
            url,
            checksum_algo,
            checksum_hex,
        };
        if best.as_ref().is_none_or(|(bv, _)| ver_key >= *bv) {
            best = Some((ver_key, desc));
        }
    }

    best.map(|(_, desc)| desc).ok_or_else(|| {
        anyhow!("no Alpine nocloud UEFI cloudinit image found for architecture `{alpine_arch}`")
    })
}

fn parse_version_pair(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}

fn parse_version_triple(s: &str) -> Option<(u32, u32, u32)> {
    let mut parts = s.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts
        .next()
        .and_then(|p| p.split('-').next())
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

fn extract_alpine_version_from_filename(file: &str) -> Option<String> {
    let rest = file.split("alpine-").nth(1)?;
    let ver = rest.split('-').next()?;
    (!ver.is_empty()).then(|| ver.to_owned())
}
