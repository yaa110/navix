use core::fmt::Write;

use crate::types::{KeyAction, KeyEncoderConfig, ModifierMask};

pub fn encode<W: Write>(
    key_num: u32,
    text: Option<&str>,
    codepoint: u32,
    modifiers: ModifierMask,
    action: KeyAction,
    config: &KeyEncoderConfig,
    w: &mut W,
) -> core::fmt::Result {
    let mods = modifiers.wrapping_add(1);
    let event = match action {
        KeyAction::Press | KeyAction::Repeat => 1u32,
        KeyAction::Release => 3u32,
    };

    if key_num == 0 {
        if let Some(t) = text {
            let ctrl = modifiers & 4 != 0;
            let alt = modifiers & 2 != 0;
            let meta = modifiers & 8 != 0;
            if !ctrl && !alt && !meta {
                return w.write_str(t);
            }
        }
        let cp = if codepoint > 0 {
            codepoint
        } else {
            text.and_then(|s| s.chars().next())
                .map(|c| c as u32)
                .unwrap_or(0)
        };
        if cp == 0 {
            return Ok(());
        }
        if config.kitty_flags.report_events {
            write!(w, "\x1b[{};{}:{}u", cp, event, mods)
        } else {
            write!(w, "\x1b[{}:{}u", cp, mods)
        }
    } else if config.kitty_flags.report_associated
        && let Some(t) = text
    {
        let cp = t.chars().next().map(|c| c as u32).unwrap_or(0);
        if config.kitty_flags.report_events {
            write!(w, "\x1b[{};{};{}:{}u", key_num, cp, event, mods)
        } else {
            write!(w, "\x1b[{};{}:{}u", key_num, cp, mods)
        }
    } else if config.kitty_flags.report_events {
        write!(w, "\x1b[{};{}:{}u", key_num, event, mods)
    } else {
        write!(w, "\x1b[{}:{}u", key_num, mods)
    }
}
