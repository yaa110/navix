use core::fmt::Write;

use crate::{
    kitty,
    types::{KeyAction, KeyEncoderConfig, ModifierMask, ModifyOtherKeys},
};

pub fn encode<W: Write>(
    kitty_key_number: u32,
    text: Option<&str>,
    codepoint: u32,
    modifiers: ModifierMask,
    action: KeyAction,
    config: &KeyEncoderConfig,
    w: &mut W,
) -> core::fmt::Result {
    let shift = modifiers & 1 != 0;
    let ctrl = modifiers & 4 != 0;
    let alt = modifiers & 2 != 0;
    let meta = modifiers & 8 != 0;

    if config.kitty_flags.report_all || config.kitty_flags.is_set() {
        return encode_kitty(
            kitty_key_number,
            text,
            codepoint,
            modifiers,
            action,
            config,
            w,
        );
    }

    // Legacy terminal protocols do not report key release events or standalone modifiers.
    if matches!(action, KeyAction::Release) || (57441..=57454).contains(&kitty_key_number) {
        return Ok(());
    }

    // Shift+Tab -> CSI Z (Backtab / CBT).
    if matches!(kitty_key_number, 9 | 57346) && shift && !ctrl && !alt && !meta {
        return w.write_str("\x1b[Z");
    }

    // Ctrl+Backspace -> send BS (\x08) when default is DEL (\x7f), or DEL when DECBKM is set.
    if matches!(kitty_key_number, 127 | 8 | 57347) && ctrl && !meta {
        if alt && config.alt_sends_escape {
            w.write_char('\x1b')?;
        }
        return w.write_str(if config.decbkm { "\x7f" } else { "\x08" });
    }

    let base = encode_canonical(kitty_key_number, config);

    if base.is_empty() && ctrl {
        // Ctrl+Space / Ctrl+@ -> NUL, Ctrl+[ / \ / ] / ^ / _ / / -> C0 controls.
        let special_ctrl = match kitty_key_number {
            32 | 50 => Some('\x00'), // Ctrl+Space, Ctrl+2 (@)
            91 => Some('\x1b'),      // Ctrl+[
            92 => Some('\x1c'),      // Ctrl+\
            93 => Some('\x1d'),      // Ctrl+]
            54 => Some('\x1e'),      // Ctrl+6 (^)
            45 | 47 => Some('\x1f'), // Ctrl+- (_), Ctrl+/
            _ => None,
        };
        if let Some(ch) = special_ctrl {
            if alt && config.alt_sends_escape {
                w.write_char('\x1b')?;
            }
            return w.write_char(ch);
        }

        // Ctrl+letter -> control character, even when the OS supplies a
        // control character (or no text) instead of the letter.
        let letter = if let Some(t) = text.and_then(|s| s.chars().next()) {
            if t.is_ascii_alphabetic() {
                Some(t.to_ascii_lowercase())
            } else if (0x01..=0x1f).contains(&(t as u32)) {
                if alt && config.alt_sends_escape {
                    w.write_char('\x1b')?;
                }
                return w.write_char(t);
            } else {
                None
            }
        } else {
            // Fall back to the physical key's codepoint when it is a letter.
            if (97..=122).contains(&kitty_key_number) {
                Some(kitty_key_number as u8 as char)
            } else {
                None
            }
        };
        if let Some(t) = letter {
            if alt && config.alt_sends_escape {
                w.write_char('\x1b')?;
            }
            return w.write_char((t as u8 - b'a' + 1) as char);
        }
        if let Some(t) = text.and_then(|s| s.chars().next())
            && t.is_ascii()
        {
            let c = t as u8;
            if (0x40..=0x5f).contains(&c) {
                if alt && config.alt_sends_escape {
                    w.write_char('\x1b')?;
                }
                return w.write_char((c - 0x40) as char);
            }
        }
    }

    let is_cursor = matches!(kitty_key_number, 57350..=57353);
    let is_func = matches!(kitty_key_number, 57361..=57372);
    let use_modify = match config.modify_other_keys {
        ModifyOtherKeys::CursorKeys if is_cursor => true,
        ModifyOtherKeys::FunctionKeys if is_cursor | is_func => true,
        ModifyOtherKeys::OtherKeysNumeric | ModifyOtherKeys::OtherKeysAll => true,
        _ => false,
    };

    // Navigation & function keys with modifiers use standard xterm CSI modifier sequences.
    if shift || ctrl || alt || meta {
        let mod_val = 1
            + if shift { 1 } else { 0 }
            + if alt { 2 } else { 0 }
            + if ctrl { 4 } else { 0 }
            + if meta { 8 } else { 0 };
        let letter = match kitty_key_number {
            57352 => Some('A'),
            57353 => Some('B'),
            57351 => Some('C'),
            57350 => Some('D'),
            57356 => Some('H'),
            57357 => Some('F'),
            57361 => Some('P'),
            57362 => Some('Q'),
            57363 => Some('R'),
            57364 => Some('S'),
            _ => None,
        };
        if let Some(final_byte) = letter {
            return write!(w, "\x1b[1;{}{}", mod_val, final_byte);
        }
        let tilde_num = match kitty_key_number {
            57348 => Some(2u16),
            57349 => Some(3),
            57354 => Some(5),
            57355 => Some(6),
            57365 => Some(15),
            57366 => Some(17),
            57367 => Some(18),
            57368 => Some(19),
            57369 => Some(20),
            57370 => Some(21),
            57371 => Some(23),
            57372 => Some(24),
            _ => None,
        };
        if let Some(num) = tilde_num {
            return write!(w, "\x1b[{};{}~", num, mod_val);
        }
    }

    if meta {
        w.write_char('\x1b')?;
    }

    if use_modify && (shift || ctrl || alt || meta) {
        let mod_val = 1u32
            + if shift { 1 } else { 0 }
            + if alt { 2 } else { 0 }
            + if ctrl { 4 } else { 0 }
            + if meta { 8 } else { 0 };
        if is_func {
            write!(w, "\x1b[{};{}u", kitty_key_number, mod_val)
        } else if is_cursor {
            let final_byte = match kitty_key_number {
                57352 => 'A',
                57353 => 'B',
                57351 => 'C',
                57350 => 'D',
                _ => 'A',
            };
            write!(w, "\x1b[1;{}{}", mod_val, final_byte)
        } else if let Some(t) = text
            && let Some(ch) = t.chars().next()
        {
            write!(w, "\x1b[27;{};{}~", mod_val, ch as u32)
        } else {
            Ok(())
        }
    } else {
        // Alt+printable ASCII when `alt_sends_escape` is enabled: use the physical
        // ASCII key (e.g. Option+f -> "\x1bf", Option+b -> "\x1bb", Option+d -> "\x1bd")
        // rather than OS-composed deadkey/symbol text (macOS sends "ƒ", "∫", "∂").
        if alt
            && config.alt_sends_escape
            && !ctrl
            && !meta
            && base.is_empty()
            && (32..=126).contains(&kitty_key_number)
        {
            let ch = shift_ascii(kitty_key_number as u8 as char, shift);
            w.write_char('\x1b')?;
            return w.write_char(ch);
        }

        if alt
            && config.alt_sends_escape
            && (!base.is_empty() || text.is_some_and(|t| !t.is_empty()))
        {
            w.write_char('\x1b')?;
        }

        // For printable keys with no ctrl/alt modifiers, prefer the OS-supplied
        // `text` over the physical-key base encoding. This is critical for IME
        // input (Persian, Arabic, CJK, etc.): the physical key maps to a Latin
        // KeyCode, but the OS input method provides the correct Unicode characters
        // in `text`. We only fall back to `base` when `text` is absent or empty.
        //
        // We skip this for alt+key and ctrl+key because those combinations are
        // intentional terminal escapes (e.g. alt-f for word-forward), not IME.
        // We also skip for multi-char text that starts with ESC — those are
        // already-encoded escape sequences from the OS (e.g. function keys).
        if base.is_empty()
            && !ctrl
            && !alt
            && !meta
            && let Some(t) = text
            && !t.is_empty()
            && !t.starts_with('\x1b')
        {
            // OS-supplied text wins for printable keys (IME, dead-key
            // composition, etc.). Named/special keys have a canonical `base`
            // encoding (arrows, Backspace/DECBKM, Enter, ...) which must take
            // precedence: some platforms also report a `text` value for them.
            return w.write_str(t);
        }

        if !base.is_empty() {
            w.write_str(base)
        } else if let Some(t) = text {
            w.write_str(t)
        } else {
            Ok(())
        }
    }
}

