use std::collections::BTreeMap;

use crate::{
    manifest::{Config, Spec as _},
    settings::{
        app::{render_value, startup_status},
        save_config,
    },
};

#[test]
fn test_save_preserves_unknown_keys_and_applies_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zepix.yaml");
    std::fs::write(
        &path,
        "version: \"1.0\"\nkind: Config\nspec:\n  appearance: dark\n  future_key_xyz: 42\n",
    )
    .unwrap();
    save_config(
        path.to_str().unwrap(),
        &BTreeMap::from([("appearance".to_owned(), "light".to_owned())]),
    )
    .unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("future_key_xyz"), "unknown key lost:\n{raw}");
    assert!(raw.contains("light"), "edit missing:\n{raw}");
    assert!(Config::new(&path).is_ok());
}

#[test]
fn test_save_adds_keys_missing_from_original_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zepix.yaml");
    std::fs::write(
        &path,
        "version: \"1.0\"\nkind: Config\nspec:\n  appearance: dark\n",
    )
    .unwrap();
    save_config(
        path.to_str().unwrap(),
        &BTreeMap::from([
            ("terminal.font_size".to_owned(), "18.0".to_owned()),
            ("appearance".to_owned(), "light".to_owned()),
        ]),
    )
    .unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("font_size"), "new nested key missing:\n{raw}");
    assert!(raw.contains("light"), "edit missing:\n{raw}");
    let cfg = Config::new(&path).unwrap();
    assert!((cfg.terminal.font_size - 18.0).abs() < f32::EPSILON);
}

#[test]
fn test_editing_buffer_is_shown_for_selected_row() {
    let shown = render_value(
        "terminal.font_size",
        "14.0",
        Some(("terminal.font_size", "18")),
    );
    assert_eq!(shown, "18");
    let other = render_value("terminal.font_size", "14.0", Some(("appearance", "18")));
    assert_eq!(other, "14.0");
    let none = render_value("appearance", "dark", None);
    assert_eq!(none, "dark");
}

#[test]
fn test_corrupt_file_produces_startup_banner() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.yaml");
    assert_eq!(startup_status(missing.to_str().unwrap()), None);
    let bad = dir.path().join("bad.yaml");
    std::fs::write(&bad, "::: not yaml ::: [\n").unwrap();
    let banner = startup_status(bad.to_str().unwrap()).expect("expected banner");
    assert!(
        banner.contains("corrupt") || banner.contains("defaults"),
        "{banner}"
    );
    let good = dir.path().join("good.yaml");
    std::fs::write(
        &good,
        "version: \"1.0\"\nkind: Config\nspec:\n  appearance: dark\n",
    )
    .unwrap();
    assert_eq!(startup_status(good.to_str().unwrap()), None);
}

#[test]
fn test_corrupt_file_falls_back_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zepix.yaml");
    std::fs::write(&path, "::: not yaml ::: [\n").unwrap();
    assert!(Config::new(&path).is_err());
    save_config(
        path.to_str().unwrap(),
        &BTreeMap::from([("appearance".to_owned(), "dark".to_owned())]),
    )
    .unwrap();
    assert!(Config::new(&path).is_ok());
}
