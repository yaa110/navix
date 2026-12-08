use crate::term::vte::{handler::TermHandler, types::SixelData};

const DCS_BUFFER_MAX: usize = 8 * 1024 * 1024;

pub fn dispatch_hook(
    handler: &mut TermHandler,
    _params: &[u16],
    _subparams: u32,
    intermediates: &[u8],
    ignore: bool,
    final_byte: char,
) {
    if ignore {
        handler.parser.dcs_buf.clear();
        handler.parser.dcs_intermediates_len = 0;
        return;
    }
    handler.parser.dcs_buf.clear();
    handler.parser.dcs_intermediates_len = intermediates.len().min(2) as u8;
    if handler.parser.dcs_intermediates_len > 0 {
        handler.parser.dcs_intermediates[0] = intermediates[0];
    }
    if handler.parser.dcs_intermediates_len > 1 {
        handler.parser.dcs_intermediates[1] = intermediates[1];
    }
    if !handler.parser.dcs_buf.is_empty() {
        handler.parser.dcs_buf.clear();
    }
    handler.parser.dcs_buf.push(final_byte as u8);
}

pub fn dispatch_put(handler: &mut TermHandler, byte: u8) {
    if handler.parser.dcs_buf.len() < DCS_BUFFER_MAX {
        handler.parser.dcs_buf.push(byte);
    }
}

pub fn dispatch_unhook(handler: &mut TermHandler) {
    if handler.parser.dcs_buf.is_empty() {
        return;
    }

    // First byte is the DCS final byte (stored in dispatch_hook)
    let dcs_type = handler.parser.dcs_buf[0] as char;
    let has_intermediate = handler.parser.dcs_intermediates_len > 0;
    let intermediate0 = if has_intermediate {
        handler.parser.dcs_intermediates[0]
    } else {
        0
    };
    let payload: Vec<u8> = handler.parser.dcs_buf[1..].to_vec();
    handler.parser.dcs_buf.clear();

    match dcs_type {
        'q' => {
            // Sixel Graphics or DECRQSS
            if has_intermediate && intermediate0 == b'$' {
                // DECRQSS — Request Status String
                handle_decrqss(handler, &payload);
            } else if has_intermediate && intermediate0 == b'+' {
                // XTGETTCAP — Query terminfo capabilities
                handle_xtgettcap(handler, &payload);
            } else {
                // Sixel Graphics — store structured data for renderer.
                //
                // TODO: The renderer should:
                // 1. Decode the sixel pixel data (RLE-compressed rows per color)
                // 2. Convert to an RGBA texture
                // 3. Render at the current cursor position, occupying (width/cell_width) ×
                //    (height/cell_height) character cells
                // 4. Support scrolling with the grid (images move with scrollback)
                // 5. Handle transparency (sixel supports 0% transparent pixels)
                if !payload.is_empty() {
                    let (width, height) = parse_sixel_dimensions(&payload);
                    handler.graphics.sixel_data = Some(SixelData {
                        width,
                        height,
                        pixel_data: payload.to_vec(),
                    });
                }
            }
        },
        '+' => {
            // XTGETTCAP (unsupported)
            let pt = String::from_utf8_lossy(&payload);
            let response = format!("\x1bP0+r{}\x1b\\", pt);
            handler.queue_response_always(response.as_bytes());
        },
        '$' => {
            // DECRQSS
            handle_decrqss(handler, &payload);
        },
        _ => {
            // Unknown DCS — ignore
        },
    }
}

fn handle_decrqss(handler: &mut TermHandler, payload: &[u8]) {
    // DECRQSS payload is the final command string being queried:
    // "m" -> SGR, " q" -> DECSCUSR, "r" -> DECSTBM, "s" -> DECSLRM
    match payload {
        b"m" => handler.respond_decrqss(0),
        b" q" => handler.respond_decrqss(1),
        b"r" => handler.respond_decrqss(2),
        b"s" => handler.respond_decrqss(3),
        _ => {
            handler.queue_response_always(b"\x1bP0$r\x1b\\");
        },
    }
}

fn hex_decode(hex: &str) -> Option<String> {
    if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).ok()?;
        out.push(u8::from_str_radix(s, 16).ok()?);
    }
    String::from_utf8(out).ok()
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{:02X}", b);
    }
    out
}

fn handle_xtgettcap(handler: &mut TermHandler, payload: &[u8]) {
    let text = String::from_utf8_lossy(payload);
    for cap_hex in text.split(';') {
        if cap_hex.is_empty() {
            continue;
        }
        let val: Option<&[u8]> = hex_decode(cap_hex).and_then(|name| match name.as_str() {
            "TN" | "name" => Some(b"xterm-256color".as_slice()),
            "RGB" => Some(b"8/8/8".as_slice()),
            "Tc" => Some(b"".as_slice()),
            "colors" | "Co" => Some(b"256".as_slice()),
            "Smulx" => Some(b"\x1b[4:%p1%dm".as_slice()),
            "Setulc" => {
                Some(b"\x1b[58:2::%p1%{65536}%/%d:%p1%{256}%/%{255}%&%d:%p1%{255}%&%d%;m".as_slice())
            },
            _ => None,
        });
        if let Some(v) = val {
            let resp = if v.is_empty() {
                format!("\x1bP1+r{}\x1b\\", cap_hex)
            } else {
                format!("\x1bP1+r{}={}\x1b\\", cap_hex, hex_encode(v))
            };
            handler.queue_response_always(resp.as_bytes());
        } else {
            let resp = format!("\x1bP0+r{}\x1b\\", cap_hex);
            handler.queue_response_always(resp.as_bytes());
        }
    }
}

/// Parses sixel dimensions from the DCS header.
/// Sixel format starts with "#" followed by parameters separated by ';'.
/// Common format: "#<width>;<height>q" or "#0;0;q" (default size).
fn parse_sixel_dimensions(payload: &[u8]) -> (u16, u16) {
    if payload.is_empty() || payload[0] != b'#' {
        return (0, 0);
    }
    let params = &payload[1..];
    let mut width = 0u16;
    let mut height = 0u16;
    let mut param_idx = 0;
    for &b in params {
        if b == b';' || b == b'q' {
            param_idx += 1;
            continue;
        }
        if b.is_ascii_digit() {
            let val = (b - b'0') as u16;
            match param_idx {
                0 => width = width.saturating_mul(10).saturating_add(val),
                1 => height = height.saturating_mul(10).saturating_add(val),
                _ => break,
            }
        }
    }
    (width, height)
}
