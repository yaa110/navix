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
                // XTGETTCAP (unsupported)
                let pt = String::from_utf8_lossy(&payload);
                let response = format!("\x1bP0+r{}\x1b\\", pt);
                handler.queue_response_always(response.as_bytes());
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
    // DECRQSS payload is the DCS parameter string, e.g. "r" for SGR, "q" for cursor style
    if payload.is_empty() {
        return;
    }
    let kind = match payload[0] {
        b'r' => {
            // SGR query
            payload
                .get(1..)
                .and_then(|d| String::from_utf8_lossy(d).parse::<u16>().ok())
                .unwrap_or(0)
        },
        _ => String::from_utf8_lossy(payload).parse::<u16>().unwrap_or(0),
    };
    handler.respond_decrqss(kind);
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
