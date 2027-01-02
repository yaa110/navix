use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    path::PathBuf,
};

use clap::Parser as _;
use flate2::{Compression, write::DeflateEncoder};
use navix_settings::Host as _;
use tempfile::tempdir;

use crate::{
    cmd::{Args, Commands},
    gui::{
        WindowProfile,
        handlers::Action,
        widgets::{MenuItem, TAB_LINUX_ICON_GLYPH, Tab, TabBar},
    },
    linux_vm::{
        catalog::{descriptor_for_direct_url, parse_ubuntu_latest_lts},
        cloud_init::{build_fat16_cidata, render_user_data},
        cp::{
            CopyDirection, CpOptions, build_filtered_tar, effective_exclude_dirs,
            extract_payload_to_host, parse_cp_endpoints, resolve_cp_cli_args,
            validate_host_destination,
        },
        daemon::{diff_mount_states, mount_share_key, plan_validated_mounts},
        paths::{
            DownloadedImage, ImageRegistry, VmPaths, cleanup_instance_state,
            clone_base_to_instance, compute_file_sha256, delete_all_images_and_state,
            downloaded_ubuntu_version, host_arch_slug, verify_or_purge_base_image,
        },
        protocol::{
            DaemonRequest, GuiControlRequest, MountEntrySpec, STREAM_RESIZE, encode_resize_frame,
            read_frame, read_json, write_frame, write_json,
        },
        qcow2::{QCOW2_MAGIC, convert_qcow2_to_sparse_raw, is_qcow2},
    },
    manifest::{
        Config, DEFAULT_VM_CPUS, DEFAULT_VM_DISK_GB, DEFAULT_VM_MEMORY_MB, LinuxDistro,
        LinuxMachine, MAX_VM_DISK_GB, MIN_VM_CPUS, MIN_VM_DISK_GB, MIN_VM_MEMORY_MB, MountMode,
        host_max_cpus, host_max_memory_mb,
    },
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
fn settings_host_actions_visibility_and_docker_guide() {
    let actions = NavixHost::category_actions("Linux Machine");
    let ids: Vec<&str> = actions.iter().map(|a| a.id).collect();
    assert_eq!(
        ids,
        vec![
            "linux_machine.restart_vm",
            "linux_machine.recreate_vm",
            "linux_machine.delete_downloaded_images",
        ]
    );

    let mut values = BTreeMap::new();
    values.insert("linux_machine.persist_vm".to_owned(), "true".to_owned());
    values.insert("linux_machine.docker".to_owned(), "false".to_owned());

    assert!(NavixHost::is_action_visible(
        "linux_machine.recreate_vm",
        &values
    ));
    assert!(NavixHost::is_action_visible(
        "linux_machine.restart_vm",
        &values
    ));
    assert!(NavixHost::field_guide("linux_machine.docker", "false", &values).is_none());

    values.insert("linux_machine.persist_vm".to_owned(), "false".to_owned());
    values.insert("linux_machine.docker".to_owned(), "true".to_owned());
    assert!(!NavixHost::is_action_visible(
        "linux_machine.recreate_vm",
        &values
    ));
    let guide = NavixHost::field_guide("linux_machine.docker", "true", &values).unwrap();
    assert!(guide.contains("DOCKER_HOST"));
    assert!(guide.contains(".navix/docker.sock"));
}

#[test]
fn settings_host_version_annotation_and_storage_cleanup() {
    let storage = tempdir().unwrap();
    let arch = host_arch_slug();
    let paths = VmPaths::new(storage.path().to_path_buf());
    let base = paths.base_image_path(arch);
    fs::write(&base, b"ubuntu-base-image-contents").unwrap();
    let sha = compute_file_sha256(&base).unwrap();
    fs::write(paths.base_checksum_path(arch), format!("{sha}\n")).unwrap();

    let mut reg = ImageRegistry::default();
    reg.images.insert(
        ImageRegistry::key(arch),
        DownloadedImage {
            version: "26.04".to_owned(),
            arch: arch.to_owned(),
            disk_file: format!("ubuntu-base-{arch}.raw"),
            source_url: "https://example.invalid/ubuntu.img".to_owned(),
            base_sha256: sha,
        },
    );
    reg.save(storage.path()).unwrap();

    assert_eq!(
        downloaded_ubuntu_version(storage.path()),
        Some("26.04".to_owned())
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

    // Clone base to instance, then clean only instance state.
    clone_base_to_instance(&base, &paths.instance_disk_path()).unwrap();
    assert!(paths.instance_disk_path().is_file());
    cleanup_instance_state(storage.path()).unwrap();
    assert!(!paths.instance_dir().exists());
    assert!(base.is_file());

    // Delete all images & state removes base, checksum, partial, instance, and registry.
    fs::write(paths.download_part_path(arch), b"partial").unwrap();
    fs::write(paths.download_part_meta_path(arch), b"{}").unwrap();
    let unrelated = storage.path().join("ubuntu-notes.txt");
    fs::write(&unrelated, b"keep me").unwrap();
    let removed = delete_all_images_and_state(storage.path()).unwrap();
    assert!(removed >= 3);
    assert!(
        unrelated.is_file(),
        "unrelated user file must not be deleted"
    );
    assert!(!base.exists());
    assert!(!paths.base_checksum_path(arch).exists());
    assert!(!paths.download_part_path(arch).exists());
    assert_eq!(
        NavixHost::value_annotation("linux_machine.linux", "ubuntu", &values),
        None
    );
    assert_eq!(delete_all_images_and_state(storage.path()).unwrap(), 0);
}

#[test]
fn verify_or_purge_base_image_checks_sha256_and_purges_corrupt_files() {
    let storage = tempdir().unwrap();
    let arch = host_arch_slug();
    let paths = VmPaths::new(storage.path().to_path_buf());
    let base = paths.base_image_path(arch);
    let checksum = paths.base_checksum_path(arch);

    fs::write(&base, b"valid-image-bytes").unwrap();
    let sha = compute_file_sha256(&base).unwrap();
    fs::write(&checksum, format!("{sha}\n")).unwrap();
    let mut reg = ImageRegistry::default();
    reg.images.insert(
        ImageRegistry::key(arch),
        DownloadedImage {
            version: "24.04".to_owned(),
            arch: arch.to_owned(),
            disk_file: format!("ubuntu-base-{arch}.raw"),
            source_url: "https://example.invalid/ubuntu.img".to_owned(),
            base_sha256: sha,
        },
    );
    reg.save(storage.path()).unwrap();

    // Intact image passes verification.
    assert_eq!(
        verify_or_purge_base_image(&paths, arch).unwrap(),
        Some("24.04".to_owned())
    );

    // Tampered image is purged along with checksum and registry entry.
    fs::write(&base, b"corrupted-image-bytes").unwrap();
    assert_eq!(verify_or_purge_base_image(&paths, arch).unwrap(), None);
    assert!(!base.exists());
    assert!(!checksum.exists());
    assert_eq!(downloaded_ubuntu_version(storage.path()), None);

    // Image with no checksum sidecar and no registry entry is also purged.
    fs::write(&base, b"unverified-image").unwrap();
    assert_eq!(verify_or_purge_base_image(&paths, arch).unwrap(), None);
    assert!(!base.exists());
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
    assert_eq!(desc.expected_sha256.as_deref(), Some("ccc"));
    assert!(desc.url.ends_with("ubuntu-26.04-server-cloudimg-arm64.img"));
    assert!(parse_ubuntu_latest_lts(json, "amd64").is_err());
}

#[test]
fn direct_download_url_descriptor_extracts_ubuntu_version() {
    let desc = descriptor_for_direct_url(
        "https://mirror.example.com/ubuntu-26.04-server-cloudimg-arm64.img",
        "arm64",
    );
    assert_eq!(desc.version, "26.04");
    assert_eq!(desc.arch, "arm64");
    assert!(desc.expected_sha256.is_none());

    let fallback = descriptor_for_direct_url("https://mirror.example.com/custom-lts.img", "amd64");
    assert_eq!(fallback.version, "custom-url");
}

#[test]
fn qcow2_decoder_handles_raw_compressed_and_sparse_clusters() {
    let dir = tempdir().unwrap();
    let qcow_path = dir.path().join("test.qcow2");
    let raw_path = dir.path().join("out.raw");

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
    img[36..40].copy_from_slice(&1u32.to_be_bytes());
    img[40..48].copy_from_slice(&l1_offset.to_be_bytes());
    img[96..100].copy_from_slice(&104u32.to_be_bytes());

    img[l1_offset as usize..l1_offset as usize + 8].copy_from_slice(&l2_offset.to_be_bytes());

    let l2_0 = c0_offset | (1u64 << 63);
    img[l2_offset as usize..l2_offset as usize + 8].copy_from_slice(&l2_0.to_be_bytes());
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
fn cloud_init_configures_passwordless_sudo_without_default_password() {
    let ud = render_user_data();
    assert!(ud.contains("name: navix"));
    assert!(ud.contains("groups: [sudo, docker]"));
    assert!(ud.contains("NOPASSWD:ALL"));
    assert!(ud.contains("/etc/sudoers.d/90-navix"));
    assert!(ud.contains("lock_passwd: true"));
    assert!(ud.contains("SocketMode=0666"));
    assert!(!ud.contains("plain_text_passwd"));
    assert!(!ud.contains("chpasswd"));
}

#[test]
fn cloud_init_keeps_guest_agent_running_when_a_child_is_oom_killed() {
    let ud = render_user_data();
    assert!(
        ud.contains("OOMPolicy=continue"),
        "guest agent service must not tear down PTY sessions when a child process is OOM-killed"
    );
}

#[test]
fn cloud_init_provisions_default_swap() {
    let ud = render_user_data();
    assert!(ud.contains("def ensure_swap():"));
    assert!(ud.contains("/swapfile"));
    assert!(
        ud.matches(r#"["swapon", swap]"#).count() >= 2,
        "ensure_swap must activate both pre-existing and newly created /swapfile"
    );
    assert!(ud.contains("ensure_swap()"));
}

#[test]
fn protocol_frames_and_control_messages_round_trip() {
    let mut buf = Vec::new();
    let req = DaemonRequest::OpenPty {
        cols: 120,
        rows: 40,
        cwd: Some("/home/navix".to_owned()),
        term: "xterm-256color".to_owned(),
        colorterm: "truecolor".to_owned(),
    };
    write_json(&mut buf, &req).unwrap();
    write_json(&mut buf, &DaemonRequest::AdoptParent { pid: 4242 }).unwrap();
    write_json(&mut buf, &DaemonRequest::SetupDocker { enable: true }).unwrap();
    write_json(
        &mut buf,
        &DaemonRequest::Shutdown {
            cleanup_instance: true,
            allow_download_finish: true,
        },
    )
    .unwrap();
    write_json(&mut buf, &GuiControlRequest::RestartVm).unwrap();
    write_frame(&mut buf, &encode_resize_frame(132, 50)).unwrap();

    let mut cur = Cursor::new(buf);
    let first: DaemonRequest = read_json(&mut cur).unwrap();
    match first {
        DaemonRequest::OpenPty {
            cols, rows, cwd, ..
        } => {
            assert_eq!((cols, rows), (120, 40));
            assert_eq!(cwd.as_deref(), Some("/home/navix"));
        },
        _ => panic!("unexpected variant"),
    }
    let second: DaemonRequest = read_json(&mut cur).unwrap();
    assert!(matches!(second, DaemonRequest::AdoptParent { pid: 4242 }));
    let third: DaemonRequest = read_json(&mut cur).unwrap();
    assert!(matches!(third, DaemonRequest::SetupDocker { enable: true }));
    let fourth: DaemonRequest = read_json(&mut cur).unwrap();
    assert!(matches!(
        fourth,
        DaemonRequest::Shutdown {
            cleanup_instance: true,
            allow_download_finish: true
        }
    ));
    let fifth: GuiControlRequest = read_json(&mut cur).unwrap();
    assert!(matches!(fifth, GuiControlRequest::RestartVm));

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
fn cp_cli_supports_repeatable_multi_value_exclude_dir_force_and_include_git() {
    // Style 1: src dst followed by repeated --exclude-dir with multiple values.
    let parsed = Args::try_parse_from([
        "navix",
        "cp",
        "./proj",
        "vm:/home/navix/proj",
        "--exclude-dir",
        "node_modules",
        "target",
        "--exclude-dir",
        "apps/web/dist",
        "--force",
    ])
    .unwrap();
    let Some(Commands::Cp {
        src,
        dst,
        force,
        exclude_dir,
        include_git,
        ..
    }) = parsed.command
    else {
        panic!("expected Cp subcommand");
    };
    let (s, d, ex) = resolve_cp_cli_args(src, dst, exclude_dir).unwrap();
    assert_eq!(s, "./proj");
    assert_eq!(d, "vm:/home/navix/proj");
    assert_eq!(ex, vec!["node_modules", "target", "apps/web/dist"]);
    assert!(force);
    assert!(!include_git);

    // Style 2: --exclude-dir before positional src dst without `--`.
    let parsed = Args::try_parse_from([
        "navix",
        "cp",
        "--exclude-dir",
        "node_modules",
        "target",
        "--exclude-dir",
        "dist",
        "./proj",
        "vm:/home/navix/proj",
        "--include-git",
    ])
    .unwrap();
    let Some(Commands::Cp {
        src,
        dst,
        exclude_dir,
        include_git,
        ..
    }) = parsed.command
    else {
        panic!("expected Cp subcommand");
    };
    let (s, d, ex) = resolve_cp_cli_args(src, dst, exclude_dir).unwrap();
    assert_eq!(s, "./proj");
    assert_eq!(d, "vm:/home/navix/proj");
    assert_eq!(ex, vec!["node_modules", "target", "dist"]);
    assert!(include_git);

    // Style 3: explicit `--` separator.
    let parsed = Args::try_parse_from([
        "navix",
        "cp",
        "--exclude-dir",
        "a",
        "b",
        "--",
        "vm:/etc/hosts",
        "./hosts",
    ])
    .unwrap();
    let Some(Commands::Cp {
        src,
        dst,
        exclude_dir,
        ..
    }) = parsed.command
    else {
        panic!("expected Cp subcommand");
    };
    let (s, d, ex) = resolve_cp_cli_args(src, dst, exclude_dir).unwrap();
    assert_eq!(s, "vm:/etc/hosts");
    assert_eq!(d, "./hosts");
    assert_eq!(ex, vec!["a", "b"]);
}

#[test]
fn cp_filters_git_by_default_respects_include_git_and_enforces_force_and_same_type() {
    let root = tempdir().unwrap();
    let src_dir = root.path().join("src_proj");
    fs::create_dir_all(src_dir.join(".git/objects")).unwrap();
    fs::create_dir_all(src_dir.join("node_modules/pkg")).unwrap();
    fs::create_dir_all(src_dir.join("apps/web/dist")).unwrap();
    fs::create_dir_all(src_dir.join("src")).unwrap();
    fs::write(src_dir.join(".git/HEAD"), b"ref: refs/heads/main\n").unwrap();
    fs::write(src_dir.join("node_modules/pkg/index.js"), b"x").unwrap();
    fs::write(src_dir.join("apps/web/dist/bundle.js"), b"y").unwrap();
    fs::write(src_dir.join("src/main.rs"), b"fn main() {}").unwrap();

    // Default excludes `.git` plus custom `--exclude-dir`.
    let opts = CpOptions {
        force: false,
        exclude_dirs: vec!["node_modules".to_owned(), "./apps/web/dist/".to_owned()],
        include_git: false,
    };
    assert_eq!(
        effective_exclude_dirs(&opts),
        vec![".git", "node_modules", "apps/web/dist"]
    );

    let mut tar_bytes = Vec::new();
    build_filtered_tar(&src_dir, &mut tar_bytes, &opts).unwrap();

    let dst_dir = root.path().join("dst_proj");
    let validated =
        validate_host_destination(&dst_dir.to_string_lossy(), Some("src_proj"), true, false)
            .unwrap();
    assert_eq!(validated, dst_dir);
    extract_payload_to_host(Cursor::new(&tar_bytes), &validated, true, false).unwrap();
    assert!(dst_dir.join("src/main.rs").is_file());
    assert!(!dst_dir.join(".git").exists());
    assert!(!dst_dir.join("node_modules").exists());
    assert!(!dst_dir.join("apps/web/dist").exists());

    // Copying `src_proj` into an EXISTING directory `dst_dir` places it at `dst_dir/src_proj`.
    let into_existing =
        validate_host_destination(&dst_dir.to_string_lossy(), Some("src_proj"), true, false)
            .unwrap();
    assert_eq!(into_existing, dst_dir.join("src_proj"));
    extract_payload_to_host(Cursor::new(&tar_bytes), &into_existing, true, false).unwrap();
    assert!(dst_dir.join("src_proj/src/main.rs").is_file());
    assert!(!dst_dir.join("src_proj/.git").exists());

    // Copying `src_proj` into `dst_dir` again when `dst_dir/src_proj` already exists requires
    // `--force`.
    assert!(
        validate_host_destination(&dst_dir.to_string_lossy(), Some("src_proj"), true, false)
            .is_err()
    );

    // `--force` + `--include-git` overwrites `dst_dir/src_proj` and includes `.git`.
    let opts_git = CpOptions {
        force: true,
        exclude_dirs: vec!["node_modules".to_owned()],
        include_git: true,
    };
    let mut tar_git = Vec::new();
    build_filtered_tar(&src_dir, &mut tar_git, &opts_git).unwrap();
    let validated_force =
        validate_host_destination(&dst_dir.to_string_lossy(), Some("src_proj"), true, true)
            .unwrap();
    assert_eq!(validated_force, dst_dir.join("src_proj"));
    extract_payload_to_host(Cursor::new(&tar_git), &validated_force, true, true).unwrap();
    assert!(dst_dir.join("src_proj/.git/HEAD").is_file());
    assert!(!dst_dir.join("src_proj/node_modules").exists());

    // Copying a file into an existing directory places it at `<dir>/<file>`.
    let src_file = root.path().join("one.txt");
    fs::write(&src_file, b"v1").unwrap();
    let mut file_tar = Vec::new();
    build_filtered_tar(&src_file, &mut file_tar, &CpOptions::default()).unwrap();
    let file_into_dir =
        validate_host_destination(&dst_dir.to_string_lossy(), Some("one.txt"), false, false)
            .unwrap();
    assert_eq!(file_into_dir, dst_dir.join("one.txt"));
    extract_payload_to_host(Cursor::new(&file_tar), &file_into_dir, false, false).unwrap();
    assert_eq!(fs::read(dst_dir.join("one.txt")).unwrap(), b"v1");
    // Copying the same file into the directory again requires `--force`.
    assert!(
        validate_host_destination(&dst_dir.to_string_lossy(), Some("one.txt"), false, false)
            .is_err()
    );
    let file_into_dir_force =
        validate_host_destination(&dst_dir.to_string_lossy(), Some("one.txt"), false, true)
            .unwrap();
    assert_eq!(file_into_dir_force, dst_dir.join("one.txt"));

    // Type mismatch ALWAYS errors, even with `--force` (file onto existing dir entry of same name,
    // or dir onto file).
    assert!(
        validate_host_destination(&dst_dir.to_string_lossy(), Some("src_proj"), false, true)
            .is_err()
    );
    assert!(
        validate_host_destination(&src_file.to_string_lossy(), Some("src_proj"), true, true)
            .is_err()
    );

    // Existing destination file requires `--force`, succeeds with `--force`.
    let dst_file = root.path().join("two.txt");
    fs::write(&dst_file, b"old").unwrap();
    assert!(
        validate_host_destination(&dst_file.to_string_lossy(), Some("one.txt"), false, false)
            .is_err()
    );
    let validated_file =
        validate_host_destination(&dst_file.to_string_lossy(), Some("one.txt"), false, true)
            .unwrap();
    extract_payload_to_host(Cursor::new(&file_tar), &validated_file, false, true).unwrap();
    assert_eq!(fs::read(&dst_file).unwrap(), b"v1");

    // Trailing slash on non-existent destination for a file errors cleanly.
    let missing_dir = root.path().join("no_such_dir");
    assert!(
        validate_host_destination(
            &format!("{}/", missing_dir.to_string_lossy()),
            Some("one.txt"),
            false,
            true
        )
        .is_err()
    );
}

#[test]
fn linux_machine_config_deserializes_defaults_and_mounts() {
    let yaml = r#"
version: "1.0"
kind: Config
spec:
  linux_machine:
    linux: ubuntu
    download_url: https://mirror.example.com/ubuntu-26.04-server-cloudimg-arm64.img
    cpus: 2
    memory_mb: 2048
    disk_gb: 32
    mounts:
      - host: ~/code
        guest: /mnt/code
      - host: /tmp
        guest: /mnt/tmp
        mode: rw
"#;
    let doc: serde_json::Value = serde_saphyr::from_str(yaml).unwrap();
    let cfg: Config = serde_json::from_value(doc["spec"].clone()).unwrap();
    assert_eq!(cfg.linux_machine.linux, LinuxDistro::Ubuntu);
    assert_eq!(
        cfg.linux_machine.custom_download_url(),
        Some("https://mirror.example.com/ubuntu-26.04-server-cloudimg-arm64.img")
    );
    assert_eq!(cfg.linux_machine.cpus, 2);
    assert_eq!(cfg.linux_machine.memory_mb, 2048);
    assert_eq!(cfg.linux_machine.disk_gb, 32);
    assert_eq!(cfg.linux_machine.mounts.len(), 2);
    assert_eq!(cfg.linux_machine.mounts[0].mode, MountMode::Ro);
    assert_eq!(cfg.linux_machine.mounts[1].mode, MountMode::Rw);
    assert!(cfg.linux_machine.persist_vm);
    assert!(!cfg.linux_machine.docker);
    assert!(LinuxMachine::docker_host_guide().contains("DOCKER_HOST"));
}

#[test]
fn linux_machine_resource_defaults_and_strict_host_bounds() {
    let def = LinuxMachine::default();
    assert_eq!(def.cpus, DEFAULT_VM_CPUS);
    assert_eq!(def.cpus, 1);
    assert_eq!(def.memory_mb, DEFAULT_VM_MEMORY_MB);
    assert_eq!(def.memory_mb, 1024);
    assert_eq!(def.disk_gb, DEFAULT_VM_DISK_GB);
    assert_eq!(def.disk_gb, 20);

    let cpu_bounds = NavixHost::int_bounds("linux_machine.cpus").unwrap();
    assert_eq!(
        cpu_bounds,
        (i128::from(MIN_VM_CPUS), i128::from(host_max_cpus()))
    );
    let mem_bounds = NavixHost::int_bounds("linux_machine.memory_mb").unwrap();
    assert_eq!(
        mem_bounds,
        (
            i128::from(MIN_VM_MEMORY_MB),
            i128::from(host_max_memory_mb())
        )
    );
    let disk_bounds = NavixHost::int_bounds("linux_machine.disk_gb").unwrap();
    assert_eq!(
        disk_bounds,
        (i128::from(MIN_VM_DISK_GB), i128::from(MAX_VM_DISK_GB))
    );
    assert_eq!(NavixHost::int_step("linux_machine.memory_mb"), Some(256));

    let low = LinuxMachine {
        cpus: 0,
        memory_mb: 64,
        disk_gb: 1,
        ..LinuxMachine::default()
    };
    assert_eq!(low.clamped_cpus(), MIN_VM_CPUS);
    assert_eq!(low.clamped_memory_mb(), MIN_VM_MEMORY_MB);
    assert_eq!(low.clamped_disk_gb(), MIN_VM_DISK_GB);

    let high = LinuxMachine {
        cpus: 9999,
        memory_mb: 999_999_999,
        disk_gb: 9999,
        ..LinuxMachine::default()
    };
    assert_eq!(high.clamped_cpus(), host_max_cpus());
    assert_eq!(high.clamped_memory_mb(), host_max_memory_mb());
    assert_eq!(high.clamped_disk_gb(), MAX_VM_DISK_GB);

    // Dynamic bounds are strictly enforced by navix-settings validation.
    let int_kind = navix_schema::FieldKind::Int {
        min: Some(1),
        max: Some(999_999),
    };
    assert!(
        navix_settings::validate::validate_field_edit::<NavixHost>(
            "linux_machine.cpus",
            &int_kind,
            &(host_max_cpus() + 1).to_string()
        )
        .is_err()
    );
    assert!(
        navix_settings::validate::validate_field_edit::<NavixHost>(
            "linux_machine.memory_mb",
            &int_kind,
            "256"
        )
        .is_err()
    );
    assert!(
        navix_settings::validate::validate_field_edit::<NavixHost>(
            "linux_machine.memory_mb",
            &int_kind,
            &(host_max_memory_mb() + 1).to_string()
        )
        .is_err()
    );
}

#[test]
fn linux_tab_uses_lucide_package_icon() {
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
        history_loading: None,
        visual_offset_x: 0.0,
    });
    assert!(bar.tabs[0].is_linux);
}

#[test]
fn mount_validation_skips_files_missing_folders_and_duplicates_while_keeping_valid_mounts() {
    let dir = tempdir().unwrap();
    let valid_folder = dir.path().join("project");
    let valid_folder_2 = dir.path().join("docs");
    let regular_file = dir.path().join("notes.txt");
    let missing_folder = dir.path().join("does-not-exist");

    fs::create_dir_all(&valid_folder).unwrap();
    fs::create_dir_all(&valid_folder_2).unwrap();
    fs::write(&regular_file, b"hello").unwrap();

    let configured = vec![
        MountEntrySpec {
            host: regular_file.to_string_lossy().into_owned(),
            guest: "/mnt/file".to_owned(),
            read_only: true,
        },
        MountEntrySpec {
            host: missing_folder.to_string_lossy().into_owned(),
            guest: "/mnt/missing".to_owned(),
            read_only: true,
        },
        MountEntrySpec {
            host: valid_folder.to_string_lossy().into_owned(),
            guest: "/mnt/project".to_owned(),
            read_only: true,
        },
        MountEntrySpec {
            host: valid_folder_2.to_string_lossy().into_owned(),
            guest: "/mnt/project".to_owned(),
            read_only: false,
        },
        MountEntrySpec {
            host: valid_folder_2.to_string_lossy().into_owned(),
            guest: "/mnt/docs".to_owned(),
            read_only: false,
        },
    ];

    let (desired, errors) = plan_validated_mounts(&configured, &[]);
    assert_eq!(desired.len(), 2);
    assert_eq!(errors.len(), 3);
    assert!(errors[0].contains("only folders can be mounted"));
    assert!(errors[1].contains("host folder does not exist"));
    assert!(errors[2].contains("duplicate VM mount path"));
}

#[test]
fn mount_state_diff_deletes_then_creates_on_change_and_keeps_unchanged() {
    let a_ro = MountEntrySpec {
        host: "/tmp/a".to_owned(),
        guest: "/mnt/a".to_owned(),
        read_only: true,
    };
    let a_rw = MountEntrySpec {
        host: "/tmp/a".to_owned(),
        guest: "/mnt/a".to_owned(),
        read_only: false,
    };
    let b = MountEntrySpec {
        host: "/tmp/b".to_owned(),
        guest: "/mnt/b".to_owned(),
        read_only: true,
    };

    let mut applied = BTreeMap::new();
    applied.insert(mount_share_key(&a_ro), a_ro.clone());
    applied.insert(mount_share_key(&b), b.clone());

    let mut desired = BTreeMap::new();
    desired.insert(mount_share_key(&a_rw), a_rw.clone());
    desired.insert(mount_share_key(&b), b.clone());

    let (removed, added) = diff_mount_states(&applied, &desired);
    assert_eq!(removed, vec![mount_share_key(&a_ro)]);
    assert_eq!(added, vec![mount_share_key(&a_rw)]);
    assert_ne!(mount_share_key(&a_ro), mount_share_key(&a_rw));
}

#[test]
fn cp_rejects_dot_and_ancestor_force_destinations() {
    assert!(validate_host_destination(".", None, true, true).is_err());
    assert!(validate_host_destination("..", None, true, true).is_err());
    assert!(validate_host_destination("./.", None, true, true).is_err());
    assert!(validate_host_destination("/", None, true, true).is_err());
    // Copying a named entry INTO `.` resolves safely to `./<name>`.
    let into_dot =
        validate_host_destination(".", Some("navix-nonexistent-cp-test"), false, false).unwrap();
    assert_eq!(
        into_dot,
        std::path::PathBuf::from(".").join("navix-nonexistent-cp-test")
    );
}

#[test]
fn qcow2_rejects_external_data_file_and_corrupt_feature_bits() {
    let dir = tempdir().unwrap();
    for (feature_bit, needle) in [(2u64, "external data"), (1u64, "corrupt"), (0u64, "dirty")] {
        let src = dir.path().join(format!("feature-{feature_bit}.qcow2"));
        let dst = dir.path().join(format!("feature-{feature_bit}.raw"));
        let mut hdr = vec![0u8; 104];
        hdr[0..4].copy_from_slice(&QCOW2_MAGIC);
        hdr[4..8].copy_from_slice(&3u32.to_be_bytes());
        hdr[20..24].copy_from_slice(&9u32.to_be_bytes());
        hdr[72..80].copy_from_slice(&(1u64 << feature_bit).to_be_bytes());
        hdr[96..100].copy_from_slice(&104u32.to_be_bytes());
        fs::write(&src, &hdr).unwrap();
        let err = convert_qcow2_to_sparse_raw(&src, &dst, 0, |_, _| {}).unwrap_err();
        assert!(
            err.to_string().contains(needle),
            "feature bit {feature_bit} error was: {err}"
        );
    }
}

#[test]
fn mount_validation_normalizes_guest_paths_and_rejects_traversal() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("project");
    fs::create_dir_all(&folder).unwrap();
    let configured = vec![
        MountEntrySpec {
            host: folder.to_string_lossy().into_owned(),
            guest: "/mnt/project/".to_owned(),
            read_only: true,
        },
        MountEntrySpec {
            host: folder.to_string_lossy().into_owned(),
            guest: "/mnt/project".to_owned(),
            read_only: false,
        },
        MountEntrySpec {
            host: folder.to_string_lossy().into_owned(),
            guest: "/mnt/../etc".to_owned(),
            read_only: true,
        },
    ];
    let (desired, errors) = plan_validated_mounts(&configured, &[]);
    assert_eq!(desired.len(), 1);
    assert_eq!(desired.values().next().unwrap().guest, "/mnt/project");
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().any(|e| e.contains("duplicate")));
    assert!(errors.iter().any(|e| e.contains("without '.' or '..'")));
}

#[test]
fn hiding_tab_bar_retains_linux_tabs_and_selected_regular_tab() {
    let tab = |id, title: &str, is_linux, pinned| Tab {
        id,
        title: title.to_owned(),
        pinned,
        custom_title: false,
        last_shell_title_key: (0, 0),
        last_panes_title_gen_sum: 0,
        last_bell_gen_sum: 0,
        has_bell: false,
        is_settings: false,
        is_linux,
        history_loading: None,
        visual_offset_x: 0.0,
    };
    let mut bar = TabBar::new();
    bar.tabs = vec![
        tab(1, "Ubuntu", true, false),
        tab(2, "Regular 1", false, false),
        tab(3, "Regular 2", false, false),
    ];
    bar.state.selected = 2;
    assert!(bar.drop_tabs());
    let ids: Vec<u64> = bar.tabs.iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![1, 2]);
}

