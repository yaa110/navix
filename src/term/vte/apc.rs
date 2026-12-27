use std::{fs, mem, path::Path, str, sync::Arc};

use flate2::read::ZlibDecoder;
use rustc_hash::FxHashSet;

use crate::term::vte::{
    handler::TermHandler,
    state::{KITTY_MAX_PAYLOAD_BYTES, KittyChunkState, KittyImage, KittyPlacement},
};

const APC_STATED_CAP: usize = 1024;
const APC_BUFFER_MAX: usize = 16 * 1024 * 1024;

pub struct ApcState {
    pub buf: Vec<u8>,
    pub kind: ApcKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApcKind {
    Unknown,
    KittyGraphics,
}

impl Default for ApcState {
    fn default() -> Self {
        Self {
            buf: Vec::with_capacity(APC_STATED_CAP),
            kind: ApcKind::Unknown,
        }
    }
}

pub fn dispatch_start(handler: &mut TermHandler) {
    handler.parser.apc.buf.clear();
    handler.parser.apc.kind = ApcKind::Unknown;
}

pub fn dispatch_put(handler: &mut TermHandler, byte: u8) {
    if handler.parser.apc.buf.len() < APC_BUFFER_MAX {
        handler.parser.apc.buf.push(byte);
        if handler.parser.apc.buf.len() == 1 && byte == b'G' {
            handler.parser.apc.kind = ApcKind::KittyGraphics;
        }
    }
}

pub fn dispatch_end(handler: &mut TermHandler) {
    if handler.parser.apc.buf.is_empty() {
        return;
    }
    match handler.parser.apc.kind {
        ApcKind::KittyGraphics => {
            let buf = mem::take(&mut handler.parser.apc.buf);
            handle_kitty_graphics(handler, &buf);
            handler.parser.apc.buf = buf;
        },
        ApcKind::Unknown => {},
    }
    handler.parser.apc.buf.clear();
}

#[derive(Default)]
struct KittyParams {
    action: Option<u8>,
    quiet: u8,
    format: Option<u32>,
    medium: Option<u8>,
    compression: u8,
    image_id: u32,
    image_number: u32,
    placement_id: u32,
    width: u32,
    height: u32,
    more: bool,
    src_x: u32,
    src_y: u32,
    src_w: u32,
    src_h: u32,
    cell_x_offset: u32,
    cell_y_offset: u32,
    cols: u32,
    rows: u32,
    no_cursor_move: bool,
    z_index: i32,
    delete_selector: u8,
    x_pos: u32,
    y_pos: u32,
}

fn parse_params(control: &[u8]) -> KittyParams {
    let mut p = KittyParams::default();
    for pair in control.split(|&b| b == b',') {
        if pair.len() < 3 || pair[1] != b'=' {
            continue;
        }
        let key = pair[0];
        let val = &pair[2..];
        match key {
            b'a' => p.action = val.first().copied(),
            b'q' => p.quiet = parse_u32(val).min(2) as u8,
            b'f' => p.format = Some(parse_u32(val)),
            b't' => p.medium = val.first().copied(),
            b'o' => p.compression = val.first().copied().unwrap_or(0),
            b'i' => p.image_id = parse_u32(val),
            b'I' => p.image_number = parse_u32(val),
            b'p' => p.placement_id = parse_u32(val),
            b's' => p.width = parse_u32(val),
            b'v' => p.height = parse_u32(val),
            b'm' => p.more = parse_u32(val) != 0,
            b'x' => {
                let v = parse_u32(val);
                p.src_x = v;
                p.x_pos = v;
            },
            b'y' => {
                let v = parse_u32(val);
                p.src_y = v;
                p.y_pos = v;
            },
            b'w' => p.src_w = parse_u32(val),
            b'h' => p.src_h = parse_u32(val),
            b'X' => p.cell_x_offset = parse_u32(val),
            b'Y' => p.cell_y_offset = parse_u32(val),
            b'c' => p.cols = parse_u32(val),
            b'r' => p.rows = parse_u32(val),
            b'C' => p.no_cursor_move = parse_u32(val) != 0,
            b'z' => p.z_index = parse_i32(val),
            b'd' => p.delete_selector = val.first().copied().unwrap_or(b'a'),
            _ => {},
        }
    }
    p
}

/// Handles Kitty Graphics protocol (`ESC _ G <control>;<base64> ESC \`).
fn handle_kitty_graphics(handler: &mut TermHandler, data: &[u8]) {
    if data.len() < 2 || data[0] != b'G' {
        return;
    }
    let body = &data[1..];
    let (control, payload_b64) = match body.iter().position(|&b| b == b';') {
        Some(pos) => (&body[..pos], &body[pos + 1..]),
        None => (body, &[][..]),
    };

    let params = parse_params(control);

    // Continuation of an active multi-chunk transmission (`m=1` followed by `m=1`/`m=0`).
    if let Some(mut chunk) = handler.graphics.chunk.take() {
        let max_b64 = (KITTY_MAX_PAYLOAD_BYTES / 3) * 4 + 4;
        if chunk.payload.len() + payload_b64.len() <= max_b64 {
            chunk.payload.extend_from_slice(payload_b64);
        }
        if params.more {
            handler.graphics.chunk = Some(chunk);
            return;
        }
        chunk.payload = base64_decode_bytes(&chunk.payload);
        finish_transmission(handler, chunk);
        return;
    }

    let action = params.action.unwrap_or(b'T');
    match action {
        b'd' => handle_delete(handler, &params),
        b'p' => handle_put(handler, &params),
        b'q' | b't' | b'T' => {
            let payload = if params.more {
                payload_b64.to_vec()
            } else {
                base64_decode_bytes(payload_b64)
            };
            let chunk = KittyChunkState {
                action,
                quiet: params.quiet,
                format: params.format.unwrap_or(32),
                medium: params.medium.unwrap_or(b'd'),
                compression: params.compression,
                image_id: params.image_id,
                image_number: params.image_number,
                placement_id: params.placement_id,
                width: params.width,
                height: params.height,
                src_x: params.src_x,
                src_y: params.src_y,
                src_w: params.src_w,
                src_h: params.src_h,
                cell_x_offset: params.cell_x_offset,
                cell_y_offset: params.cell_y_offset,
                cols: params.cols,
                rows: params.rows,
                no_cursor_move: params.no_cursor_move,
                z_index: params.z_index,
                payload,
            };
            if params.more {
                handler.graphics.chunk = Some(chunk);
            } else {
                finish_transmission(handler, chunk);
            }
        },
        _ => {},
    }
}

fn finish_transmission(handler: &mut TermHandler, chunk: KittyChunkState) {
    let raw_bytes = match chunk.medium {
        b'd' => chunk.payload,
        b'f' | b't' => {
            let Ok(path_str) = str::from_utf8(&chunk.payload) else {
                send_response(
                    handler,
                    chunk.image_id,
                    chunk.placement_id,
                    chunk.quiet,
                    Err("EINVAL:invalid file path"),
                );
                return;
            };
            let path = Path::new(path_str.trim());
            let data = fs::read(path);
            if chunk.medium == b't' && path_str.contains("tty-graphics-protocol") {
                let _ = fs::remove_file(path);
            }
            match data {
                Ok(b) if b.len() <= KITTY_MAX_PAYLOAD_BYTES => b,
                Ok(_) => {
                    send_response(
                        handler,
                        chunk.image_id,
                        chunk.placement_id,
                        chunk.quiet,
                        Err("EFBIG:image too large"),
                    );
                    return;
                },
                Err(_) => {
                    send_response(
                        handler,
                        chunk.image_id,
                        chunk.placement_id,
                        chunk.quiet,
                        Err("ENOENT:cannot read file"),
                    );
                    return;
                },
            }
        },
        _ => {
            send_response(
                handler,
                chunk.image_id,
                chunk.placement_id,
                chunk.quiet,
                Err("ENOTSUP:unsupported transmission medium"),
            );
            return;
        },
    };

    let raw_bytes = match chunk.compression {
        0 => raw_bytes,
        b'z' => {
            use std::io::Read;
            let mut decoder =
                ZlibDecoder::new(raw_bytes.as_slice()).take((KITTY_MAX_PAYLOAD_BYTES as u64) + 1);
            let mut out = Vec::new();
            if decoder.read_to_end(&mut out).is_err() {
                send_response(
                    handler,
                    chunk.image_id,
                    chunk.placement_id,
                    chunk.quiet,
                    Err("EINVAL:invalid zlib payload"),
                );
                return;
            }
            if out.len() > KITTY_MAX_PAYLOAD_BYTES {
                send_response(
                    handler,
                    chunk.image_id,
                    chunk.placement_id,
                    chunk.quiet,
                    Err("EFBIG:decompressed image too large"),
                );
                return;
            }
            out
        },
        _ => {
            send_response(
                handler,
                chunk.image_id,
                chunk.placement_id,
                chunk.quiet,
                Err("ENOTSUP:unsupported compression"),
            );
            return;
        },
    };

    let decoded = match decode_image(chunk.format, chunk.width, chunk.height, &raw_bytes) {
        Ok(res) => res,
        Err(msg) => {
            send_response(
                handler,
                chunk.image_id,
                chunk.placement_id,
                chunk.quiet,
                Err(msg),
            );
            return;
        },
    };

    if chunk.action == b'q' {
        send_response(
            handler,
            chunk.image_id,
            chunk.placement_id,
            chunk.quiet,
            Ok(()),
        );
        return;
    }

    let (width, height, rgba) = decoded;
    let id = handler.graphics.alloc_id(chunk.image_id);
    handler.graphics.insert_image(KittyImage {
        id,
        number: chunk.image_number,
        width,
        height,
        rgba: Arc::new(rgba),
        last_used: 0,
    });

    if chunk.action == b'T' {
        place_image(
            handler,
            id,
            chunk.placement_id,
            width,
            height,
            chunk.src_x,
            chunk.src_y,
            chunk.src_w,
            chunk.src_h,
            chunk.cell_x_offset,
            chunk.cell_y_offset,
            chunk.cols,
            chunk.rows,
            chunk.no_cursor_move,
            chunk.z_index,
        );
    }

    send_response(handler, id, chunk.placement_id, chunk.quiet, Ok(()));
}

fn handle_put(handler: &mut TermHandler, params: &KittyParams) {
    let img_info = if params.image_id != 0 {
        handler
            .graphics
            .images
            .get(&params.image_id)
            .map(|i| (i.id, i.width, i.height))
    } else if params.image_number != 0 {
        handler
            .graphics
            .images
            .values()
            .filter(|i| i.number == params.image_number)
            .max_by_key(|i| i.last_used)
            .map(|i| (i.id, i.width, i.height))
    } else {
        None
    };

    let Some((id, width, height)) = img_info else {
        send_response(
            handler,
            params.image_id,
            params.placement_id,
            params.quiet,
            Err("ENOENT:image not found"),
        );
        return;
    };

    place_image(
        handler,
        id,
        params.placement_id,
        width,
        height,
        params.src_x,
        params.src_y,
        params.src_w,
        params.src_h,
        params.cell_x_offset,
        params.cell_y_offset,
        params.cols,
        params.rows,
        params.no_cursor_move,
        params.z_index,
    );
    send_response(handler, id, params.placement_id, params.quiet, Ok(()));
}

#[allow(clippy::too_many_arguments)]
fn place_image(
    handler: &mut TermHandler,
    image_id: u32,
    placement_id: u32,
    img_w: u32,
    img_h: u32,
    src_x: u32,
    src_y: u32,
    src_w: u32,
    src_h: u32,
    cell_x_offset: u32,
    cell_y_offset: u32,
    cols: u32,
    rows: u32,
    no_cursor_move: bool,
    z_index: i32,
) {
    let is_alt = handler.grid.is_alt;
    let (anchor_row, anchor_col) = if is_alt {
        (
            handler.grid.alt.state.cursor_row,
            handler.grid.alt.state.cursor_col,
        )
    } else {
        let first_row = handler.grid.scrollback().first_row();
        (first_row + handler.grid.cursor.row, handler.grid.cursor.col)
    };

    let cell_w = handler.grid.cell_width.max(1.0);
    let cell_h = handler.grid.cell_height.max(1.0);
    let eff_w = if src_w > 0 { src_w } else { img_w } as f32;
    let eff_h = if src_h > 0 { src_h } else { img_h } as f32;

    let (disp_cols, disp_rows) = match (cols, rows) {
        (c, r) if c > 0 && r > 0 => (c, r),
        (c, 0) if c > 0 => {
            let px_w = c as f32 * cell_w;
            let px_h = if eff_w > 0.0 {
                px_w * (eff_h / eff_w)
            } else {
                cell_h
            };
            (c, (px_h / cell_h).ceil().max(1.0) as u32)
        },
        (0, r) if r > 0 => {
            let px_h = r as f32 * cell_h;
            let px_w = if eff_h > 0.0 {
                px_h * (eff_w / eff_h)
            } else {
                cell_w
            };
            ((px_w / cell_w).ceil().max(1.0) as u32, r)
        },
        _ => (
            (eff_w / cell_w).ceil().max(1.0) as u32,
            (eff_h / cell_h).ceil().max(1.0) as u32,
        ),
    };

    handler.graphics.add_placement(KittyPlacement {
        image_id,
        placement_id,
        anchor_row,
        anchor_col,
        is_alt,
        src_x,
        src_y,
        src_w,
        src_h,
        cell_x_offset,
        cell_y_offset,
        cols: disp_cols,
        rows: disp_rows,
        explicit_cols: cols,
        explicit_rows: rows,
        z_index,
        saved_line: None,
        saved_row_in_line: 0,
    });

    if !no_cursor_move {
        let grid_cols = handler.grid.cols().max(1);
        for _ in 0..disp_rows.saturating_sub(1) {
            handler.grid.newline();
        }
        let end_col = (anchor_col + disp_cols as usize).min(grid_cols.saturating_sub(1));
        if is_alt {
            handler.grid.alt.state.cursor_col = end_col;
        } else {
            handler.grid.cursor.col = end_col;
        }
    }
}

fn handle_delete(handler: &mut TermHandler, params: &KittyParams) {
    let sel = if params.delete_selector == 0 {
        b'a'
    } else {
        params.delete_selector
    };
    let free_images = sel.is_ascii_uppercase();
    let lower = sel.to_ascii_lowercase();
    let is_alt = handler.grid.is_alt;
    let before = handler.graphics.placements.len();

    let (cur_row, cur_col) = if is_alt {
        (
            handler.grid.alt.state.cursor_row,
            handler.grid.alt.state.cursor_col,
        )
    } else {
        (handler.grid.cursor.row, handler.grid.cursor.col)
    };
    let first_row = if is_alt {
        0
    } else {
        handler.grid.scrollback().first_row()
    };
    let placement_row = |p: &KittyPlacement| {
        if p.is_alt {
            Some(p.anchor_row)
        } else {
            p.anchor_row.checked_sub(first_row)
        }
    };
    let viewport_top = if is_alt {
        0
    } else {
        handler
            .grid
            .scrollback()
            .len()
            .saturating_sub(handler.grid.rows())
    };

    match lower {
        b'a' => {
            handler.graphics.placements.retain(|p| p.is_alt != is_alt);
        },
        b'i' => {
            let pid = params.placement_id;
            handler.graphics.placements.retain(|p| {
                !(p.image_id == params.image_id && (pid == 0 || p.placement_id == pid))
            });
        },
        b'n' => {
            let target_ids: FxHashSet<u32> = handler
                .graphics
                .images
                .values()
                .filter(|img| img.number == params.image_number)
                .map(|img| img.id)
                .collect();
            let pid = params.placement_id;
            handler.graphics.placements.retain(|p| {
                !(target_ids.contains(&p.image_id) && (pid == 0 || p.placement_id == pid))
            });
        },
        b'c' => {
            handler.graphics.placements.retain(|p| {
                if p.is_alt != is_alt {
                    return true;
                }
                let Some(row) = placement_row(p) else {
                    return true;
                };
                let in_row = cur_row >= row && cur_row < row + p.rows as usize;
                let in_col = cur_col >= p.anchor_col && cur_col < p.anchor_col + p.cols as usize;
                !(in_row && in_col)
            });
        },
        b'p' => {
            let tx = params.x_pos.saturating_sub(1) as usize;
            let ty = viewport_top + params.y_pos.saturating_sub(1) as usize;
            handler.graphics.placements.retain(|p| {
                if p.is_alt != is_alt {
                    return true;
                }
                let Some(row) = placement_row(p) else {
                    return true;
                };
                let in_row = ty >= row && ty < row + p.rows as usize;
                let in_col = tx >= p.anchor_col && tx < p.anchor_col + p.cols as usize;
                !(in_row && in_col)
            });
        },
        b'x' => {
            let tx = params.x_pos.saturating_sub(1) as usize;
            handler.graphics.placements.retain(|p| {
                if p.is_alt != is_alt {
                    return true;
                }
                !(tx >= p.anchor_col && tx < p.anchor_col + p.cols as usize)
            });
        },
        b'y' => {
            let ty = viewport_top + params.y_pos.saturating_sub(1) as usize;
            handler.graphics.placements.retain(|p| {
                if p.is_alt != is_alt {
                    return true;
                }
                let Some(row) = placement_row(p) else {
                    return true;
                };
                !(ty >= row && ty < row + p.rows as usize)
            });
        },
        b'z' => {
            handler
                .graphics
                .placements
                .retain(|p| !(p.is_alt == is_alt && p.z_index == params.z_index));
        },
        _ => {},
    }

    if handler.graphics.placements.len() != before {
        handler.graphics.generation = handler.graphics.generation.wrapping_add(1);
    }
    if free_images {
        handler.graphics.prune_unreferenced_images();
    }
}

fn decode_image(
    format: u32,
    width: u32,
    height: u32,
    raw: &[u8],
) -> Result<(u32, u32, Vec<u8>), &'static str> {
    match format {
        100 => {
            let img = image::load_from_memory_with_format(raw, image::ImageFormat::Png)
                .map_err(|_| "EINVAL:invalid PNG data")?
                .to_rgba8();
            let (w, h) = img.dimensions();
            if w == 0 || h == 0 || w > 8192 || h > 8192 {
                return Err("EINVAL:invalid PNG dimensions");
            }
            Ok((w, h, img.into_raw()))
        },
        32 => {
            if width == 0 || height == 0 || width > 8192 || height > 8192 {
                return Err("EINVAL:invalid RGBA dimensions");
            }
            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or("EINVAL:dimension overflow")?;
            if raw.len() < expected {
                return Err("ENODATA:insufficient RGBA bytes");
            }
            Ok((width, height, raw[..expected].to_vec()))
        },
        24 => {
            if width == 0 || height == 0 || width > 8192 || height > 8192 {
                return Err("EINVAL:invalid RGB dimensions");
            }
            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(3))
                .ok_or("EINVAL:dimension overflow")?;
            if raw.len() < expected {
                return Err("ENODATA:insufficient RGB bytes");
            }
            let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for px in raw[..expected].as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            Ok((width, height, rgba))
        },
        _ => Err("ENOTSUP:unsupported image format"),
    }
}

