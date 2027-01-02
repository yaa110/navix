use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tracing::{error, warn};

use crate::linux_vm::{
    catalog::{
        ImageDescriptor, UBUNTU_STREAMS_URL, descriptor_for_direct_url, parse_ubuntu_latest_lts,
    },
    paths::{VmPaths, compute_file_sha256_cancellable, host_arch_slug},
    protocol::DownloadProgress,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct PartMeta {
    url: String,
    version: String,
    expected_sha256: Option<String>,
    total_bytes: Option<u64>,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
}

/// Generous cap for Ubuntu SimpleStreams catalog JSON (~15–30 MiB uncompressed).
const MAX_CATALOG_BYTES: u64 = 128 * 1024 * 1024;

fn http_agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .timeout_per_write(Some(Duration::from_secs(30)))
        .build();
    config.into()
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
    let agent = http_agent();
    let mut response = agent
        .get(url)
        .header("User-Agent", concat!("navix/", env!("CARGO_PKG_VERSION")))
        .call()
        .with_context(|| format!("HTTP GET failed for {url}"))?;
    response
        .body_mut()
        .with_config()
        .limit(MAX_CATALOG_BYTES)
        .read_to_string()
        .with_context(|| format!("failed to read HTTP body from {url}"))
}

/// Resumable HTTPS download with SHA-256 verification.
///
/// Reuses an existing `.part` file via HTTP `Range` when it matches the same URL.
/// If checksum verification fails after completion, removes the corrupted `.part`
/// file and retries once from scratch.
pub fn download_and_verify_resumable<F, C>(
    desc: &ImageDescriptor,
    paths: &VmPaths,
    dst_path: &Path,
    mut on_progress: F,
    should_cancel: C,
) -> Result<String>
where
    F: FnMut(DownloadProgress),
    C: Fn() -> bool,
{
    let part_path = paths.download_part_path(&desc.arch);
    let meta_path = paths.download_part_meta_path(&desc.arch);
    fs::create_dir_all(&paths.storage_dir)?;

    for attempt in 0..2 {
        if should_cancel() {
            bail!("Ubuntu image download cancelled");
        }
        download_into_part(
            desc,
            &part_path,
            &meta_path,
            &mut on_progress,
            &should_cancel,
        )?;
        if should_cancel() {
            bail!("Ubuntu image download cancelled");
        }

        let actual_sha = compute_file_sha256_cancellable(&part_path, &should_cancel)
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

fn download_into_part<F, C>(
    desc: &ImageDescriptor,
    part_path: &Path,
    meta_path: &Path,
    on_progress: &mut F,
    should_cancel: &C,
) -> Result<()>
where
    F: FnMut(DownloadProgress),
    C: Fn() -> bool,
{
    let existing_meta = fs::read_to_string(meta_path)
        .ok()
        .and_then(|s| serde_json::from_str::<PartMeta>(&s).ok());
    let mut resume_from = match (&existing_meta, fs::metadata(part_path).ok()) {
        (Some(meta), Some(file_meta))
            if meta.url == desc.url
                && meta.version == desc.version
                && meta.expected_sha256 == desc.expected_sha256
                && file_meta.len() > 0 =>
        {
            if let Some(total) = meta.total_bytes
                && file_meta.len() == total
                && desc.expected_sha256.is_some()
            {
                on_progress(DownloadProgress {
                    downloaded_bytes: total,
                    total_bytes: Some(total),
                    bytes_per_sec: 0,
                });
                return Ok(());
            }
            if meta.total_bytes.is_some_and(|t| file_meta.len() >= t) {
                let _ = fs::remove_file(part_path);
                let _ = fs::remove_file(meta_path);
                0
            } else {
                file_meta.len()
            }
        },
        _ => {
            let _ = fs::remove_file(part_path);
            let _ = fs::remove_file(meta_path);
            0
        },
    };
    let if_range = existing_meta
        .as_ref()
        .and_then(|m| m.etag.clone().or_else(|| m.last_modified.clone()));

    let agent = http_agent();
    let mut restarted = false;
    let mut response = loop {
        if should_cancel() {
            bail!("Ubuntu image download cancelled");
        }
        let mut req = agent
            .get(&desc.url)
            .header("User-Agent", concat!("navix/", env!("CARGO_PKG_VERSION")))
            .header("Accept-Encoding", "identity");
        if resume_from > 0 {
            req = req.header("Range", &format!("bytes={resume_from}-"));
            if let Some(ref validator) = if_range {
                req = req.header("If-Range", validator);
            }
        }
        match req.call() {
            Ok(resp) => {
                let status = resp.status().as_u16();
                if resume_from > 0 && status == 206 {
                    let expected_range = format!("bytes {resume_from}-");
                    let range_ok = resp
                        .headers()
                        .get("content-range")
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|v| v.trim().starts_with(&expected_range));
                    if !range_ok {
                        if restarted {
                            bail!(
                                "server returned an invalid Content-Range for resumed download of {}",
                                desc.url
                            );
                        }
                        let _ = fs::remove_file(part_path);
                        let _ = fs::remove_file(meta_path);
                        resume_from = 0;
                        restarted = true;
                        continue;
                    }
                }
                break resp;
            },
            Err(ureq::Error::StatusCode(416)) if resume_from > 0 && !restarted => {
                let _ = fs::remove_file(part_path);
                let _ = fs::remove_file(meta_path);
                resume_from = 0;
                restarted = true;
            },
            Err(ureq::Error::StatusCode(416)) if resume_from > 0 => {
                bail!("server rejected resumed download range for {}", desc.url);
            },
            Err(err) => {
                return Err(err).with_context(|| format!("failed to download {}", desc.url));
            },
        }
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

    let etag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let last_modified = response
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let meta = PartMeta {
        url: desc.url.clone(),
        version: desc.version.clone(),
        expected_sha256: desc.expected_sha256.clone(),
        total_bytes,
        etag,
        last_modified,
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
        if should_cancel() {
            bail!("Ubuntu image download cancelled");
        }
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
    if let Some(expected_total) = total_bytes
        && downloaded != expected_total
    {
        bail!(
            "download for {} ended early: received {downloaded} of {expected_total} bytes",
            desc.url
        );
    }
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    on_progress(DownloadProgress {
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        bytes_per_sec: (session_bytes as f64 / elapsed) as u64,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::http_agent;

    #[test]
    fn http_agent_uses_native_tls_and_per_read_timeout_without_body_cap() {
        let agent = http_agent();
        let cfg = agent.config();
        assert_eq!(
            cfg.tls_config().provider(),
            ureq::tls::TlsProvider::NativeTls
        );
        assert!(matches!(
            cfg.tls_config().root_certs(),
            ureq::tls::RootCerts::PlatformVerifier
        ));
        assert_eq!(cfg.timeouts().recv_body, None);
        assert_eq!(cfg.timeouts().global, None);
        assert_eq!(cfg.timeouts().per_call, None);
        assert_eq!(cfg.timeout_per_read(), Some(Duration::from_secs(30)));
        assert_eq!(cfg.timeout_per_write(), Some(Duration::from_secs(30)));
        // Verify HTTPS requests attempt TLS via native-tls + platform roots
        // rather than failing with a missing Cargo feature error.
        let err = agent
            .get("https://127.0.0.1:1/")
            .call()
            .unwrap_err()
            .to_string();
        assert!(
            !err.contains("requires feature"),
            "unexpected TLS feature error: {err}"
        );
    }
}
