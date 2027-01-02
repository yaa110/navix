use std::{fs, path::Path};

use anyhow::{Context, Result, bail};

use crate::linux_vm::protocol::GUEST_VSOCK_PORT;

const SECTOR_SIZE: usize = 512;
const SECTORS_PER_CLUSTER: usize = 1; // 512 bytes per cluster
const CLUSTER_SIZE: usize = SECTOR_SIZE * SECTORS_PER_CLUSTER;
const RESERVED_SECTORS: usize = 1;
const NUM_FATS: usize = 2;
const ROOT_ENTRIES: usize = 64;
const ROOT_DIR_SECTORS: usize = (ROOT_ENTRIES * 32) / SECTOR_SIZE; // 4
// 17 sectors/FAT holds 4,352 16-bit entries. With TOTAL_SECTORS = 4200,
// data sectors = 4200 - (1 + 2*17 + 4) = 4161 clusters (>= 4085 required for
// true FAT16 per Microsoft FAT spec and Linux fs/fat/inode.c).
const SECTORS_PER_FAT: usize = 17;
const TOTAL_SECTORS: usize = 4200;
const FIRST_DATA_SECTOR: usize = RESERVED_SECTORS + NUM_FATS * SECTORS_PER_FAT + ROOT_DIR_SECTORS;
const MAX_DATA_CLUSTERS: usize = (TOTAL_SECTORS - FIRST_DATA_SECTOR) / SECTORS_PER_CLUSTER;

/// Generates a NoCloud `cidata` FAT16 seed disk image containing `meta-data`
/// and `user-data` for Ubuntu Server cloud-init bootstrap.
pub fn write_cidata_image(path: &Path, instance_id: &str, hostname: &str) -> Result<()> {
    let meta_data = format!("instance-id: {instance_id}\nlocal-hostname: {hostname}\n");
    let user_data = render_user_data();
    let img = build_fat16_cidata(meta_data.as_bytes(), user_data.as_bytes())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("img.tmp.{}", std::process::id()));
    fs::write(&tmp, &img).with_context(|| format!("failed to write {}", tmp.display()))?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Builds a minimal valid FAT16 image labeled `CIDATA` with `meta-data` and
/// `user-data` using VFAT LFN entries.
pub fn build_fat16_cidata(meta_data: &[u8], user_data: &[u8]) -> Result<Vec<u8>> {
    let mut img = vec![0u8; TOTAL_SECTORS * SECTOR_SIZE];

    img[0] = 0xeb;
    img[1] = 0x3c;
    img[2] = 0x90;
    img[3..11].copy_from_slice(b"MSDOS5.0");
    put_le16(&mut img, 11, SECTOR_SIZE as u16);
    img[13] = SECTORS_PER_CLUSTER as u8;
    put_le16(&mut img, 14, RESERVED_SECTORS as u16);
    img[16] = NUM_FATS as u8;
    put_le16(&mut img, 17, ROOT_ENTRIES as u16);
    put_le16(&mut img, 19, TOTAL_SECTORS as u16);
    img[21] = 0xf8;
    put_le16(&mut img, 22, SECTORS_PER_FAT as u16);
    put_le16(&mut img, 24, 32);
    put_le16(&mut img, 26, 64);
    put_le32(&mut img, 28, 0);
    put_le32(&mut img, 32, 0);
    img[36] = 0x80;
    img[38] = 0x29;
    put_le32(&mut img, 39, 0x4e56_5831);
    img[43..54].copy_from_slice(b"CIDATA     ");
    img[54..62].copy_from_slice(b"FAT16   ");
    img[510] = 0x55;
    img[511] = 0xaa;

    let fat1_offset = RESERVED_SECTORS * SECTOR_SIZE;
    let fat2_offset = (RESERVED_SECTORS + SECTORS_PER_FAT) * SECTOR_SIZE;
    let root_offset = (RESERVED_SECTORS + NUM_FATS * SECTORS_PER_FAT) * SECTOR_SIZE;
    let data_offset = root_offset + ROOT_DIR_SECTORS * SECTOR_SIZE;

    set_fat16(&mut img, fat1_offset, 0, 0xfff8);
    set_fat16(&mut img, fat1_offset, 1, 0xffff);

    let mut next_cluster: u16 = 2;
    let mut dir_slot: usize = 0;

    let vol_off = root_offset + dir_slot * 32;
    img[vol_off..vol_off + 11].copy_from_slice(b"CIDATA     ");
    img[vol_off + 11] = 0x08;
    dir_slot += 1;

    let files: [(&str, [u8; 11], &[u8]); 2] = [
        ("meta-data", *b"META-D~1   ", meta_data),
        ("user-data", *b"USER-D~1   ", user_data),
    ];

    for (long_name, short_name, contents) in files {
        let first_cluster = if contents.is_empty() {
            0
        } else {
            let start = next_cluster;
            let num_clusters = contents.len().div_ceil(CLUSTER_SIZE);
            let used_after = (start as usize - 2) + num_clusters;
            if used_after > MAX_DATA_CLUSTERS {
                bail!(
                    "cidata payload '{long_name}' ({} bytes) exceeds FAT16 image capacity ({} bytes)",
                    contents.len(),
                    MAX_DATA_CLUSTERS * CLUSTER_SIZE
                );
            }
            for i in 0..num_clusters {
                let cluster = start + i as u16;
                let next_val = if i + 1 == num_clusters {
                    0xffff
                } else {
                    cluster + 1
                };
                set_fat16(&mut img, fat1_offset, cluster as usize, next_val);
                let src_start = i * CLUSTER_SIZE;
                let src_end = (src_start + CLUSTER_SIZE).min(contents.len());
                let dst_start = data_offset + (cluster as usize - 2) * CLUSTER_SIZE;
                img[dst_start..dst_start + (src_end - src_start)]
                    .copy_from_slice(&contents[src_start..src_end]);
            }
            next_cluster += num_clusters as u16;
            start
        };

        let checksum = sfn_checksum(&short_name);
        let lfn_off = root_offset + dir_slot * 32;
        write_lfn_entry(&mut img[lfn_off..lfn_off + 32], long_name, checksum);
        dir_slot += 1;

        let sfn_off = root_offset + dir_slot * 32;
        img[sfn_off..sfn_off + 11].copy_from_slice(&short_name);
        img[sfn_off + 11] = 0x20;
        put_le16(&mut img, sfn_off + 26, first_cluster);
        put_le32(&mut img, sfn_off + 28, contents.len() as u32);
        dir_slot += 1;
    }

    let fat_len = SECTORS_PER_FAT * SECTOR_SIZE;
    let fat1_copy = img[fat1_offset..fat1_offset + fat_len].to_vec();
    img[fat2_offset..fat2_offset + fat_len].copy_from_slice(&fat1_copy);

    Ok(img)
}

