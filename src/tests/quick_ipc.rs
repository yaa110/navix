use std::{
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use navix_settings::Host as _;
use tempfile::TempDir;

use crate::{
    gui::{
        handlers::{Action, ShortcutTarget, ShortcutsHandler},
        widgets::MenuItem,
    },
    manifest::{Config, KeyMapping, Keymap},
    quick_terminal::{
        autostart,
        controller::{self, ControllerEnv},
        events::{QuickEvent, QuickEventQueue},
        ipc::{self, IpcRequest, IpcResponse, PROTOCOL_VERSION, SingleInstanceGuard},
        paths::QuickPaths,
    },
    settings_host::NavixHost,
};

fn write_config(dir: &TempDir, enabled: bool) -> String {
    let path = dir.path().join("navix.yaml");
    fs::write(
        &path,
        format!(
            "version: \"1.0\"\nkind: Config\nspec:\n  quick_terminal:\n    enabled: {enabled}\n"
        ),
    )
    .unwrap();
    path.to_str().unwrap().to_owned()
}

#[test]
fn ipc_json_round_trip_and_socket_exchange() {
    let requests = [
        IpcRequest::Ping,
        IpcRequest::EnsureRunning,
        IpcRequest::ReloadConfig,
        IpcRequest::Show,
        IpcRequest::Hide,
        IpcRequest::Toggle,
        IpcRequest::ShutdownAndClean,
    ];
    for request in &requests {
        let json = serde_json::to_string(request).unwrap();
        let back: IpcRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(&back, request);
    }
    let response = IpcResponse {
        ok: false,
        version: PROTOCOL_VERSION,
        pid: 1234,
        visible: false,
        error: Some("boom".to_owned()),
        helper_build_id: Some("test-build".to_owned()),
    };
    let json = serde_json::to_string(&response).unwrap();
    let back: IpcResponse = serde_json::from_str(&json).unwrap();
    assert_eq!(back, response);
    let legacy: IpcResponse =
        serde_json::from_str(r#"{"ok":true,"version":1,"pid":1,"visible":false,"error":null}"#)
            .unwrap();
    assert_eq!(legacy.helper_build_id, None);

    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("helper.sock");
    let listener = ipc::bind_socket(&socket).unwrap();
    let metadata = fs::metadata(&socket).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = ipc::read_request(&mut stream).unwrap();
        assert_eq!(request, IpcRequest::Toggle);
        ipc::write_response(
            &mut stream,
            &IpcResponse {
                ok: true,
                version: PROTOCOL_VERSION,
                pid: process::id(),
                visible: true,
                error: None,
                helper_build_id: Some("test-build".to_owned()),
            },
        )
        .unwrap();
    });
    let response = ipc::send_request(&socket, &IpcRequest::Toggle, Duration::from_secs(2)).unwrap();
    assert!(response.ok);
    assert_eq!(response.version, PROTOCOL_VERSION);
    assert_eq!(response.pid, process::id());
    assert!(response.visible);
    assert_eq!(response.error, None);
    assert_eq!(response.helper_build_id.as_deref(), Some("test-build"));
    server.join().unwrap();
}

#[test]
fn helper_compatibility_requires_current_protocol_and_build_id() {
    let mut response = IpcResponse::ok(false);
    assert!(controller::helper_response_compatible(&response, None));
    assert!(!controller::helper_response_compatible(
        &response,
        Some("expected")
    ));

    response.helper_build_id = Some("expected".to_owned());
    assert!(controller::helper_response_compatible(
        &response,
        Some("expected")
    ));
    assert!(!controller::helper_response_compatible(
        &response,
        Some("other")
    ));

    response.version = 0;
    assert!(!controller::helper_response_compatible(
        &response,
        Some("expected")
    ));
}

#[test]
fn executable_build_id_changes_with_file_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("helper");
    fs::write(&exe, "first").unwrap();
    let first = ipc::executable_build_id(&exe).expect("first build id");
    fs::write(&exe, "second-version").unwrap();
    let second = ipc::executable_build_id(&exe).expect("second build id");
    assert_ne!(first, second);
    assert!(ipc::executable_build_id(&dir.path().join("missing")).is_none());
}

#[test]
fn single_instance_lock_and_stale_socket_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("helper.lock");
    let first = SingleInstanceGuard::acquire(&lock)
        .unwrap()
        .expect("first lock");
    assert!(SingleInstanceGuard::acquire(&lock).unwrap().is_none());
    assert_eq!(
        fs::read_to_string(&lock).unwrap(),
        process::id().to_string()
    );
    drop(first);
    let second = SingleInstanceGuard::acquire(&lock)
        .unwrap()
        .expect("reacquired lock");
    drop(second);

    let socket = dir.path().join("helper.sock");
    fs::write(&socket, "stale socket placeholder").unwrap();
    let listener = ipc::bind_socket(&socket).unwrap();
    assert!(socket.exists());
    assert_eq!(
        fs::metadata(&socket).unwrap().permissions().mode() & 0o777,
        0o600
    );
    drop(listener);
}

