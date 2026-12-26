use std::cell::RefCell;

pub use navix_vte::{CursorShape, KITTY_KEY_MAP, KittyFlags};
use navix_vte::{
    KeyAction, KeyEncoderConfig, KittyKeyboard, ModifyOtherKeys, MouseEvent, MouseMode,
    encode_key as vte_encode_key, encode_mouse as vte_encode_mouse,
};
use winit::keyboard::{KeyCode, ModifiersState};

fn winit_mods_to_mask(mods: ModifiersState) -> u8 {
    let mut m = 0u8;
    if mods.shift_key() {
        m |= 1;
    }
    if mods.alt_key() {
        m |= 2;
    }
    if mods.control_key() {
        m |= 4;
    }
    if mods.meta_key() {
        m |= 8;
    }
    m
}

fn winit_key_to_kitty(key: KeyCode) -> u32 {
    match key {
        KeyCode::Escape => 27,
        KeyCode::Digit1 => 49,
        KeyCode::Digit2 => 50,
        KeyCode::Digit3 => 51,
        KeyCode::Digit4 => 52,
        KeyCode::Digit5 => 53,
        KeyCode::Digit6 => 54,
        KeyCode::Digit7 => 55,
        KeyCode::Digit8 => 56,
        KeyCode::Digit9 => 57,
        KeyCode::Digit0 => 48,
        KeyCode::Minus => 45,
        KeyCode::Equal => 61,
        KeyCode::Backspace => 127,
        KeyCode::Tab => 9,
        KeyCode::KeyQ => 113,
        KeyCode::KeyW => 119,
        KeyCode::KeyE => 101,
        KeyCode::KeyR => 114,
        KeyCode::KeyT => 116,
        KeyCode::KeyY => 121,
        KeyCode::KeyU => 117,
        KeyCode::KeyI => 105,
        KeyCode::KeyO => 111,
        KeyCode::KeyP => 112,
        KeyCode::BracketLeft => 91,
        KeyCode::BracketRight => 93,
        KeyCode::Enter | KeyCode::NumpadEnter => 13,
        KeyCode::ControlLeft => 57442,
        KeyCode::ControlRight => 57448,
        KeyCode::KeyA => 97,
        KeyCode::KeyS => 115,
        KeyCode::KeyD => 100,
        KeyCode::KeyF => 102,
        KeyCode::KeyG => 103,
        KeyCode::KeyH => 104,
        KeyCode::KeyJ => 106,
        KeyCode::KeyK => 107,
        KeyCode::KeyL => 108,
        KeyCode::Semicolon => 59,
        KeyCode::Quote => 39,
        KeyCode::Backquote => 96,
        KeyCode::ShiftLeft => 57441,
        KeyCode::ShiftRight => 57447,
        KeyCode::Backslash => 92,
        KeyCode::KeyZ => 122,
        KeyCode::KeyX => 120,
        KeyCode::KeyC => 99,
        KeyCode::KeyV => 118,
        KeyCode::KeyB => 98,
        KeyCode::KeyN => 110,
        KeyCode::KeyM => 109,
        KeyCode::Comma => 44,
        KeyCode::Period => 46,
        KeyCode::Slash => 47,
        KeyCode::NumpadMultiply => 57411,
        KeyCode::AltLeft => 57443,
        KeyCode::AltRight => 57449,
        KeyCode::Space => 32,
        KeyCode::CapsLock => 57358,
        KeyCode::F1 => 57361,
        KeyCode::F2 => 57362,
        KeyCode::F3 => 57363,
        KeyCode::F4 => 57364,
        KeyCode::F5 => 57365,
        KeyCode::F6 => 57366,
        KeyCode::F7 => 57367,
        KeyCode::F8 => 57368,
        KeyCode::F9 => 57369,
        KeyCode::F10 => 57370,
        KeyCode::NumLock => 57360,
        KeyCode::ScrollLock => 57359,
        KeyCode::Numpad7 => 57406,
        KeyCode::Numpad8 => 57407,
        KeyCode::Numpad9 => 57408,
        KeyCode::NumpadSubtract => 57412,
        KeyCode::Numpad4 => 57403,
        KeyCode::Numpad5 => 57404,
        KeyCode::Numpad6 => 57405,
        KeyCode::NumpadAdd => 57413,
        KeyCode::Numpad1 => 57400,
        KeyCode::Numpad2 => 57401,
        KeyCode::Numpad3 => 57402,
        KeyCode::Numpad0 => 57399,
        KeyCode::NumpadDecimal => 57409,
        KeyCode::F11 => 57371,
        KeyCode::F12 => 57372,
        KeyCode::NumpadEqual => 57415,
        KeyCode::NumpadDivide => 57410,
        KeyCode::ArrowUp => 57352,
        KeyCode::ArrowDown => 57353,
        KeyCode::ArrowRight => 57351,
        KeyCode::ArrowLeft => 57350,
        KeyCode::Home => 57356,
        KeyCode::End => 57357,
        KeyCode::Insert => 57348,
        KeyCode::Delete => 57349,
        KeyCode::PageUp => 57354,
        KeyCode::PageDown => 57355,
        KeyCode::MetaLeft => 57444,
        KeyCode::MetaRight => 57450,
        _ => 0,
    }
}

