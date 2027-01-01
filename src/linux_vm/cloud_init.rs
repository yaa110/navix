use std::{fs, path::Path};

use anyhow::{Context, Result};

use crate::linux_vm::protocol::GUEST_VSOCK_PORT;

const SECTOR_SIZE: usize = 512;
const SECTORS_PER_CLUSTER: usize = 4; // 2048 bytes per cluster
const CLUSTER_SIZE: usize = SECTOR_SIZE * SECTORS_PER_CLUSTER;
const TOTAL_SECTORS: usize = 4096; // 2 MiB FAT16 image
const RESERVED_SECTORS: usize = 1;
const NUM_FATS: usize = 2;
const ROOT_ENTRIES: usize = 64;
const ROOT_DIR_SECTORS: usize = (ROOT_ENTRIES * 32) / SECTOR_SIZE; // 4
const SECTORS_PER_FAT: usize = 4; // covers up to 1024 clusters (~2 MiB)

/// Generates a NoCloud `cidata` FAT16 seed disk image containing `meta-data`
/// and `user-data` for cloud-init bootstrap (zero external tooling required).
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
/// `user-data` (using VFAT LFN entries so Linux cloud-init finds the exact
/// lowercase hyphenated filenames).
pub fn build_fat16_cidata(meta_data: &[u8], user_data: &[u8]) -> Result<Vec<u8>> {
    let mut img = vec![0u8; TOTAL_SECTORS * SECTOR_SIZE];

    // Boot sector / BPB (FAT16)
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
    img[21] = 0xf8; // fixed disk media descriptor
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

    // FAT media header entries 0 and 1.
    set_fat16(&mut img, fat1_offset, 0, 0xfff8);
    set_fat16(&mut img, fat1_offset, 1, 0xffff);

    let mut next_cluster: u16 = 2;
    let mut dir_slot: usize = 0;

    // Volume label entry (`CIDATA     `).
    let vol_off = root_offset + dir_slot * 32;
    img[vol_off..vol_off + 11].copy_from_slice(b"CIDATA     ");
    img[vol_off + 11] = 0x08; // ATTR_VOLUME_ID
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

        // Write VFAT LFN entry (single entry suffices for <= 13 chars).
        let checksum = sfn_checksum(&short_name);
        let lfn_off = root_offset + dir_slot * 32;
        write_lfn_entry(&mut img[lfn_off..lfn_off + 32], long_name, checksum);
        dir_slot += 1;

        // Write 8.3 short directory entry.
        let sfn_off = root_offset + dir_slot * 32;
        img[sfn_off..sfn_off + 11].copy_from_slice(&short_name);
        img[sfn_off + 11] = 0x20; // ATTR_ARCHIVE
        put_le16(&mut img, sfn_off + 26, first_cluster);
        put_le32(&mut img, sfn_off + 28, contents.len() as u32);
        dir_slot += 1;
    }

    // Mirror FAT1 into FAT2.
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
    entry[0] = 0x41; // last & first LFN entry (seq 1)
    entry[11] = 0x0f; // ATTR_LONG_NAME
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

