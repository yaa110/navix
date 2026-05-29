use std::cell::RefCell;

pub use navix_vte::{CursorShape, KITTY_KEY_MAP, KittyFlags};
use navix_vte::{
    KeyAction, KeyEncoderConfig, KittyKeyboard, ModifyOtherKeys, MouseMode,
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
        KeyCode::Escape => 57344,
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
        KeyCode::Backspace => 57347,
        KeyCode::Tab => 57346,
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
        KeyCode::Enter | KeyCode::NumpadEnter => 57345,
        KeyCode::ControlLeft | KeyCode::ControlRight => 57418,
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
        KeyCode::ShiftLeft | KeyCode::ShiftRight => 57416,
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
        KeyCode::AltLeft | KeyCode::AltRight => 57420,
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
        KeyCode::MetaLeft | KeyCode::MetaRight => 57422,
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
        let mut buf = self.buf.borrow_mut();
        buf.clear();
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
}
