use core::fmt::Write;

/// Mouse tracking protocol in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    X10,
    Normal,
    ButtonEvent,
    AnyEvent,
    Sgr,
    Urxvt,
    Utf8,
}

/// Represents a mouse event.
#[derive(Clone, Copy, Debug)]
pub struct MouseEvent {
    pub col: u16,
    pub row: u16,
    pub button: u8,
    pub press: bool,
    pub modifiers: u8,
}

/// Encodes a mouse event into a terminal escape sequence.
///
/// Writes the encoded bytes to `w`.
pub fn encode<W: Write>(
    event: MouseEvent,
    mode: Mode,
    sgr_pixels: bool,
    cell_width: u16,
    cell_height: u16,
    w: &mut W,
) -> core::fmt::Result {
    match mode {
        Mode::Off => Ok(()),
        Mode::X10 => {
            if !event.press {
                return Ok(());
            }
            let cb = 32u8
                .wrapping_add(event.button)
                .wrapping_add(event.modifiers);
            // Legacy X10 encoding is 7-bit ASCII safe up to col/row 94 (33 + 94 = 127).
            let cx = (event.col.min(94) as u8 + 33) as char;
            let cy = (event.row.min(94) as u8 + 33) as char;
            write!(w, "\x1b[M{}{}{}", cb as char, cx, cy)
        },
        Mode::Normal | Mode::ButtonEvent | Mode::AnyEvent => {
            let cb = if event.press {
                32u8.wrapping_add(event.button)
                    .wrapping_add(event.modifiers)
            } else {
                35u8.wrapping_add(event.modifiers)
            };
            let cx = (event.col.min(94) as u8 + 33) as char;
            let cy = (event.row.min(94) as u8 + 33) as char;
            write!(w, "\x1b[M{}{}{}", cb as char, cx, cy)
        },
        Mode::Sgr => {
            let action = encode_sgr_action(event.button, event.press);
            let mods = event.modifiers as u32;
            write_sgr_event(
                action,
                event,
                mods,
                sgr_pixels,
                cell_width,
                cell_height,
                w,
                event.press,
            )
        },
        Mode::Urxvt => {
            let cb = if event.press {
                32u32
                    .wrapping_add(event.button as u32)
                    .wrapping_add(event.modifiers as u32)
            } else {
                35u32.wrapping_add(event.modifiers as u32)
            };
            write!(w, "\x1b[{};{};{}M", cb, event.col + 1, event.row + 1)
        },
        Mode::Utf8 => {
            let cb = if event.press {
                32u8.wrapping_add(event.button)
                    .wrapping_add(event.modifiers)
            } else {
                35u8.wrapping_add(event.modifiers)
            };
            // UTF-8 mouse encoding (1005) encodes (coord + 33) as a single UTF-8
            // scalar (up to U+07FF, i.e. coord <= 2014). Writing `char` directly
            // to `fmt::Write` produces valid 1- or 2-byte UTF-8 with no NULs.
            let col_ch = char::from_u32((event.col.min(2014) as u32) + 33).unwrap_or('!');
            let row_ch = char::from_u32((event.row.min(2014) as u32) + 33).unwrap_or('!');
            write!(w, "\x1b[M{}{}{}", cb as char, col_ch, row_ch)
        },
    }
}

fn encode_sgr_action(button: u8, _press: bool) -> u32 {
    match button {
        0 => 0,
        1 => 1,
        2 => 2,
        4 => 64,
        5 => 65,
        _ => button as u32,
    }
}

#[allow(clippy::too_many_arguments)]
fn write_sgr_event<W: Write>(
    action: u32,
    event: MouseEvent,
    mods: u32,
    sgr_pixels: bool,
    cell_width: u16,
    cell_height: u16,
    w: &mut W,
    press: bool,
) -> core::fmt::Result {
    // SGR (1006) mouse encoding uses uppercase 'M' for press, lowercase 'm' for release.
    // Without this distinction, applications like htop treat every release as another
    // press and never see the click as completed.
    let terminator = if press { 'M' } else { 'm' };
    // Encode modifier bits into the action value (bit 4 = shift, bit 8 = meta, bit 16 = ctrl).
    let action_with_mods = action | mods;
    if sgr_pixels {
        let px_col = (event.col as u32).saturating_mul(cell_width as u32);
        let px_row = (event.row as u32).saturating_mul(cell_height as u32);
        write!(
            w,
            "\x1b[<{};{};{}{}",
            action_with_mods, px_col, px_row, terminator
        )
    } else {
        write!(
            w,
            "\x1b[<{};{};{}{}",
            action_with_mods,
            event.col + 1,
            event.row + 1,
            terminator
        )
    }
}