fn encode_canonical(kitty_num: u32, config: &KeyEncoderConfig) -> &'static str {
    let cursor_app = config.application_cursor;
    let kp_app = config.application_keypad;

    match kitty_num {
        57352 => {
            if cursor_app {
                "\x1bOA"
            } else {
                "\x1b[A"
            }
        },
        57353 => {
            if cursor_app {
                "\x1bOB"
            } else {
                "\x1b[B"
            }
        },
        57351 => {
            if cursor_app {
                "\x1bOC"
            } else {
                "\x1b[C"
            }
        },
        57350 => {
            if cursor_app {
                "\x1bOD"
            } else {
                "\x1b[D"
            }
        },
        57356 => {
            if cursor_app {
                "\x1bOH"
            } else {
                "\x1b[H"
            }
        },
        57357 => {
            if cursor_app {
                "\x1bOF"
            } else {
                "\x1b[F"
            }
        },
        57348 => "\x1b[2~",
        57349 => "\x1b[3~",
        57354 => "\x1b[5~",
        57355 => "\x1b[6~",
        57361 => "\x1bOP",
        57362 => "\x1bOQ",
        57363 => "\x1bOR",
        57364 => "\x1bOS",
        57365 => "\x1b[15~",
        57366 => "\x1b[17~",
        57367 => "\x1b[18~",
        57368 => "\x1b[19~",
        57369 => "\x1b[20~",
        57370 => "\x1b[21~",
        57371 => "\x1b[23~",
        57372 => "\x1b[24~",
        57399 if kp_app => "\x1bOp",
        57399 => "0",
        57400 => {
            if kp_app {
                "\x1bOq"
            } else {
                "1"
            }
        },
        57401 => {
            if kp_app {
                "\x1bOr"
            } else {
                "2"
            }
        },
        57402 => {
            if kp_app {
                "\x1bOs"
            } else {
                "3"
            }
        },
        57403 => {
            if kp_app {
                "\x1bOt"
            } else {
                "4"
            }
        },
        57404 => {
            if kp_app {
                "\x1bOu"
            } else {
                "5"
            }
        },
        57405 => {
            if kp_app {
                "\x1bOv"
            } else {
                "6"
            }
        },
        57406 => {
            if kp_app {
                "\x1bOw"
            } else {
                "7"
            }
        },
        57407 => {
            if kp_app {
                "\x1bOx"
            } else {
                "8"
            }
        },
        57408 => {
            if kp_app {
                "\x1bOy"
            } else {
                "9"
            }
        },
        57409 => {
            if kp_app {
                "\x1bOn"
            } else {
                "."
            }
        },
        57413 => "\x1bOl",
        57412 => "\x1bOm",
        57411 => "\x1bOj",
        57410 => "\x1bOo",
        57415 => "\x1bOX",
        9 | 57346 => "\t",
        127 | 8 | 57347 => {
            // DECBKM (CSI ? 67 h) switches Backspace from DEL (\x7f) to BS (\x08).
            if config.decbkm { "\x08" } else { "\x7f" }
        },
        13 | 57345 => "\r",
        27 | 57344 => "\x1b",
        _ => "",
    }
}

