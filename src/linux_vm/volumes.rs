use std::{
    ffi::CStr,
    fs,
    path::{Path, PathBuf},
};

use objc2::rc::Retained;
use objc2_foundation::{
    NSNumber, NSString, NSURL, NSURLVolumeIsInternalKey, NSURLVolumeIsRemovableKey,
};

use crate::linux_vm::protocol::MountEntrySpec;

/// Discovers external/removable volumes currently mounted by macOS under `/Volumes`.
///
/// Excludes symlinks to the root filesystem (`Macintosh HD`) and internal disks so
/// plugged-in USB drives and external storage appear automatically at `/mnt/volumes/<Name>`.
pub fn discover_removable_volumes() -> Vec<MountEntrySpec> {
    let Ok(entries) = fs::read_dir("/Volumes") else {
        return Vec::new();
    };
    let mut mounts = Vec::new();
    let mut used_guests = std::collections::BTreeSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if is_removable_or_external_volume(&path) {
            let base = sanitize_volume_name(&name);
            let mut guest = format!("/mnt/volumes/{base}");
            let mut suffix = 2u32;
            while !used_guests.insert(guest.clone()) {
                guest = format!("/mnt/volumes/{base}-{suffix}");
                suffix += 1;
            }
            mounts.push(MountEntrySpec {
                host: path.to_string_lossy().into_owned(),
                guest,
                read_only: false,
            });
        }
    }
    mounts.sort_by(|a, b| a.guest.cmp(&b.guest));
    mounts
}

fn is_removable_or_external_volume(path: &Path) -> bool {
    if !is_real_mountpoint(path) {
        return false;
    }
    let Some(path_str) = path.to_str() else {
        return false;
    };
    let ns_path = NSString::from_str(path_str);
    let url = NSURL::fileURLWithPath_isDirectory(&ns_path, true);

    let removable = url_bool_resource(&url, unsafe { NSURLVolumeIsRemovableKey });
    if removable == Some(true) {
        return true;
    }
    let internal = url_bool_resource(&url, unsafe { NSURLVolumeIsInternalKey });
    internal == Some(false)
}

fn url_bool_resource(url: &NSURL, key: &NSString) -> Option<bool> {
    let mut out = None;
    let ok = unsafe { url.getResourceValue_forKey_error(&mut out, key) }.is_ok();
    if !ok {
        return None;
    }
    let obj = out?;
    let num: Retained<NSNumber> = obj.downcast().ok()?;
    Some(num.boolValue())
}

fn is_real_mountpoint(path: &Path) -> bool {
    let Ok(c_path) = std::ffi::CString::new(path.to_string_lossy().as_bytes()) else {
        return false;
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c_path.as_ptr(), &mut st) } != 0 {
        return false;
    }
    let mnt_on = unsafe { CStr::from_ptr(st.f_mntonname.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    let fs_type = unsafe { CStr::from_ptr(st.f_fstypename.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    if mnt_on == "/" || matches!(fs_type.as_str(), "devfs" | "autofs" | "nullfs") {
        return false;
    }
    PathBuf::from(mnt_on) == path
}

fn sanitize_volume_name(name: &str) -> String {
    let mut safe: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c == '\0' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    if safe.is_empty() || safe.chars().all(|c| c == '.') {
        safe = format!("_{safe}");
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::sanitize_volume_name;

    #[test]
    fn volume_names_cannot_escape_the_mount_root() {
        assert_eq!(sanitize_volume_name(".."), "_..");
        assert_eq!(sanitize_volume_name("."), "_.");
        assert_eq!(sanitize_volume_name("a/b"), "a_b");
        assert_eq!(sanitize_volume_name("a\0b"), "a_b");
    }
}
