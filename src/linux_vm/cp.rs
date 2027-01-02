use std::{
    fs,
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::{Component, Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};

use crate::{
    linux_vm::{
        paths::VmPaths,
        protocol::{DaemonRequest, DaemonResponse, read_frame, read_json, write_frame, write_json},
    },
    manifest::{Config, Spec},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CpOptions {
    pub force: bool,
    pub exclude_dirs: Vec<String>,
    pub include_git: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyDirection {
    HostToVm { host: PathBuf, guest: String },
    VmToHost { guest: String, host: PathBuf },
}

/// Resolves positional `<SRC>` and `<DST>` together with greedy `--exclude-dir`
/// values so all three flag placements work seamlessly:
/// - `navix cp ./src vm:/dst --exclude-dir a b --exclude-dir c`
/// - `navix cp --exclude-dir a b --exclude-dir c -- ./src vm:/dst`
/// - `navix cp --exclude-dir a b --exclude-dir c ./src vm:/dst`
pub fn resolve_cp_cli_args(
    src: Option<String>,
    dst: Option<String>,
    mut exclude_dirs: Vec<String>,
) -> Result<(String, String, Vec<String>)> {
    match (src, dst) {
        (Some(s), Some(d)) => Ok((s, d, exclude_dirs)),
        (Some(s), None) if exclude_dirs.len() >= 2 => {
            let last_has_vm = exclude_dirs
                .last()
                .is_some_and(|last| s.starts_with("vm:") || last.starts_with("vm:"));
            if !last_has_vm {
                bail!("missing required <DST> path (one of <SRC>/<DST> must start with `vm:`)");
            }
            let d = exclude_dirs.pop().unwrap();
            Ok((s, d, exclude_dirs))
        },
        (None, None) if exclude_dirs.len() >= 3 => {
            let n = exclude_dirs.len();
            let last_two_has_vm =
                exclude_dirs[n - 2].starts_with("vm:") || exclude_dirs[n - 1].starts_with("vm:");
            if !last_two_has_vm {
                bail!("missing required <SRC> and <DST> paths (one must start with `vm:`)");
            }
            let d = exclude_dirs.pop().unwrap();
            let s = exclude_dirs.pop().unwrap();
            Ok((s, d, exclude_dirs))
        },
        _ => bail!(
            "navix cp requires exactly one <SRC> and one <DST> path (use `--` after `--exclude-dir` if needed)"
        ),
    }
}

/// Parses `navix cp <SRC> <DST>` endpoints where exactly one side uses `vm:<path>`.
pub fn parse_cp_endpoints(src: &str, dst: &str) -> Result<CopyDirection> {
    let src_vm = src.strip_prefix("vm:");
    let dst_vm = dst.strip_prefix("vm:");
    match (src_vm, dst_vm) {
        (Some(_), Some(_)) => bail!("cannot copy from vm: to vm:; one side must be a host path"),
        (None, None) => bail!(
            "one path must target the Linux VM using the `vm:` prefix (e.g. `navix cp ./file vm:/home/navix/file`)"
        ),
        (None, Some(guest)) => {
            if guest.trim().is_empty() {
                bail!("VM destination path cannot be empty");
            }
            Ok(CopyDirection::HostToVm {
                host: PathBuf::from(src),
                guest: guest.to_owned(),
            })
        },
        (Some(guest), None) => {
            if guest.trim().is_empty() {
                bail!("VM source path cannot be empty");
            }
            Ok(CopyDirection::VmToHost {
                guest: guest.to_owned(),
                host: PathBuf::from(dst),
            })
        },
    }
}

/// Computes normalized directory exclusion patterns (always includes `.git`
/// unless `include_git` is true).
pub fn effective_exclude_dirs(opts: &CpOptions) -> Vec<String> {
    let mut patterns = Vec::new();
    if !opts.include_git {
        patterns.push(".git".to_owned());
    }
    for raw in &opts.exclude_dirs {
        let mut p = raw.trim();
        while let Some(rest) = p.strip_prefix("./") {
            p = rest;
        }
        let p = p.trim_matches('/');
        if !p.is_empty() && !patterns.iter().any(|existing| existing == p) {
            patterns.push(p.to_owned());
        }
    }
    patterns
}

/// Returns `true` if a subdirectory at relative POSIX path `rel_posix` with
/// basename `dir_name` matches any exclusion pattern.
pub fn should_exclude_dir(rel_posix: &str, dir_name: &str, patterns: &[String]) -> bool {
    for pat in patterns {
        if pat.contains('/') {
            if rel_posix == pat
                || rel_posix
                    .strip_prefix(pat.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                return true;
            }
        } else if dir_name == pat {
            return true;
        }
    }
    false
}

/// Extracts a validated single-segment basename from a host source path
/// (resolving `.` / `..` so copying `.` into a directory uses its real name).
pub fn host_source_name(src: &Path) -> Result<String> {
    let resolved = fs::canonicalize(src)
        .ok()
        .or_else(|| normalized_absolute(src))
        .unwrap_or_else(|| src.to_path_buf());
    let name = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| is_safe_entry_name(s))
        .ok_or_else(|| anyhow::anyhow!("cannot determine source name for '{}'", src.display()))?;
    Ok(name.to_owned())
}

fn guest_source_name(guest_raw: &str) -> Option<String> {
    let trimmed = guest_raw.trim().trim_end_matches('/');
    let name = trimmed.rsplit('/').next()?;
    is_safe_entry_name(name).then(|| name.to_owned())
}

fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

/// Resolves and validates a host destination path against source type and `--force`.
///
/// When `dst_raw` points to an existing directory (including symlinks to
/// directories such as `/tmp` on macOS) and `src_name` is provided, the copy
/// targets `<dst>/<src_name>` inside that directory.
pub fn validate_host_destination(
    dst_raw: &str,
    src_name: Option<&str>,
    src_is_dir: bool,
    force: bool,
) -> Result<PathBuf> {
    let raw_trimmed = dst_raw.trim_end_matches('/');
    let probe = if raw_trimmed.is_empty() && dst_raw.starts_with('/') {
        PathBuf::from("/")
    } else if raw_trimmed.is_empty() {
        bail!("destination path cannot be empty");
    } else {
        PathBuf::from(raw_trimmed)
    };

    let dst = if fs::metadata(&probe).is_ok_and(|m| m.is_dir()) {
        if let Some(name) = src_name {
            if !is_safe_entry_name(name) {
                bail!("invalid source name '{name}'");
            }
            probe.join(name)
        } else {
            probe
        }
    } else {
        if !src_is_dir && dst_raw.ends_with('/') {
            bail!("destination directory '{dst_raw}' does not exist");
        }
        if raw_trimmed.is_empty() {
            bail!("cannot overwrite root directory '/'");
        }
        probe
    };

    reject_unsafe_host_destination(&dst)?;
    if let Ok(meta) = fs::symlink_metadata(&dst) {
        let dst_is_dir = meta.is_dir();
        if src_is_dir != dst_is_dir {
            let src_kind = if src_is_dir { "directory" } else { "file" };
            let dst_kind = if dst_is_dir { "directory" } else { "file" };
            bail!(
                "type mismatch: source is a {src_kind}, but destination '{}' is a {dst_kind}",
                dst.display()
            );
        }
        if !force {
            let kind = if dst_is_dir { "directory" } else { "file" };
            bail!(
                "destination {kind} '{}' already exists (use --force to overwrite)",
                dst.display()
            );
        }
    }
    if let Some(parent) = dst.parent().filter(|p| !p.as_os_str().is_empty())
        && parent.exists()
        && !parent.is_dir()
    {
        bail!("parent path '{}' is not a directory", parent.display());
    }
    Ok(dst)
}

fn normalized_absolute(path: &Path) -> Option<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {},
            Component::ParentDir => {
                out.pop();
            },
            Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

fn reject_unsafe_host_destination(dst: &Path) -> Result<()> {
    let Some(normalized) = normalized_absolute(dst) else {
        bail!(
            "cannot resolve destination path '{}' against the current directory",
            dst.display()
        );
    };
    if normalized == Path::new("/") {
        bail!("cannot overwrite root directory '/'");
    }
    if let Some(cwd) = normalized_absolute(Path::new("."))
        && (normalized == cwd || cwd.starts_with(&normalized))
    {
        bail!(
            "refusing to overwrite destination '{}' because it is or contains the current working directory",
            dst.display()
        );
    }
    Ok(())
}

/// Archives `src` (file or directory) into `writer` under the canonical root
/// entry `"payload"`, recursively excluding matching directories.
pub fn build_filtered_tar<W: Write>(src: &Path, writer: W, opts: &CpOptions) -> Result<()> {
    let mut builder = tar::Builder::new(writer);
    builder.follow_symlinks(false);
    if src.is_dir() {
        let patterns = effective_exclude_dirs(opts);
        builder
            .append_dir("payload", src)
            .with_context(|| format!("failed to archive directory {}", src.display()))?;
        append_dir_recursive(&mut builder, src, Path::new(""), &patterns)?;
    } else {
        builder
            .append_path_with_name(src, "payload")
            .with_context(|| format!("failed to archive file {}", src.display()))?;
    }
    builder.finish()?;
    Ok(())
}

fn append_dir_recursive<W: Write>(
    builder: &mut tar::Builder<W>,
    src_root: &Path,
    rel_dir: &Path,
    patterns: &[String],
) -> Result<()> {
    let current = if rel_dir.as_os_str().is_empty() {
        src_root.to_path_buf()
    } else {
        src_root.join(rel_dir)
    };
    let mut entries: Vec<fs::DirEntry> = Vec::new();
    for entry in fs::read_dir(&current)
        .with_context(|| format!("failed to read directory {}", current.display()))?
    {
        entries.push(
            entry.with_context(|| {
                format!("failed to read directory entry in {}", current.display())
            })?,
        );
    }
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        let rel_child = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(&file_name)
        } else {
            rel_dir.join(&file_name)
        };
        let full_path = entry.path();
        let meta = fs::symlink_metadata(&full_path)?;
        let archive_path = Path::new("payload").join(&rel_child);

        if meta.file_type().is_dir() {
            let rel_posix = rel_child.to_string_lossy().replace('\\', "/");
            if should_exclude_dir(&rel_posix, &name_str, patterns) {
                continue;
            }
            builder.append_dir(&archive_path, &full_path)?;
            append_dir_recursive(builder, src_root, &rel_child, patterns)?;
        } else {
            builder
                .append_path_with_name(&full_path, &archive_path)
                .with_context(|| format!("failed to archive {}", full_path.display()))?;
        }
    }
    Ok(())
}

