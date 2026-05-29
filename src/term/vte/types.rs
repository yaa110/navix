#[derive(Clone, Default)]
pub struct SgrState {
    pub fg: u32,
    pub bg: u32,
    pub flags: u16,
    pub underline_color: u32,
}

#[derive(Clone)]
pub struct SavedState {
    pub col: usize,
    pub row: usize,
    pub sgr: SgrState,
}

#[derive(Default)]
pub struct OscState {
    pub buf: Vec<u8>,
}

#[derive(Clone, Copy, Default)]
pub struct ColorEntry {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

pub struct PendingResponse {
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct SavedMode {
    pub mode: u16,
    pub state: bool,
}
