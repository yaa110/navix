use crate::term::scrollback::{Cell, ScrollbackBuffer};

pub struct ScrollbackIter<'a> {
    buffer: &'a ScrollbackBuffer,
    logical: usize,
    len: usize,
}

impl<'a> ScrollbackIter<'a> {
    pub fn new(buffer: &'a ScrollbackBuffer) -> Self {
        let len = buffer.len();
        Self {
            buffer,
            logical: 0,
            len,
        }
    }
}

impl<'a> Iterator for ScrollbackIter<'a> {
    type Item = ScrollbackRow;

    fn next(&mut self) -> Option<Self::Item> {
        if self.logical >= self.len {
            return None;
        }

        let mut cells = vec![Cell::BLANK; self.buffer.cols()];
        if let Some((wrapped, line_type)) = self.buffer.read_row(self.logical, &mut cells) {
            let row = ScrollbackRow {
                cells,
                wrapped,
                line_type,
            };
            self.logical += 1;
            Some(row)
        } else {
            None
        }
    }
}

pub struct ScrollbackRow {
    pub cells: Vec<Cell>,
    pub wrapped: bool,
    pub line_type: u8,
}
