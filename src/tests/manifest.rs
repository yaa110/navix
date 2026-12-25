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
    assert!((config.terminal.scroll_speed - 1.0).abs() < f32::EPSILON);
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
    use crate::manifest::KeyMapping;

    let mut keymap = Keymap::with_mapping(KeyMapping::Prefix);
    let prefix = KeyBinding {
        key: KeyCode::KeyB,
        modifiers: ModifiersState::CONTROL,
    };

    // Unprefixed keys are passed through to the terminal.
    assert_eq!(
        keymap.action(KeyBinding {
            key: KeyCode::KeyV,
            modifiers: ModifiersState::empty(),
        }),
        None
    );

    // Prefix + v -> PaneSplitVertical
    assert_eq!(keymap.action(prefix.clone()), Some(Action::PrefixMode));
    assert_eq!(
        keymap.action(KeyBinding {
            key: KeyCode::KeyV,
            modifiers: ModifiersState::empty(),
        }),
        Some(Action::PaneSplitVertical(None))
    );

    // Prefix + n / p -> TabGotoNext / TabGotoPrevious
    assert_eq!(keymap.action(prefix.clone()), Some(Action::PrefixMode));
    assert_eq!(
        keymap.action(KeyBinding {
            key: KeyCode::KeyN,
            modifiers: ModifiersState::empty(),
        }),
        Some(Action::TabGotoNext)
    );
    assert_eq!(keymap.action(prefix.clone()), Some(Action::PrefixMode));
    assert_eq!(
        keymap.action(KeyBinding {
            key: KeyCode::KeyP,
            modifiers: ModifiersState::empty(),
        }),
        Some(Action::TabGotoPrevious)
    );

    // Prefix + ? -> KeyboardShortcuts
    assert_eq!(keymap.action(prefix), Some(Action::PrefixMode));
    assert_eq!(
        keymap.action(KeyBinding {
            key: KeyCode::Slash,
            modifiers: ModifiersState::SHIFT,
        }),
        Some(Action::KeyboardShortcuts)
    );

    // Shortcuts UI strings include the prefix key in prefix mode.
    let shortcuts = keymap.shortcuts();
    assert!(
        shortcuts
            .iter()
            .all(|(_, display)| display.starts_with("Ctrl+B ")),
        "all prefix mode shortcuts should include the prefix key"
    );
}

#[test]
fn test_keymap_defaults_have_no_collisions_and_cover_all_actions() {
    use std::collections::HashMap;

    use strum::IntoEnumIterator;

    type BindingFn = fn(Action) -> KeyBinding;

    let modes: [(&str, BindingFn); 3] = [
        ("prefix", Action::default_prefix_binding),
        ("direct-macos", Action::default_direct_binding_macos),
        ("direct-linux", Action::default_direct_binding_linux),
    ];

    for (name, binding_fn) in modes {
        let mut seen: HashMap<KeyBinding, Action> = HashMap::new();
        for action in Action::iter() {
            let binding = binding_fn(action);
            if matches!(
                action,
                Action::PrefixMode | Action::PrefixInvalidCombination
            ) {
                assert_eq!(
                    binding.key,
                    KeyCode::Unidentified,
                    "{name}: internal action {action:?} should be unbound"
                );
                continue;
            }
            assert_ne!(
                binding.key,
                KeyCode::Unidentified,
                "{name}: action {action:?} must have a default binding"
            );
            if let Some(prev) = seen.insert(binding.clone(), action) {
                panic!(
                    "{name}: duplicate binding {} for both {prev:?} and {action:?}",
                    binding.display()
                );
            }
        }
    }
}

#[test]
fn test_keymap_direct_modes_do_not_hijack_shell_editing_keys() {
    use std::collections::HashSet;

    use strum::IntoEnumIterator;

    let macos: HashSet<KeyBinding> = Action::iter()
        .map(Action::default_direct_binding_macos)
        .collect();
    let linux: HashSet<KeyBinding> = Action::iter()
        .map(Action::default_direct_binding_linux)
        .collect();

    let forbidden = [
        KeyBinding {
            key: KeyCode::ArrowLeft,
            modifiers: ModifiersState::ALT,
        },
        KeyBinding {
            key: KeyCode::ArrowRight,
            modifiers: ModifiersState::ALT,
        },
        KeyBinding {
            key: KeyCode::ArrowUp,
            modifiers: ModifiersState::ALT,
        },
        KeyBinding {
            key: KeyCode::ArrowDown,
            modifiers: ModifiersState::ALT,
        },
        KeyBinding {
            key: KeyCode::ArrowLeft,
            modifiers: ModifiersState::SHIFT,
        },
        KeyBinding {
            key: KeyCode::ArrowRight,
            modifiers: ModifiersState::SHIFT,
        },
        KeyBinding {
            key: KeyCode::Enter,
            modifiers: ModifiersState::ALT,
        },
        KeyBinding {
            key: KeyCode::Home,
            modifiers: ModifiersState::CONTROL,
        },
        KeyBinding {
            key: KeyCode::End,
            modifiers: ModifiersState::CONTROL,
        },
        KeyBinding {
            key: KeyCode::Backspace,
            modifiers: ModifiersState::META,
        },
    ];

    for binding in forbidden {
        assert!(
            !macos.contains(&binding),
            "macOS direct keymap must not hijack {}",
            binding.display()
        );
        assert!(
            !linux.contains(&binding),
            "Linux direct keymap must not hijack {}",
            binding.display()
        );
    }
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
