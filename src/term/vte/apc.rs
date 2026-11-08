use crate::term::vte::{handler::TermHandler, types::KittyAction};

const APC_STATED_CAP: usize = 1024;
const APC_BUFFER_MAX: usize = 8 * 1024 * 1024;
/// Upper bound on queued Kitty graphics actions to prevent unbounded memory growth
/// from untrusted/streaming escape sequences. Oldest actions are dropped when exceeded.
const KITTY_ACTIONS_MAX: usize = 4096;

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
        if handler.parser.apc.buf.len() == 1 && byte == b'T' {
            handler.parser.apc.kind = ApcKind::KittyGraphics;
        }
    }
}

pub fn dispatch_end(handler: &mut TermHandler) {
    if handler.parser.apc.buf.is_empty() {
        return;
    }
    match handler.parser.apc.kind {
        ApcKind::KittyGraphics => handle_kitty_graphics(handler),
        ApcKind::Unknown => {},
    }
    handler.parser.apc.buf.clear();
}

/// Handles Kitty Graphics protocol (APC T ... ST).
///
/// Parses the APC payload and stores structured `KittyAction` in
/// `handler.kitty_graphics_actions` for the renderer to consume.
///
/// TODO: The renderer should:
/// 1. For Transmit: decode base64 payload, store in texture atlas
/// 2. For Display: calculate pixel position from (row, col) + cell metrics, place inline image
///    reference at that grid position
/// 3. For Delete: remove image from texture atlas
/// 4. For Query: report last displayed image ID via DCS response
fn handle_kitty_graphics(handler: &mut TermHandler) {
    let data = &handler.parser.apc.buf;
    if data.len() < 2 {
        return;
    }
    let payload = &data[1..];

    let mut action = 0u32;
    let mut image_id = 0u32;
    let mut image_number = 0u32;
    let mut placement_id = 0u32;
    let mut format = 0u32;
    let mut size = 0u32;
    let mut movement = 0u32;
    let mut delete_target = 0u32;
    let mut display_col = 0u32;
    let mut display_row = 0u32;
    let mut display_width = 0u32;
    let mut display_height = 0u32;
    let mut display_mode = 0u32;
    let mut payload_data = Vec::new();

    for token in payload.split(|&b| b == b' ' || b == b';') {
        if token.is_empty() {
            continue;
        }
        if let Some(v) = token.strip_prefix(b"a=") {
            action = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"i=") {
            image_id = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"I=") {
            image_number = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"p=") {
            placement_id = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"d=") {
            delete_target = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"f=") {
            format = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"s=") {
            size = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"v=") {
            movement = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"m=") {
            display_mode = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"c=") {
            display_width = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"r=") {
            display_height = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"C=") {
            display_col = parse_u32(v);
        } else if let Some(v) = token.strip_prefix(b"R=") {
            display_row = parse_u32(v);
        } else if !token.starts_with(b"t=")
            && !token.starts_with(b"s=")
            && !token.starts_with(b"v=")
        {
            payload_data.extend_from_slice(token);
        }
    }

    match action {
        100 => {
            // Delete
            push_kitty_action(
                handler,
                KittyAction::Delete {
                    target: delete_target,
                    image_id,
                    image_number,
                    placement_id,
                },
            );
        },
        106 => {
            // Query
            push_kitty_action(handler, KittyAction::Query);
        },
        _ => {
            // Transmit/Display
            if display_mode == 1 {
                push_kitty_action(
                    handler,
                    KittyAction::Display {
                        image_id,
                        placement_id,
                        col: display_col,
                        row: display_row,
                        width: display_width,
                        height: display_height,
                    },
                );
            } else if !payload_data.is_empty() {
                push_kitty_action(
                    handler,
                    KittyAction::Transmit {
                        image_id,
                        image_number,
                        placement_id,
                        format,
                        size,
                        movement,
                        data: payload_data,
                    },
                );
            }
        },
    }
}

fn parse_u32(v: &[u8]) -> u32 {
    v.iter().fold(0u32, |acc, &b| match b {
        b'0'..=b'9' => acc.saturating_mul(10).saturating_add((b - b'0') as u32),
        _ => acc,
    })
}

fn push_kitty_action(handler: &mut TermHandler, action: crate::term::vte::types::KittyAction) {
    let actions = &mut handler.graphics.kitty_actions;
    if actions.len() >= KITTY_ACTIONS_MAX {
        let drop_n = actions.len() - KITTY_ACTIONS_MAX + 1;
        actions.drain(0..drop_n);
    }
    actions.push(action);
}