/// Extracts a tar stream whose root entry is `"payload"` into `dst` (atomically
/// via a sibling temporary directory, replacing `dst` only when `force` is set).
pub fn extract_payload_to_host<R: Read>(
    reader: R,
    dst: &Path,
    src_is_dir: bool,
    force: bool,
) -> Result<()> {
    let parent = dst
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let tmp_dir = tempfile::Builder::new()
        .prefix(".navix-cp-")
        .tempdir_in(parent)?;
    let mut archive = tar::Archive::new(reader);
    archive.unpack(tmp_dir.path())?;

    commit_staging_payload(tmp_dir.path(), dst, src_is_dir, force)
}

fn commit_staging_payload(
    staging_dir: &Path,
    dst: &Path,
    src_is_dir: bool,
    force: bool,
) -> Result<()> {
    let payload = staging_dir.join("payload");
    if fs::symlink_metadata(&payload).is_err() {
        bail!("transferred archive missing payload entry");
    }

    reject_unsafe_host_destination(dst)?;
    if let Ok(existing) = fs::symlink_metadata(dst) {
        if !force {
            let kind = if existing.is_dir() {
                "directory"
            } else {
                "file"
            };
            bail!(
                "destination {kind} '{}' already exists (use --force to overwrite)",
                dst.display()
            );
        }
        if existing.is_dir() != src_is_dir {
            bail!(
                "type mismatch while replacing destination '{}'",
                dst.display()
            );
        }
        if existing.is_dir() {
            fs::remove_dir_all(dst)?;
        } else {
            fs::remove_file(dst)?;
        }
    }

    fs::rename(&payload, dst)
        .with_context(|| format!("failed to move transferred data into {}", dst.display()))?;
    Ok(())
}