fn shift_ascii(ch: char, shift: bool) -> char {
    if !shift {
        return ch;
    }
    match ch {
        'a'..='z' => ch.to_ascii_uppercase(),
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        '`' => '~',
        _ => ch,
    }
}

fn encode_kitty<W: Write>(
    key_num: u32,
    text: Option<&str>,
    codepoint: u32,
    modifiers: ModifierMask,
    action: KeyAction,
    config: &KeyEncoderConfig,
    w: &mut W,
) -> core::fmt::Result {
    kitty::encode(key_num, text, codepoint, modifiers, action, config, w)
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests {
    use std::string::String;

    use super::*;

    fn encode_key(
        key: u32,
        text: Option<&str>,
        mods: ModifierMask,
        config: &KeyEncoderConfig,
    ) -> String {
        let mut out = String::new();
        encode(key, text, 0, mods, KeyAction::Press, config, &mut out).unwrap();
        out
    }

    #[test]
    fn plain_arrows_use_csi() {
        let config = KeyEncoderConfig::default();
        assert_eq!(encode_key(57350, None, 0, &config), "\x1b[D");
        assert_eq!(encode_key(57351, None, 0, &config), "\x1b[C");
        assert_eq!(encode_key(57352, None, 0, &config), "\x1b[A");
        assert_eq!(encode_key(57353, None, 0, &config), "\x1b[B");
    }

    #[test]
    fn arrows_in_application_cursor_mode_use_ss3() {
        let config = KeyEncoderConfig {
            application_cursor: true,
            ..KeyEncoderConfig::default()
        };
        assert_eq!(encode_key(57350, None, 0, &config), "\x1bOD");
        assert_eq!(encode_key(57351, None, 0, &config), "\x1bOC");
    }

    #[test]
    fn modified_arrows_use_csi_modifier() {
        let config = KeyEncoderConfig::default();
        // Ctrl = bit 2 (value 4) => modifier parameter 1 + 4 = 5.
        assert_eq!(encode_key(57350, None, 4, &config), "\x1b[1;5D");
        // Alt = bit 1 (value 2) => 3.
        assert_eq!(encode_key(57351, None, 2, &config), "\x1b[1;3C");
    }

    #[test]
    fn canonical_special_keys_win_over_os_text() {
        // Default (decbkm == false): Backspace sends DEL (\x7f) even if OS reports \x08.
        let default_cfg = KeyEncoderConfig::default();
        assert_eq!(encode_key(127, Some("\x08"), 0, &default_cfg), "\x7f");
        // DECBKM enabled (CSI ? 67 h): Backspace sends BS (\x08).
        let decbkm_cfg = KeyEncoderConfig {
            decbkm: true,
            ..KeyEncoderConfig::default()
        };
        assert_eq!(encode_key(127, Some("\x7f"), 0, &decbkm_cfg), "\x08");
        // Ctrl+Backspace sends BS (\x08) by default; Alt+Backspace sends ESC+DEL.
        assert_eq!(encode_key(127, None, 4, &default_cfg), "\x08");
        assert_eq!(encode_key(127, None, 2, &default_cfg), "\x1b\x7f");
        // Enter keeps its canonical CR.
        assert_eq!(encode_key(13, Some("\r"), 0, &default_cfg), "\r");
    }

    #[test]
    fn shift_tab_and_ctrl_special_keys() {
        let config = KeyEncoderConfig::default();
        assert_eq!(encode_key(9, Some("\t"), 1, &config), "\x1b[Z");
        assert_eq!(encode_key(32, Some(" "), 4, &config), "\x00");
        assert_eq!(encode_key(47, Some("/"), 4, &config), "\x1f");
        assert_eq!(encode_key(91, None, 4, &config), "\x1b");
        assert_eq!(encode_key(92, None, 4, &config), "\x1c");
        assert_eq!(encode_key(93, None, 4, &config), "\x1d");
    }

    #[test]
    fn alt_printable_ignores_macos_deadkey_symbol_text() {
        let config = KeyEncoderConfig {
            alt_sends_escape: true,
            ..KeyEncoderConfig::default()
        };
        // macOS Option+f produces "ƒ", Option+b produces "∫", Option+d produces "∂".
        assert_eq!(encode_key(102, Some("ƒ"), 2, &config), "\x1bf");
        assert_eq!(encode_key(98, Some("∫"), 2, &config), "\x1bb");
        assert_eq!(encode_key(100, Some("∂"), 2, &config), "\x1bd");
        // Alt+Shift+b -> ESC B
        assert_eq!(encode_key(98, Some("ı"), 3, &config), "\x1bB");
    }

    #[test]
    fn printable_keys_still_use_os_text_for_ime() {
        let config = KeyEncoderConfig::default();
        assert_eq!(encode_key(97, Some("ش"), 0, &config), "ش");
        assert_eq!(encode_key(97, Some("A"), 0, &config), "A");
    }

    #[test]
    fn kitty_protocol_encodes_arrows_correctly() {
        let config = KeyEncoderConfig {
            kitty_flags: crate::types::KittyFlags {
                disambiguate: true,
                ..Default::default()
            },
            ..KeyEncoderConfig::default()
        };
        assert_eq!(encode_key(57350, None, 0, &config), "\x1b[D");
        assert_eq!(encode_key(57350, None, 4, &config), "\x1b[1;5D");
        // Standalone modifier key must not emit anything in disambiguate mode.
        assert_eq!(encode_key(57441, None, 1, &config), "");
    }

    #[test]
    fn kitty_disambiguate_keeps_legacy_enter_tab_backspace() {
        let config = KeyEncoderConfig {
            kitty_flags: crate::types::KittyFlags {
                disambiguate: true,
                ..Default::default()
            },
            ..KeyEncoderConfig::default()
        };
        // Unmodified Enter, Tab, and Backspace must remain legacy in disambiguate-only mode.
        assert_eq!(encode_key(13, Some("\r"), 0, &config), "\r");
        assert_eq!(encode_key(9, Some("\t"), 0, &config), "\t");
        assert_eq!(encode_key(127, None, 0, &config), "\x7f");
        // Escape is still disambiguated as CSI 27 u.
        assert_eq!(encode_key(27, None, 0, &config), "\x1b[27u");
        // Modified Backspace / Enter / Tab still use CSI u.
        assert_eq!(encode_key(127, None, 2, &config), "\x1b[127;3u");
        assert_eq!(encode_key(13, Some("\r"), 1, &config), "\x1b[13;2u");
        // Under report_all, unmodified Backspace / Enter / Tab use CSI u.
        let report_all_cfg = KeyEncoderConfig {
            kitty_flags: crate::types::KittyFlags {
                disambiguate: true,
                report_all: true,
                ..Default::default()
            },
            ..KeyEncoderConfig::default()
        };
        assert_eq!(encode_key(127, None, 0, &report_all_cfg), "\x1b[127u");
        assert_eq!(encode_key(13, Some("\r"), 0, &report_all_cfg), "\x1b[13u");
        assert_eq!(encode_key(9, Some("\t"), 0, &report_all_cfg), "\x1b[9u");
    }

    #[test]
    fn alt_printable_sends_escape_prefix() {
        let config = KeyEncoderConfig {
            alt_sends_escape: true,
            ..KeyEncoderConfig::default()
        };
        assert_eq!(encode_key(102, Some("f"), 2, &config), "\x1bf");
    }

    #[test]
    fn shift_and_ctrl_shift_arrows_encode_modifiers() {
        let config = KeyEncoderConfig::default();
        // Shift = 1 => 1 + 1 = 2
        assert_eq!(encode_key(57352, None, 1, &config), "\x1b[1;2A");
        // Ctrl (4) + Shift (1) => 1 + 5 = 6
        assert_eq!(encode_key(57352, None, 5, &config), "\x1b[1;6A");
    }

    #[test]
    fn legacy_mode_ignores_key_release() {
        let config = KeyEncoderConfig::default();
        let mut out = String::new();
        encode(97, Some("a"), 0, 0, KeyAction::Release, &config, &mut out).unwrap();
        assert!(out.is_empty());
    }
}