#[test]
fn autostart_renders_and_installs_in_temp_dir() {
    let dir = tempfile::tempdir().unwrap();
    let exe = Path::new("/Applications/Navix & Co/navix");
    let conf = Path::new("/tmp/navix & co/navix.yaml");
    let plist = autostart::render_launch_agent_plist(exe, conf);
    assert!(plist.contains("run.navix.quick-terminal"));
    assert!(plist.contains("<key>AssociatedBundleIdentifiers</key>"));
    assert!(plist.contains("<string>run.navix</string>"));
    assert!(plist.contains("quick-terminal"));
    assert!(plist.contains("Navix &amp; Co"));
    assert!(plist.contains("--config"));

    let desktop = autostart::render_desktop_entry(exe, conf);
    assert!(desktop.starts_with("[Desktop Entry]"));
    assert!(desktop.contains("Type=Application"));
    assert!(desktop.contains("quick-terminal"));
    assert!(desktop.contains("X-GNOME-Autostart-enabled=true"));
    assert!(desktop.contains("Navix & Co"));

    let auto = dir.path().join("autostart/run.navix.quick-terminal.entry");
    autostart::install_at(&auto, exe, conf).unwrap();
    let installed = fs::read_to_string(&auto).unwrap();
    assert!(installed.contains("quick-terminal"));
    assert!(installed.contains("--config"));
    autostart::uninstall_at(&auto).unwrap();
    assert!(!auto.exists());
    autostart::uninstall_at(&auto).unwrap();
}

#[test]
fn autostart_owner_checks_only_remove_matching_config() {
    let dir = tempfile::tempdir().unwrap();
    let matching = dir.path().join("matching.plist");
    let other = dir.path().join("other.plist");
    let conf_a = dir.path().join("navix-a.yaml");
    let conf_b = dir.path().join("navix-b.yaml");
    fs::write(&matching, format!("<string>{}</string>", conf_a.display())).unwrap();
    fs::write(&other, format!("<string>{}</string>", conf_b.display())).unwrap();

    assert!(autostart::references_config(&matching, &conf_a));
    assert!(!autostart::references_config(&other, &conf_a));
    assert!(autostart::uninstall_if_config_at(&matching, &conf_a).unwrap());
    assert!(!matching.exists());
    assert!(!autostart::uninstall_if_config_at(&other, &conf_a).unwrap());
    assert!(other.exists());
}

#[test]
fn event_queue_drains_and_tracks_visibility() {
    let queue = QuickEventQueue::default();
    assert!(!queue.is_visible());
    queue.set_visible(true);
    assert!(queue.is_visible());
    queue.set_helper_build_id(Some("build-123".to_owned()));
    assert_eq!(queue.helper_build_id().as_deref(), Some("build-123"));
    queue.push(QuickEvent::ReloadConfig);
    queue.push(QuickEvent::Toggle);
    assert_eq!(
        queue.drain(),
        vec![QuickEvent::ReloadConfig, QuickEvent::Toggle]
    );
    assert!(queue.drain().is_empty());
}

#[test]
fn controller_disabled_cleans_without_spawning_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let paths = QuickPaths::from_data_local(dir.path());
    paths.ensure_root().unwrap();
    fs::write(&paths.session, "layout").unwrap();
    let auto = dir.path().join("run.navix.quick-terminal.plist");
    fs::write(&auto, "autostart").unwrap();
    let env = ControllerEnv {
        paths: paths.clone(),
        autostart_path: auto.clone(),
        exe: dir.path().join("nonexistent-navix-binary"),
        conf_path: dir.path().join("navix.yaml"),
    };

    controller::sync_config_with(&env, false).unwrap();
    assert!(!auto.exists());
    assert!(!paths.root.exists());
    controller::sync_config_with(&env, false).unwrap();
    assert!(!paths.root.exists());
}

#[test]
fn ipc_ensure_running_reports_helper_build_id() {
    let queue = QuickEventQueue::new();
    queue.set_helper_build_id(Some("helper-build".to_owned()));
    let cleanup = AtomicBool::new(false);
    let response = controller::handle_ipc_request(IpcRequest::EnsureRunning, &queue, &cleanup);
    assert!(response.ok);
    assert_eq!(response.helper_build_id.as_deref(), Some("helper-build"));
}