fn sfn_checksum(short_name: &[u8; 11]) -> u8 {
    let mut sum: u8 = 0;
    for &b in short_name {
        sum = sum.rotate_right(1).wrapping_add(b);
    }
    sum
}

fn write_lfn_entry(entry: &mut [u8], name: &str, checksum: u8) {
    entry.fill(0xff);
    entry[0] = 0x41;
    entry[11] = 0x0f;
    entry[12] = 0x00;
    entry[13] = checksum;
    entry[26] = 0x00;
    entry[27] = 0x00;

    let mut units: Vec<u16> = name.encode_utf16().collect();
    units.push(0x0000);
    while units.len() < 13 {
        units.push(0xffff);
    }
    let slots = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
    for (idx, &offset) in slots.iter().enumerate() {
        let val = units[idx].to_le_bytes();
        entry[offset] = val[0];
        entry[offset + 1] = val[1];
    }
}

fn set_fat16(img: &mut [u8], fat_offset: usize, cluster: usize, val: u16) {
    put_le16(img, fat_offset + cluster * 2, val);
}

fn put_le16(buf: &mut [u8], off: usize, val: u16) {
    buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_le32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

pub fn render_user_data() -> String {
    let agent = GUEST_AGENT_PY.replace("__VSOCK_PORT__", &GUEST_VSOCK_PORT.to_string());
    let agent_indented = indent_yaml_block(&agent, 6);
    let systemd_unit = indent_yaml_block(SYSTEMD_UNIT, 6);
    let profile_hook = indent_yaml_block(OSC7_PROFILE_HOOK, 6);

    format!(
        r#"#cloud-config
groups:
  - docker
users:
  - name: navix
    sudo: ALL=(ALL) NOPASSWD:ALL
    groups: [sudo, docker]
    shell: /bin/bash
    lock_passwd: true
growpart:
  mode: auto
  devices: ['/']
resize_rootfs: true
write_files:
  - path: /etc/sudoers.d/90-navix
    permissions: '0440'
    content: |
      navix ALL=(ALL) NOPASSWD:ALL
  - path: /usr/local/bin/navix-guest-agent
    permissions: '0755'
    content: |
{agent_indented}
  - path: /etc/systemd/system/navix-guest-agent.service
    permissions: '0644'
    content: |
{systemd_unit}
  - path: /etc/profile.d/navix-osc7.sh
    permissions: '0644'
    content: |
{profile_hook}
runcmd:
  - |
    modprobe vsock || true
    modprobe vmw_vsock_virtio_transport || true
    modprobe virtiofs || true
    mkdir -p /run/navix/mounts /mnt/volumes
    mount -t virtiofs navix-mounts /run/navix/mounts || true
    grep -q 'navix-osc7.sh' /etc/bash.bashrc 2>/dev/null || printf '\n[ -r /etc/profile.d/navix-osc7.sh ] && . /etc/profile.d/navix-osc7.sh\n' >> /etc/bash.bashrc
    systemctl daemon-reload
    systemctl enable --now navix-guest-agent.service
"#
    )
}

fn indent_yaml_block(text: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const SYSTEMD_UNIT: &str = r#"[Unit]
Description=Navix Guest Agent
After=local-fs.target network.target

[Service]
Type=simple
ExecStart=/usr/bin/env python3 /usr/local/bin/navix-guest-agent
Restart=always
RestartSec=1
OOMPolicy=continue

[Install]
WantedBy=multi-user.target
"#;

const OSC7_PROFILE_HOOK: &str = r#"__navix_osc7() {
  local p="$PWD"
  p="${p//%/%25}"
  p="${p// /%20}"
  printf '\033]7;file://%s%s\007' "${HOSTNAME:-ubuntu}" "$p"
}
if [ -n "${BASH_VERSION:-}" ]; then
  case "${PROMPT_COMMAND:-}" in
    *__navix_osc7*) ;;
    "") PROMPT_COMMAND="__navix_osc7" ;;
    *) PROMPT_COMMAND="__navix_osc7;${PROMPT_COMMAND}" ;;
  esac
