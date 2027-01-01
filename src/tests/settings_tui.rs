use std::{collections::BTreeMap, fs, path::Path};

use navix_schema::ConfigMeta as _;
use navix_settings::{
    Host as _,
    app::{render_value, startup_status},
    filter::rank_fields,
    save_config,
};

use crate::{
    color::Color,
    gui::handlers::Action,
    manifest::{Config, KeymapSpec, Spec as _, Theme},
    settings_host::NavixHost,
};

#[test]
fn test_save_preserves_unknown_keys_and_applies_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("navix.yaml");
    fs::write(
        &path,
        "version: \"1.0\"\nkind: Config\nspec:\n  theme: Inherit\n  future_key_xyz: 42\n",
    )
    .unwrap();
    save_config(
        path.to_str().unwrap(),
        &BTreeMap::from([("theme".to_owned(), "One Dark Two".to_owned())]),
    )
    .unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("future_key_xyz"), "unknown key lost:\n{raw}");
    assert!(raw.contains("One Dark Two"), "edit missing:\n{raw}");
    assert!(Config::new(&path).is_ok());
}

#[test]
fn test_save_adds_keys_missing_from_original_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("navix.yaml");
    fs::write(
        &path,
        "version: \"1.0\"\nkind: Config\nspec:\n  theme: Inherit\n",
    )
    .unwrap();
    save_config(
        path.to_str().unwrap(),
        &BTreeMap::from([
            ("terminal.font_size".to_owned(), "18.0".to_owned()),
            ("theme".to_owned(), "One Dark Two".to_owned()),
        ]),
    )
    .unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("font_size"), "new nested key missing:\n{raw}");
    assert!(raw.contains("One Dark Two"), "edit missing:\n{raw}");
    let cfg = Config::new(&path).unwrap();
    assert!((cfg.terminal.font_size - 18.0).abs() < f32::EPSILON);
}

#[test]
fn test_save_null_clears_font_family_override_for_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("navix.yaml");
    fs::write(
        &path,
        "version: \"1.0\"\nkind: Config\nspec:\n  terminal:\n    font_family:\n      latin: Menlo\n",
    )
    .unwrap();
    save_config(
        path.to_str().unwrap(),
        &BTreeMap::from([("terminal.font_family.latin".to_owned(), "null".to_owned())]),
    )
    .unwrap();
    let cfg = Config::new(&path).unwrap();
    assert_eq!(cfg.terminal.font_family.latin, None);
}

#[test]
fn test_editing_buffer_is_shown_for_selected_row() {
    let shown = render_value(
        "terminal.font_size",
        "14.0",
        Some(("terminal.font_size", "18")),
    );
    assert_eq!(shown, "18");
    let other = render_value("terminal.font_size", "14.0", Some(("scale_factor", "18")));
    assert_eq!(other, "14.0");
    let none = render_value("theme", "Inherit", None);
    assert_eq!(none, "Inherit");
}

#[test]
fn test_scrollback_value_is_formatted_but_edit_buffer_stays_raw() {
    assert_eq!(
        render_value("terminal.scrollback_size", "2000000", None),
        "2,000,000 Bytes"
    );
    assert_eq!(
        render_value(
            "terminal.scrollback_size",
            "2000000",
            Some(("terminal.scrollback_size", "2000000"))
        ),
        "2000000"
    );
}

#[test]
fn test_corrupt_file_produces_startup_banner() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.yaml");
    assert_eq!(startup_status(missing.to_str().unwrap()), None);
    let bad = dir.path().join("bad.yaml");
    fs::write(&bad, "::: not yaml ::: [\n").unwrap();
    let banner = startup_status(bad.to_str().unwrap()).expect("expected banner");
    assert!(
        banner.contains("corrupt") || banner.contains("defaults"),
        "{banner}"
    );
    let good = dir.path().join("good.yaml");
    fs::write(
        &good,
        "version: \"1.0\"\nkind: Config\nspec:\n  theme: Inherit\n",
    )
    .unwrap();
    assert_eq!(startup_status(good.to_str().unwrap()), None);
}

#[test]
fn test_corrupt_file_falls_back_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("navix.yaml");
    fs::write(&path, "::: not yaml ::: [\n").unwrap();
    assert!(Config::new(&path).is_err());
    save_config(
        path.to_str().unwrap(),
        &BTreeMap::from([("theme".to_owned(), "Inherit".to_owned())]),
    )
    .unwrap();
    assert!(Config::new(&path).is_ok());
}

#[test]
fn test_fuzzy_filter_ranks_display_name_matches_first() {
    let fields = Config::fields();
    let hits = rank_fields(&fields, "font size");
    assert!(!hits.is_empty());
    assert_eq!(hits[0].1.path, "terminal.font_size");
}

#[test]
fn test_fuzzy_filter_matches_description_and_path() {
    let fields = Config::fields();
    assert!(
        rank_fields(&fields, "arabic")
            .iter()
            .any(|(_, f)| f.path.contains("font_family"))
    );
    assert!(rank_fields(&fields, "zzz-no-such-setting").is_empty());
    // Empty query returns everything, unranked but stable.
    assert_eq!(rank_fields(&fields, "").len(), fields.len());
}

#[test]
fn test_host_bridges_manifest_registry_and_categories() {
    // The settings crate owns no manifest data; the host must supply it.
    assert!(NavixHost::enum_variants("Appearance").is_none());
    assert!(NavixHost::enum_variants("NoSuchEnum").is_none());
    let cats = NavixHost::categories();
    #[cfg(target_os = "macos")]
    assert_eq!(cats.len(), 9);
    #[cfg(not(target_os = "macos"))]
    assert_eq!(cats.len(), 8);
    assert_eq!(cats[0].0, "Terminal");
    assert!(cats[0].1.contains(&"theme"));
    assert!(cats[0].1.contains(&"keymap"));
}

