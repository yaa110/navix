use std::{fs, time::Duration};

use crate::{
    gui::{
        AppMode,
        handlers::should_exit_on_close,
        session::{
            SavedLayout, SavedTab, SessionState, clear_quick_session_data, flush_session_saver,
            load_session_from_path, queue_session_save_for_test,
        },
    },
    quick_terminal::{
        paths::QuickPaths,
        runtime::{EmptyWindowAction, empty_window_action},
    },
};

#[test]
fn clear_quick_session_data_clears_layout_history_and_and_kitty_only() {
    let dir = tempfile::tempdir().unwrap();
    let paths = QuickPaths::from_data_local(dir.path());
    paths.ensure_root().unwrap();
    fs::write(&paths.session, "layout").unwrap();
    fs::create_dir_all(&paths.history_dir).unwrap();
    fs::write(paths.history_dir.join("t0_l0_s0.txt"), "history").unwrap();
    fs::write(paths.history_dir.join("t0_l0_s0_img1.png"), "kitty").unwrap();
    fs::write(&paths.geometry, "geometry").unwrap();
    fs::write(&paths.log, "log").unwrap();
    fs::write(&paths.lock, "lock").unwrap();
    fs::write(&paths.socket, "socket").unwrap();

    clear_quick_session_data(&paths).unwrap();
    assert!(!paths.session.exists());
    assert!(!paths.history_dir.exists());
    assert!(paths.root.exists());
    assert_eq!(fs::read_to_string(&paths.geometry).unwrap(), "geometry");
    assert!(paths.log.exists());
    assert!(paths.lock.exists());
    assert!(paths.socket.exists());

    clear_quick_session_data(&paths).unwrap();
}

#[test]
fn session_saver_flush_barrier_prevents_recreating_cleared_quick_state() {
    let dir = tempfile::tempdir().unwrap();
    let paths = QuickPaths::from_data_local(dir.path());
    paths.ensure_root().unwrap();
    let state = SessionState {
        selected_tab: 0,
        tabs: vec![SavedTab {
            title: "quick".to_owned(),
            pinned: false,
            custom_title: false,
            linux: false,
            layout: SavedLayout::Leaf {
                stack_count: 1,
                active_stack: 0,
                history_files: Vec::new(),
                cwds: Vec::new(),
            },
            focused_leaf: 0,
        }],
    };
    queue_session_save_for_test(paths.session.clone(), state);
    assert!(flush_session_saver(Duration::from_secs(2)));
    assert!(load_session_from_path(&paths.session).is_some());

    clear_quick_session_data(&paths).unwrap();
    assert!(flush_session_saver(Duration::from_secs(2)));
    assert!(!paths.session.exists());
    assert!(!paths.history_dir.exists());
    assert!(paths.root.exists());
}

#[test]
fn last_shell_exit_and_close_request_policy_are_mode_aware() {
    assert_eq!(
        empty_window_action(AppMode::Main, true, true),
        EmptyWindowAction::ExitMain
    );
    assert_eq!(
        empty_window_action(AppMode::Quick, true, true),
        EmptyWindowAction::ResetQuick
    );
    assert_eq!(
        empty_window_action(AppMode::Quick, false, true),
        EmptyWindowAction::None
    );
    assert_eq!(
        empty_window_action(AppMode::Quick, true, false),
        EmptyWindowAction::None
    );
    assert!(should_exit_on_close(AppMode::Main));
    assert!(!should_exit_on_close(AppMode::Quick));
}
