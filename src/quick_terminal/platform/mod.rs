use winit::keyboard::{KeyCode, ModifiersState};

use crate::manifest::KeyBinding;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
pub use self::linux::*;
#[cfg(target_os = "macos")]
pub use self::macos::*;

pub const X11_SHIFT_MASK: u16 = 1 << 0;
pub const X11_LOCK_MASK: u16 = 1 << 1;
pub const X11_CONTROL_MASK: u16 = 1 << 2;
pub const X11_MOD1_MASK: u16 = 1 << 3;
pub const X11_MOD2_MASK: u16 = 1 << 4;
pub const X11_MOD4_MASK: u16 = 1 << 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X11Hotkey {
    pub keysym: u32,
    pub modifiers: u16,
}

/// Maps a winit logical key to its X11 keysym.
pub fn x11_keysym(key: KeyCode) -> Option<u32> {
    Some(match key {
        KeyCode::KeyA => 0x61,
        KeyCode::KeyB => 0x62,
        KeyCode::KeyC => 0x63,
        KeyCode::KeyD => 0x64,
        KeyCode::KeyE => 0x65,
        KeyCode::KeyF => 0x66,
        KeyCode::KeyG => 0x67,
        KeyCode::KeyH => 0x68,
        KeyCode::KeyI => 0x69,
        KeyCode::KeyJ => 0x6a,
        KeyCode::KeyK => 0x6b,
        KeyCode::KeyL => 0x6c,
        KeyCode::KeyM => 0x6d,
        KeyCode::KeyN => 0x6e,
        KeyCode::KeyO => 0x6f,
        KeyCode::KeyP => 0x70,
        KeyCode::KeyQ => 0x71,
        KeyCode::KeyR => 0x72,
        KeyCode::KeyS => 0x73,
        KeyCode::KeyT => 0x74,
        KeyCode::KeyU => 0x75,
        KeyCode::KeyV => 0x76,
        KeyCode::KeyW => 0x77,
        KeyCode::KeyX => 0x78,
        KeyCode::KeyY => 0x79,
        KeyCode::KeyZ => 0x7a,
        KeyCode::Digit0 => 0x30,
        KeyCode::Digit1 => 0x31,
        KeyCode::Digit2 => 0x32,
        KeyCode::Digit3 => 0x33,
        KeyCode::Digit4 => 0x34,
        KeyCode::Digit5 => 0x35,
        KeyCode::Digit6 => 0x36,
        KeyCode::Digit7 => 0x37,
        KeyCode::Digit8 => 0x38,
        KeyCode::Digit9 => 0x39,
        KeyCode::Minus => 0x2d,
        KeyCode::Equal => 0x3d,
        KeyCode::BracketLeft => 0x5b,
        KeyCode::BracketRight => 0x5d,
        KeyCode::Backslash => 0x5c,
        KeyCode::Semicolon => 0x3b,
        KeyCode::Quote => 0x27,
        KeyCode::Comma => 0x2c,
        KeyCode::Period => 0x2e,
        KeyCode::Slash => 0x2f,
        KeyCode::Backquote => 0x60,
        KeyCode::Enter => 0xff0d,
        KeyCode::Tab => 0xff09,
        KeyCode::Space => 0x20,
        KeyCode::Backspace => 0xff08,
        KeyCode::Escape => 0xff1b,
        KeyCode::Delete => 0xffff,
        KeyCode::ArrowLeft => 0xff51,
        KeyCode::ArrowUp => 0xff52,
        KeyCode::ArrowRight => 0xff53,
        KeyCode::ArrowDown => 0xff54,
        KeyCode::Home => 0xff50,
        KeyCode::End => 0xff57,
        KeyCode::PageUp => 0xff55,
        KeyCode::PageDown => 0xff56,
        KeyCode::F1 => 0xffbe,
        KeyCode::F2 => 0xffbf,
        KeyCode::F3 => 0xffc0,
        KeyCode::F4 => 0xffc1,
        KeyCode::F5 => 0xffc2,
        KeyCode::F6 => 0xffc3,
        KeyCode::F7 => 0xffc4,
        KeyCode::F8 => 0xffc5,
        KeyCode::F9 => 0xffc6,
        KeyCode::F10 => 0xffc7,
        KeyCode::F11 => 0xffc8,
        KeyCode::F12 => 0xffc9,
        _ => return None,
    })
}

pub fn x11_modifiers(modifiers: ModifiersState) -> u16 {
    let mut mask = 0u16;
    if modifiers.contains(ModifiersState::SHIFT) {
        mask |= X11_SHIFT_MASK;
    }
    if modifiers.contains(ModifiersState::CONTROL) {
        mask |= X11_CONTROL_MASK;
    }
    if modifiers.contains(ModifiersState::ALT) {
        mask |= X11_MOD1_MASK;
    }
    if modifiers.contains(ModifiersState::META) {
        mask |= X11_MOD4_MASK;
    }
    mask
}

pub fn binding_to_x11_hotkey(binding: &KeyBinding) -> Result<X11Hotkey, String> {
    if matches!(binding.key, KeyCode::Unidentified) {
        return Err("quick terminal shortcut is disabled or unset".to_owned());
    }
    let keysym = x11_keysym(binding.key)
        .ok_or_else(|| format!("unsupported Quick Terminal shortcut key: {:?}", binding.key))?;
    Ok(X11Hotkey {
        keysym,
        modifiers: x11_modifiers(binding.modifiers),
    })
}

/// Capabilities and fallback policy for the active display server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub supports_anchor: bool,
    pub supports_animation: bool,
    pub supports_global_shortcut: bool,
    pub warning: Option<String>,
}

pub fn platform_capabilities(is_wayland: bool, portal_available: bool) -> PlatformCapabilities {
    if !is_wayland {
        return PlatformCapabilities {
            supports_anchor: true,
            supports_animation: true,
            supports_global_shortcut: true,
            warning: None,
        };
    }
    if portal_available {
        PlatformCapabilities {
            supports_anchor: false,
            supports_animation: false,
            supports_global_shortcut: true,
            warning: Some(
                "Wayland session: GlobalShortcuts portal active, but exact anchoring and slide animation are disabled; Quick Terminal uses a borderless fallback window."
                    .to_owned(),
            ),
        }
    } else {
        PlatformCapabilities {
            supports_anchor: false,
            supports_animation: false,
            supports_global_shortcut: false,
            warning: Some(
                "Wayland GlobalShortcuts portal unavailable: global shortcut registration is disabled, and Quick Terminal uses a borderless fallback window without anchoring or slide animation. Configure a compositor keybinding to `navix quick-terminal-ctl toggle` or use an X11 session."
                    .to_owned(),
            ),
        }
    }
}
