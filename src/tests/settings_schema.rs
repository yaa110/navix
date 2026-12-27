use navix_schema::ConfigMeta as _;

use crate::manifest::{Config, enum_variants};

#[test]
fn test_every_leaf_has_description_and_category() {
    for f in Config::fields() {
        assert!(
            !f.display_name.is_empty(),
            "missing display_name {}",
            f.path
        );
        assert!(!f.description.is_empty(), "missing description {}", f.path);
    }
    let cats = Config::categories();
    assert_eq!(cats.len(), 9);
    assert!(cats.iter().any(|(t, _)| *t == "Theme Dark"));
    assert!(
        Config::fields()
            .into_iter()
            .any(|f| f.path == "terminal.scroll_speed"),
        "terminal.scroll_speed must be exposed to the settings TUI"
    );
    assert!(
        cats.iter()
            .any(|(t, paths)| *t == "Terminal" && paths.contains(&"terminal.scroll_speed")),
        "terminal.scroll_speed must appear in the Terminal settings category"
    );
    assert!(
        Config::fields()
            .into_iter()
            .any(|f| f.path == "tab.restore_history"),
        "tab.restore_history must be exposed to the settings TUI"
    );
    assert!(
        cats.iter()
            .any(|(t, paths)| *t == "Tabs" && paths.contains(&"tab.restore_history")),
        "tab.restore_history must appear in the Tabs settings category"
    );
}

#[test]
fn test_enum_variants_cover_all_select_types() {
    for name in [
        "Appearance",
        "ContextMenuStyle",
        "Decorations",
        "TabRestoreHistory",
        "TabPosition",
        "QuickTerminalPosition",
        "QuickTerminalTabPosition",
        "QuickTerminalScreen",
        "PaneBorderStyle",
        "PaneEqualizeMode",
        "CursorShape",
        "UnfocusedCursorShape",
        "ShellIntegrationName",
        "Tint",
    ] {
        let variants = enum_variants(name).unwrap_or_else(|| panic!("no variants for {name}"));
        assert!(!variants.is_empty(), "empty variants for {name}");
    }
    assert_eq!(enum_variants("Nope"), None);
    assert_eq!(
        enum_variants("TabRestoreHistory"),
        Some(&["none", "pinned", "all"][..])
    );
    // Enum-typed fields point at the registry via type_name.
    let appearance = Config::fields()
        .into_iter()
        .find(|f| f.path == "appearance")
        .unwrap();
    match appearance.kind {
        navix_schema::FieldKind::Enum { type_name } => {
            assert!(enum_variants(type_name).is_some());
        },
        other => panic!("appearance should be Enum, got {other:?}"),
    }
}