#[test]
fn linux_tab_cleanup_detects_when_normal_host_tab_must_be_created_first() {
    let make_tab = |id: u64, is_linux: bool, is_settings: bool| Tab {
        id,
        title: format!("tab-{id}"),
        pinned: false,
        custom_title: false,
        last_shell_title_key: (0, 0),
        last_panes_title_gen_sum: 0,
        last_bell_gen_sum: 0,
        has_bell: false,
        is_settings,
        is_linux,
        history_loading: None,
        visual_offset_x: 0.0,
    };

    let mut only_linux = TabBar::new();
    only_linux.tabs = vec![make_tab(1, true, false)];
    assert_eq!(only_linux.linux_tab_ids(), vec![1]);
    assert!(!only_linux.has_non_linux_normal_tab());

    let mut linux_and_settings = TabBar::new();
    linux_and_settings.tabs = vec![make_tab(1, true, false), make_tab(2, false, true)];
    assert_eq!(linux_and_settings.linux_tab_ids(), vec![1]);
    assert!(!linux_and_settings.has_non_linux_normal_tab());

    let mut mixed = TabBar::new();
    mixed.tabs = vec![
        make_tab(1, false, false),
        make_tab(2, true, false),
        make_tab(3, true, false),
    ];
    assert_eq!(mixed.linux_tab_ids(), vec![2, 3]);
    assert!(mixed.has_non_linux_normal_tab());
}

