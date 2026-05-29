const DEC_SPECIAL_GRAPHICS: [char; 256] = {
    let mut table = ['\0'; 256];
    let mut i = 0usize;
    while i < 256 {
        table[i] = i as u8 as char;
        i += 1;
    }
    table[0x5f] = '\u{00A0}';
    table[0x60] = '\u{25C6}';
    table[0x61] = '\u{2592}';
    table[0x62] = '\u{2409}';
    table[0x63] = '\u{240C}';
    table[0x64] = '\u{240D}';
    table[0x65] = '\u{240A}';
    table[0x66] = '\u{00B0}';
    table[0x67] = '\u{00B1}';
    table[0x68] = '\u{2424}';
    table[0x69] = '\u{240B}';
    table[0x6a] = '\u{2518}';
    table[0x6b] = '\u{2510}';
    table[0x6c] = '\u{250C}';
    table[0x6d] = '\u{2514}';
    table[0x6e] = '\u{253C}';
    table[0x6f] = '\u{23BA}';
    table[0x70] = '\u{23BB}';
    table[0x71] = '\u{2500}';
    table[0x72] = '\u{23BC}';
    table[0x73] = '\u{23BD}';
    table[0x74] = '\u{251C}';
    table[0x75] = '\u{2524}';
    table[0x76] = '\u{2534}';
    table[0x77] = '\u{252C}';
    table[0x78] = '\u{2502}';
    table[0x79] = '\u{2264}';
    table[0x7a] = '\u{2265}';
    table[0x7b] = '\u{03C0}';
    table[0x7c] = '\u{2260}';
    table[0x7d] = '\u{00A3}';
    table[0x7e] = '\u{00B7}';
    table
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Charset {
    Ascii,
    DecSpecialGraphics,
    British,
}

impl Default for Charset {
    fn default() -> Self {
        Self::Ascii
    }
}

impl Charset {
    pub fn translate(self, byte: u8) -> char {
        match self {
            Charset::Ascii => {
                if byte < 0x20 || byte == 0x7f {
                    ' '
                } else {
                    byte as char
                }
            },
            Charset::DecSpecialGraphics => DEC_SPECIAL_GRAPHICS[byte as usize],
            Charset::British => {
                if byte == 0x23 {
                    '\u{00A3}'
                } else {
                    Self::Ascii.translate(byte)
                }
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlMap {
    #[default]
    G0,
    G1,
    G2,
    G3,
}

#[derive(Clone, Debug)]
pub struct CharsetState {
    pub g0: Charset,
    pub g1: Charset,
    pub g2: Charset,
    pub g3: Charset,
    pub gl: GlMap,
    pub gr: GlMap,
    pub single_shift: Option<GlMap>,
}

impl Default for CharsetState {
    fn default() -> Self {
        Self {
            g0: Charset::Ascii,
            g1: Charset::DecSpecialGraphics,
            g2: Charset::DecSpecialGraphics,
            g3: Charset::DecSpecialGraphics,
            gl: GlMap::G0,
            gr: GlMap::G2,
            single_shift: None,
        }
    }
}

impl CharsetState {
    pub fn designator(&mut self, g: GlMap, final_byte: char) {
        let charset = match final_byte {
            '0' => Charset::DecSpecialGraphics,
            'A' => Charset::British,
            'B' => Charset::Ascii,
            _ => Charset::Ascii,
        };
        match g {
            GlMap::G0 => self.g0 = charset,
            GlMap::G1 => self.g1 = charset,
            GlMap::G2 => self.g2 = charset,
            GlMap::G3 => self.g3 = charset,
        }
    }

    pub fn current_gl(&self) -> Charset {
        match self.single_shift.unwrap_or(self.gl) {
            GlMap::G0 => self.g0,
            GlMap::G1 => self.g1,
            GlMap::G2 => self.g2,
            GlMap::G3 => self.g3,
        }
    }

    pub fn current_gr(&self) -> Charset {
        match self.gr {
            GlMap::G0 => self.g0,
            GlMap::G1 => self.g1,
            GlMap::G2 => self.g2,
            GlMap::G3 => self.g3,
        }
    }

    pub fn translate(&self, byte: u8) -> char {
        if byte < 0x80 {
            self.current_gl().translate(byte)
        } else {
            self.current_gr().translate(byte & 0x7f)
        }
    }

    pub fn lock_shift(&mut self, g: GlMap) {
        self.gl = g;
        self.single_shift = None;
    }

    pub fn lock_shift_gr(&mut self, g: GlMap) {
        self.gr = g;
        self.single_shift = None;
    }

    pub fn single_shift(&mut self, g: GlMap) {
        self.single_shift = Some(g);
    }

    pub fn shift_out(&mut self) {
        self.gl = GlMap::G1;
    }

    pub fn shift_in(&mut self) {
        self.gl = GlMap::G0;
    }
}