elif [ -n "${ZSH_VERSION:-}" ]; then
  precmd_functions+=(__navix_osc7)
fi
"#;

const GUEST_AGENT_PY: &str = r#"#!/usr/bin/env python3
import errno
import fcntl
import json
import os
import pty
import pwd
import select
import shutil
import signal
import socket
import struct
import subprocess
import tarfile
import tempfile
import termios
import threading
import time

PORT = __VSOCK_PORT__
VIRTIOFS_ROOT = "/run/navix/mounts"
DOCKER_SOCK = "/var/run/docker.sock"
ACTIVE_MOUNTS = {}
MOUNTS_LOCK = threading.Lock()
DOCKER_LOCK = threading.Lock()


def recv_exact(conn, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)


def read_frame(conn):
    hdr = recv_exact(conn, 4)
    if hdr is None:
        return None
    (length,) = struct.unpack(">I", hdr)
    if length == 0:
        return b""
    return recv_exact(conn, length)


def write_frame(conn, payload):
    conn.sendall(struct.pack(">I", len(payload)) + payload)


def ensure_virtiofs():
    os.makedirs(VIRTIOFS_ROOT, exist_ok=True)
    if not os.path.ismount(VIRTIOFS_ROOT):
        subprocess.run(
            ["mount", "-t", "virtiofs", "navix-mounts", VIRTIOFS_ROOT],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )


def unmount_mounts(guests):
    with MOUNTS_LOCK:
        for guest in guests:
            if not guest:
                continue
            subprocess.run(["umount", "-l", guest], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            ACTIVE_MOUNTS.pop(guest, None)


def mount_mounts(entries):
    ensure_virtiofs()
    mounted_keys = []
    errors = []
    with MOUNTS_LOCK:
        for m in entries:
            key = m.get("key", "")
            host = m.get("host", "")
            guest = m.get("guest", "")
            read_only = bool(m.get("read_only", True))
            if not key or not guest:
                continue
            label = f"{host} -> {guest}" if host else guest
            src = os.path.join(VIRTIOFS_ROOT, key)
            try:
                if not os.path.isdir(src):
                    errors.append(f"Mount '{label}' skipped: shared folder not available in VirtioFS")
                    continue
                if os.path.exists(guest) and not os.path.isdir(guest):
                    errors.append(f"Mount '{label}' skipped: VM path '{guest}' exists and is not a folder")
                    continue
                os.makedirs(guest, exist_ok=True)
                res = subprocess.run(["mount", "--bind", src, guest], capture_output=True, text=True)
                if res.returncode != 0:
                    detail = res.stderr.strip() or res.stdout.strip() or "bind mount failed"
                    errors.append(f"Mount '{label}' failed: {detail}")
                    continue
                if read_only:
                    ro = subprocess.run(["mount", "-o", "remount,bind,ro", guest], capture_output=True, text=True)
                    if ro.returncode != 0:
                        detail = ro.stderr.strip() or ro.stdout.strip() or "read-only remount failed"
                        subprocess.run(["umount", "-l", guest], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                        errors.append(f"Mount '{label}' failed: {detail}")
                        continue
                ACTIVE_MOUNTS[guest] = (key, read_only)
                mounted_keys.append(key)
            except Exception as exc:
                errors.append(f"Mount '{label}' failed: {exc}")
    return mounted_keys, errors


def docker_socket_ready():
    if not os.path.exists(DOCKER_SOCK):
        return False
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(2.0)
        s.connect(DOCKER_SOCK)
        s.close()
        return True
    except OSError:
        return False


def ensure_docker_nonroot_access():
    try:
        subprocess.run(
            ["usermod", "-aG", "docker", "navix"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=30,
        )
    except Exception:
        pass
    try:
        dropin_dir = "/etc/systemd/system/docker.socket.d"
        os.makedirs(dropin_dir, exist_ok=True)
        dropin_path = os.path.join(dropin_dir, "navix.conf")
        desired = "[Socket]\nSocketUser=root\nSocketGroup=docker\nSocketMode=0666\n"
        existing = None
        if os.path.exists(dropin_path):
            with open(dropin_path, "r", encoding="utf-8") as fh:
                existing = fh.read()
        if existing != desired:
            with open(dropin_path, "w", encoding="utf-8") as fh:
                fh.write(desired)
            subprocess.run(
                ["systemctl", "daemon-reload"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=30,
            )
    except Exception:
        pass
    try:
        if os.path.exists(DOCKER_SOCK):
            os.chmod(DOCKER_SOCK, 0o666)
    except OSError:
        pass


def setup_docker():
    with DOCKER_LOCK:
        if docker_socket_ready():
            ensure_docker_nonroot_access()
            return None
        env = os.environ.copy()
        env["DEBIAN_FRONTEND"] = "noninteractive"
        if shutil.which("dockerd") is None:
            try:
                upd = subprocess.run(
                    ["apt-get", "-o", "DPkg::Lock::Timeout=60", "update", "-qq"],
                    env=env,
                    capture_output=True,
                    text=True,
                    timeout=600,
                )
            except subprocess.TimeoutExpired:
                return "apt-get update timed out"
            if upd.returncode != 0:
                return f"apt-get update failed: {upd.stderr.strip() or upd.stdout.strip()}"
            try:
                inst = subprocess.run(
                    ["apt-get", "-o", "DPkg::Lock::Timeout=60", "install", "-y", "-qq", "docker.io"],
                    env=env,
                    capture_output=True,
                    text=True,
                    timeout=900,
                )
            except subprocess.TimeoutExpired:
                return "docker.io installation timed out"
            if inst.returncode != 0:
                return f"docker.io installation failed: {inst.stderr.strip() or inst.stdout.strip()}"
        ensure_docker_nonroot_access()
        try:
            start = subprocess.run(
                ["systemctl", "enable", "--now", "docker.socket", "docker.service"],
                capture_output=True,
                text=True,
                timeout=60,
            )
        except subprocess.TimeoutExpired:
            return "systemctl enable docker.service timed out"
        if start.returncode != 0:
            return f"failed to start docker.service: {start.stderr.strip() or start.stdout.strip()}"
        deadline = time.time() + 25.0
        while time.time() < deadline:
            if docker_socket_ready():
                ensure_docker_nonroot_access()
                return None
            time.sleep(0.25)
        return "docker.service started, but /var/run/docker.sock did not become ready"


def handle_docker_proxy(conn):
    try:
        dsock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        dsock.connect(DOCKER_SOCK)
    except OSError as exc:
        write_frame(conn, json.dumps({"ok": False, "error": str(exc)}).encode("utf-8"))
        return

    write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))

    def pump(src, dst):
        try:
            while True:
                data = src.recv(32768)
                if not data:
                    break
                dst.sendall(data)
        except OSError:
            pass
        finally:
            try:
                dst.shutdown(socket.SHUT_WR)
            except OSError:
                pass

    t = threading.Thread(target=pump, args=(dsock, conn), daemon=True)
    t.start()
    pump(conn, dsock)
    t.join(timeout=2.0)
    try:
        dsock.close()
    except OSError:
        pass


def set_winsize(fd, rows, cols):
    try:
        winsize = struct.pack("HHHH", max(1, rows), max(1, cols), 0, 0)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, winsize)
    except OSError:
        pass


def resolve_user():
    try:
        return pwd.getpwnam("navix")
    except KeyError:
        return pwd.getpwuid(0)


def handle_pty(conn, req):
    cols = int(req.get("cols", 80))
    rows = int(req.get("rows", 24))
    cwd = req.get("cwd") or ""
    term = req.get("term") or "xterm-256color"
    colorterm = req.get("colorterm") or "truecolor"
    pw = resolve_user()
    shell = pw.pw_shell if (pw.pw_shell and os.path.exists(pw.pw_shell)) else "/bin/bash"
    start_dir = cwd if (cwd and os.path.isdir(cwd)) else (pw.pw_dir if os.path.isdir(pw.pw_dir) else "/")

    master_fd, slave_fd = pty.openpty()
    set_winsize(slave_fd, rows, cols)

    pid = os.fork()
    if pid == 0:
        try:
            os.close(master_fd)
            os.setsid()
            fcntl.ioctl(slave_fd, termios.TIOCSCTTY, 0)
            os.dup2(slave_fd, 0)
            os.dup2(slave_fd, 1)
            os.dup2(slave_fd, 2)
            if slave_fd > 2:
                os.close(slave_fd)
            if pw.pw_uid != 0:
                os.initgroups(pw.pw_name, pw.pw_gid)
                os.setgid(pw.pw_gid)
                os.setuid(pw.pw_uid)
            os.chdir(start_dir)
            env = {
                "HOME": pw.pw_dir,
                "PWD": start_dir,
                "USER": pw.pw_name,
                "LOGNAME": pw.pw_name,
                "SHELL": shell,
                "TERM": term,
                "COLORTERM": colorterm,
                "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                "LANG": "C.UTF-8",
            }
            argv0 = "-" + os.path.basename(shell)
            os.execve(shell, [argv0], env)
        except Exception:
            os._exit(127)

    os.close(slave_fd)
    write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))

    conn.setblocking(True)
    stop_event = threading.Event()

    def reap_child():
        for sig in (signal.SIGHUP, signal.SIGTERM, signal.SIGKILL):
            deadline = time.time() + (0.6 if sig != signal.SIGKILL else 1.0)
            while time.time() < deadline:
                try:
                    waited_pid, status = os.waitpid(pid, os.WNOHANG)
                    if waited_pid == pid:
                        return os.waitstatus_to_exitcode(status)
                except ChildProcessError:
                    return 0
                time.sleep(0.05)
            try:
                os.killpg(pid, sig)
            except ProcessLookupError:
                return 0
            except Exception:
                pass
        try:
            waited_pid, status = os.waitpid(pid, os.WNOHANG)
            if waited_pid == pid:
                return os.waitstatus_to_exitcode(status)
        except Exception:
            pass
        return 0

    def pty_to_sock():
        try:
            while not stop_event.is_set():
                r, _, _ = select.select([master_fd], [], [], 0.1)
                if not r:
                    continue
                try:
                    data = os.read(master_fd, 16384)
                except OSError as e:
                    if e.errno == errno.EIO:
                        break
                    raise
                if not data:
                    break
                write_frame(conn, b"\x01" + data)
        except Exception:
            pass
        finally:
            stop_event.set()
            code = reap_child()
            try:
                write_frame(conn, b"\x03" + struct.pack(">i", code))
            except Exception:
                pass
            try:
                conn.shutdown(socket.SHUT_RDWR)
            except Exception:
                pass

    reader = threading.Thread(target=pty_to_sock, daemon=True)
    reader.start()

    try:
        while not stop_event.is_set():
            frame = read_frame(conn)
            if frame is None:
                break
            if not frame:
                continue
            kind = frame[0]
            if kind == 0x01:
                view = memoryview(frame)[1:]
                while view and not stop_event.is_set():
                    written = os.write(master_fd, view)
                    if written <= 0:
                        break
                    view = view[written:]
            elif kind == 0x02 and len(frame) >= 5:
                c, r = struct.unpack(">HH", frame[1:5])
                set_winsize(master_fd, r, c)
    except Exception:
        pass
    finally:
        stop_event.set()
        try:
            os.killpg(pid, signal.SIGHUP)
        except Exception:
            pass
        reader.join(timeout=3.0)
        try:
            os.close(master_fd)
        except Exception:
            pass