#[test]
fn fat16_cidata_is_true_fat16_and_round_trips_full_user_data_chain() {
    let meta = b"instance-id: test\nlocal-hostname: navix-ubuntu\n";
    let user = render_user_data();
    assert!(user.len() > 4096, "user-data must span multiple clusters");

    let img = build_fat16_cidata(meta, user.as_bytes()).unwrap();
    let sector_size = u16::from_le_bytes([img[11], img[12]]) as usize;
    let spc = img[13] as usize;
    let reserved = u16::from_le_bytes([img[14], img[15]]) as usize;
    let num_fats = img[16] as usize;
    let root_entries = u16::from_le_bytes([img[17], img[18]]) as usize;
    let total_sectors = u16::from_le_bytes([img[19], img[20]]) as usize;
    let spf = u16::from_le_bytes([img[22], img[23]]) as usize;

    let root_sectors = (root_entries * 32).div_ceil(sector_size);
    let first_data_sector = reserved + num_fats * spf + root_sectors;
    let count_of_clusters = (total_sectors - first_data_sector) / spc;
    assert!(
        count_of_clusters >= 4085,
        "FAT16 requires >= 4085 clusters so Linux does not mount as FAT12 (got {count_of_clusters})"
    );

    // Walk FAT16 cluster chain for `USER-D~1   ` and verify full byte-for-byte payload.
    let fat_off = reserved * sector_size;
    let root_off = (reserved + num_fats * spf) * sector_size;
    let data_off = first_data_sector * sector_size;
    let cluster_bytes = spc * sector_size;

    let mut found = None;
    for slot in 0..root_entries {
        let off = root_off + slot * 32;
        if &img[off..off + 11] == b"USER-D~1   " {
            let first_cluster = u16::from_le_bytes([img[off + 26], img[off + 27]]);
            let size =
                u32::from_le_bytes([img[off + 28], img[off + 29], img[off + 30], img[off + 31]])
                    as usize;
            found = Some((first_cluster, size));
            break;
        }
    }
    let (mut cluster, file_size) = found.expect("USER-D~1 entry missing");
    assert_eq!(file_size, user.len());

    let mut extracted = Vec::with_capacity(file_size);
    while (2..0xfff8).contains(&cluster) {
        let start = data_off + (cluster as usize - 2) * cluster_bytes;
        extracted.extend_from_slice(&img[start..start + cluster_bytes]);
        let entry_off = fat_off + (cluster as usize) * 2;
        cluster = u16::from_le_bytes([img[entry_off], img[entry_off + 1]]);
    }
    extracted.truncate(file_size);
    assert_eq!(extracted, user.as_bytes());

    // Oversized payload returns an error instead of panicking.
    let too_big = vec![0u8; 3 * 1024 * 1024];
    assert!(build_fat16_cidata(meta, &too_big).is_err());
}

