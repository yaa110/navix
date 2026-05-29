use core::fmt::Write;

use crate::{
    kitty,
    types::{KeyAction, KeyEncoderConfig, ModifierMask, ModifyOtherKeys},
};

pub fn encode(
    kitty_key_number: u32,
    text: Option<&str>,
    codepoint: u32,
    modifiers: ModifierMask,
    action: KeyAction,
    config: &KeyEncoderConfig,
    w: &mut dyn Write,
) -> core::fmt::Result {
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

    let base = encode_canonical(kitty_key_number, config);

    if base.is_empty() && ctrl {
        if let Some(t) = text.and_then(|s| s.chars().next()) {
            if t.is_ascii_alphabetic() {
                return w.write_char((t.to_ascii_lowercase() as u8 - b'a' + 1) as char);
            }
            if t.is_ascii() {
                let c = t as u8;
                if (0x40..=0x5f).contains(&c) {
                    return w.write_char((c - 0x40) as char);
                }
            }
        }
    }

    let is_cursor = matches!(kitty_key_number, 294 | 295 | 296 | 297);
    let is_func = (59..=68).contains(&kitty_key_number) || (87..=88).contains(&kitty_key_number);
    let use_modify = match config.modify_other_keys {
        ModifyOtherKeys::CursorKeys if is_cursor => true,
        ModifyOtherKeys::FunctionKeys if is_cursor | is_func => true,
        ModifyOtherKeys::OtherKeysNumeric | ModifyOtherKeys::OtherKeysAll => true,
        _ => false,
    };

    if meta {
        w.write_char('\x1b')?;
    }

    if use_modify {
        let mod_val =
            1u32 + if ctrl { 2 } else { 0 } + if alt { 3 } else { 0 } + if meta { 4 } else { 0 };
        if kitty_key_number >= 59 && kitty_key_number <= 88 {
            write!(w, "\x1b[{}{}u", kitty_key_number, mod_val)
        } else if is_cursor {
            let final_byte = match kitty_key_number {
                294 => 'A',
                295 => 'B',
                296 => 'C',
                297 => 'D',
                _ => 'A',
            };
            write!(w, "\x1b[1;{}{}", mod_val, final_byte)
        } else if let Some(t) = text {
            write!(
                w,
                "\x1b[{};{}u",
                t.chars().next().map(|c| c as u32).unwrap_or(0),
                mod_val
            )
        } else {
            Ok(())
        }
    } else {
        if alt && config.alt_sends_escape && !base.is_empty() {
            w.write_char('\x1b')?;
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
        294 => "\x1b[A",
        295 => "\x1b[B",
        296 => "\x1b[C",
        297 => "\x1b[D",
        300 => {
            if cursor_app {
                "\x1bOH"
            } else {
                "\x1b[H"
            }
        },
        301 => {
            if cursor_app {
                "\x1bOF"
            } else {
                "\x1b[F"
            }
        },
        302 => "\x1b[2~",
        303 => "\x1b[3~",
        304 => "\x1b[5~",
        305 => "\x1b[6~",
        59 => "\x1bOP",
        60 => "\x1bOQ",
        61 => "\x1bOR",
        62 => "\x1bOS",
        63 => "\x1b[15~",
        64 => "\x1b[17~",
        65 => "\x1b[18~",
        66 => "\x1b[19~",
        67 => "\x1b[20~",
        68 => "\x1b[21~",
        87 => "\x1b[23~",
        88 => "\x1b[24~",
        82 if kp_app => "\x1bOp",
        82 => "0",
        79 => {
            if kp_app {
                "\x1bOq"
            } else {
                "1"
            }
        },
        80 => {
            if kp_app {
                "\x1bOr"
            } else {
                "2"
            }
        },
        81 => {
            if kp_app {
                "\x1bOs"
            } else {
                "3"
            }
        },
        75 => {
            if kp_app {
                "\x1bOt"
            } else {
                "4"
            }
        },
        76 => {
            if kp_app {
                "\x1bOu"
            } else {
                "5"
            }
        },
        77 => {
            if kp_app {
                "\x1bOv"
            } else {
                "6"
            }
        },
        71 => {
            if kp_app {
                "\x1bOw"
            } else {
                "7"
            }
        },
        72 => {
            if kp_app {
                "\x1bOx"
            } else {
                "8"
            }
        },
        73 => {
            if kp_app {
                "\x1bOy"
            } else {
                "9"
            }
        },
        83 => {
            if kp_app {
                "\x1bOn"
            } else {
                "."
            }
        },
        78 => "\x1bOl",
        74 => "\x1bOm",
        55 => "\x1bOj",
        95 => "\x1bOo",
        89 => "\x1bOX",
        15 => "\t",
        14 => {
            if config.decbkm {
                "\x7f"
            } else {
                "\x08"
            }
        },
        28 => "\r",
        1 => "\x1b",
        _ => "",
    }
}

fn encode_kitty(
    key_num: u32,
    text: Option<&str>,
    codepoint: u32,
    modifiers: ModifierMask,
    action: KeyAction,
    config: &KeyEncoderConfig,
    w: &mut dyn Write,
) -> core::fmt::Result {
    kitty::encode(key_num, text, codepoint, modifiers, action, config, w)
}
