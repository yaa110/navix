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
            write!(
                w,
                "\x1b[M{}{}{}",
                cb as char,
                (event.col.wrapping_add(33)) as u8 as char,
                (event.row.wrapping_add(33)) as u8 as char
            )
        },
        Mode::Normal | Mode::ButtonEvent | Mode::AnyEvent => {
            let cb = if event.press {
                32u8.wrapping_add(event.button)
                    .wrapping_add(event.modifiers)
            } else {
                35u8.wrapping_add(event.modifiers)
            };
            write!(
                w,
                "\x1b[M{}{}{}",
                cb as char,
                (event.col.wrapping_add(33)) as u8 as char,
                (event.row.wrapping_add(33)) as u8 as char
            )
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
            } else if !event.press && event.button == 0 {
                35u8.wrapping_add(event.modifiers)
            } else {
                return Ok(());
            };
            let col_enc = utf8_encode(event.col.wrapping_add(33) as u32);
            let row_enc = utf8_encode(event.row.wrapping_add(33) as u32);
            write!(w, "\x1b[M{}", cb as char)?;
            for &b in &col_enc {
                w.write_char(b as char)?;
            }
            for &b in &row_enc {
                w.write_char(b as char)?;
            }
            Ok(())
        },
    }
}

fn utf8_encode(v: u32) -> [u8; 2] {
    if v < 0x80 {
        [v as u8, 0]
    } else {
        [0xc0 | (v >> 6) as u8, 0x80 | (v & 0x3f) as u8]
    }
}

fn encode_sgr_action(button: u8, press: bool) -> u32 {
    if press {
        match button {
            0 => 0,
            1 => 1,
            2 => 2,
            4 => 64,
            5 => 65,
            _ => button as u32,
        }
    } else {
        match button {
            4 => 64,
            5 => 65,
            _ => 0,
        }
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
