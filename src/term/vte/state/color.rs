use super::super::types::ColorEntry;

#[derive(Clone, Debug)]
pub struct ColorState {
    pub palette: [ColorEntry; 256],
    pub highlight_bg: Option<(u8, u8, u8)>,
    pub highlight_fg: Option<(u8, u8, u8)>,
    pub is_dark_scheme: bool,
}

impl Default for ColorState {
    fn default() -> Self {
        Self {
            palette: Self::xterm_palette(),
            highlight_bg: None,
            highlight_fg: None,
            is_dark_scheme: false,
        }
    }
}

impl ColorState {
    /// XTerm-compatible 256-colour palette.
    pub fn xterm_palette() -> [ColorEntry; 256] {
        let mut p = [ColorEntry::default(); 256];

        // ANSI 16 colours
        p[0] = ColorEntry { r: 0, g: 0, b: 0 };
        p[1] = ColorEntry { r: 187, g: 0, b: 0 };
        p[2] = ColorEntry { r: 0, g: 187, b: 0 };
        p[3] = ColorEntry {
            r: 187,
            g: 187,
            b: 0,
        };
        p[4] = ColorEntry { r: 0, g: 0, b: 187 };
        p[5] = ColorEntry {
            r: 187,
            g: 0,
            b: 187,
        };
        p[6] = ColorEntry {
            r: 0,
            g: 187,
            b: 187,
        };
        p[7] = ColorEntry {
            r: 187,
            g: 187,
            b: 187,
        };
        p[8] = ColorEntry {
            r: 85,
            g: 85,
            b: 85,
        };
        p[9] = ColorEntry {
            r: 255,
            g: 85,
            b: 85,
        };
        p[10] = ColorEntry {
            r: 85,
            g: 255,
            b: 85,
        };
        p[11] = ColorEntry {
            r: 255,
            g: 255,
            b: 85,
        };
        p[12] = ColorEntry {
            r: 85,
            g: 85,
            b: 255,
        };
        p[13] = ColorEntry {
            r: 255,
            g: 85,
            b: 255,
        };
        p[14] = ColorEntry {
            r: 85,
            g: 255,
            b: 255,
        };
        p[15] = ColorEntry {
            r: 255,
            g: 255,
            b: 255,
        };

        // 6×6×6 colour cube
        for i in 0..=5u8 {
            for j in 0..=5u8 {
                for k in 0..=5u8 {
                    let idx = 16 + (i as usize) * 36 + (j as usize) * 6 + (k as usize);
                    p[idx] = ColorEntry {
                        r: if i == 0 { 0 } else { i * 40 + 55 },
                        g: if j == 0 { 0 } else { j * 40 + 55 },
                        b: if k == 0 { 0 } else { k * 40 + 55 },
                    };
                }
            }
        }

        // Grayscale ramp
        for i in 232..=255u8 {
            let v = (i as usize - 232) * 10 + 8;
            p[i as usize] = ColorEntry {
                r: v as u8,
                g: v as u8,
                b: v as u8,
            };
        }

        p
    }
}
