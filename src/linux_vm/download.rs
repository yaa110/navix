use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::Path,
    time::Instant,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tracing::{error, warn};

use crate::linux_vm::{
    catalog::{
        ImageDescriptor, UBUNTU_STREAMS_URL, descriptor_for_direct_url, parse_ubuntu_latest_lts,
    },
    paths::{VmPaths, compute_file_sha256, host_arch_slug},
    protocol::DownloadProgress,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct PartMeta {
    url: String,
    version: String,
    expected_sha256: Option<String>,
    total_bytes: Option<u64>,
}

/// Resolves the Ubuntu Server LTS image descriptor (custom direct URL if configured,
/// otherwise official Ubuntu SimpleStreams latest LTS).
pub fn resolve_ubuntu_image(custom_url: Option<&str>) -> Result<ImageDescriptor> {
    let arch = host_arch_slug();
    if let Some(url) = custom_url.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(descriptor_for_direct_url(url, arch));
    }
    let body = fetch_text(UBUNTU_STREAMS_URL)
        .context("failed to query official Ubuntu cloud image catalog")?;
    parse_ubuntu_latest_lts(&body, arch)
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

/// Resumable HTTPS download with SHA-256 verification.
///
/// Reuses an existing `.part` file via HTTP `Range` when it matches the same URL.
/// If checksum verification fails after completion, removes the corrupted `.part`
/// file and retries once from scratch.
pub fn download_and_verify_resumable<F>(
    desc: &ImageDescriptor,
    paths: &VmPaths,
    dst_path: &Path,
    mut on_progress: F,
) -> Result<String>
where
    F: FnMut(DownloadProgress),
{
    let part_path = paths.download_part_path(&desc.arch);
    let meta_path = paths.download_part_meta_path(&desc.arch);
    fs::create_dir_all(&paths.storage_dir)?;

    for attempt in 0..2 {
        download_into_part(desc, &part_path, &meta_path, &mut on_progress)?;

        let actual_sha = compute_file_sha256(&part_path)
            .with_context(|| format!("failed to hash {}", part_path.display()))?;
        if let Some(expected) = desc.expected_sha256.as_deref()
            && !expected.is_empty()
            && actual_sha != expected
        {
            let _ = fs::remove_file(&part_path);
            let _ = fs::remove_file(&meta_path);
            if attempt == 0 {
                warn!(
                    url = %desc.url,
                    expected,
                    actual = %actual_sha,
                    "downloaded Ubuntu image SHA-256 mismatch; deleting and retrying download"
                );
                continue;
            }
            error!(
                url = %desc.url,
                expected,
                actual = %actual_sha,
                "downloaded Ubuntu image SHA-256 mismatch after retry"
            );
            bail!(
                "SHA-256 checksum mismatch for {} (expected {}, got {})",
                desc.url,
                expected,
                actual_sha
            );
        }

        fs::rename(&part_path, dst_path)
            .with_context(|| format!("failed to finalize {}", dst_path.display()))?;
        let _ = fs::remove_file(&meta_path);
        return Ok(actual_sha);
    }

    unreachable!()
}

fn download_into_part<F>(
    desc: &ImageDescriptor,
    part_path: &Path,
    meta_path: &Path,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(DownloadProgress),
{
    let existing_meta = fs::read_to_string(meta_path)
        .ok()
        .and_then(|s| serde_json::from_str::<PartMeta>(&s).ok());
    let mut resume_from = match (&existing_meta, fs::metadata(part_path).ok()) {
        (Some(meta), Some(file_meta)) if meta.url == desc.url && file_meta.len() > 0 => {
            if let Some(total) = meta.total_bytes
                && file_meta.len() == total
            {
                on_progress(DownloadProgress {
                    downloaded_bytes: total,
                    total_bytes: Some(total),
                    bytes_per_sec: 0,
                });
                return Ok(());
            }
            file_meta.len()
        },
        _ => {
            let _ = fs::remove_file(part_path);
            let _ = fs::remove_file(meta_path);
            0
        },
    };

    let mut req =
        ureq::get(&desc.url).header("User-Agent", concat!("navix/", env!("CARGO_PKG_VERSION")));
    if resume_from > 0 {
        req = req.header("Range", &format!("bytes={resume_from}-"));
    }

    let mut response = match req.call() {
        Ok(resp) => resp,
        Err(ureq::Error::StatusCode(416)) if resume_from > 0 => {
            let _ = fs::remove_file(part_path);
            let _ = fs::remove_file(meta_path);
            resume_from = 0;
            ureq::get(&desc.url)
                .header("User-Agent", concat!("navix/", env!("CARGO_PKG_VERSION")))
                .call()
                .with_context(|| format!("failed to download {}", desc.url))?
        },
        Err(err) => return Err(err).with_context(|| format!("failed to download {}", desc.url)),
    };

    let status = response.status().as_u16();
    let resuming = status == 206 && resume_from > 0;
    if !resuming {
        resume_from = 0;
    }

    let content_len = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let total_bytes = content_len.map(|cl| if resuming { resume_from + cl } else { cl });

    let meta = PartMeta {
        url: desc.url.clone(),
        version: desc.version.clone(),
        expected_sha256: desc.expected_sha256.clone(),
        total_bytes,
    };
    if let Ok(bytes) = serde_json::to_vec(&meta) {
        let _ = fs::write(meta_path, bytes);
    }

    let mut file = if resuming {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(part_path)
            .with_context(|| format!("failed to open {} for resume", part_path.display()))?
    } else {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part_path)
            .with_context(|| format!("failed to create {}", part_path.display()))?
    };

    let mut reader = response.body_mut().as_reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = resume_from;
    let mut session_bytes = 0u64;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    on_progress(DownloadProgress {
        downloaded_bytes: downloaded,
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
        downloaded += n as u64;
        session_bytes += n as u64;

        if last_emit.elapsed().as_millis() >= 120 {
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            on_progress(DownloadProgress {
                downloaded_bytes: downloaded,
                total_bytes,
                bytes_per_sec: (session_bytes as f64 / elapsed) as u64,
            });
            last_emit = Instant::now();
        }
    }

    file.flush()?;
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    on_progress(DownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        bytes_per_sec: (session_bytes as f64 / elapsed) as u64,
    });
    Ok(())
}