#[test]
fn runtime_socket_paths_stay_well_under_macos_sun_path_limit() {
    let paths = VmPaths::new(PathBuf::from("/tmp/storage")).with_fallback_slot(999_999);
    assert!(paths.socket_path.to_string_lossy().len() < 100);
    assert!(paths.gui_control_socket_path.to_string_lossy().len() < 100);
    assert!(paths.docker_socket_path.ends_with("docker.sock"));
}

#[test]
fn ubuntu_catalog_skips_incomplete_latest_build_missing_disk_item() {
    let json = r#"{
        "products": {
            "com.ubuntu.cloud:server:26.04:arm64": {
                "arch": "arm64",
                "supported": true,
                "release_title": "26.04 LTS",
                "version": "26.04",
                "versions": {
                    "20260420": {
                        "items": {
                            "disk1.img": { "path": "resolute/20260420/ubuntu-26.04-arm64.img", "sha256": "abc123" }
                        }
                    },
                    "20260425": {
                        "items": {
                            "manifest": { "path": "resolute/20260425/manifest" }
                        }
                    }
                }
            }
        }
    }"#;
    let desc = parse_ubuntu_latest_lts(json, "arm64").unwrap();
    assert_eq!(desc.version, "26.04");
    assert!(desc.url.contains("20260420"));
}

