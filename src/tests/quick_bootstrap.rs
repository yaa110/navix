use clap::Parser;

use crate::{
    cmd::{Args, Commands, QuickTerminalCtl},
    gui::{
        AppMode,
        session::{
            SavedLayout, SavedTab, SessionState, load_session_from_path, save_session_to_path,
            session_path_for_mode,
        },
    },
    quick_terminal::paths::QuickPaths,
};

fn write_config(dir: &tempfile::TempDir, enabled: bool) -> String {
    let path = dir.path().join("navix.yaml");
    std::fs::write(
        &path,
        format!(
            "version: \"1.0\"\nkind: Config\nspec:\n  quick_terminal:\n    enabled: {enabled}\n"
        ),
    )
    .unwrap();
    path.to_str().unwrap().to_owned()
}

#[test]
fn cli_parses_hidden_quick_terminal_subcommand_and_config() {
    let args = Args::try_parse_from(["navix", "quick-terminal"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Commands::QuickTerminal { config: None })
    ));

    let args = Args::try_parse_from([
        "navix",
        "quick-terminal",
        "--config",
        "/tmp/navix-quick.yaml",
    ])
    .unwrap();
    assert!(matches!(
        args.command,
        Some(Commands::QuickTerminal { config: Some(path) }) if path == "/tmp/navix-quick.yaml"
    ));

    let args = Args::try_parse_from(["navix", "quick-terminal-ctl", "toggle"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Commands::QuickTerminalCtl {
            action: QuickTerminalCtl::Toggle,
            config: None
        })
    ));
}

#[test]
fn quick_session_path_is_isolated_from_main_session() {
    let main = session_path_for_mode(AppMode::Main).expect("main session path");
    let quick = session_path_for_mode(AppMode::Quick).expect("quick session path");
    let paths = crate::quick_terminal::paths::quick_paths().expect("quick paths");

    assert_eq!(quick, paths.session);
    assert_eq!(quick.parent(), Some(paths.root.as_path()));
    assert_ne!(main, quick);
    assert_eq!(
        main.file_name().and_then(|n| n.to_str()),
        Some("session.yaml")
    );
    assert_ne!(paths.session, main);
}

#[test]
fn quick_session_save_and_restore_use_isolated_layout_path() {
    let dir = tempfile::tempdir().unwrap();
    let paths = QuickPaths::from_data_local(dir.path());
    paths.ensure_root().unwrap();
    let state = SessionState {
        selected_tab: 0,
        tabs: vec![SavedTab {
            title: "quick".to_owned(),
            pinned: false,
            custom_title: false,
            layout: SavedLayout::Leaf {
                stack_count: 1,
                active_stack: 0,
                history_files: Vec::new(),
                cwds: vec![Some("/tmp".to_owned())],
            },
            focused_leaf: 0,
        }],
    };

    save_session_to_path(&paths.session, &state).unwrap();
    assert!(paths.session.exists());
    assert!(paths.root.join("session.yaml").exists());
    assert!(!dir.path().join("session.yaml").exists());
    assert_eq!(load_session_from_path(&paths.session), Some(state));
}

#[test]
fn disabled_helper_refuses_to_start_and_invalid_config_errors() {
    let dir = tempfile::tempdir().unwrap();
    let disabled = write_config(&dir, false);
    crate::quick_terminal::process::run_helper(disabled).expect("disabled helper exits cleanly");

    let invalid = dir.path().join("invalid.yaml");
    std::fs::write(&invalid, "not: [valid").unwrap();
    assert!(
        crate::quick_terminal::process::run_helper(invalid.to_str().unwrap().to_owned()).is_err()
    );
}