#[derive(Clone, Debug)]
pub struct KeyboardEncoder {
    pub kitty: KittyKeyboard,
    pub modify_other_keys: ModifyOtherKeys,
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub alt_sends_escape: bool,
    pub decbkm: bool,
    pub mouse_tracking_mode: u8,
    pub mouse_encoding: u8,
    pub sgr_pixels_mode: bool,
    pub focus_tracking_mode: bool,
    pub bracketed_paste_mode: bool,
    pub(crate) buf: RefCell<String>,
}

impl Default for KeyboardEncoder {
    fn default() -> Self {
        Self {
            kitty: KittyKeyboard::default(),
            modify_other_keys: ModifyOtherKeys::Off,
            application_cursor: false,
            application_keypad: false,
            alt_sends_escape: true,
            decbkm: false,
            mouse_tracking_mode: 0,
            mouse_encoding: 0,
            sgr_pixels_mode: false,
            focus_tracking_mode: false,
            bracketed_paste_mode: false,
            buf: RefCell::new(String::with_capacity(64)),
        }
    }
}

impl KeyboardEncoder {
    pub fn encode_press(
        &self,
        key: KeyCode,
        text: Option<&str>,
        mods: ModifiersState,
        repeat: bool,
    ) -> String {
        // macOS Natural Text Editing shortcuts (matching Ghostty, iTerm2, and
        // Terminal.app).
        //
        // Command (Meta) line-editing shortcuts apply even when Kitty keyboard
        // protocol is active (e.g. Fish 4 enables CSI > 1 u by default, but
        // binds Ctrl+U / Ctrl+K / Ctrl+A / Ctrl+E rather than Super+Backspace).
        // Option (Alt) word-movement shortcuts yield to Kitty keyboard protocol
        // so editors like Helix/Neovim receive structured Alt+Arrow sequences.
        #[cfg(target_os = "macos")]
        {
            if !self.kitty.flags.report_all && mods == ModifiersState::META {
                match key {
                    KeyCode::Backspace => return "\x15".to_string(),
                    KeyCode::Delete => return "\x0b".to_string(),
                    KeyCode::ArrowLeft => return "\x01".to_string(),
                    KeyCode::ArrowRight => return "\x05".to_string(),
                    _ => {},
                }
            }
            if !self.kitty.flags.is_set() {
                if mods == ModifiersState::ALT {
                    match key {
                        KeyCode::ArrowLeft => return "\x1bb".to_string(),
                        KeyCode::ArrowRight => return "\x1bf".to_string(),
                        KeyCode::Backspace => return "\x1b\x7f".to_string(),
                        KeyCode::Delete => return "\x1bd".to_string(),
                        _ => {},
                    }
                }
                // Do not leak unbound Command+<key> combos as bogus ESC sequences on macOS.
                if mods.meta_key() && !mods.control_key() {
                    return String::new();
                }
            }
        }

        let mut buf = self.buf.borrow_mut();
        buf.clear();
        let config = self.to_config();
        let action = if repeat {
            KeyAction::Repeat
        } else {
            KeyAction::Press
        };
        let _ = vte_encode_key(
            winit_key_to_kitty(key),
            text,
            0,
            winit_mods_to_mask(mods),
            action,
            &config,
            &mut *buf,
        );
        buf.clone()
    }

    pub fn encode_release(&self, key: KeyCode, mods: ModifiersState) -> Option<String> {
        if !self.kitty.flags.report_events {
            return None;
        }
        // Match `encode_press`: macOS Command line-editing shortcuts are
        // translated to legacy control characters on press, so do not emit a
        // mismatched Kitty release sequence for them.
        #[cfg(target_os = "macos")]
        if !self.kitty.flags.report_all
            && mods == ModifiersState::META
            && matches!(
                key,
                KeyCode::Backspace | KeyCode::Delete | KeyCode::ArrowLeft | KeyCode::ArrowRight
            )
        {
            return None;
        }
        let mut buf = self.buf.borrow_mut();
        buf.clear();
        let config = self.to_config();
        let _ = vte_encode_key(
            winit_key_to_kitty(key),
            None,
            0,
            winit_mods_to_mask(mods),
            KeyAction::Release,
            &config,
            &mut *buf,
        );
        Some(buf.clone())
    }

