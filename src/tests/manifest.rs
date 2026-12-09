use std::path::PathBuf;

use winit::keyboard::{KeyCode, ModifiersState};

use crate::{
    gui::handlers::Action,
    manifest::{
        Appearance, Config, Decorations, KeyBinding, Keymap, PaneBorderStyle, Spec, Theme,
        ThemeSpec, Tint,
    },
};

fn get_test_data_path(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/tests/data")
        .join(file)
}

#[test]
fn test_spec_new_valid_config() {
    let path = get_test_data_path("valid_config.yaml");
    let config = Config::new(path).expect("Failed to load valid config");

    assert_eq!(config.appearance, Appearance::Dark);
    assert!((config.scale_factor - 1.2).abs() < 1e-5);
    assert_eq!(config.window.decorations, Decorations::Native);
    assert!(!config.window.toolbar);
}

#[test]
fn test_spec_new_valid_theme() {
    let path = get_test_data_path("valid_theme.yaml");
    let theme = ThemeSpec::new(path).expect("Failed to load valid theme");

    assert_eq!(theme.surface.primary.background.red, 0.0);
    assert_eq!(theme.surface.primary.foreground.red, 1.0);
}

#[test]
fn test_spec_new_wrong_kind() {
    let path = get_test_data_path("wrong_kind.yaml");
    let result = Config::new(path);
    assert!(result.is_err());
    let err = format!("{result:?}").to_lowercase();
    assert!(
        err.contains("kind") && err.contains("config"),
        "unexpected error: {err}"
    );
}

#[test]
fn test_spec_new_non_existent() {
    let result = Config::new("non_existent.yaml");
    assert!(result.is_err());
}

#[test]
fn test_config_defaults() {
    let config = Config::default();
    assert_eq!(config.appearance, Appearance::System);
    assert!(config.window.toolbar);
    assert_eq!(
        config.window.decorations,
        if cfg!(target_os = "linux") {
            Decorations::Native
        } else {
            Decorations::Custom
        }
    );
}

#[test]
fn test_config_theme_selection() {
    let config = Config::default();
    match config.theme(true) {
        Theme::Builtin(_) => (),
        _ => panic!("Expected builtin dark theme"),
    }
    match config.theme(false) {
        Theme::Builtin(_) => (),
        _ => panic!("Expected builtin light theme"),
    }
}

#[test]
fn test_keymap_direct_action() {
    let mut keymap = Keymap::default();

    let binding = KeyBinding {
        key: KeyCode::Escape,
        modifiers: ModifiersState::empty(),
    };

    assert_eq!(keymap.action(binding), Some(Action::Escape));
}

#[test]
fn test_keymap_prefix_mode() {
    let _keymap = Keymap::default();
}

#[test]
fn test_tint_to_color() {
    let theme = Theme::default_dark();
    let tint = Tint::Red;
    let color = tint.to_color(&theme);
    assert_eq!(color, theme.palettes.normal.red);

    let tint_fg = Tint::Foreground;
    let color_fg = tint_fg.to_color(&theme);
    assert_eq!(color_fg, theme.surface.primary.foreground);
}

#[test]
fn test_pane_border_style_as_f32() {
    assert_eq!(PaneBorderStyle::Frame.as_f32(), 0.0);
    assert_eq!(PaneBorderStyle::Outline.as_f32(), 1.0);
    assert_eq!(PaneBorderStyle::Compact.as_f32(), 2.0);
    assert_eq!(PaneBorderStyle::Borderless.as_f32(), 3.0);
}

#[test]
fn test_key_binding_modifiers() {
    let mut binding = KeyBinding {
        key: KeyCode::KeyA,
        modifiers: ModifiersState::empty(),
    };

    assert!(binding.modifiers.is_empty());
    binding.modifiers.insert(ModifiersState::CONTROL);
    assert!(binding.modifiers.contains(ModifiersState::CONTROL));
}

#[test]
fn test_example_manifests_parse_cleanly() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("example");
    Config::new(root.join("config.yaml")).expect("example/config.yaml must parse");
    ThemeSpec::new(root.join("theme.yaml")).expect("example/theme.yaml must parse");
    crate::manifest::KeymapSpec::new(root.join("keymap.yaml"))
        .expect("example/keymap.yaml must parse");
}
