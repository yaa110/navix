#[cfg(target_os = "macos")]
mod macos_tests {
    use winit::keyboard::{KeyCode, ModifiersState};

    use crate::{
        manifest::{KeyBinding as ConfigKeyBinding, QuickTerminalScreen},
        quick_terminal::platform::{
            HotkeyRegistration, binding_to_hotkey, cocoa_rect_to_top_left, pick_work_area,
        },
    };

    #[test]
    fn macos_hotkey_binding_conversion_and_errors() {
        let f12 = binding_to_hotkey(&ConfigKeyBinding {
            key: KeyCode::F12,
            modifiers: ModifiersState::empty(),
        })
        .unwrap();
        assert_eq!(f12.key_code, 111);
        assert_eq!(f12.modifiers, 0);

        let cmd_shift_a = binding_to_hotkey(&ConfigKeyBinding {
            key: KeyCode::KeyA,
            modifiers: ModifiersState::META | ModifiersState::SHIFT,
        })
        .unwrap();
        assert_eq!(cmd_shift_a.key_code, 0);
        assert_eq!(cmd_shift_a.modifiers, 0x0100 | 0x0200);

        let all_mods = binding_to_hotkey(&ConfigKeyBinding {
            key: KeyCode::Space,
            modifiers: ModifiersState::CONTROL
                | ModifiersState::ALT
                | ModifiersState::SHIFT
                | ModifiersState::META,
        })
        .unwrap();
        assert_eq!(all_mods.key_code, 49);
        assert_eq!(all_mods.modifiers, 0x1000 | 0x0800 | 0x0200 | 0x0100);

        let err = binding_to_hotkey(&ConfigKeyBinding {
            key: KeyCode::Unidentified,
            modifiers: ModifiersState::empty(),
        })
        .unwrap_err();
        assert!(err.to_lowercase().contains("disabled") || err.to_lowercase().contains("unset"));

        let err = binding_to_hotkey(&ConfigKeyBinding {
            key: KeyCode::F24,
            modifiers: ModifiersState::empty(),
        })
        .unwrap_err();
        assert!(err.contains("unsupported"));
        assert!(err.contains("F24"));

        // Registration type is part of the platform contract; keep the import
        // exercised so the public API remains covered.
        let _ = std::any::type_name::<HotkeyRegistration>();
    }

    #[test]
    fn macos_work_area_selection_uses_pointer_and_primary_fallback() {
        let converted = cocoa_rect_to_top_left(0.0, 0.0, 1440.0, 900.0, 900.0);
        assert_eq!(converted.x, 0.0);
        assert_eq!(converted.y, 0.0);
        assert_eq!(converted.width, 1440.0);
        assert_eq!(converted.height, 900.0);

        let screens = [
            ((0.0, 0.0, 1440.0, 900.0), (0.0, 0.0, 1440.0, 875.0)),
            ((-1280.0, 0.0, 1280.0, 800.0), (-1280.0, 0.0, 1280.0, 760.0)),
        ];
        let primary = pick_work_area(900.0, &screens, QuickTerminalScreen::Primary, None).unwrap();
        assert_eq!(primary.x, 0.0);
        assert_eq!(primary.y, 25.0);
        assert_eq!(primary.width, 1440.0);
        assert_eq!(primary.height, 875.0);

        let mouse = pick_work_area(
            900.0,
            &screens,
            QuickTerminalScreen::Mouse,
            Some((-200.0, 500.0)),
        )
        .unwrap();
        assert_eq!(mouse.x, -1280.0);
        assert_eq!(mouse.y, 140.0);
        assert_eq!(mouse.width, 1280.0);
        assert_eq!(mouse.height, 760.0);

        let fallback = pick_work_area(
            900.0,
            &screens,
            QuickTerminalScreen::Mouse,
            Some((9999.0, 9999.0)),
        )
        .unwrap();
        assert_eq!(fallback, primary);
    }
}
