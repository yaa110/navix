use crate::term::cell::*;

use crate::term::vte::handler::TermHandler;
use crate::term::vte::types::SgrState;

pub fn apply(h: &mut TermHandler, params: &[u16]) {
    if params.is_empty() {
        h.sgr = SgrState::default();
        return;
    }
    let mut i = 0;
    while i < params.len() {
        match params[i] {
            0 => h.sgr = SgrState::default(),
            1 => h.sgr.flags |= FLAG_BOLD,
            2 => h.sgr.flags |= FLAG_DIM,
            3 => h.sgr.flags |= FLAG_ITALIC,
            4 => {
                if i + 1 < params.len() {
                    match params[i + 1] {
                        0 => {
                            h.sgr.flags &= !(FLAG_UNDERLINE
                                | FLAG_DOUBLE_UNDERLINE
                                | FLAG_CURLY_UNDERLINE
                                | FLAG_DOTTED_UNDERLINE
                                | FLAG_DASHED_UNDERLINE);
                        }
                        2 => h.sgr.flags |= FLAG_DOUBLE_UNDERLINE,
                        3 => h.sgr.flags |= FLAG_CURLY_UNDERLINE,
                        4 => h.sgr.flags |= FLAG_DOTTED_UNDERLINE,
                        5 => h.sgr.flags |= FLAG_DASHED_UNDERLINE,
                        _ => h.sgr.flags |= FLAG_UNDERLINE,
                    }
                    i += 1;
                } else {
                    h.sgr.flags |= FLAG_UNDERLINE;
                }
            }
            5 => h.sgr.flags |= FLAG_BLINK,
            6 => h.sgr.flags |= FLAG_RAPID_BLINK,
            7 => h.sgr.flags |= FLAG_INVERSE,
            8 => h.sgr.flags |= FLAG_HIDDEN,
            9 => h.sgr.flags |= FLAG_STRIKETHROUGH,
            21 => h.sgr.flags |= FLAG_DOUBLE_UNDERLINE,
            22 => h.sgr.flags &= !(FLAG_BOLD | FLAG_DIM),
            23 => h.sgr.flags &= !FLAG_ITALIC,
            24 => {
                h.sgr.flags &= !(FLAG_UNDERLINE
                    | FLAG_DOUBLE_UNDERLINE
                    | FLAG_CURLY_UNDERLINE
                    | FLAG_DOTTED_UNDERLINE
                    | FLAG_DASHED_UNDERLINE)
            }
            25 => h.sgr.flags &= !(FLAG_BLINK | FLAG_RAPID_BLINK),
            27 => h.sgr.flags &= !FLAG_INVERSE,
            28 => h.sgr.flags &= !FLAG_HIDDEN,
            29 => h.sgr.flags &= !FLAG_STRIKETHROUGH,
            30..=37 => h.sgr.fg = encode_palette((params[i] - 30) as u8),
            38 => {
                if i + 2 < params.len() && params[i + 1] == 2 {
                    if i + 5 < params.len() && (2..=8).contains(&params[i + 2]) {
                        h.sgr.fg = encode_rgb(
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                            params[i + 5] as u8,
                        );
                        i += 5;
                    } else {
                        h.sgr.fg = encode_rgb(
                            params[i + 2] as u8,
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                        );
                        i += 4;
                    }
                } else if i + 2 < params.len() && params[i + 1] == 5 {
                    h.sgr.fg = color_from_256(params[i + 2]);
                    i += 2;
                }
            }
            39 => h.sgr.fg = 0,
            40..=47 => h.sgr.bg = encode_palette((params[i] - 40) as u8),
            48 => {
                if i + 2 < params.len() && params[i + 1] == 2 {
                    if i + 5 < params.len() && (2..=8).contains(&params[i + 2]) {
                        h.sgr.bg = encode_rgb(
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                            params[i + 5] as u8,
                        );
                        i += 5;
                    } else {
                        h.sgr.bg = encode_rgb(
                            params[i + 2] as u8,
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                        );
                        i += 4;
                    }
                } else if i + 2 < params.len() && params[i + 1] == 5 {
                    h.sgr.bg = color_from_256(params[i + 2]);
                    i += 2;
                }
            }
            49 => h.sgr.bg = 0,
            51 => h.sgr.flags |= FLAG_FRAMED,
            52 => h.sgr.flags |= FLAG_ENCIRCLED,
            53 => h.sgr.flags |= FLAG_OVERLINED,
            54 => h.sgr.flags &= !(FLAG_FRAMED | FLAG_ENCIRCLED),
            55 => h.sgr.flags &= !FLAG_OVERLINED,
            58 => {
                if i + 2 < params.len() && params[i + 1] == 2 {
                    if i + 5 < params.len() && (2..=8).contains(&params[i + 2]) {
                        h.sgr.underline_color = encode_rgb(
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                            params[i + 5] as u8,
                        );
                        i += 5;
                    } else {
                        h.sgr.underline_color = encode_rgb(
                            params[i + 2] as u8,
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                        );
                        i += 4;
                    }
                } else if i + 2 < params.len() && params[i + 1] == 5 {
                    h.sgr.underline_color = color_from_256(params[i + 2]);
                    i += 2;
                }
            }
            59 => h.sgr.underline_color = 0,
            60..=65 => {}
            73 => {}
            74 => {}
            75 => {}
            90..=97 => h.sgr.fg = encode_palette((params[i] - 90 + 8) as u8),
            100..=107 => h.sgr.bg = encode_palette((params[i] - 100 + 8) as u8),
            _ => {}
        }
        i += 1;
    }
}

pub fn color_from_256(n: u16) -> u32 {
    let n = n as u32;
    if n < 8 {
        encode_palette(n as u8)
    } else if n < 16 {
        encode_palette((n - 8 + 8) as u8)
    } else if n < 232 {
        let idx = n - 16;
        encode_rgb(
            ((idx / 36) * 51) as u8,
            (((idx / 6) % 6) * 51) as u8,
            ((idx % 6) * 51) as u8,
        )
    } else {
        let gray = ((n - 232) * 10 + 8) as u8;
        encode_rgb(gray, gray, gray)
    }
}
