use std::collections::BTreeMap;

use crate::{
    manifest::{Config, Spec as _},
    settings::save_config,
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
