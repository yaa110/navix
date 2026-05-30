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

/// Encodes a mouse event into a terminal escape sequence.
///
/// Writes the encoded bytes to `w`.
///
/// `button`: 0=left, 1=middle, 2=right, 3=release, 4/5=scroll up/down.
/// `modifiers`: bitmask (shift=4, alt=8, ctrl=16).
/// `sgr_pixels`: mode 1016, report pixel positions.
/// `cell_width` / `cell_height`: character cell dimensions in pixels.
pub fn encode<W: Write>(
    col: u16,
    row: u16,
    button: u8,
    press: bool,
    modifiers: u8,
    mode: Mode,
    sgr_pixels: bool,
    cell_width: u16,
    cell_height: u16,
    w: &mut W,
) -> core::fmt::Result {
    match mode {
        Mode::Off => Ok(()),
        Mode::X10 => {
            if !press {
                return Ok(());
            }
            let cb = 32u8.wrapping_add(button).wrapping_add(modifiers);
            write!(
                w,
                "\x1b[M{}{}{}",
                cb as char,
                (col.wrapping_add(33)) as u8 as char,
                (row.wrapping_add(33)) as u8 as char
            )
        },
        Mode::Normal | Mode::ButtonEvent | Mode::AnyEvent => {
            let cb = if press {
                32u8.wrapping_add(button).wrapping_add(modifiers)
            } else {
                35u8.wrapping_add(modifiers)
            };
            write!(
                w,
                "\x1b[M{}{}{}",
                cb as char,
                (col.wrapping_add(33)) as u8 as char,
                (row.wrapping_add(33)) as u8 as char
            )
        },
        Mode::Sgr => {
            let action = encode_sgr_action(button, press);
            let mods = modifiers as u32;
            write_sgr_event(
                action,
                col,
                row,
                mods,
                sgr_pixels,
                cell_width,
                cell_height,
                w,
            )
        },
        Mode::Urxvt => {
            let cb = if press {
                32u32
                    .wrapping_add(button as u32)
                    .wrapping_add(modifiers as u32)
            } else {
                35u32.wrapping_add(modifiers as u32)
            };
            write!(w, "\x1b[{};{};{}M", cb, col + 1, row + 1)
        },
        Mode::Utf8 => {
            let cb = if press {
                32u8.wrapping_add(button).wrapping_add(modifiers)
            } else if !press && button == 0 {
                35u8.wrapping_add(modifiers)
            } else {
                return Ok(());
            };
            let col_enc = utf8_encode(col.wrapping_add(33) as u32);
            let row_enc = utf8_encode(row.wrapping_add(33) as u32);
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

fn write_sgr_event<W: Write>(
    action: u32,
    col: u16,
    row: u16,
    mods: u32,
    sgr_pixels: bool,
    cell_width: u16,
    cell_height: u16,
    w: &mut W,
) -> core::fmt::Result {
    if sgr_pixels {
        let px_col = (col as u32).saturating_mul(cell_width as u32);
        let px_row = (row as u32).saturating_mul(cell_height as u32);
        write!(w, "\x1b[<{};{};{};{}M", action, px_col, px_row, mods)
    } else {
        write!(w, "\x1b[<{};{};{}M", action, col, row)
    }
}