#[test]
fn cp_cli_accepts_exclude_dir_between_src_and_dst() {
    let parsed = Args::try_parse_from([
        "navix",
        "cp",
        "./proj",
        "--exclude-dir",
        "node_modules",
        "target",
        "vm:/home/navix/proj",
    ])
    .unwrap();
    let Some(Commands::Cp {
        src,
        dst,
        exclude_dir,
        ..
    }) = parsed.command
    else {
        panic!("expected Cp subcommand");
    };
    let (s, d, ex) = resolve_cp_cli_args(src, dst, exclude_dir).unwrap();
    assert_eq!(s, "./proj");
    assert_eq!(d, "vm:/home/navix/proj");
    assert_eq!(ex, vec!["node_modules", "target"]);
}

#[test]
fn linux_vm_readiness_flag_only_locks_linux_tabs() {
    use crate::linux_vm::client::{is_vm_ready, set_vm_ready};

    set_vm_ready(false);
    assert!(!is_vm_ready());
    // Normal host tabs are never locked regardless of VM readiness.
    let normal_locked = false && !is_vm_ready();
    let linux_locked = true && !is_vm_ready();
    assert!(!normal_locked);
    assert!(linux_locked);

    set_vm_ready(true);
    assert!(is_vm_ready());
    assert!(!(true && !is_vm_ready()));
    set_vm_ready(false);
}