def expand_guest_path(path):
    if path == "~" or path.startswith("~/"):
        pw = resolve_user()
        return pw.pw_dir if path == "~" else os.path.join(pw.pw_dir, path[2:])
    return path


def chown_path_if_in_home(path):
    try:
        pw = resolve_user()
        if pw.pw_uid == 0:
            return
        home = os.path.realpath(pw.pw_dir)
        target = os.path.realpath(path)
        if target != home and not target.startswith(home + os.sep):
            return
        os.lchown(path, pw.pw_uid, pw.pw_gid)
    except OSError:
        pass


def chown_if_in_user_home(dest):
    chown_path_if_in_home(dest)
    try:
        pw = resolve_user()
        if pw.pw_uid == 0:
            return
        home = os.path.realpath(pw.pw_dir)
        target = os.path.realpath(dest)
        if target != home and not target.startswith(home + os.sep):
            return
        if os.path.isdir(dest) and not os.path.islink(dest):
            for dirpath, dirnames, filenames in os.walk(dest, followlinks=False):
                for d in dirnames:
                    os.lchown(os.path.join(dirpath, d), pw.pw_uid, pw.pw_gid)
                for f in filenames:
                    os.lchown(os.path.join(dirpath, f), pw.pw_uid, pw.pw_gid)
    except OSError:
        pass


