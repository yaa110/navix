use crate::term::{
    scrollback,
    vte::{handler::TermHandler, types::SgrState},
};

pub fn apply(h: &mut TermHandler, params: &[u16], subparams: u32) {
    if params.is_empty() {
        h.sgr = SgrState::default();
        h.grid.set_erase_bg(0);
        return;
    }
    let mut i = 0;
    while i < params.len() {
        let p = params[i];
        let has_sub = i + 1 < params.len() && (subparams & (1 << (i + 1))) != 0;

        match p {
            0 => h.sgr = SgrState::default(),
            1 => h.sgr.flags |= scrollback::FLAG_BOLD,
            2 => h.sgr.flags |= scrollback::FLAG_DIM,
            3 => h.sgr.flags |= scrollback::FLAG_ITALIC,
            4 => {
                let ul_mask = scrollback::FLAG_UNDERLINE
                    | scrollback::FLAG_DOUBLE_UNDERLINE
                    | scrollback::FLAG_CURLY_UNDERLINE
                    | scrollback::FLAG_DOTTED_UNDERLINE
                    | scrollback::FLAG_DASHED_UNDERLINE;
                h.sgr.flags &= !ul_mask;
                if has_sub {
                    let sub = params[i + 1];
                    match sub {
                        0 => {},
                        2 => h.sgr.flags |= scrollback::FLAG_DOUBLE_UNDERLINE,
                        3 => h.sgr.flags |= scrollback::FLAG_CURLY_UNDERLINE,
                        4 => h.sgr.flags |= scrollback::FLAG_DOTTED_UNDERLINE,
                        5 => h.sgr.flags |= scrollback::FLAG_DASHED_UNDERLINE,
                        _ => h.sgr.flags |= scrollback::FLAG_UNDERLINE,
                    }
                    i += 1;
                } else {
                    h.sgr.flags |= scrollback::FLAG_UNDERLINE;
                }
            },
            5 => h.sgr.flags |= scrollback::FLAG_BLINK,
            6 => h.sgr.flags |= scrollback::FLAG_RAPID_BLINK,
            7 => h.sgr.flags |= scrollback::FLAG_INVERSE,
            8 => h.sgr.flags |= scrollback::FLAG_HIDDEN,
            9 => h.sgr.flags |= scrollback::FLAG_STRIKETHROUGH,
            21 => h.sgr.flags |= scrollback::FLAG_DOUBLE_UNDERLINE,
            22 => h.sgr.flags &= !(scrollback::FLAG_BOLD | scrollback::FLAG_DIM),
            23 => h.sgr.flags &= !scrollback::FLAG_ITALIC,
            24 => {
                h.sgr.flags &= !(scrollback::FLAG_UNDERLINE
                    | scrollback::FLAG_DOUBLE_UNDERLINE
                    | scrollback::FLAG_CURLY_UNDERLINE
                    | scrollback::FLAG_DOTTED_UNDERLINE
                    | scrollback::FLAG_DASHED_UNDERLINE)
            },
            25 => h.sgr.flags &= !(scrollback::FLAG_BLINK | scrollback::FLAG_RAPID_BLINK),
            27 => h.sgr.flags &= !scrollback::FLAG_INVERSE,
            28 => h.sgr.flags &= !scrollback::FLAG_HIDDEN,
            29 => h.sgr.flags &= !scrollback::FLAG_STRIKETHROUGH,
            30..=37 => h.sgr.fg = scrollback::encode_palette((p - 30) as u8),
            38 | 48 | 58 => {
                if let Some(color) = parse_color(params, subparams, &mut i) {
                    if p == 38 {
                        h.sgr.fg = color;
                    } else if p == 48 {
                        h.sgr.bg = color;
                    } else {
                        h.sgr.underline_color = color;
                    }
                }
            },
            39 => h.sgr.fg = 0,
            40..=47 => h.sgr.bg = scrollback::encode_palette((p - 40) as u8),
            49 => h.sgr.bg = 0,
            51 => h.sgr.flags |= scrollback::FLAG_FRAMED,
            52 => h.sgr.flags |= scrollback::FLAG_ENCIRCLED,
            53 => h.sgr.flags |= scrollback::FLAG_OVERLINED,
            54 => h.sgr.flags &= !(scrollback::FLAG_FRAMED | scrollback::FLAG_ENCIRCLED),
            55 => h.sgr.flags &= !scrollback::FLAG_OVERLINED,
            59 => h.sgr.underline_color = 0,
            60 => h.sgr.ideogram |= 0x01,
            61 => h.sgr.ideogram |= 0x02,
            62 => h.sgr.ideogram |= 0x04,
            63 => h.sgr.ideogram |= 0x08,
            64 => h.sgr.ideogram |= 0x10,
            65 => h.sgr.ideogram = 0,
            73 => h.sgr.super_sub = 1,
            74 => h.sgr.super_sub = 2,
            75 => h.sgr.super_sub = 0,
            90..=97 => h.sgr.fg = scrollback::encode_palette((p - 90 + 8) as u8),
            100..=107 => h.sgr.bg = scrollback::encode_palette((p - 100 + 8) as u8),
            _ => {},
        }
        i += 1;
    }
    h.grid.set_erase_bg(h.sgr.bg);
}

fn parse_color(params: &[u16], subparams: u32, i: &mut usize) -> Option<u32> {
    if *i + 1 >= params.len() {
        return None;
    }
    let is_colon = (subparams & (1 << (*i + 1))) != 0;
    let color_type = params[*i + 1];

    if color_type == 5 {
        if *i + 2 < params.len() {
            let color = color_from_256(params[*i + 2]);
            *i += 2;
            return Some(color);
        }
        return None;
    }

    if color_type == 2 {
        if is_colon {
            let mut j = *i + 2;
            while j < params.len() && (subparams & (1 << j)) != 0 {
                j += 1;
            }
            let sub_count = j - (*i + 1);
            if sub_count >= 4 {
                let offset = if sub_count >= 5 { 3 } else { 2 };
                let r = params[*i + offset] as u8;
                let g = params[*i + offset + 1] as u8;
                let b = params[*i + offset + 2] as u8;
                *i = j - 1;
                return Some(scrollback::encode_rgb(r, g, b));
            }
        } else {
            if *i + 4 < params.len() {
                let r = params[*i + 2] as u8;
                let g = params[*i + 3] as u8;
                let b = params[*i + 4] as u8;
                *i += 4;
                return Some(scrollback::encode_rgb(r, g, b));
            }
        }
    }
    None
}

pub fn color_from_256(n: u16) -> u32 {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let n = (n as u32).min(255);
    if n < 16 {
        scrollback::encode_palette(n as u8)
    } else if n < 232 {
        let idx = (n - 16) as usize;
        scrollback::encode_rgb(CUBE[idx / 36], CUBE[(idx / 6) % 6], CUBE[idx % 6])
    } else {
        let gray = ((n - 232) * 10 + 8) as u8;
        scrollback::encode_rgb(gray, gray, gray)
    }
}