fn send_response(
    handler: &mut TermHandler,
    image_id: u32,
    placement_id: u32,
    quiet: u8,
    status: Result<(), &str>,
) {
    match (status, quiet) {
        (Ok(()), 1 | 2) => return,
        (Err(_), 2) => return,
        _ => {},
    }
    let body = match status {
        Ok(()) => "OK",
        Err(e) => e,
    };
    let resp = match (image_id, placement_id) {
        (0, 0) => format!("\x1b_G;{body}\x1b\\"),
        (i, 0) => format!("\x1b_Gi={i};{body}\x1b\\"),
        (i, p) => format!("\x1b_Gi={i},p={p};{body}\x1b\\"),
    };
    handler.queue_response_always(resp.as_bytes());
}

fn parse_u32(v: &[u8]) -> u32 {
    v.iter().fold(0u32, |acc, &b| match b {
        b'0'..=b'9' => acc.saturating_mul(10).saturating_add((b - b'0') as u32),
        _ => acc,
    })
}

fn parse_i32(v: &[u8]) -> i32 {
    if let Some(rest) = v.strip_prefix(b"-") {
        -(parse_u32(rest).min(i32::MAX as u32) as i32)
    } else {
        parse_u32(v).min(i32::MAX as u32) as i32
    }
}

/// Decodes standard Base64 bytes directly into raw binary `Vec<u8>` (required
/// for binary PNG / RGB / RGBA payloads without UTF-8 conversion).
fn base64_decode_bytes(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for &b in input {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                // Reset any remaining padding bits so individually-padded
                // multi-chunk payloads decode seamlessly back-to-back.
                buf = 0;
                bits = 0;
                continue;
            },
            _ => continue,
        };
        buf = (buf << 6) | val as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    out
}
