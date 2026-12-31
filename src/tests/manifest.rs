use std::{fs, path::PathBuf};

use navix_schema::FieldKind;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::{
    gui::handlers::Action,
    manifest::{
        Config, ContextMenuStyle, Decorations, KeyBinding, Keymap, KeymapSpec, PaneBorderStyle,
        QuickTerminal, QuickTerminalPosition, QuickTerminalScreen, QuickTerminalTabPosition, Spec,
        Terminal, Theme, ThemeSetting, ThemeSpec, Tint, Window,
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

    assert_eq!(config.theme, ThemeSetting::Inherit);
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
    assert_eq!(config.theme, ThemeSetting::Inherit);
    assert!(config.window.toolbar);
    assert_eq!(config.terminal.scrollback_size, 16 * 1024 * 1024);
    assert!((config.terminal.scroll_speed - 1.0).abs() < f32::EPSILON);
    assert!((config.terminal.font_size - 14.0).abs() < f32::EPSILON);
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
fn test_decorations_state_uses_native_macos_controls_for_custom_chrome() {
    let mut window = Window {
        decorations: Decorations::Custom,
        toolbar: true,
        maximized: false,
        context_menu: ContextMenuStyle::Native,
    };
    let custom = window.decorations_state();
    if cfg!(target_os = "macos") {
        assert!(custom.native);
        assert!(custom.custom_buttons);
        assert!(!custom.draw_custom_buttons);
    } else {
        assert!(!custom.native);
        assert!(custom.custom_buttons);
        assert!(custom.draw_custom_buttons);
    }

    window.decorations = Decorations::Native;
    let native = window.decorations_state();
    assert!(native.native);
    assert!(!native.custom_buttons);
    assert!(!native.draw_custom_buttons);

    window.decorations = Decorations::Hidden;
    let hidden = window.decorations_state();
    assert!(!hidden.native);
    assert!(!hidden.custom_buttons);
    assert!(!hidden.draw_custom_buttons);
}

#[test]
fn hiding_tab_bar_disables_custom_controls_and_layout_reservation() {
    let mut window = Window {
        decorations: Decorations::Custom,
        toolbar: false,
        maximized: false,
        context_menu: ContextMenuStyle::Native,
    };
    let hidden = window.decorations_state();
    assert!(!hidden.toolbar);
    assert!(!hidden.custom_buttons);
    assert!(!hidden.draw_custom_buttons);

    window.toolbar = true;
    let shown = window.decorations_state();
    assert!(shown.toolbar);
    assert!(shown.custom_buttons);
    #[cfg(target_os = "macos")]
    assert!(!shown.draw_custom_buttons);
    #[cfg(not(target_os = "macos"))]
    assert!(shown.draw_custom_buttons);
}

#[test]
fn test_quick_terminal_config_defaults() {
    let quick = Config::default().quick_terminal;
    assert!(!quick.enabled);
    assert_eq!(quick.shortcut.key, KeyCode::F12);
    assert!(quick.shortcut.modifiers.is_empty());
    assert_eq!(quick.shortcut.to_config_string(), "F12");
    assert_eq!(quick.position, QuickTerminalPosition::Top);
    assert_eq!(quick.tab_position, QuickTerminalTabPosition::None);
    assert_eq!(quick.screen, QuickTerminalScreen::Mouse);
    assert!(quick.animation);
    assert!(quick.hide_on_focus_loss);
    assert_eq!(QuickTerminal::default().shortcut.key, KeyCode::F12);
}

#[test]
fn test_quick_terminal_config_parses_all_fields_and_enums() {
    use navix_schema::ConfigMeta as _;

    let quick: QuickTerminal = serde_saphyr::from_str(
        r#"
enabled: true
shortcut: Cmd+Shift+Space
position: bottom
tab_position: inherit
screen: primary
animation: false
hide_on_focus_loss: false
"#,
    )
    .unwrap();
    assert!(quick.enabled);
    assert_eq!(quick.shortcut.key, KeyCode::Space);
    assert_eq!(quick.shortcut.to_config_string(), "Shift Cmd Space");
    assert_eq!(quick.position, QuickTerminalPosition::Bottom);
    assert_eq!(quick.tab_position, QuickTerminalTabPosition::Inherit);
    assert_eq!(quick.screen, QuickTerminalScreen::Primary);
    assert!(!quick.animation);
    assert!(!quick.hide_on_focus_loss);

    for (yaml, expected) in [
        ("position: top\n", QuickTerminalPosition::Top),
        ("position: bottom\n", QuickTerminalPosition::Bottom),
    ] {
        let q: QuickTerminal = serde_saphyr::from_str(yaml).unwrap();
        assert_eq!(q.position, expected);
    }
    for (yaml, expected) in [
        ("tab_position: none\n", QuickTerminalTabPosition::None),
        ("tab_position: auto\n", QuickTerminalTabPosition::Auto),
        ("tab_position: inherit\n", QuickTerminalTabPosition::Inherit),
        ("tab_position: top\n", QuickTerminalTabPosition::Top),
        ("tab_position: bottom\n", QuickTerminalTabPosition::Bottom),
        ("tab_position: left\n", QuickTerminalTabPosition::Left),
        ("tab_position: right\n", QuickTerminalTabPosition::Right),
    ] {
        let q: QuickTerminal = serde_saphyr::from_str(yaml).unwrap();
        assert_eq!(q.tab_position, expected);
    }
    for (yaml, expected) in [
        ("screen: mouse\n", QuickTerminalScreen::Mouse),
        ("screen: primary\n", QuickTerminalScreen::Primary),
    ] {
        let q: QuickTerminal = serde_saphyr::from_str(yaml).unwrap();
        assert_eq!(q.screen, expected);
    }

    assert!(serde_saphyr::from_str::<QuickTerminal>("position: middle\n").is_err());
    assert!(serde_saphyr::from_str::<QuickTerminal>("screen: left\n").is_err());
    assert!(serde_saphyr::from_str::<QuickTerminal>("tab_position: nowhere\n").is_err());

    let paths: Vec<_> = QuickTerminal::fields()
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(
        paths,
        vec![
            "enabled",
            "shortcut",
            "position",
            "tab_position",
            "screen",
            "animation",
            "hide_on_focus_loss"
        ]
    );
    let shortcut_field = QuickTerminal::fields()
        .into_iter()
        .find(|f| f.path == "shortcut")
        .unwrap();
    assert!(matches!(shortcut_field.kind, FieldKind::KeyBinding));

    let config_paths: Vec<_> = Config::fields().into_iter().map(|f| f.path).collect();
    for expected in [
        "quick_terminal.enabled",
        "quick_terminal.shortcut",
        "quick_terminal.position",
        "quick_terminal.tab_position",
        "quick_terminal.screen",
        "quick_terminal.animation",
        "quick_terminal.hide_on_focus_loss",
    ] {
        assert!(config_paths.contains(&expected), "missing {expected}");
    }
    assert!(
        Config::categories()
            .iter()
            .any(|(title, fields)| *title == "Quick Terminal"
                && fields.contains(&"quick_terminal.enabled"))
    );
}

#[test]
fn test_config_manifests_include_every_field() {
    use navix_schema::ConfigMeta as _;

    fn has_path(value: &serde_json::Value, path: &str) -> bool {
        let mut current = value;
        for part in path.split('.') {
            let Some(map) = current.as_object() else {
                return false;
            };
            let Some(next) = map.get(part) else {
                return false;
            };
            current = next;
        }
        true
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for relative in ["example/config.yaml", "data/config.yaml"] {
        let source = fs::read_to_string(root.join(relative)).expect("read config manifest");
        let manifest: serde_json::Value =
            serde_saphyr::from_str(&source).expect("parse config manifest as value");
        let spec = &manifest["spec"];
        for field in Config::fields() {
            assert!(
                has_path(spec, field.path),
                "{relative} is missing field {}",
                field.path
            );
        }
    }
    Config::new(root.join("example/config.yaml")).expect("example config must load");
    Config::new(root.join("data/config.yaml")).expect("data config must load");
}

#[test]
fn test_key_binding_parse_config_canonicalizes_and_rejects_invalid() {
    assert_eq!(
        KeyBinding::parse_config("F12").unwrap().to_config_string(),
        "F12"
    );
    assert_eq!(
        KeyBinding::parse_config("Cmd+Shift+Space")
            .unwrap()
            .to_config_string(),
        "Shift Cmd Space"
    );
    assert!(KeyBinding::parse_config("None").unwrap().key == KeyCode::Unidentified);
    assert!(KeyBinding::parse_config("").unwrap().key == KeyCode::Unidentified);
    assert!(KeyBinding::parse_config("Cmd+NotAKey").is_err());
}

#[test]
fn test_terminal_close_confirmation_defaults_true_and_parses() {
    use navix_schema::ConfigMeta as _;

    let config = Config::default();
    assert!(config.terminal.close_confirmation);

    let terminal: Terminal = serde_saphyr::from_str("close_confirmation: false\n").unwrap();
    assert!(!terminal.close_confirmation);

    let config_paths: Vec<_> = Config::fields().into_iter().map(|f| f.path).collect();
    assert!(
        config_paths.contains(&"terminal.close_confirmation"),
        "terminal.close_confirmation must be exposed to settings"
    );
    let categories = Config::categories();
    assert!(
        categories.iter().any(|(title, fields)| *title == "Terminal"
            && fields.contains(&"terminal.close_confirmation")),
        "close confirmation setting must appear in the Terminal category"
    );
}

#[test]
fn test_config_theme_selection() {
    let config = Config::default();
    assert!(matches!(config.resolve_theme(true), Theme::Builtin(_)));
    assert!(matches!(config.resolve_theme(false), Theme::Builtin(_)));
    assert_eq!(
        config.resolve_theme(true).surface.primary.background,
        Theme::default_dark().surface.primary.background
    );
    assert_eq!(
        config.resolve_theme(false).surface.primary.background,
        Theme::default_light().surface.primary.background
    );
}

#[test]
fn test_theme_inherit_and_explicit_selection() {
    let config = Config::default();
    assert_eq!(config.theme, ThemeSetting::Inherit);
    assert_eq!(config.resolve_theme(true), Theme::default_dark());
    assert_eq!(config.resolve_theme(false), Theme::default_light());

    let dark_name = ThemeSetting::Theme(Theme::load("One Dark Two"));
    assert_eq!(dark_name.resolve(true), Theme::default_dark());
    assert_eq!(dark_name.resolve(false), Theme::default_dark());

    let light_name = ThemeSetting::Theme(Theme::load("Ayu Light"));
    assert_eq!(light_name.resolve(true), Theme::default_light());
    assert_eq!(light_name.resolve(false), Theme::default_light());
}

#[test]
fn test_config_parses_single_theme_and_legacy_mapping_as_inherit() {
    let dir = tempfile::tempdir().unwrap();
    let single = dir.path().join("single.yaml");
    fs::write(
        &single,
        "version: \"1.0\"\nkind: Config\nspec:\n  theme: Ayu Light\n",
    )
    .unwrap();
    let config = Config::new(&single).unwrap();
    assert_eq!(config.theme, ThemeSetting::Theme(Theme::load("Ayu Light")));

    let adaptive = dir.path().join("adaptive.yaml");
    fs::write(
        &adaptive,
        "version: \"1.0\"\nkind: Config\nspec:\n  theme: Inherit\n",
    )
    .unwrap();
    assert_eq!(Config::new(&adaptive).unwrap().theme, ThemeSetting::Inherit);

    let legacy = dir.path().join("legacy.yaml");
    fs::write(
        &legacy,
        "version: \"1.0\"\nkind: Config\nspec:\n  appearance: dark\n  theme:\n    dark: One Dark Two\n    light: GitHub Light Default\n",
    )
    .unwrap();
    assert_eq!(Config::new(&legacy).unwrap().theme, ThemeSetting::Inherit);
}

#[test]
fn test_default_dark_theme_is_one_dark_two() {
    assert_eq!(Theme::default_dark_name(), "One Dark Two");
    let default = Theme::default_dark();
    let one_dark_two = Theme::load("One Dark Two");
    assert_eq!(
        default.surface.primary.background,
        one_dark_two.surface.primary.background
    );
    assert_eq!(
        default.surface.primary.foreground,
        one_dark_two.surface.primary.foreground
    );
}

#[test]
fn test_default_cursor_shape_is_beam() {
    assert_eq!(
        Config::default().terminal.cursor.shape,
        crate::manifest::CursorShape::Beam
    );
    assert_eq!(
        crate::manifest::CursorShape::default(),
        crate::manifest::CursorShape::Beam
    );
}

#[test]
fn test_default_light_theme_is_ayu_light() {
    assert_eq!(Theme::default_light_name(), "Ayu Light");
    let default = Theme::default_light();
    let ayu_light = Theme::load("Ayu Light");
    assert_eq!(
        default.surface.primary.background,
        ayu_light.surface.primary.background
    );
    assert_eq!(
        default.surface.primary.foreground,
        ayu_light.surface.primary.foreground
    );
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
fn toggle_tab_bar_has_default_shortcut_in_every_mapping_mode() {
    assert_eq!(
        Action::ToggleTabBar.default_prefix_binding(),
        KeyBinding {
            key: KeyCode::KeyB,
            modifiers: ModifiersState::ALT,
        }
    );
    assert_eq!(
        Action::ToggleTabBar.default_direct_binding_macos(),
        KeyBinding {
            key: KeyCode::KeyB,
            modifiers: ModifiersState::META | ModifiersState::ALT,
        }
    );
    assert_eq!(
        Action::ToggleTabBar.default_direct_binding_linux(),
        KeyBinding {
            key: KeyCode::KeyB,
            modifiers: ModifiersState::CONTROL | ModifiersState::ALT,
        }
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
            if matches!(
                action,
                Action::SetDefaultTerminal
                    | Action::MoveTabBarTop
                    | Action::MoveTabBarLeft
                    | Action::MoveTabBarRight
                    | Action::MoveTabBarBottom
            ) {
                assert_eq!(
                    binding.key,
                    KeyCode::Unidentified,
                    "{name}: menu-only action {action:?} should be unbound"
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
    let config = Config::new(root.join("config.yaml")).expect("example/config.yaml must parse");
    let quick = config.quick_terminal;
    assert!(!quick.enabled);
    assert_eq!(quick.shortcut.to_config_string(), "F12");
    assert_eq!(quick.position, QuickTerminalPosition::Top);
    assert_eq!(quick.tab_position, QuickTerminalTabPosition::None);
    assert_eq!(quick.screen, QuickTerminalScreen::Mouse);
    assert!(quick.animation);
    assert!(quick.hide_on_focus_loss);
    ThemeSpec::new(root.join("theme.yaml")).expect("example/theme.yaml must parse");
    KeymapSpec::new(root.join("keymap.yaml")).expect("example/keymap.yaml must parse");

    let readme = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("README.md"))
        .expect("README.md");
    let lower = readme.to_lowercase();
    assert!(lower.contains("quick terminal"));
    assert!(lower.contains("tabs and panes"));
}