/// Executes `navix cp <SRC> <DST>` against the currently running Linux VM.
pub fn run_cp(conf_path: &str, src: &str, dst: &str, opts: &CpOptions) -> Result<()> {
    let direction = parse_cp_endpoints(src, dst)?;
    let conf = Config::new(conf_path).unwrap_or_else(|_| {
        let mut c = Config::default();
        c.mutate();
        c
    });
    let paths = crate::linux_vm::client::active_paths(conf.linux_machine.resolved_storage_path());
    let mut stream = connect_active_daemon(&paths).map_err(|_| {
        anyhow::anyhow!(
            "no Linux VM is currently running. Open a Linux Machine tab in Navix first."
        )
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(300)))?;
    stream.set_write_timeout(Some(Duration::from_secs(300)))?;

    match direction {
        CopyDirection::HostToVm { host, guest } => {
            copy_host_to_vm(&mut stream, &host, &guest, opts)
        },
        CopyDirection::VmToHost { guest, host } => {
            copy_vm_to_host(&mut stream, &guest, &host.to_string_lossy(), opts)
        },
    }
}

fn connect_active_daemon(paths: &VmPaths) -> io::Result<UnixStream> {
    if let Ok(s) = UnixStream::connect(&paths.socket_path) {
        return Ok(s);
    }
    if let Ok(entries) = fs::read_dir(&paths.runtime_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(s) = name.to_str()
                && s.starts_with("control-")
                && s.ends_with(".sock")
                && let Ok(conn) = UnixStream::connect(entry.path())
            {
                return Ok(conn);
            }
        }
    }
    UnixStream::connect(&paths.socket_path)
}