    pub fn encode_mouse(
        &self,
        col: u16,
        row: u16,
        button: u8,
        press: bool,
        mods: u8,
        cell_size: (u16, u16),
    ) -> Option<String> {
        // Tracking mode must be explicitly enabled (9/1000/1002/1003); encoding
        // flags (1005/1006/1015/1016) alone never enable mouse reporting.
        match self.mouse_tracking_mode {
            0 => return None,
            // Mode 9 (X10): press-only, no release or motion events.
            1 => {
                if !press || (button & 32 != 0) {
                    return None;
                }
            },
            // Mode 1000 (Normal): press, release, wheel; no motion events.
            2 => {
                if button & 32 != 0 {
                    return None;
                }
            },
            // Mode 1002 (Button-event): press, release, wheel, drag motion; no hover motion (35).
            3 => {
                if button == 35 {
                    return None;
                }
            },
            // Mode 1003 (Any-event): all events allowed.
            4 => {},
            _ => return None,
        }
        let mode = if self.sgr_pixels_mode || self.mouse_encoding == 2 {
            MouseMode::Sgr
        } else if self.mouse_encoding == 1 {
            MouseMode::Utf8
        } else if self.mouse_encoding == 3 {
            MouseMode::Urxvt
        } else {
            match self.mouse_tracking_mode {
                1 => MouseMode::X10,
                2..=4 => MouseMode::Normal,
                _ => return None,
            }
        };
        let mut buf = self.buf.borrow_mut();
        buf.clear();
        let _ = vte_encode_mouse(
            MouseEvent {
                col,
                row,
                button,
                press,
                modifiers: mods,
            },
            mode,
            self.sgr_pixels_mode,
            cell_size.0,
            cell_size.1,
            &mut *buf,
        );
        if buf.is_empty() {
            None
        } else {
            Some(buf.clone())
        }
    }

    fn to_config(&self) -> KeyEncoderConfig {
        KeyEncoderConfig {
            kitty_flags: self.kitty.flags,
            modify_other_keys: self.modify_other_keys,
            application_cursor: self.application_cursor,
            application_keypad: self.application_keypad,
            alt_sends_escape: self.alt_sends_escape,
            decbkm: self.decbkm,
        }
    }

    pub fn pack(&self) -> u64 {
        let mut packed: u64 = 0;
        packed |= self.kitty.flags.to_bits() as u64;
        let mok = match self.modify_other_keys {
            ModifyOtherKeys::Off => 0,
            ModifyOtherKeys::CursorKeys => 1,
            ModifyOtherKeys::FunctionKeys => 2,
            ModifyOtherKeys::OtherKeysNumeric => 3,
            ModifyOtherKeys::OtherKeysAll => 4,
        };
        packed |= mok << 8;
        packed |= (self.mouse_tracking_mode as u64) << 16;
        packed |= (self.mouse_encoding as u64) << 31;
        if self.application_cursor {
            packed |= 1 << 24;
        }
        if self.application_keypad {
            packed |= 1 << 25;
        }
        if self.alt_sends_escape {
            packed |= 1 << 26;
        }
        if self.decbkm {
            packed |= 1 << 27;
        }
        if self.sgr_pixels_mode {
            packed |= 1 << 28;
        }
        if self.focus_tracking_mode {
            packed |= 1 << 29;
        }
        if self.bracketed_paste_mode {
            packed |= 1 << 30;
        }
        packed
    }

    pub fn unpack(packed: u64) -> Self {
        let mut kitty = KittyKeyboard::default();
        kitty.flags = KittyFlags::from_bits((packed & 0xff) as u8);

        Self {
            kitty,
            modify_other_keys: match (packed >> 8) & 0xff {
                1 => ModifyOtherKeys::CursorKeys,
                2 => ModifyOtherKeys::FunctionKeys,
                3 => ModifyOtherKeys::OtherKeysNumeric,
                4 => ModifyOtherKeys::OtherKeysAll,
                _ => ModifyOtherKeys::Off,
            },
            mouse_tracking_mode: ((packed >> 16) & 0xff) as u8,
            mouse_encoding: ((packed >> 31) & 0xff) as u8,
            application_cursor: (packed & (1 << 24)) != 0,
            application_keypad: (packed & (1 << 25)) != 0,
            alt_sends_escape: (packed & (1 << 26)) != 0,
            decbkm: (packed & (1 << 27)) != 0,
            sgr_pixels_mode: (packed & (1 << 28)) != 0,
            focus_tracking_mode: (packed & (1 << 29)) != 0,
            bracketed_paste_mode: (packed & (1 << 30)) != 0,
            buf: std::cell::RefCell::new(String::with_capacity(64)),
        }
    }
}
