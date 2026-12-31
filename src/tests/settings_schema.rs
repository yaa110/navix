use navix_schema::{ConfigMeta as _, FieldKind};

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
    assert_eq!(cats.len(), 8);
    assert!(
        cats.iter()
            .any(|(t, paths)| *t == "Theme" && paths.contains(&"theme"))
    );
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
    // The single theme field accepts arbitrary names and paths.
    let theme = Config::fields()
        .into_iter()
        .find(|f| f.path == "theme")
        .unwrap();
    assert!(matches!(theme.kind, FieldKind::Str { .. }));
    assert!(Config::fields().iter().all(|f| f.path != "appearance"));
}
