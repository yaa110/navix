#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CsiParams {
    pub params: Vec<u16>,
    pub subparams: u32,
    pub intermediates: Vec<u8>,
    pub final_byte: char,
}

impl CsiParams {
    pub fn new(params: &[u16], subparams: u32, intermediates: &[u8], final_byte: char) -> Self {
        Self {
            params: params.to_vec(),
            subparams,
            intermediates: intermediates.to_vec(),
            final_byte,
        }
    }

    pub fn get(&self, index: usize, default: u16) -> u16 {
        self.params
            .get(index)
            .copied()
            .filter(|&p| p > 0)
            .unwrap_or(default)
    }

    pub fn cursor_row(&self) -> u16 {
        self.get(0, 1)
    }

    pub fn cursor_col(&self) -> u16 {
        self.get(1, 1)
    }

    pub fn has_intermediate(&self, byte: u8) -> bool {
        self.intermediates.first() == Some(&byte)
    }
}