#[test]
fn controller_restarts_helper_with_incompatible_protocol_or_build() {
    let dir = tempfile::tempdir().unwrap();
    let conf = write_config(&dir, true);
    let paths = QuickPaths::from_data_local(dir.path());
    paths.ensure_root().unwrap();
    let socket = paths.socket.clone();
    let listener = ipc::bind_socket(&socket).unwrap();
    let exe = dir.path().join("helper.sh");
    fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let expected_build_id = ipc::executable_build_id(&exe).expect("helper build id");
    let server_build_id = expected_build_id.clone();
    let server = thread::spawn(move || {
        let mut requests = Vec::new();

        let (mut stream, _) = listener.accept().unwrap();
        requests.push(ipc::read_request(&mut stream).unwrap());
        ipc::write_response(
            &mut stream,
            &IpcResponse {
                ok: true,
                version: PROTOCOL_VERSION.saturating_sub(1),
                pid: u32::MAX,
                visible: false,
                error: None,
                helper_build_id: None,
            },
        )
        .unwrap();

        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            requests.push(ipc::read_request(&mut stream).unwrap());
            ipc::write_response(
                &mut stream,
                &IpcResponse {
                    ok: true,
                    version: PROTOCOL_VERSION,
                    pid: process::id(),
                    visible: false,
                    error: None,
                    helper_build_id: Some(server_build_id.clone()),
                },
            )
            .unwrap();
        }
        requests
    });
    let auto = dir.path().join("run.navix.quick-terminal.entry");
    let env = ControllerEnv {
        paths,
        autostart_path: auto,
        exe,
        conf_path: Path::new(&conf).to_path_buf(),
    };
    controller::sync_config_with(&env, true).unwrap();
    let requests = server.join().unwrap();
    assert_eq!(
        requests,
        vec![
            IpcRequest::EnsureRunning,
            IpcRequest::EnsureRunning,
            IpcRequest::ReloadConfig
        ]
    );
}

#[test]
fn controller_enabled_sync_installs_autostart_and_notifies_running_helper() {
    let dir = tempfile::tempdir().unwrap();
    let conf = write_config(&dir, true);
    let paths = QuickPaths::from_data_local(dir.path());
    let socket = paths.socket.clone();
    let listener = ipc::bind_socket(&socket).unwrap();
    let server = thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            requests.push(ipc::read_request(&mut stream).unwrap());
            ipc::write_response(&mut stream, &IpcResponse::ok(false)).unwrap();
        }
        requests
    });
    let auto = dir.path().join("run.navix.quick-terminal.entry");
    let env = ControllerEnv {
        paths: paths.clone(),
        autostart_path: auto.clone(),
        exe: dir.path().join("nonexistent-navix-binary"),
        conf_path: Path::new(&conf).to_path_buf(),
    };
    controller::sync_config_with(&env, true).unwrap();
    let requests = server.join().unwrap();
    assert_eq!(
        requests,
        vec![IpcRequest::EnsureRunning, IpcRequest::ReloadConfig]
    );
    assert!(auto.exists());
}

#[test]
fn settings_save_hook_syncs_controller() {
    let dir = tempfile::tempdir().unwrap();
    let conf = write_config(&dir, false);
    let paths = QuickPaths::from_data_local(dir.path());
    paths.ensure_root().unwrap();
    fs::write(&paths.session, "layout").unwrap();
    let auto = dir.path().join("run.navix.quick-terminal.plist");
    fs::write(&auto, "autostart").unwrap();
    let env = ControllerEnv {
        paths: paths.clone(),
        autostart_path: auto.clone(),
        exe: dir.path().join("nonexistent-navix-binary"),
        conf_path: Path::new(&conf).to_path_buf(),
    };

    controller::with_test_env(env, || NavixHost::on_config_saved(&conf)).unwrap();
    assert!(!paths.root.exists());
    assert!(!auto.exists());
}

#[test]
fn shortcuts_dialog_contains_independent_quick_row_and_toggle_hook() {
    let entries = ShortcutsHandler::build_entries(&Config::default());
    let quick = entries
        .iter()
        .find(|entry| entry.target == ShortcutTarget::QuickTerminal)
        .expect("quick terminal row");
    assert_eq!(quick.category, "Quick Terminal");
    assert_eq!(quick.label, "Show/Hide Quick Terminal");
    assert_eq!(quick.keys, "F12");
    assert!(
        entries
            .iter()
            .any(|entry| matches!(entry.target, ShortcutTarget::Action(_)))
    );

    for mapping in [KeyMapping::Direct, KeyMapping::Prefix, KeyMapping::None] {
        let config = Config {
            keymap: Keymap::with_mapping(mapping),
            ..Config::default()
        };
        let entries = ShortcutsHandler::build_entries(&config);
        let quick = entries
            .iter()
            .find(|entry| entry.target == ShortcutTarget::QuickTerminal)
            .expect("quick row independent of keymap mode");
        assert_eq!(quick.keys, "F12");
    }

    let mut action_called = None;
    let mut quick_called = false;
    let handled = ShortcutTarget::QuickTerminal.activate(
        |action| {
            action_called = Some(action);
            true
        },
        || {
            quick_called = true;
            true
        },
    );
    assert!(handled);
    assert!(quick_called);
    assert_eq!(action_called, None);

    let mut action_called = None;
    let mut quick_called = false;
    let handled = ShortcutTarget::Action(Action::SettingsOpen).activate(
        |action| {
            action_called = Some(action);
            true
        },
        || {
            quick_called = true;
            true
        },
    );
    assert!(handled);
    assert_eq!(action_called, Some(Action::SettingsOpen));
    assert!(!quick_called);

    let quick_items = MenuItem::quick_overflow_items();
    assert_eq!(quick_items.len(), 3);
}

