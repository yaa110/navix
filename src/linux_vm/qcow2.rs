use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

use anyhow::{Context, Result, anyhow, bail};
use flate2::read::DeflateDecoder;

pub const QCOW2_MAGIC: [u8; 4] = *b"QFI\xfb";

const L1_OFLAG_MASK: u64 = 0x00ff_ffff_ffff_fe00;
const L2_COMPRESSED_FLAG: u64 = 1 << 62;
const L2_ZERO_FLAG: u64 = 1 << 0;
const L2_OFFSET_MASK: u64 = 0x00ff_ffff_ffff_fe00;

/// Returns true if `path` starts with the QCOW2 magic header (`QFI\xfb`).
pub fn is_qcow2(path: &Path) -> Result<bool> {
    let mut f = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut magic = [0u8; 4];
    let n = f.read(&mut magic)?;
    Ok(n == 4 && magic == QCOW2_MAGIC)
}

const MAX_QCOW2_VIRTUAL_SIZE: u64 = 1024 * 1024 * 1024 * 1024; // 1 TiB upper bound

/// Converts a QCOW2 v2/v3 disk image into a sparse raw disk image on disk.
///
/// Zero and unallocated clusters are skipped with `seek` so APFS keeps them
/// sparse. If `min_virtual_size` exceeds the image's virtual size, the output
/// file is extended sparsely to `min_virtual_size`.
pub fn convert_qcow2_to_sparse_raw<F>(
    src_path: &Path,
    dst_path: &Path,
    min_virtual_size: u64,
    on_progress: F,
) -> Result<u64>
where
    F: FnMut(u64, u64),
{
    convert_qcow2_to_sparse_raw_cancellable(
        src_path,
        dst_path,
        min_virtual_size,
        on_progress,
        || false,
    )
}