fn render_user_data() -> String {
    let agent = GUEST_AGENT_PY.replace("__VSOCK_PORT__", &GUEST_VSOCK_PORT.to_string());
    let agent_indented = indent_yaml_block(&agent, 6);
    let systemd_unit = indent_yaml_block(SYSTEMD_UNIT, 6);
    let openrc_service = indent_yaml_block(OPENRC_SERVICE, 6);
    let profile_hook = indent_yaml_block(OSC7_PROFILE_HOOK, 6);

    format!(
        r#"#cloud-config
users:
  - name: navix
    sudo: ALL=(ALL) NOPASSWD:ALL
    groups: [sudo, wheel]
    shell: /bin/sh
    lock_passwd: false
    plain_text_passwd: navix
growpart:
  mode: auto
  devices: ['/']
resize_rootfs: true
write_files:
  - path: /usr/local/bin/navix-guest-agent
    permissions: '0755'
    content: |
{agent_indented}
  - path: /etc/systemd/system/navix-guest-agent.service
    permissions: '0644'
    content: |
{systemd_unit}
  - path: /etc/init.d/navix-guest-agent
    permissions: '0755'
    content: |
{openrc_service}
  - path: /etc/profile.d/navix-osc7.sh
    permissions: '0644'
    content: |
{profile_hook}
runcmd:
  - |
    if [ -x /bin/bash ]; then
      sed -i 's|^navix:\(.*\):/bin/sh$|navix:\1:/bin/bash|' /etc/passwd || true
    fi
    modprobe vsock || true
    modprobe vmw_vsock_virtio_transport || true
    modprobe virtiofs || true
    mkdir -p /run/navix/mounts /mnt/volumes
    mount -t virtiofs navix-mounts /run/navix/mounts || true
    if command -v systemctl >/dev/null 2>&1; then
      systemctl daemon-reload
      systemctl enable --now navix-guest-agent.service
    elif command -v rc-update >/dev/null 2>&1; then
      rc-update add navix-guest-agent default
      rc-service navix-guest-agent start
    else
      nohup /usr/local/bin/navix-guest-agent >/var/log/navix-guest-agent.log 2>&1 &
    fi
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

[Install]
WantedBy=multi-user.target
"#;

const OPENRC_SERVICE: &str = r#"#!/sbin/openrc-run
name="navix-guest-agent"
command="/usr/bin/env"
command_args="python3 /usr/local/bin/navix-guest-agent"
command_background=true
pidfile="/run/navix-guest-agent.pid"

depend() {
    need localmount
}
"#;

const OSC7_PROFILE_HOOK: &str = r#"if [ -n "${BASH_VERSION:-}" ]; then
  __navix_osc7() { printf '\033]7;file://%s%s\007' "${HOSTNAME:-linux}" "$PWD"; }
  case "${PROMPT_COMMAND:-}" in
    *__navix_osc7*) ;;
    "") PROMPT_COMMAND="__navix_osc7" ;;
    *) PROMPT_COMMAND="__navix_osc7;${PROMPT_COMMAND}" ;;
  esac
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
import sys
import tarfile
import tempfile
import termios
import threading

PORT = __VSOCK_PORT__
VIRTIOFS_ROOT = "/run/navix/mounts"
ACTIVE_MOUNTS = {}
MOUNTS_LOCK = threading.Lock()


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


