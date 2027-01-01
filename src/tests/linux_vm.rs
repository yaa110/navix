use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    path::PathBuf,
};

use flate2::{Compression, write::DeflateEncoder};
use navix_settings::Host as _;
use tempfile::tempdir;

use crate::{
    gui::{
        WindowProfile,
        handlers::Action,
        widgets::{MenuItem, TAB_LINUX_ICON_GLYPH, Tab, TabBar},
    },
    linux_vm::{
        catalog::{ChecksumAlgo, parse_alpine_latest_cloud, parse_ubuntu_latest_lts},
        cloud_init::build_fat16_cidata,
        cp::{CopyDirection, parse_cp_endpoints},
        paths::{
            DownloadedImage, ImageRegistry, delete_downloaded_images, downloaded_version_for,
            host_arch_slug,
        },
        protocol::{
            DaemonRequest, STREAM_RESIZE, encode_resize_frame, read_frame, read_json, write_frame,
            write_json,
        },
        qcow2::{QCOW2_MAGIC, convert_qcow2_to_sparse_raw, is_qcow2},
    },
    manifest::{Config, LinuxDistro, MountMode},
    settings_host::NavixHost,
};

#[test]
fn overflow_menu_starts_with_new_tab_linux_machine_and_divider() {
    let items = MenuItem::overflow_items(1.0, 14.0);
    assert!(matches!(
        items[0],
        MenuItem::Action {
            action: Action::TabNew(None),
            label: "New Tab",
            ..
        }
    ));
    assert!(matches!(
        items[1],
        MenuItem::Action {
            action: Action::TabNewLinux,
            label: "New Linux Machine",
            ..
        }
    ));
    assert!(matches!(items[2], MenuItem::Splitter));
    assert!(
        !MenuItem::quick_overflow_items().iter().any(|item| matches!(
            item,
            MenuItem::Action {
                action: Action::TabNewLinux,
                ..
            }
        ))
    );
}

#[test]
fn quick_terminal_disallows_linux_machine_while_main_allows_it() {
    let conf = Config::default();
    let main = WindowProfile::main(&conf);
    let quick = WindowProfile::quick(&conf);
    assert!(main.allows_action(Action::TabNewLinux));
    assert!(!quick.allows_action(Action::TabNewLinux));
}

#[test]
fn settings_host_hides_custom_image_path_unless_custom_selected() {
    let mut values = BTreeMap::new();
    values.insert("linux_machine.linux".to_owned(), "ubuntu".to_owned());
    assert!(!NavixHost::is_field_visible(
        "linux_machine.custom_image_path",
        &values
    ));

    values.insert("linux_machine.linux".to_owned(), "alpine".to_owned());
    assert!(!NavixHost::is_field_visible(
        "linux_machine.custom_image_path",
        &values
    ));

    values.insert("linux_machine.linux".to_owned(), "custom".to_owned());
    assert!(NavixHost::is_field_visible(
        "linux_machine.custom_image_path",
        &values
    ));
}

#[test]
fn settings_host_version_annotation_and_delete_downloaded_images_preserve_custom() {
    let storage = tempdir().unwrap();
    let custom_dir = tempdir().unwrap();
    let custom_img = custom_dir.path().join("my-custom.raw");
    fs::write(&custom_img, b"custom-data").unwrap();

    let arch = host_arch_slug();
    let ubuntu_disk = storage.path().join(format!("ubuntu-{arch}-disk.raw"));
    fs::write(&ubuntu_disk, b"ubuntu-disk").unwrap();

    let mut reg = ImageRegistry::default();
    reg.images.insert(
        ImageRegistry::key(LinuxDistro::Ubuntu, arch),
        DownloadedImage {
            distro: "ubuntu".to_owned(),
            version: "26.04".to_owned(),
            arch: arch.to_owned(),
            disk_file: format!("ubuntu-{arch}-disk.raw"),
            source_url: "https://example.invalid/ubuntu.img".to_owned(),
            checksum: "abc".to_owned(),
        },
    );
    reg.save(storage.path()).unwrap();

    assert_eq!(
        downloaded_version_for(storage.path(), LinuxDistro::Ubuntu),
        Some("26.04".to_owned())
    );
    assert_eq!(
        downloaded_version_for(storage.path(), LinuxDistro::Custom),
        None
    );

    let mut values = BTreeMap::new();
    values.insert(
        "linux_machine.storage_path".to_owned(),
        storage.path().to_string_lossy().into_owned(),
    );
    assert_eq!(
        NavixHost::value_annotation("linux_machine.linux", "ubuntu", &values),
        Some("(Downloaded 26.04)".to_owned())
    );

    let actions = NavixHost::category_actions("Linux Machine");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].id, "linux_machine.delete_downloaded_images");

    let msg = NavixHost::run_action(actions[0].id, &values).unwrap();
    assert!(msg.contains("Deleted"));
    assert!(!ubuntu_disk.exists());
    assert!(custom_img.exists(), "custom image must never be deleted");
    assert_eq!(
        NavixHost::value_annotation("linux_machine.linux", "ubuntu", &values),
        None
    );
    assert_eq!(delete_downloaded_images(storage.path()).unwrap(), 0);
}