/// Cancellable variant of [`convert_qcow2_to_sparse_raw`] used by the daemon
/// so shutdown aborts conversion cleanly.
pub fn convert_qcow2_to_sparse_raw_cancellable<F, C>(
    src_path: &Path,
    dst_path: &Path,
    min_virtual_size: u64,
    mut on_progress: F,
    should_cancel: C,
) -> Result<u64>
where
    F: FnMut(u64, u64),
    C: Fn() -> bool,
{
    let mut src =
        File::open(src_path).with_context(|| format!("failed to open {}", src_path.display()))?;

    let mut hdr = [0u8; 104];
    src.read_exact(&mut hdr[..72])
        .context("failed to read QCOW2 header")?;
    if hdr[0..4] != QCOW2_MAGIC {
        bail!("file is not a valid QCOW2 image");
    }

    let version = be_u32(&hdr[4..8]);
    if version != 2 && version != 3 {
        bail!("unsupported QCOW2 version {version} (expected 2 or 3)");
    }

    let backing_file_size = be_u32(&hdr[16..20]);
    if backing_file_size != 0 {
        bail!("QCOW2 images with external backing files are not supported");
    }

    let cluster_bits = be_u32(&hdr[20..24]);
    if !(9..=21).contains(&cluster_bits) {
        bail!("invalid QCOW2 cluster_bits {cluster_bits}");
    }
    let cluster_size = 1u64 << cluster_bits;
    let virtual_size = be_u64(&hdr[24..32]);
    if virtual_size > MAX_QCOW2_VIRTUAL_SIZE {
        bail!(
            "QCOW2 virtual size {virtual_size} bytes exceeds maximum supported size {MAX_QCOW2_VIRTUAL_SIZE}"
        );
    }
    let crypt_method = be_u32(&hdr[32..36]);
    if crypt_method != 0 {
        bail!("encrypted QCOW2 images are not supported");
    }
    let l1_size = be_u32(&hdr[36..40]) as usize;
    let l1_table_offset = be_u64(&hdr[40..48]);

    if version >= 3 {
        src.read_exact(&mut hdr[72..104])
            .context("failed to read QCOW2 v3 header")?;
        let incompatible_features = be_u64(&hdr[72..80]);
        // Per QEMU QCOW2 v3 spec: bit 0 = dirty, bit 1 = corrupt,
        // bit 2 = external data file, bit 3 = zstd compression, bit 4 = extended L2.
        if incompatible_features & (1 << 0) != 0 {
            bail!("QCOW2 image is marked dirty");
        }
        if incompatible_features & (1 << 1) != 0 {
            bail!("QCOW2 image is marked corrupt");
        }
        if incompatible_features & (1 << 2) != 0 {
            bail!("QCOW2 images with an external data file are not supported");
        }
        // Bit 3 indicates zstd compression; bit 4 indicates extended L2 entries.
        if incompatible_features & (1 << 3) != 0 {
            bail!("QCOW2 zstd-compressed images are not supported; use zlib or raw");
        }
        if incompatible_features & (1 << 4) != 0 {
            bail!("QCOW2 extended-L2 images are not supported");
        }
        if incompatible_features & !((1 << 5) - 1) != 0 {
            bail!(
                "QCOW2 image uses unsupported incompatible feature bits {incompatible_features:#x}"
            );
        }
    }

    let file_len = src.metadata()?.len();
    let l2_entries_per_table = (cluster_size / 8) as usize;
    let l1_bytes = l1_size
        .checked_mul(8)
        .ok_or_else(|| anyhow!("QCOW2 L1 table size overflows"))?;
    let l1_end = l1_table_offset
        .checked_add(l1_bytes as u64)
        .ok_or_else(|| anyhow!("QCOW2 L1 table span overflows"))?;
    if l1_end > file_len {
        bail!("QCOW2 L1 table at {l1_table_offset}..{l1_end} exceeds image size {file_len}");
    }
    let mut l1_raw = vec![0u8; l1_bytes];
    src.seek(SeekFrom::Start(l1_table_offset))?;
    src.read_exact(&mut l1_raw)
        .context("failed to read QCOW2 L1 table")?;

    let mut dst = File::create(dst_path)
        .with_context(|| format!("failed to create {}", dst_path.display()))?;
    let final_size = virtual_size.max(min_virtual_size);
    dst.set_len(final_size)
        .context("failed to set output raw disk virtual size")?;

    let mut l2_raw = vec![0u8; cluster_size as usize];
    let mut cluster_buf = vec![0u8; cluster_size as usize];
    let mut compressed_buf = Vec::new();
    let mut last_reported = 0u64;

    let csize_shift = 62 - (cluster_bits - 8);
    let csize_mask = (1u64 << (cluster_bits - 8)) - 1;
    let coffset_mask = (1u64 << csize_shift) - 1;

    for l1_idx in 0..l1_size {
        if should_cancel() {
            bail!("QCOW2 image conversion cancelled");
        }
        let l1_entry = be_u64(&l1_raw[l1_idx * 8..(l1_idx + 1) * 8]);
        let l2_offset = l1_entry & L1_OFLAG_MASK;
        if l2_offset == 0 {
            continue;
        }
        if l2_offset
            .checked_add(cluster_size)
            .is_none_or(|end| end > file_len)
        {
            bail!("QCOW2 L2 table at {l2_offset} exceeds image size {file_len}");
        }
        src.seek(SeekFrom::Start(l2_offset))?;
        src.read_exact(&mut l2_raw)
            .with_context(|| format!("failed to read QCOW2 L2 table at {l2_offset}"))?;

        for l2_idx in 0..l2_entries_per_table {
            let Some(cluster_index) = (l1_idx as u64)
                .checked_mul(l2_entries_per_table as u64)
                .and_then(|base| base.checked_add(l2_idx as u64))
            else {
                bail!("QCOW2 cluster index overflow");
            };
            let Some(guest_offset) = cluster_index.checked_mul(cluster_size) else {
                bail!("QCOW2 guest offset overflow");
            };
            if guest_offset >= virtual_size {
                break;
            }
            let l2_entry = be_u64(&l2_raw[l2_idx * 8..(l2_idx + 1) * 8]);
            if l2_entry == 0 {
                continue;
            }

            let write_len = (virtual_size - guest_offset).min(cluster_size) as usize;
            if l2_entry & L2_COMPRESSED_FLAG != 0 {
                let host_offset = l2_entry & coffset_mask;
                let nb_sectors = ((l2_entry >> csize_shift) & csize_mask) + 1;
                let max_comp_bytes = nb_sectors.saturating_mul(512);
                if host_offset >= file_len {
                    bail!(
                        "QCOW2 compressed cluster at {host_offset} exceeds image size {file_len}"
                    );
                }
                let comp_bytes = max_comp_bytes.min(file_len - host_offset) as usize;
                compressed_buf.resize(comp_bytes, 0);
                src.seek(SeekFrom::Start(host_offset))?;
                let n = read_up_to(&mut src, &mut compressed_buf)?;
                let mut decoder = DeflateDecoder::new(&compressed_buf[..n]);
                cluster_buf[..write_len].fill(0);
                let decoded =
                    read_up_to(&mut decoder, &mut cluster_buf[..write_len]).map_err(|err| {
                        anyhow!("QCOW2 deflate decode failed at {guest_offset}: {err}")
                    })?;
                if !is_all_zero(&cluster_buf[..decoded]) {
                    dst.seek(SeekFrom::Start(guest_offset))?;
                    dst.write_all(&cluster_buf[..decoded])?;
                }
            } else {
                if l2_entry & L2_ZERO_FLAG != 0 {
                    continue;
                }
                let host_offset = l2_entry & L2_OFFSET_MASK;
                if host_offset == 0 {
                    continue;
                }
                if host_offset
                    .checked_add(write_len as u64)
                    .is_none_or(|end| end > file_len)
                {
                    bail!("QCOW2 data cluster at {host_offset} exceeds image size {file_len}");
                }
                src.seek(SeekFrom::Start(host_offset))?;
                src.read_exact(&mut cluster_buf[..write_len])?;
                if !is_all_zero(&cluster_buf[..write_len]) {
                    dst.seek(SeekFrom::Start(guest_offset))?;
                    dst.write_all(&cluster_buf[..write_len])?;
                }
            }

            if guest_offset.saturating_sub(last_reported) >= 8 * 1024 * 1024 {
                last_reported = guest_offset;
                on_progress(guest_offset, virtual_size);
            }
        }
    }

    dst.flush()?;
    on_progress(virtual_size, virtual_size);
    Ok(final_size)
}

fn read_up_to<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = reader.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

fn is_all_zero(buf: &[u8]) -> bool {
    buf.iter().all(|&b| b == 0)
}

fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be_u64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}
