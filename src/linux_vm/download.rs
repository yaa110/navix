use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    time::Instant,
};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256, Sha512};

use crate::{
    linux_vm::{
        catalog::{
            ALPINE_RELEASES_YAML_URL, ChecksumAlgo, ImageDescriptor, UBUNTU_STREAMS_URL,
            parse_alpine_latest_cloud, parse_ubuntu_latest_lts,
        },
        paths::host_arch_slug,
        protocol::DownloadProgress,
    },
    manifest::LinuxDistro,
};

pub fn resolve_official_image(distro: LinuxDistro) -> Result<ImageDescriptor> {
    let arch = host_arch_slug();
    match distro {
        LinuxDistro::Ubuntu => {
            let body = fetch_text(UBUNTU_STREAMS_URL)
                .context("failed to query official Ubuntu cloud image catalog")?;
            parse_ubuntu_latest_lts(&body, arch)
        },
        LinuxDistro::Alpine => {
            let body = fetch_text(ALPINE_RELEASES_YAML_URL)
                .context("failed to query official Alpine Linux cloud release catalog")?;
            parse_alpine_latest_cloud(&body, arch)
        },
        LinuxDistro::Custom => bail!("custom images are not downloaded from a catalog"),
    }
}

fn fetch_text(url: &str) -> Result<String> {
    let mut response = ureq::get(url)
        .header("User-Agent", concat!("navix/", env!("CARGO_PKG_VERSION")))
        .call()
        .with_context(|| format!("HTTP GET failed for {url}"))?;
    response
        .body_mut()
        .read_to_string()
        .with_context(|| format!("failed to read HTTP body from {url}"))
}

/// Downloads `desc.url` into `dst_path` atomically while verifying its official
/// SHA-256 or SHA-512 checksum and emitting streaming progress updates.
pub fn download_and_verify<F>(
    desc: &ImageDescriptor,
    dst_path: &Path,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(DownloadProgress),
{
    if let Some(parent) = dst_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let part_path = dst_path.with_extension("part");
    let _ = fs::remove_file(&part_path);

    let mut response = ureq::get(&desc.url)
        .header("User-Agent", concat!("navix/", env!("CARGO_PKG_VERSION")))
        .call()
        .with_context(|| format!("failed to download {}", desc.url))?;

    let total_bytes = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let mut reader = response.body_mut().as_reader();
    let mut file = File::create(&part_path)
        .with_context(|| format!("failed to create {}", part_path.display()))?;

    let mut sha256 = matches!(desc.checksum_algo, ChecksumAlgo::Sha256).then(Sha256::new);
    let mut sha512 = matches!(desc.checksum_algo, ChecksumAlgo::Sha512).then(Sha512::new);

    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    on_progress(DownloadProgress {
        downloaded_bytes: 0,
        total_bytes,
        bytes_per_sec: 0,
    });

    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("download interrupted for {}", desc.url))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        if let Some(h) = sha256.as_mut() {
            h.update(&buf[..n]);
        }
        if let Some(h) = sha512.as_mut() {
            h.update(&buf[..n]);
        }
        downloaded += n as u64;

        if last_emit.elapsed().as_millis() >= 120 {
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            on_progress(DownloadProgress {
                downloaded_bytes: downloaded,
                total_bytes,
                bytes_per_sec: (downloaded as f64 / elapsed) as u64,
            });
            last_emit = Instant::now();
        }
    }

    file.flush()?;
    drop(file);

    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    on_progress(DownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        bytes_per_sec: (downloaded as f64 / elapsed) as u64,
    });

    let actual_hex = if let Some(h) = sha256 {
        hex_lower(&h.finalize())
    } else if let Some(h) = sha512 {
        hex_lower(&h.finalize())
    } else {
        String::new()
    };

    if !desc.checksum_hex.is_empty() && actual_hex != desc.checksum_hex {
        let _ = fs::remove_file(&part_path);
        bail!(
            "checksum mismatch for {}: expected {}, got {}",
            desc.url,
            desc.checksum_hex,
            actual_hex
        );
    }

    fs::rename(&part_path, dst_path)
        .with_context(|| format!("failed to finalize {}", dst_path.display()))?;
    Ok(())
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}