#[test]
fn ensure_running_skips_disabled_config() {
    let dir = tempfile::tempdir().unwrap();
    let conf = write_config(&dir, false);
    let paths = QuickPaths::from_data_local(dir.path());
    let env = ControllerEnv {
        paths: paths.clone(),
        autostart_path: dir.path().join("run.navix.quick-terminal.plist"),
        exe: dir.path().join("nonexistent-navix-binary"),
        conf_path: PathBuf::from(&conf),
    };

    controller::with_test_env(env, || controller::ensure_running(&conf)).unwrap();
    assert!(!paths.root.exists());
}

#[test]
fn watchdog_re_ensures_running_helper_and_stops_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let conf = write_config(&dir, true);
    let paths = QuickPaths::from_data_local(dir.path());
    let socket = paths.socket.clone();
    let listener = ipc::bind_socket(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let exe = dir.path().join("helper");
    fs::write(&exe, "helper").unwrap();
    let expected_build_id = ipc::executable_build_id(&exe).unwrap();
    let stop_server = Arc::new(AtomicBool::new(false));
    let count = Arc::new(AtomicUsize::new(0));
    let server = {
        let stop_server = Arc::clone(&stop_server);
        let count = Arc::clone(&count);
        thread::spawn(move || {
            while !stop_server.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                        if matches!(
                            ipc::read_request(&mut stream),
                            Ok(IpcRequest::EnsureRunning)
                        ) {
                            count.fetch_add(1, Ordering::AcqRel);
                            ipc::write_response(
                                &mut stream,
                                &IpcResponse {
                                    ok: true,
                                    version: PROTOCOL_VERSION,
                                    pid: process::id(),
                                    visible: false,
                                    error: None,
                                    helper_build_id: Some(expected_build_id.clone()),
                                },
                            )
                            .unwrap();
                        }
                    },
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    },
                    Err(_) => break,
                }
            }
        })
    };
    let env = ControllerEnv {
        paths,
        autostart_path: dir.path().join("run.navix.quick-terminal.plist"),
        exe,
        conf_path: PathBuf::from(&conf),
    };
    let watchdog = controller::spawn_watchdog_for_env(env, Duration::from_millis(30));
    let deadline = Instant::now() + Duration::from_secs(2);
    while count.load(Ordering::Acquire) < 2 {
        assert!(Instant::now() < deadline, "watchdog did not ensure helper");
        thread::sleep(Duration::from_millis(10));
    }

    drop(watchdog);
    thread::sleep(Duration::from_millis(80));
    let settled = count.load(Ordering::Acquire);
    thread::sleep(Duration::from_millis(120));
    assert_eq!(
        count.load(Ordering::Acquire),
        settled,
        "watchdog kept polling after drop"
    );
    stop_server.store(true, Ordering::Release);
    server.join().unwrap();
}

#[test]
fn quick_helper_bundle_path_is_nested_inside_main_app() {
    let main_exe = Path::new("/Applications/Navix.app/Contents/MacOS/navix");
    assert_eq!(
        controller::macos_helper_bundle_exe(main_exe),
        Some(PathBuf::from(
            "/Applications/Navix.app/Contents/Library/LoginItems/NavixQuick.app/Contents/MacOS/navix"
        ))
    );
}

#[cfg(target_os = "macos")]
#[test]
fn quick_helper_prefers_nested_bundle_when_present() {
    let dir = tempfile::tempdir().unwrap();
    let main_exe = dir.path().join("Navix.app/Contents/MacOS/navix");
    let helper = dir
        .path()
        .join("Navix.app/Contents/Library/LoginItems/NavixQuick.app/Contents/MacOS/navix");
    fs::create_dir_all(main_exe.parent().unwrap()).unwrap();
    fs::write(&main_exe, "main").unwrap();
    assert_eq!(controller::resolve_helper_exe(&main_exe), main_exe);
    fs::create_dir_all(helper.parent().unwrap()).unwrap();
    fs::write(&helper, "helper").unwrap();
    assert_eq!(controller::resolve_helper_exe(&main_exe), helper);
}
