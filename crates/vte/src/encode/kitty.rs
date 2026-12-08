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
    // If key release is not requested, suppress release events completely.
    if matches!(action, KeyAction::Release) && !config.kitty_flags.report_events {
        return Ok(());
    }

    let shift = modifiers & 1 != 0;
    let ctrl = modifiers & 4 != 0;
    let alt = modifiers & 2 != 0;
    let meta = modifiers & 8 != 0;
    let mods = modifiers.wrapping_add(1);
    let event = match action {
        KeyAction::Press => 1u32,
        KeyAction::Repeat => 2u32,
        KeyAction::Release => 3u32,
    };

    // Determine if this is a "special" key (function key, arrow, etc.) for
    // which the kitty key map number is the canonical codepoint, OR a printable
    // key for which we should use the OS-supplied text character.
    //
    // Kitty key map numbers are >= 57344 (the PUA range). Anything below is a
    // direct printable Unicode codepoint. For printable keys, the *visible
    // character* (after layout/shift/IME) is in `text`, not in `key_num` which
    // only carries the unshifted physical-layer codepoint.
    let is_special = key_num >= 57344
        || key_num == 9
        || key_num == 13
        || key_num == 27
        || key_num == 127
        || key_num == 8;

    // For printable keys with no ctrl/alt/meta, the OS character in `text`
    // is the authoritative codepoint (handles Shift, IME, dead keys, layouts).
    // - Shift+A → text="A" → codepoint 65 (not 97 from key_num)
    // - Persian KeyA → text="ش" → codepoint 1588 (not 97)
    let effective_cp = if !is_special && let Some(t) = text {
        t.chars().next().map(|c| c as u32).unwrap_or(key_num)
    } else if codepoint > 0 {
        codepoint
    } else {
        key_num
    };

    if key_num == 0 {
        if let Some(t) = text
            && !ctrl
            && !alt
            && !meta
        {
            return w.write_str(t);
        }
        if effective_cp == 0 {
            return Ok(());
        }
        return if config.kitty_flags.report_events {
            write!(w, "\x1b[{};{}:{}u", effective_cp, mods, event)
        } else if mods == 1 {
            write!(w, "\x1b[{}u", effective_cp)
        } else {
            write!(w, "\x1b[{};{}u", effective_cp, mods)
        };
    }

    // For printable keys without modifiers (other than shift which is already
    // reflected in `text`), we can write the raw character directly. This is
    // what most apps actually want and what avoids the "Shift+A prints 'a'"
    // and "Persian keys print latin" bugs.
    //
    // The disambiguate flag is meant to disambiguate between e.g. Ctrl-Tab and
    // Tab, not to force CSI-u for plain printable input. Many shells only
    // disambiguate non-printables.
    if !is_special
        && !ctrl
        && !alt
        && !meta
        && !config.kitty_flags.report_all
        && !matches!(action, KeyAction::Release)
        && !(config.kitty_flags.report_events && matches!(action, KeyAction::Repeat))
        && let Some(t) = text
        && !t.is_empty()
        && !t.starts_with('\x1b')
    {
        return w.write_str(t);
    }

    // Shift alone for a printable letter is reflected in the text already
    // (e.g. text="A"). Don't repeat it as a modifier in the kitty sequence,
    // and use the shifted character as the codepoint.
    let mods_for_seq = if !is_special && shift && !ctrl && !alt && !meta {
        1u8 // 1 = no modifiers (kitty mods are +1)
    } else {
        mods
    };

    // Kitty keyboard protocol: `CSI key-code[:alternates];modifiers:event;
    // text-as-codepoints u`. We don't emit alternate key codes; text is only
    // included when the app explicitly requested associated text.
    let associated = config.kitty_flags.report_associated && text.is_some_and(|t| !t.is_empty());

    match (config.kitty_flags.report_events, associated) {
        (true, true) => {
            write!(w, "\x1b[{};{}:{};", effective_cp, mods_for_seq, event)?;
            write_text_codepoints(w, text.unwrap_or_default())?;
            write!(w, "u")
        },
        (true, false) => write!(w, "\x1b[{};{}:{}u", effective_cp, mods_for_seq, event),
        (false, true) => {
            write!(w, "\x1b[{};{};", effective_cp, mods_for_seq)?;
            write_text_codepoints(w, text.unwrap_or_default())?;
            write!(w, "u")
        },
        (false, false) if mods_for_seq == 1 => write!(w, "\x1b[{}u", effective_cp),
        (false, false) => write!(w, "\x1b[{};{}u", effective_cp, mods_for_seq),
    }
}

fn write_text_codepoints<W: Write>(w: &mut W, text: &str) -> core::fmt::Result {
    let mut first = true;
    for c in text.chars() {
        if !first {
            w.write_char(':')?;
        }
        first = false;
        write!(w, "{}", c as u32)?;
    }
    Ok(())
}