#[test]
fn ubuntu_catalog_picks_latest_lts_for_matching_arch() {
    let json = r#"{
        "products": {
            "com.ubuntu.cloud:server:24.04:arm64": {
                "arch": "arm64",
                "supported": true,
                "release_title": "24.04 LTS",
                "version": "24.04",
                "versions": {
                    "20250101": {
                        "items": {
                            "disk1.img": { "path": "noble/release-20250101/ubuntu-24.04-server-cloudimg-arm64.img", "sha256": "aaa" }
                        }
                    }
                }
            },
            "com.ubuntu.cloud:server:25.10:arm64": {
                "arch": "arm64",
                "supported": true,
                "release_title": "25.10",
                "version": "25.10",
                "versions": {
                    "20251015": {
                        "items": {
                            "disk1.img": { "path": "questing/release/ubuntu-25.10-server-cloudimg-arm64.img", "sha256": "bbb" }
                        }
                    }
                }
            },
            "com.ubuntu.cloud:server:26.04:arm64": {
                "arch": "arm64",
                "supported": true,
                "release_title": "26.04 LTS",
                "version": "26.04",
                "versions": {
                    "20260423": {
                        "items": {
                            "disk1.img": { "path": "resolute/release-20260423/ubuntu-26.04-server-cloudimg-arm64.img", "sha256": "CCC" }
                        }
                    }
                }
            }
        }
    }"#;

    let desc = parse_ubuntu_latest_lts(json, "arm64").unwrap();
    assert_eq!(desc.version, "26.04");
    assert_eq!(desc.arch, "arm64");
    assert_eq!(desc.checksum_algo, ChecksumAlgo::Sha256);
    assert_eq!(desc.checksum_hex, "ccc");
    assert!(desc.url.ends_with("ubuntu-26.04-server-cloudimg-arm64.img"));
    assert!(parse_ubuntu_latest_lts(json, "amd64").is_err());
}

#[test]
fn alpine_catalog_picks_nocloud_uefi_cloudinit_for_arch() {
    let yaml = r#"
- file: aws_alpine-3.22.0-aarch64-uefi-tiny-r0.qcow2
  arch: aarch64
  cloud: aws
  firmware: uefi
  bootstrap: tiny
  version: "3.22.0"
  sha512: "111"
- file: nocloud_alpine-3.22.1-aarch64-uefi-cloudinit-r0.qcow2
  arch: aarch64
  cloud: nocloud
  firmware: uefi
  bootstrap: cloudinit
  version: "3.22.1"
  sha512: "ABCDEF"
- file: nocloud_alpine-3.22.1-x86_64-uefi-cloudinit-r0.qcow2
  arch: x86_64
  cloud: nocloud
  firmware: uefi
  bootstrap: cloudinit
  version: "3.22.1"
  sha256: "999"
"#;

    let arm = parse_alpine_latest_cloud(yaml, "arm64").unwrap();
    assert_eq!(arm.version, "3.22.1");
    assert_eq!(arm.checksum_algo, ChecksumAlgo::Sha512);
    assert_eq!(arm.checksum_hex, "abcdef");

    let x64 = parse_alpine_latest_cloud(yaml, "amd64").unwrap();
    assert_eq!(x64.version, "3.22.1");
    assert_eq!(x64.checksum_algo, ChecksumAlgo::Sha256);
    assert_eq!(x64.checksum_hex, "999");
}