def normalize_guest_path(raw, allow_root=False):
    if not raw or not raw.strip():
        return None
    expanded = expand_guest_path(raw.strip())
    if not expanded.startswith("/"):
        return None
    parts = []
    for part in expanded.split("/"):
        if part in ("", "."):
            continue
        if part == "..":
            return None
        parts.append(part)
    if not parts:
        return "/" if allow_root else None
    return "/" + "/".join(parts)


def is_safe_entry_name(name):
    return (
        bool(name)
        and name not in (".", "..")
        and "/" not in name
        and "\\" not in name
        and "\x00" not in name
    )


def normalize_exclude_patterns(exclude_dirs, include_git):
    patterns = []
    if not include_git:
        patterns.append(".git")
    for raw in exclude_dirs or []:
        p = str(raw).strip()
        while p.startswith("./"):
            p = p[2:]
        p = p.strip("/")
        if p and p not in patterns:
            patterns.append(p)
    return patterns


def should_exclude_dir(rel_posix, dir_name, patterns):
    for pat in patterns:
        if "/" in pat:
            if rel_posix == pat or rel_posix.startswith(pat + "/"):
                return True
        else:
            if dir_name == pat:
                return True
    return False


def handle_copy_to_vm(conn, req):
    raw_dest = req.get("guest_path", "")
    src_name = str(req.get("src_name") or "").strip()
    src_is_dir = bool(req.get("src_is_dir", False))
    force = bool(req.get("force", False))
    if not raw_dest or not raw_dest.strip():
        write_frame(conn, json.dumps({"ok": False, "error": "missing guest_path"}).encode("utf-8"))
        return
    dest = normalize_guest_path(raw_dest, allow_root=True)
    if not dest:
        write_frame(
            conn,
            json.dumps({
                "ok": False,
                "error": "VM destination path must be an absolute path without '..' segments",
            }).encode("utf-8"),
        )
        return
    if os.path.isdir(dest):
        if not is_safe_entry_name(src_name):
            write_frame(
                conn,
                json.dumps({
                    "ok": False,
                    "error": f"cannot copy into existing directory '{dest}': invalid source name",
                }).encode("utf-8"),
            )
            return
        dest = os.path.join(dest, src_name)
    elif not src_is_dir and raw_dest.endswith("/"):
        write_frame(
            conn,
            json.dumps({
                "ok": False,
                "error": f"destination directory '{raw_dest}' does not exist",
            }).encode("utf-8"),
        )
        return
    if dest == "/":
        write_frame(
            conn,
            json.dumps({"ok": False, "error": "cannot overwrite root directory '/'"}).encode("utf-8"),
        )
        return
    if os.path.lexists(dest):
        dst_is_dir = os.path.isdir(dest) and not os.path.islink(dest)
        if src_is_dir != dst_is_dir:
            src_kind = "directory" if src_is_dir else "file"
            dst_kind = "directory" if dst_is_dir else "file"
            write_frame(
                conn,
                json.dumps({
                    "ok": False,
                    "error": f"type mismatch: source is a {src_kind}, but destination '{dest}' is a {dst_kind}",
                }).encode("utf-8"),
            )
            return
        if not force:
            kind = "directory" if dst_is_dir else "file"
            write_frame(
                conn,
                json.dumps({
                    "ok": False,
                    "error": f"destination {kind} '{dest}' already exists (use --force to overwrite)",
                }).encode("utf-8"),
            )
            return

    parent = os.path.dirname(dest) or "/"
    if os.path.exists(parent) and not os.path.isdir(parent):
        write_frame(
            conn,
            json.dumps({"ok": False, "error": f"parent path '{parent}' is not a directory"}).encode("utf-8"),
        )
        return

    staging = None
    created_parents = []
    r_fd = None
    try:
        probe = parent
        while probe and probe != "/" and not os.path.exists(probe):
            created_parents.append(probe)
            probe = os.path.dirname(probe)
        os.makedirs(parent, exist_ok=True)
        staging = tempfile.mkdtemp(prefix=".navix-cp-", dir=parent)
        write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))
        r_fd, w_fd = os.pipe()

        def feeder():
            try:
                while True:
                    chunk = read_frame(conn)
                    if not chunk:
                        break
                    view = memoryview(chunk)
                    while view:
                        try:
                            written = os.write(w_fd, view)
                        except BrokenPipeError:
                            return
                        if written <= 0:
                            return
                        view = view[written:]
            except OSError:
                pass
            finally:
                try:
                    os.close(w_fd)
                except OSError:
                    pass

        t = threading.Thread(target=feeder, daemon=True)
        t.start()
        rf = os.fdopen(r_fd, "rb")
        r_fd = None
        staging_real = os.path.realpath(staging)
        with rf:
            with tarfile.open(fileobj=rf, mode="r|*") as tf:
                for member in tf:
                    norm_name = os.path.normpath(member.name)
                    if (
                        member.name.startswith("/")
                        or norm_name == ".."
                        or norm_name.startswith(".." + os.sep)
                        or (norm_name != "payload" and not norm_name.startswith("payload" + os.sep))
                    ):
                        raise RuntimeError(f"unsafe archive entry path: {member.name}")
                    if member.isdev() or member.isfifo():
                        raise RuntimeError(f"unsupported special file in archive: {member.name}")
                    target_path = os.path.realpath(os.path.join(staging_real, norm_name))
                    if target_path != staging_real and not target_path.startswith(staging_real + os.sep):
                        raise RuntimeError(f"archive entry escapes staging dir: {member.name}")
                    if member.islnk():
                        link_norm = os.path.normpath(member.linkname)
                        if link_norm.startswith("/") or link_norm == ".." or link_norm.startswith(".." + os.sep):
                            raise RuntimeError(f"unsafe hardlink target: {member.linkname}")
                    try:
                        tf.extract(member, path=staging, set_attrs=True, filter="fully_trusted")
                    except TypeError:
                        tf.extract(member, path=staging, set_attrs=True)
        t.join(timeout=2.0)

        payload = os.path.join(staging, "payload")
        if not os.path.lexists(payload):
            raise RuntimeError("transferred archive missing payload entry")
        if os.path.lexists(dest):
            if os.path.isdir(dest) and not os.path.islink(dest):
                shutil.rmtree(dest)
            else:
                os.unlink(dest)
        shutil.move(payload, dest)
        chown_if_in_user_home(dest)
        for created in created_parents:
            chown_path_if_in_home(created)
        shutil.rmtree(staging, ignore_errors=True)
        staging = None
        write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))
    except Exception as exc:
        if r_fd is not None:
            try:
                os.close(r_fd)
            except OSError:
                pass
        if staging is not None:
            shutil.rmtree(staging, ignore_errors=True)
        write_frame(conn, json.dumps({"ok": False, "error": str(exc)}).encode("utf-8"))