fn copy_host_to_vm(
    stream: &mut UnixStream,
    host: &Path,
    guest: &str,
    opts: &CpOptions,
) -> Result<()> {
    if !host.exists() {
        bail!("source path does not exist: {}", host.display());
    }
    let src_is_dir = host.is_dir();
    let src_name = host_source_name(host)?;
    write_json(
        stream,
        &DaemonRequest::CopyToVm {
            guest_path: guest.to_owned(),
            src_name,
            src_is_dir,
            force: opts.force,
        },
    )?;
    let ack: DaemonResponse = read_json(stream)?;
    if !ack.ok {
        bail!(
            "{}",
            ack.error
                .unwrap_or_else(|| "VM rejected copy request".to_owned())
        );
    }

    let frame_writer = FrameStreamWriter { stream };
    build_filtered_tar(host, frame_writer, opts)?;
    write_frame(stream, &[])?;

    let final_resp: DaemonResponse = read_json(stream)?;
    if !final_resp.ok {
        bail!(
            "{}",
            final_resp
                .error
                .unwrap_or_else(|| "copy into VM failed".to_owned())
        );
    }
    Ok(())
}

fn copy_vm_to_host(
    stream: &mut UnixStream,
    guest: &str,
    dst_raw: &str,
    opts: &CpOptions,
) -> Result<()> {
    write_json(
        stream,
        &DaemonRequest::CopyFromVm {
            guest_path: guest.to_owned(),
            exclude_dirs: opts.exclude_dirs.clone(),
            include_git: opts.include_git,
        },
    )?;
    let ack: DaemonResponse = read_json(stream)?;
    if !ack.ok {
        bail!(
            "{}",
            ack.error
                .unwrap_or_else(|| "VM rejected copy request".to_owned())
        );
    }

    let src_name = ack
        .src_name
        .as_deref()
        .map(str::to_owned)
        .or_else(|| guest_source_name(guest));
    let dst = validate_host_destination(dst_raw, src_name.as_deref(), ack.is_dir, opts.force)?;

    let parent = dst
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp_dir = tempfile::Builder::new()
        .prefix(".navix-cp-")
        .tempdir_in(parent)?;

    let mut reader = FrameStreamReader {
        stream,
        buf: Vec::new(),
        pos: 0,
        eof: false,
    };
    {
        let mut archive = tar::Archive::new(&mut reader);
        archive.unpack(tmp_dir.path())?;
    }
    reader.drain_to_sentinel()?;

    let final_resp: DaemonResponse = read_json(stream)?;
    if !final_resp.ok {
        bail!(
            "{}",
            final_resp
                .error
                .unwrap_or_else(|| "copy from VM failed in guest".to_owned())
        );
    }

    commit_staging_payload(tmp_dir.path(), &dst, ack.is_dir, opts.force)?;
    thread::yield_now();
    Ok(())
}

struct FrameStreamWriter<'a> {
    stream: &'a mut UnixStream,
}

impl Write for FrameStreamWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        for chunk in buf.chunks(32 * 1024) {
            write_frame(self.stream, chunk)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

struct FrameStreamReader<'a> {
    stream: &'a mut UnixStream,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl FrameStreamReader<'_> {
    fn drain_to_sentinel(&mut self) -> io::Result<()> {
        while !self.eof {
            match read_frame(self.stream)? {
                Some(frame) if !frame.is_empty() => {},
                Some(_) => {
                    self.eof = true;
                    return Ok(());
                },
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Linux VM stream terminated before transfer completed",
                    ));
                },
            }
        }
        Ok(())
    }
}

impl Read for FrameStreamReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.eof {
            return Ok(0);
        }
        while self.pos >= self.buf.len() {
            match read_frame(self.stream)? {
                Some(frame) if !frame.is_empty() => {
                    self.buf = frame;
                    self.pos = 0;
                },
                Some(_) => {
                    self.eof = true;
                    return Ok(0);
                },
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Linux VM stream terminated unexpectedly",
                    ));
                },
            }
        }
        let avail = self.buf.len() - self.pos;
        let n = avail.min(out.len());
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}
