#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CsiParams<'a> {
    pub params: &'a [u16],
    pub subparams: u32,
    pub intermediates: &'a [u8],
    pub final_byte: char,
}

impl<'a> CsiParams<'a> {
    #[inline]
    pub fn new(
        params: &'a [u16],
        subparams: u32,
        intermediates: &'a [u8],
        final_byte: char,
    ) -> Self {
        Self {
            params,
            subparams,
            intermediates,
            final_byte,
        }
    }

    #[inline]
    pub fn get(&self, index: usize, default: u16) -> u16 {
        self.params
            .get(index)
            .copied()
            .filter(|&p| p > 0)
            .unwrap_or(default)
    }

    #[inline]
    pub fn cursor_row(&self) -> u16 {
        self.get(0, 1)
    }

    #[inline]
    pub fn cursor_col(&self) -> u16 {
        self.get(1, 1)
    }

    #[inline]
    pub fn has_intermediate(&self, byte: u8) -> bool {
        self.intermediates.contains(&byte)
    }
}