def handle_copy_from_vm(conn, req):
    raw_src = req.get("guest_path", "")
    src = normalize_guest_path(raw_src) if raw_src else None
    if not src:
        write_frame(
            conn,
            json.dumps({
                "ok": False,
                "error": "VM source path must be an absolute non-root path without '.' or '..' segments",
            }).encode("utf-8"),
        )
        return
    if not os.path.lexists(src):
        write_frame(conn, json.dumps({"ok": False, "error": f"source path not found in VM: {raw_src}"}).encode("utf-8"))
        return
    src_is_dir = os.path.isdir(src) and not os.path.islink(src)
    patterns = normalize_exclude_patterns(
        req.get("exclude_dirs", []),
        bool(req.get("include_git", False)),
    )
    write_frame(
        conn,
        json.dumps({"ok": True, "is_dir": src_is_dir, "src_name": os.path.basename(src)}).encode("utf-8"),
    )
    r_fd, w_fd = os.pipe()
    writer_err = [None]

    def writer():
        try:
            with os.fdopen(w_fd, "wb") as wf:
                with tarfile.open(fileobj=wf, mode="w|") as tf:
                    if not src_is_dir:
                        tf.add(src, arcname="payload", recursive=False)
                    else:
                        src_root = src.rstrip("/") or "/"
                        tf.add(src_root, arcname="payload", recursive=False)
                        for dirpath, dirnames, filenames in os.walk(src_root, followlinks=False):
                            rel_dir = os.path.relpath(dirpath, src_root)
                            kept_dirs = []
                            for d in sorted(dirnames):
                                rel_sub = d if rel_dir == "." else os.path.join(rel_dir, d)
                                rel_posix = rel_sub.replace(os.sep, "/")
                                if should_exclude_dir(rel_posix, d, patterns):
                                    continue
                                kept_dirs.append(d)
                                full_d = os.path.join(dirpath, d)
                                tf.add(full_d, arcname=os.path.join("payload", rel_sub), recursive=False)
                            dirnames[:] = kept_dirs
                            for fn in sorted(filenames):
                                rel_file = fn if rel_dir == "." else os.path.join(rel_dir, fn)
                                full_f = os.path.join(dirpath, fn)
                                tf.add(full_f, arcname=os.path.join("payload", rel_file), recursive=False)
        except Exception as exc:
            writer_err[0] = str(exc)

    t = threading.Thread(target=writer, daemon=True)
    t.start()
    try:
        while True:
            chunk = os.read(r_fd, 32768)
            if not chunk:
                break
            write_frame(conn, chunk)
        write_frame(conn, b"")
    finally:
        os.close(r_fd)
        t.join(timeout=2.0)
    if writer_err[0] is not None:
        write_frame(conn, json.dumps({"ok": False, "error": writer_err[0]}).encode("utf-8"))
    else:
        write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))


