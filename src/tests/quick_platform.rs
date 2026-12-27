use winit::keyboard::{KeyCode, ModifiersState};

use crate::{
    manifest::KeyBinding as ConfigKeyBinding,
    quick_terminal::platform::{
        binding_to_x11_hotkey, platform_capabilities, x11_keysym, x11_modifiers,
    },
};
#[test]
fn x11_hotkey_key_and_modifier_mapping() {
    assert_eq!(x11_keysym(KeyCode::F12), Some(0xffc9));
    assert_eq!(x11_keysym(KeyCode::KeyA), Some(0x61));
    assert_eq!(x11_keysym(KeyCode::Digit5), Some(0x35));
    assert_eq!(x11_keysym(KeyCode::Space), Some(0x20));
    assert_eq!(x11_keysym(KeyCode::F24), None);
    assert_eq!(
        x11_modifiers(
            ModifiersState::SHIFT
                | ModifiersState::CONTROL
                | ModifiersState::ALT
                | ModifiersState::META
        ),
        1 | 4 | 8 | 64
    );

    let f12 = binding_to_x11_hotkey(&ConfigKeyBinding {
        key: KeyCode::F12,
        modifiers: ModifiersState::empty(),
    })
    .unwrap();
    assert_eq!(f12.keysym, 0xffc9);
    assert_eq!(f12.modifiers, 0);

    let ctrl_alt_a = binding_to_x11_hotkey(&ConfigKeyBinding {
        key: KeyCode::KeyA,
        modifiers: ModifiersState::CONTROL | ModifiersState::ALT,
    })
    .unwrap();
    assert_eq!(ctrl_alt_a.keysym, 0x61);
    assert_eq!(ctrl_alt_a.modifiers, 4 | 8);

    let disabled = binding_to_x11_hotkey(&ConfigKeyBinding {
        key: KeyCode::Unidentified,
        modifiers: ModifiersState::empty(),
    })
    .unwrap_err();
    assert!(
        disabled.to_lowercase().contains("disabled") || disabled.to_lowercase().contains("unset")
    );

    let unsupported = binding_to_x11_hotkey(&ConfigKeyBinding {
        key: KeyCode::F24,
        modifiers: ModifiersState::empty(),
    })
    .unwrap_err();
    assert!(unsupported.contains("unsupported"));
    assert!(unsupported.contains("F24"));
}

#[test]
fn wayland_fallback_capability_decisions_and_messages() {
    let x11 = platform_capabilities(false, false);
    assert!(x11.supports_anchor);
    assert!(x11.supports_animation);
    assert!(x11.supports_global_shortcut);
    assert_eq!(x11.warning, None);

    let portal = platform_capabilities(true, true);
    assert!(!portal.supports_anchor);
    assert!(!portal.supports_animation);
    assert!(portal.supports_global_shortcut);
    let warning = portal.warning.expect("portal warning");
    assert!(warning.contains("Wayland"));
    assert!(warning.contains("fallback"));
    assert!(warning.contains("animation"));

    let fallback = platform_capabilities(true, false);
    assert!(!fallback.supports_anchor);
    assert!(!fallback.supports_animation);
    assert!(!fallback.supports_global_shortcut);
    let warning = fallback.warning.expect("fallback warning");
    assert!(warning.contains("portal unavailable"));
    assert!(warning.contains("fallback"));
    assert!(warning.contains("compositor"));
}

#[cfg(target_os = "macos")]
mod macos_tests {
    use std::any;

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
        let _ = any::type_name::<HotkeyRegistration>();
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

        // Pointer in the secondary display's top menu-strip area still belongs
        // to that display's frame and selects its visible work area.
        let top_strip = pick_work_area(
            900.0,
            &screens,
            QuickTerminalScreen::Mouse,
            Some((-200.0, 110.0)),
        )
        .unwrap();
        assert_eq!(top_strip, mouse);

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
