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
    let titles: Vec<&str> = cats.iter().map(|(title, _)| *title).collect();
    #[cfg(target_os = "macos")]
    let expected_titles = vec![
        "Terminal",
        "Window",
        "Quick Terminal",
        "Tabs",
        "Panes",
        "Fonts",
        "Cursor",
        "Shell",
        "Linux Machine",
    ];
    #[cfg(not(target_os = "macos"))]
    let expected_titles = vec![
        "Terminal",
        "Window",
        "Quick Terminal",
        "Tabs",
        "Panes",
        "Fonts",
        "Cursor",
        "Shell",
    ];
    assert_eq!(titles, expected_titles);
    let terminal = &cats[0].1;
    for path in [
        "scale_factor",
        "theme",
        "keymap",
        "terminal.scrollback_size",
        "terminal.scroll_speed",
        "terminal.copy_on_select",
        "terminal.middle_click_paste",
        "terminal.close_confirmation",
    ] {
        assert!(
            terminal.contains(&path),
            "{path} must appear in the Terminal settings category"
        );
    }
    let fonts = &cats[5].1;
    for path in [
        "terminal.font_family.perso_arabic",
        "terminal.font_family.latin",
        "terminal.font_family.cjk",
        "terminal.font_size",
        "terminal.ligatures",
    ] {
        assert!(fonts.contains(&path), "{path} must appear in Fonts");
    }
    let cursor = &cats[6].1;
    for path in [
        "terminal.cursor.shape",
        "terminal.cursor.blink",
        "terminal.cursor.blink_interval",
        "terminal.cursor.thickness",
        "terminal.cursor.unfocused",
    ] {
        assert!(cursor.contains(&path), "{path} must appear in Cursor");
    }
    let shell = &cats[7].1;
    for path in [
        "terminal.shell.command",
        "terminal.shell.args",
        "terminal.shell.envs",
        "terminal.shell.integration",
        "terminal.shell.login",
    ] {
        assert!(shell.contains(&path), "{path} must appear in Shell");
    }

    let all_fields: Vec<&str> = Config::fields().iter().map(|f| f.path).collect();
    for field in &all_fields {
        let count = cats
            .iter()
            .filter(|(_, paths)| paths.contains(field))
            .count();
        assert_eq!(count, 1, "{field} must belong to exactly one category");
    }
    for (_, paths) in &cats {
        for path in paths {
            assert!(all_fields.contains(path), "unknown category field {path}");
        }
    }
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
        "LinuxDistro",
        "MountMode",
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