#[test]
fn qcow2_decoder_handles_raw_compressed_and_sparse_clusters() {
    let dir = tempdir().unwrap();
    let qcow_path = dir.path().join("test.qcow2");
    let raw_path = dir.path().join("out.raw");

    // Build a minimal QCOW2 v3 image with cluster_bits = 12 (4096-byte clusters) and 3 clusters.
    let cluster_bits: u32 = 12;
    let cluster_size: usize = 1 << cluster_bits;
    let virtual_size: u64 = (cluster_size * 3) as u64;

    let l1_offset: u64 = cluster_size as u64;
    let l2_offset: u64 = (cluster_size * 2) as u64;
    let c0_offset: u64 = (cluster_size * 3) as u64;
    let c2_comp_offset: u64 = (cluster_size * 4) as u64;

    let mut c0_data = vec![0u8; cluster_size];
    c0_data[..11].copy_from_slice(b"HELLO-RAW!!");

    let mut c2_plain = vec![0u8; cluster_size];
    c2_plain[..12].copy_from_slice(b"COMPRESSED!!");
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&c2_plain).unwrap();
    let c2_compressed = encoder.finish().unwrap();

    let mut img = vec![0u8; cluster_size * 5];
    img[0..4].copy_from_slice(&QCOW2_MAGIC);
    img[4..8].copy_from_slice(&3u32.to_be_bytes());
    img[20..24].copy_from_slice(&cluster_bits.to_be_bytes());
    img[24..32].copy_from_slice(&virtual_size.to_be_bytes());
    img[36..40].copy_from_slice(&1u32.to_be_bytes()); // l1_size = 1
    img[40..48].copy_from_slice(&l1_offset.to_be_bytes());
    img[96..100].copy_from_slice(&104u32.to_be_bytes()); // header_length

    // L1[0] -> l2_offset
    img[l1_offset as usize..l1_offset as usize + 8].copy_from_slice(&l2_offset.to_be_bytes());

    // L2[0] -> uncompressed cluster at c0_offset
    let l2_0 = c0_offset | (1u64 << 63);
    img[l2_offset as usize..l2_offset as usize + 8].copy_from_slice(&l2_0.to_be_bytes());
    // L2[1] -> zero/unallocated (0)
    // L2[2] -> zlib-compressed cluster at c2_comp_offset
    let csize_shift = 62 - (cluster_bits - 8);
    let nb_sectors_minus_1 = (c2_compressed.len().div_ceil(512).saturating_sub(1)) as u64;
    let l2_2 = (1u64 << 62) | (nb_sectors_minus_1 << csize_shift) | c2_comp_offset;
    img[l2_offset as usize + 16..l2_offset as usize + 24].copy_from_slice(&l2_2.to_be_bytes());

    img[c0_offset as usize..c0_offset as usize + cluster_size].copy_from_slice(&c0_data);
    img[c2_comp_offset as usize..c2_comp_offset as usize + c2_compressed.len()]
        .copy_from_slice(&c2_compressed);

    fs::write(&qcow_path, &img).unwrap();
    assert!(is_qcow2(&qcow_path).unwrap());

    let target_size = (cluster_size * 4) as u64;
    let final_size =
        convert_qcow2_to_sparse_raw(&qcow_path, &raw_path, target_size, |_, _| {}).unwrap();
    assert_eq!(final_size, target_size);
    assert!(!is_qcow2(&raw_path).unwrap());

    let raw = fs::read(&raw_path).unwrap();
    assert_eq!(raw.len() as u64, target_size);
    assert_eq!(&raw[..11], b"HELLO-RAW!!");
    assert!(raw[cluster_size..cluster_size * 2].iter().all(|&b| b == 0));
    assert_eq!(
        &raw[cluster_size * 2..cluster_size * 2 + 12],
        b"COMPRESSED!!"
    );
}

#[test]
fn fat16_cidata_contains_boot_signature_label_and_files() {
    let img = build_fat16_cidata(b"instance-id: test\n", b"#cloud-config\n").unwrap();
    assert_eq!(&img[510..512], &[0x55, 0xaa]);
    assert_eq!(&img[43..54], b"CIDATA     ");
    assert!(img.windows(18).any(|w| w == b"instance-id: test\n"));
    assert!(img.windows(14).any(|w| w == b"#cloud-config\n"));
}

#[test]
fn protocol_frames_and_resize_encoding_round_trip() {
    let mut buf = Vec::new();
    let req = DaemonRequest::OpenPty {
        cols: 120,
        rows: 40,
        cwd: Some("/home/navix".to_owned()),
        term: "xterm-256color".to_owned(),
        colorterm: "truecolor".to_owned(),
    };
    write_json(&mut buf, &req).unwrap();
    write_frame(&mut buf, &encode_resize_frame(132, 50)).unwrap();

    let mut cur = Cursor::new(buf);
    let decoded: DaemonRequest = read_json(&mut cur).unwrap();
    match decoded {
        DaemonRequest::OpenPty {
            cols, rows, cwd, ..
        } => {
            assert_eq!((cols, rows), (120, 40));
            assert_eq!(cwd.as_deref(), Some("/home/navix"));
        },
        _ => panic!("unexpected variant"),
    }
    let frame = read_frame(&mut cur).unwrap().unwrap();
    assert_eq!(frame[0], STREAM_RESIZE);
    assert_eq!(u16::from_be_bytes([frame[1], frame[2]]), 132);
    assert_eq!(u16::from_be_bytes([frame[3], frame[4]]), 50);
}