#[test]
fn test_host_monospace_fonts_are_sorted_unique_and_exclude_default() {
    match NavixHost::monospace_fonts() {
        Ok(fonts) => {
            assert!(
                font_list_is_sorted_unique(&fonts),
                "font list must be case-insensitively sorted and unique: {fonts:?}"
            );
            assert!(
                !fonts.iter().any(|f| f.eq_ignore_ascii_case("default")),
                "default is prepended by the TUI and must not duplicate from host"
            );
        },
        Err(err) => assert!(
            !err.trim().is_empty(),
            "font loading errors must be non-empty"
        ),
    }
}

fn font_list_is_sorted_unique(fonts: &[String]) -> bool {
    fonts
        .windows(2)
        .all(|w| w[0].to_ascii_lowercase() < w[1].to_ascii_lowercase())
}

#[test]
fn test_host_theme_preview_matches_loaded_theme() {
    let names = NavixHost::theme_names();
    assert!(!names.is_empty(), "host must expose the builtin themes");
    let preview = NavixHost::theme_preview(names[0]);
    let theme = Theme::load(names[0]);
    // The bridge must hand the TUI exactly the colors the GUI renders.
    assert_eq!(
        preview.background,
        to_rgb(&theme.surface.primary.background)
    );
    assert_eq!(
        preview.foreground,
        to_rgb(&theme.surface.primary.foreground)
    );
    assert_eq!(preview.normal[1], to_rgb(&theme.palettes.normal.red));
    assert_eq!(preview.bright[7], to_rgb(&theme.palettes.bright.white));
}

/// Independent 0–255 conversion used to check the host bridge.
fn to_rgb(c: &Color) -> [u8; 3] {
    [
        (c.red.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.green.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[test]
fn test_host_defaults_and_keymap_round_trip() {
    assert_eq!(
        NavixHost::default_value("theme").as_deref(),
        Some("Inherit")
    );
    assert_eq!(
        NavixHost::adaptive_theme_name(true),
        Theme::default_dark_name()
    );
    assert_eq!(
        NavixHost::adaptive_theme_name(false),
        Theme::default_light_name()
    );
    assert_eq!(
        NavixHost::default_value("keymap").as_deref(),
        Some("default")
    );
    assert_eq!(
        NavixHost::default_value("terminal.cursor.shape").as_deref(),
        Some("beam")
    );
    assert_eq!(
        NavixHost::default_value("terminal.cursor.thickness").as_deref(),
        Some("1.0")
    );
    assert_eq!(
        NavixHost::default_value("quick_terminal.enabled").as_deref(),
        Some("false")
    );
    assert_eq!(
        NavixHost::default_value("quick_terminal.shortcut").as_deref(),
        Some("F12")
    );
    assert_eq!(
        NavixHost::default_value("quick_terminal.position").as_deref(),
        Some("top")
    );
    assert_eq!(
        NavixHost::default_value("quick_terminal.tab_position").as_deref(),
        Some("none")
    );
    assert_eq!(
        NavixHost::default_value("quick_terminal.screen").as_deref(),
        Some("mouse")
    );
    assert_eq!(
        NavixHost::default_value("quick_terminal.animation").as_deref(),
        Some("true")
    );
    assert_eq!(
        NavixHost::default_value("quick_terminal.hide_on_focus_loss").as_deref(),
        Some("true")
    );
    assert_eq!(
        NavixHost::default_value("terminal.font_size").as_deref(),
        Some("14.0")
    );
    assert_eq!(
        NavixHost::default_value("terminal.close_confirmation").as_deref(),
        Some("true")
    );
    assert_eq!(NavixHost::validate_key_binding("F12").as_deref(), Ok("F12"));
    assert_eq!(
        NavixHost::validate_key_binding("Cmd+Shift+Space").as_deref(),
        Ok("Shift Cmd Space")
    );
    assert_eq!(
        NavixHost::validate_key_binding("None").as_deref(),
        Ok("None")
    );
    assert!(NavixHost::validate_key_binding("NotAKey").is_err());
    assert_eq!(
        NavixHost::default_value("tab.restore_history").as_deref(),
        Some("pinned")
    );
    for path in [
        "terminal.font_family.latin",
        "terminal.font_family.perso_arabic",
        "terminal.font_family.cjk",
    ] {
        assert_eq!(
            NavixHost::default_value(path).as_deref(),
            Some("default"),
            "font family default for {path}"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let conf_path = dir.path().join("config.yaml");
    let conf_str = conf_path.to_str().unwrap();

    let mut data = NavixHost::load_keymap(conf_str, None, None);
    assert_eq!(data.mapping, "direct");
    assert!(!data.entries.is_empty());

    // Edit a tuple-variant action (`tab-new`) and save.
    let tab_new = data
        .entries
        .iter_mut()
        .find(|e| e.action_id == "tab-new")
        .expect("tab-new entry present");
    tab_new.binding = "Ctrl Alt KeyN".to_owned();

    let saved_path = NavixHost::save_keymap(conf_str, None, &data).unwrap();
    assert!(Path::new(&saved_path).exists());

    // Reload through NavixHost and verify persistence.
    let reloaded = NavixHost::load_keymap(conf_str, Some(&saved_path), None);
    let reloaded_tab_new = reloaded
        .entries
        .iter()
        .find(|e| e.action_id == "tab-new")
        .unwrap();
    assert_eq!(reloaded_tab_new.binding, "Ctrl Alt KeyN");

    // Also verify `KeymapSpec::new` parses the saved YAML directly.
    let spec = KeymapSpec::new(&saved_path).unwrap();
    assert!(spec.bindings.contains_key(&Action::TabNew(None)));
}
