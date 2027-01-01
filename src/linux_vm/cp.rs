use std::{
    fs,
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyDirection {
    HostToVm { host: PathBuf, guest: String },
    VmToHost { guest: String, host: PathBuf },
}

/// Parses `navix cp <SRC> <DST>` endpoints where exactly one side uses `vm:<path>`.
pub fn parse_cp_endpoints(src: &str, dst: &str) -> Result<CopyDirection> {
    let src_vm = src.strip_prefix("vm:");
    let dst_vm = dst.strip_prefix("vm:");
    match (src_vm, dst_vm) {
        (Some(_), Some(_)) => bail!("cannot copy from vm: to vm:; one side must be a host path"),
        (None, None) => bail!(
            "one path must target the Linux VM using the `vm:` prefix (e.g. `navix cp ./file vm:/home/navix/`)"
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

/// Executes `navix cp <SRC> <DST>` against the currently running Linux VM.
pub fn run_cp(conf_path: &str, src: &str, dst: &str) -> Result<()> {
    let direction = parse_cp_endpoints(src, dst)?;
    let conf = Config::new(conf_path).unwrap_or_else(|_| {
        let mut c = Config::default();
        c.mutate();
        c
    });
    let paths = VmPaths::new(conf.linux_machine.resolved_storage_path());
    let mut stream = connect_active_daemon(&paths).map_err(|_| {
        anyhow::anyhow!(
            "no Linux VM is currently running. Open a Linux Machine tab in Navix first."
        )
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(300)))?;
    stream.set_write_timeout(Some(Duration::from_secs(300)))?;

    match direction {
        CopyDirection::HostToVm { host, guest } => copy_host_to_vm(&mut stream, &host, &guest),
        CopyDirection::VmToHost { guest, host } => copy_vm_to_host(&mut stream, &guest, &host),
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

fn copy_host_to_vm(stream: &mut UnixStream, host: &Path, guest: &str) -> Result<()> {
    if !host.exists() {
        bail!("host path does not exist: {}", host.display());
    }
    write_json(
        stream,
        &DaemonRequest::CopyToVm {
            guest_path: guest.to_owned(),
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

    let mut frame_writer = FrameStreamWriter { stream };
    {
        let mut builder = tar::Builder::new(&mut frame_writer);
        builder.follow_symlinks(false);
        let name = host
            .file_name()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("file"));
        if host.is_dir() {
            builder
                .append_dir_all(&name, host)
                .with_context(|| format!("failed to archive directory {}", host.display()))?;
        } else {
            builder
                .append_path_with_name(host, &name)
                .with_context(|| format!("failed to archive file {}", host.display()))?;
        }
        builder.finish()?;
    }
    // End-of-stream empty sentinel frame.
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

fn copy_vm_to_host(stream: &mut UnixStream, guest: &str, host: &Path) -> Result<()> {
    write_json(
        stream,
        &DaemonRequest::CopyFromVm {
            guest_path: guest.to_owned(),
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

    let host_is_existing_dir = host.is_dir();
    let dst_str = host.to_string_lossy();
    let treat_as_dir = host_is_existing_dir || dst_str.ends_with('/');

    let staging_parent = if treat_as_dir {
        fs::create_dir_all(host)?;
        host.to_path_buf()
    } else {
        let parent = host
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        parent.to_path_buf()
    };

    let reader = FrameStreamReader {
        stream,
        buf: Vec::new(),
        pos: 0,
        eof: false,
    };

    if treat_as_dir {
        let mut archive = tar::Archive::new(reader);
        archive.unpack(host)?;
    } else {
        let tmp_dir = tempfile::Builder::new()
            .prefix(".navix-cp-")
            .tempdir_in(&staging_parent)?;
        let mut archive = tar::Archive::new(reader);
        archive.unpack(tmp_dir.path())?;
        let mut entries: Vec<PathBuf> = fs::read_dir(tmp_dir.path())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        if entries.len() == 1 {
            let single = entries.remove(0);
            if host.exists() {
                if host.is_dir() {
                    fs::remove_dir_all(host)?;
                } else {
                    fs::remove_file(host)?;
                }
            }
            fs::rename(&single, host)?;
        } else {
            fs::create_dir_all(host)?;
            for entry in entries {
                if let Some(name) = entry.file_name() {
                    fs::rename(&entry, host.join(name))?;
                }
            }
        }
    }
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
                _ => {
                    self.eof = true;
                    return Ok(0);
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