def handle_client(conn):
    try:
        raw = read_frame(conn)
        if not raw:
            return
        req = json.loads(raw.decode("utf-8"))
        op = req.get("op")
        if op == "ping":
            ensure_virtiofs()
            write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))
        elif op == "unmount_mounts":
            unmount_mounts(req.get("guests", []))
            write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))
        elif op == "mount_mounts":
            mounted, errs = mount_mounts(req.get("mounts", []))
            write_frame(
                conn,
                json.dumps({"ok": True, "mounted": mounted, "errors": errs}).encode("utf-8"),
            )
        elif op == "setup_docker":
            err = setup_docker()
            if err:
                write_frame(conn, json.dumps({"ok": False, "error": err}).encode("utf-8"))
            else:
                write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))
        elif op == "docker_proxy":
            handle_docker_proxy(conn)
        elif op == "open_pty":
            handle_pty(conn, req)
        elif op == "copy_to_vm":
            handle_copy_to_vm(conn, req)
        elif op == "copy_from_vm":
            handle_copy_from_vm(conn, req)
        else:
            write_frame(conn, json.dumps({"ok": False, "error": f"unknown op: {op}"}).encode("utf-8"))
    except Exception as exc:
        try:
            write_frame(conn, json.dumps({"ok": False, "error": str(exc)}).encode("utf-8"))
        except Exception:
            pass
    finally:
        try:
            conn.close()
        except Exception:
            pass


def grow_root_disk():
    try:
        res = subprocess.run(
            ["findmnt", "-n", "-o", "SOURCE", "/"],
            capture_output=True,
            text=True,
        )
        root_dev = res.stdout.strip()
        if not root_dev.startswith("/dev/"):
            return
        disk = root_dev.rstrip("0123456789")
        part = root_dev[len(disk):]
        if disk.endswith("p") and part:
            disk = disk[:-1]
        if disk and part:
            if shutil.which("growpart"):
                subprocess.run(["growpart", disk, part], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if shutil.which("resize2fs"):
                subprocess.run(["resize2fs", root_dev], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except Exception:
        pass


def ensure_swap():
    try:
        if os.path.exists("/proc/swaps"):
            with open("/proc/swaps", "r", encoding="utf-8") as f:
                if len(f.read().strip().splitlines()) > 1:
                    return
        swap = "/swapfile"
        if os.path.isfile(swap):
            activate = subprocess.run(
                ["swapon", swap],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if activate.returncode != 0:
                try:
                    os.unlink(swap)
                except OSError:
                    return
        if not os.path.isfile(swap):
            stat = os.statvfs("/")
            free = stat.f_bavail * stat.f_frsize
            gib = 1024 ** 3
            if free >= 14 * gib:
                size = 8 * gib
            elif free >= 8 * gib:
                size = 4 * gib
            elif free >= 4 * gib:
                size = 2 * gib
            else:
                return
            res = subprocess.run(
                ["fallocate", "-l", str(size), swap],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if res.returncode != 0:
                return
            os.chmod(swap, 0o600)
            mk = subprocess.run(
                ["mkswap", swap],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if mk.returncode != 0:
                try:
                    os.unlink(swap)
                except OSError:
                    pass
                return
            activate = subprocess.run(
                ["swapon", swap],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if activate.returncode != 0:
                return
        else:
            os.chmod(swap, 0o600)
        fstab = "/etc/fstab"
        try:
            with open(fstab, "r", encoding="utf-8") as f:
                has_swap = "/swapfile" in f.read()
        except OSError:
            has_swap = False
        if not has_swap:
            with open(fstab, "a", encoding="utf-8") as f:
                f.write("\n/swapfile none swap sw 0 0\n")
        with open("/etc/sysctl.d/99-navix-swap.conf", "w", encoding="utf-8") as f:
            f.write("vm.swappiness=30\n")
        subprocess.run(
            ["sysctl", "-q", "vm.swappiness=30"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except Exception:
        pass


def main():
    grow_root_disk()
    ensure_swap()
    ensure_virtiofs()
    srv = socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((socket.VMADDR_CID_ANY, PORT))
    srv.listen(64)
    while True:
        conn, _ = srv.accept()
        threading.Thread(target=handle_client, args=(conn,), daemon=True).start()


if __name__ == "__main__":
    main()
"#;
