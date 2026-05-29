use navix_vte::{
    KeyAction, KeyEncoderConfig, KittyKeyboard, ModifyOtherKeys, MouseMode,
    encode_key as vte_encode_key, encode_mouse as vte_encode_mouse,
};
use winit::keyboard::{KeyCode, ModifiersState};

pub use navix_vte::{CursorShape, KITTY_KEY_MAP, KittyFlags};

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
        KeyCode::Escape => 1,
        KeyCode::Digit1 => 2,
        KeyCode::Digit2 => 3,
        KeyCode::Digit3 => 4,
        KeyCode::Digit4 => 5,
        KeyCode::Digit5 => 6,
        KeyCode::Digit6 => 7,
        KeyCode::Digit7 => 8,
        KeyCode::Digit8 => 9,
        KeyCode::Digit9 => 10,
        KeyCode::Digit0 => 11,
        KeyCode::Minus => 12,
        KeyCode::Equal => 13,
        KeyCode::Backspace => 14,
        KeyCode::Tab => 15,
        KeyCode::KeyQ => 16,
        KeyCode::KeyW => 17,
        KeyCode::KeyE => 18,
        KeyCode::KeyR => 19,
        KeyCode::KeyT => 20,
        KeyCode::KeyY => 21,
        KeyCode::KeyU => 22,
        KeyCode::KeyI => 23,
        KeyCode::KeyO => 24,
        KeyCode::KeyP => 25,
        KeyCode::BracketLeft => 26,
        KeyCode::BracketRight => 27,
        KeyCode::Enter | KeyCode::NumpadEnter => 28,
        KeyCode::ControlLeft | KeyCode::ControlRight => 29,
        KeyCode::KeyA => 30,
        KeyCode::KeyS => 31,
        KeyCode::KeyD => 32,
        KeyCode::KeyF => 33,
        KeyCode::KeyG => 34,
        KeyCode::KeyH => 35,
        KeyCode::KeyJ => 36,
        KeyCode::KeyK => 37,
        KeyCode::KeyL => 38,
        KeyCode::Semicolon => 39,
        KeyCode::Quote => 40,
        KeyCode::Backquote => 41,
        KeyCode::ShiftLeft | KeyCode::ShiftRight => 42,
        KeyCode::Backslash => 43,
        KeyCode::KeyZ => 44,
        KeyCode::KeyX => 45,
        KeyCode::KeyC => 46,
        KeyCode::KeyV => 47,
        KeyCode::KeyB => 48,
        KeyCode::KeyN => 49,
        KeyCode::KeyM => 50,
        KeyCode::Comma => 51,
        KeyCode::Period => 52,
        KeyCode::Slash => 53,
        KeyCode::NumpadMultiply => 55,
        KeyCode::AltLeft | KeyCode::AltRight => 56,
        KeyCode::Space => 57,
        KeyCode::CapsLock => 58,
        KeyCode::F1 => 59,
        KeyCode::F2 => 60,
        KeyCode::F3 => 61,
        KeyCode::F4 => 62,
        KeyCode::F5 => 63,
        KeyCode::F6 => 64,
        KeyCode::F7 => 65,
        KeyCode::F8 => 66,
        KeyCode::F9 => 67,
        KeyCode::F10 => 68,
        KeyCode::NumLock => 69,
        KeyCode::ScrollLock => 70,
        KeyCode::Numpad7 => 71,
        KeyCode::Numpad8 => 72,
        KeyCode::Numpad9 => 73,
        KeyCode::NumpadSubtract => 74,
        KeyCode::Numpad4 => 75,
        KeyCode::Numpad5 => 76,
        KeyCode::Numpad6 => 77,
        KeyCode::NumpadAdd => 78,
        KeyCode::Numpad1 => 79,
        KeyCode::Numpad2 => 80,
        KeyCode::Numpad3 => 81,
        KeyCode::Numpad0 => 82,
        KeyCode::NumpadDecimal => 83,
        KeyCode::F11 => 87,
        KeyCode::F12 => 88,
        KeyCode::NumpadEqual => 89,
        KeyCode::NumpadDivide => 95,
        KeyCode::ArrowUp => 294,
        KeyCode::ArrowDown => 295,
        KeyCode::ArrowRight => 296,
        KeyCode::ArrowLeft => 297,
        KeyCode::Home => 300,
        KeyCode::End => 301,
        KeyCode::Insert => 302,
        KeyCode::Delete => 303,
        KeyCode::PageUp => 304,
        KeyCode::PageDown => 305,
        KeyCode::MetaLeft | KeyCode::MetaRight => 311,
        _ => 0,
    }
}

#[derive(Clone, Debug)]
pub struct KeyboardEncoder {
    pub kitty: KittyKeyboard,
    pub modify_other_keys: ModifyOtherKeys,
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub cursor_key_mode: bool,
    pub alt_sends_escape: bool,
    pub decbkm: bool,
    pub mouse_tracking_mode: u8,
    pub sgr_pixels_mode: bool,
    pub focus_tracking_mode: bool,
    pub bracketed_paste_mode: bool,
}

impl Default for KeyboardEncoder {
    fn default() -> Self {
        Self {
            kitty: KittyKeyboard::default(),
            modify_other_keys: ModifyOtherKeys::Off,
            application_cursor: false,
            application_keypad: false,
            cursor_key_mode: false,
            alt_sends_escape: true,
            decbkm: false,
            mouse_tracking_mode: 0,
            sgr_pixels_mode: false,
            focus_tracking_mode: false,
            bracketed_paste_mode: false,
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
        let mut buf = String::with_capacity(64);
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
            &mut buf,
        );
        buf
    }

    pub fn encode_release(&self, key: KeyCode, mods: ModifiersState) -> Option<String> {
        if !self.kitty.flags.report_events {
            return None;
        }
        let mut buf = String::with_capacity(64);
        let config = self.to_config();
        let _ = vte_encode_key(
            winit_key_to_kitty(key),
            None,
            0,
            winit_mods_to_mask(mods),
            KeyAction::Release,
            &config,
            &mut buf,
        );
        Some(buf)
    }

    pub fn encode_mouse(
        &self,
        col: u16,
        row: u16,
        button: u8,
        press: bool,
        mods: u8,
        cell_width: u16,
        cell_height: u16,
    ) -> Option<String> {
        let mode = match self.mouse_tracking_mode {
            1 => MouseMode::X10,
            2 => MouseMode::Normal,
            3 => MouseMode::Sgr,
            4 => MouseMode::Urxvt,
            _ => return None,
        };
        let mut buf = String::with_capacity(64);
        let _ = vte_encode_mouse(
            col,
            row,
            button,
            press,
            mods,
            mode,
            self.sgr_pixels_mode,
            cell_width,
            cell_height,
            &mut buf,
        );
        if buf.is_empty() { None } else { Some(buf) }
    }

    fn to_config(&self) -> KeyEncoderConfig {
        KeyEncoderConfig {
            kitty_flags: self.kitty.flags,
            modify_other_keys: self.modify_other_keys,
            application_cursor: self.application_cursor || self.cursor_key_mode,
            application_keypad: self.application_keypad,
            alt_sends_escape: self.alt_sends_escape,
            decbkm: self.decbkm,
        }
    }
}