#[test]
fn cp_endpoint_parsing_handles_directions_and_errors() {
    assert_eq!(
        parse_cp_endpoints("./local.txt", "vm:/home/navix/local.txt").unwrap(),
        CopyDirection::HostToVm {
            host: PathBuf::from("./local.txt"),
            guest: "/home/navix/local.txt".to_owned(),
        }
    );
    assert_eq!(
        parse_cp_endpoints("vm:/var/log/syslog", "./syslog").unwrap(),
        CopyDirection::VmToHost {
            guest: "/var/log/syslog".to_owned(),
            host: PathBuf::from("./syslog"),
        }
    );
    assert!(parse_cp_endpoints("./a", "./b").is_err());
    assert!(parse_cp_endpoints("vm:/a", "vm:/b").is_err());
    assert!(parse_cp_endpoints("./a", "vm:").is_err());
}

#[test]
fn linux_machine_config_deserializes_mounts_with_ro_default() {
    let yaml = r#"
version: "1.0"
kind: Config
spec:
  linux_machine:
    linux: alpine
    cpus: 2
    memory_gb: 2
    mounts:
      - host: ~/code
        guest: /mnt/code
      - host: /tmp
        guest: /mnt/tmp
        mode: rw
"#;
    let doc: serde_json::Value = serde_saphyr::from_str(yaml).unwrap();
    let cfg: Config = serde_json::from_value(doc["spec"].clone()).unwrap();
    assert_eq!(cfg.linux_machine.linux, LinuxDistro::Alpine);
    assert_eq!(cfg.linux_machine.cpus, 2);
    assert_eq!(cfg.linux_machine.mounts.len(), 2);
    assert_eq!(cfg.linux_machine.mounts[0].mode, MountMode::Ro);
    assert_eq!(cfg.linux_machine.mounts[1].mode, MountMode::Rw);
    assert!(!cfg.linux_machine.keep_running);
}

#[test]
fn linux_tab_uses_lucide_package_icon_and_supports_restart_flag() {
    assert_eq!(TAB_LINUX_ICON_GLYPH, "\u{e129}");
    let items = MenuItem::overflow_items(1.0, 14.0);
    assert!(matches!(
        items[1],
        MenuItem::Action {
            action: Action::TabNewLinux,
            icon: "\u{e129}",
            ..
        }
    ));

    let mut bar = TabBar::new();
    bar.tabs.push(Tab {
        id: 1,
        title: "Ubuntu Server".to_owned(),
        pinned: false,
        custom_title: false,
        last_shell_title_key: (0, 0),
        last_panes_title_gen_sum: 0,
        last_bell_gen_sum: 0,
        has_bell: false,
        is_settings: false,
        is_linux: true,
        restarting_linux: false,
        history_loading: None,
        visual_offset_x: 0.0,
    });
    bar.set_linux_tabs_restarting(true);
    assert!(bar.tabs[0].restarting_linux);
    bar.set_linux_tabs_restarting(false);
    assert!(!bar.tabs[0].restarting_linux);
}

#[test]
fn linux_machine_image_change_detection_tracks_distro_custom_path_and_storage() {
    use crate::manifest::LinuxMachine;

    let base = LinuxMachine::default();
    let mut same = base.clone();
    same.keep_running = true;
    same.cpus = 8;
    assert!(!base.image_changed(&same));

    let mut alpine = base.clone();
    alpine.linux = LinuxDistro::Alpine;
    assert!(base.image_changed(&alpine));

    let mut custom_a = base.clone();
    custom_a.linux = LinuxDistro::Custom;
    custom_a.custom_image_path = Some("/tmp/a.raw".to_owned());
    let mut custom_b = custom_a.clone();
    custom_b.custom_image_path = Some("/tmp/b.raw".to_owned());
    assert!(custom_a.image_changed(&custom_b));

    let mut other_storage = base.clone();
    other_storage.storage_path = Some("/tmp/other-images".to_owned());
    assert!(base.image_changed(&other_storage));
}