def sync_mounts(desired):
    ensure_virtiofs()
    errors = []
    desired_map = {}
    for m in desired:
        key = m.get("key", "")
        guest = m.get("guest", "")
        read_only = bool(m.get("read_only", True))
        if key and guest:
            desired_map[guest] = (key, read_only)

    with MOUNTS_LOCK:
        for guest in list(ACTIVE_MOUNTS.keys()):
            if guest not in desired_map or ACTIVE_MOUNTS[guest] != desired_map[guest]:
                subprocess.run(["umount", "-l", guest], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                ACTIVE_MOUNTS.pop(guest, None)

        for guest, (key, read_only) in desired_map.items():
            if ACTIVE_MOUNTS.get(guest) == (key, read_only):
                continue
            src = os.path.join(VIRTIOFS_ROOT, key)
            try:
                os.makedirs(guest, exist_ok=True)
                res = subprocess.run(["mount", "--bind", src, guest], capture_output=True, text=True)
                if res.returncode != 0:
                    errors.append(f"{guest}: {res.stderr.strip() or 'bind mount failed'}")
                    continue
                if read_only:
                    subprocess.run(["mount", "-o", "remount,bind,ro", guest], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                ACTIVE_MOUNTS[guest] = (key, read_only)
            except Exception as exc:
                errors.append(f"{guest}: {exc}")
    return errors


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
    shell = pw.pw_shell if (pw.pw_shell and os.path.exists(pw.pw_shell)) else "/bin/sh"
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

    # Multiplex framed messages: 0x01=data, 0x02=resize(u16 cols,u16 rows), 0x03=exit(i32)
    conn.setblocking(True)
    stop_event = threading.Event()

    def pty_to_sock():
        try:
            while not stop_event.is_set():
                r, _, _ = select.select([master_fd], [], [], 0.25)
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
            try:
                _, status = os.waitpid(pid, 0)
                code = os.waitstatus_to_exitcode(status)
            except Exception:
                code = 0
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
                os.write(master_fd, frame[1:])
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
        try:
            os.close(master_fd)
        except Exception:
            pass
        reader.join(timeout=1.0)


def handle_copy_to_vm(conn, req):
    dest = req.get("guest_path", "")
    if not dest:
        write_frame(conn, json.dumps({"ok": False, "error": "missing guest_path"}).encode("utf-8"))
        return
    dest = os.path.expanduser(dest)
    is_dir_hint = dest.endswith("/") or os.path.isdir(dest)
    parent = dest if is_dir_hint else (os.path.dirname(dest) or "/")
    staging = None
    try:
        os.makedirs(parent, exist_ok=True)
        write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))
        r_fd, w_fd = os.pipe()

        def feeder():
            try:
                while True:
                    chunk = read_frame(conn)
                    if not chunk:
                        break
                    os.write(w_fd, chunk)
            finally:
                os.close(w_fd)

        t = threading.Thread(target=feeder, daemon=True)
        t.start()
        extract_root = dest if is_dir_hint else tempfile.mkdtemp(prefix=".navix-cp-", dir=parent)
        if not is_dir_hint:
            staging = extract_root
        with os.fdopen(r_fd, "rb") as rf:
            with tarfile.open(fileobj=rf, mode="r|*") as tf:
                tf.extractall(path=extract_root)
        t.join(timeout=2.0)
        if staging is not None:
            entries = os.listdir(staging)
            if len(entries) == 1:
                src_entry = os.path.join(staging, entries[0])
                if os.path.exists(dest) and os.path.isdir(dest) and not os.path.islink(dest):
                    shutil.rmtree(dest)
                elif os.path.lexists(dest):
                    os.unlink(dest)
                shutil.move(src_entry, dest)
            else:
                os.makedirs(dest, exist_ok=True)
                for name in entries:
                    shutil.move(os.path.join(staging, name), os.path.join(dest, name))
            shutil.rmtree(staging, ignore_errors=True)
            staging = None
        write_frame(conn, json.dumps({"ok": True}).encode("utf-8"))
    except Exception as exc:
        if staging is not None:
            shutil.rmtree(staging, ignore_errors=True)
        write_frame(conn, json.dumps({"ok": False, "error": str(exc)}).encode("utf-8"))


def handle_copy_from_vm(conn, req):
    src = req.get("guest_path", "")
    if not src or not os.path.exists(src):
        write_frame(conn, json.dumps({"ok": False, "error": f"path not found in VM: {src}"}).encode("utf-8"))
        return
    write_frame(conn, json.dumps({"ok": True, "is_dir": os.path.isdir(src)}).encode("utf-8"))
    r_fd, w_fd = os.pipe()

    def writer():
        try:
            with os.fdopen(w_fd, "wb") as wf:
                with tarfile.open(fileobj=wf, mode="w|") as tf:
                    arcname = os.path.basename(src.rstrip("/")) or "root"
                    tf.add(src, arcname=arcname)
        except Exception:
            pass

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
        elif op == "sync_mounts":
            errs = sync_mounts(req.get("mounts", []))
            write_frame(conn, json.dumps({"ok": True, "errors": errs}).encode("utf-8"))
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


def main():
    ensure_virtiofs()
    srv = socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((socket.VMADDR_CID_ANY, PORT))
    srv.listen(32)
    while True:
        conn, _ = srv.accept()
        threading.Thread(target=handle_client, args=(conn,), daemon=True).start()


if __name__ == "__main__":
    main()
"#;
