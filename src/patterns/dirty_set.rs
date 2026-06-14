use std::sync::atomic::{AtomicU64, Ordering};

/// Unified dirty row tracking for terminal grid
///
/// Uses bitset: 1 bit per physical row, 64 rows per u64 word
/// Writer (PTY thread): marks rows dirty via fetch_or
/// Reader (render thread): consumes and clears via swap
pub struct DirtySet {
    /// One u64 per 64 rows (one bit per row)
    words: Vec<AtomicU64>,

    /// Total rows this tracks
    total_rows: usize,
}

impl DirtySet {
    /// Create new dirty set for `total_rows`
    pub fn new(total_rows: usize) -> Self {
        let num_words = total_rows.div_ceil(64);
        let mut words = Vec::with_capacity(num_words);

        for _ in 0..num_words {
            words.push(AtomicU64::new(0));
        }

        Self { words, total_rows }
    }

    /// Mark a row as dirty (can be called from any thread)
    #[inline]
    pub fn mark_dirty(&self, row: usize) {
        if row >= self.total_rows {
            return;
        }

        let word_idx = row / 64;
        let bit = row % 64;
        self.words[word_idx].fetch_or(1u64 << bit, Ordering::Release);
    }

    /// Mark multiple rows as dirty
    #[inline]
    pub fn mark_dirty_range(&self, start: usize, end: usize) {
        for row in start..end.min(self.total_rows) {
            self.mark_dirty(row);
        }
    }

    /// Get and clear a dirty word (consume from render thread)
    /// Returns u64 where each bit = 1 means row is dirty
    #[inline]
    pub fn consume_word(&self, word_idx: usize) -> u64 {
        if word_idx < self.words.len() {
            self.words[word_idx].swap(0, Ordering::AcqRel)
        } else {
            0
        }
    }

    /// Clear all dirty bits
    pub fn clear_all(&self) {
        for word in self.words.iter() {
            word.store(0, Ordering::Release);
        }
    }

    /// Iterate over all dirty rows efficiently
    pub fn dirty_rows(&self) -> DirtyRowIter {
        let mut dirty_words = Vec::with_capacity(self.words.len());

        for (idx, word) in self.words.iter().enumerate() {
            let mask = word.swap(0, Ordering::AcqRel);
            if mask != 0 {
                dirty_words.push((idx, mask));
            }
        }

        let current_mask = dirty_words.first().map(|(_, m)| *m).unwrap_or(0);
        DirtyRowIter {
            dirty_words,
            current_word_idx: 0,
            current_mask,
            current_row_offset: 0,
        }
    }

    pub fn num_words(&self) -> usize {
        self.words.len()
    }

    pub fn total_rows(&self) -> usize {
        self.total_rows
    }
}

/// Iterator over dirty rows
pub struct DirtyRowIter {
    dirty_words: Vec<(usize, u64)>,
    current_word_idx: usize,
    current_mask: u64,
    current_row_offset: usize,
}

impl Iterator for DirtyRowIter {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        while self.current_mask == 0 {
            self.current_word_idx += 1;
            if self.current_word_idx >= self.dirty_words.len() {
                return None;
            }
            self.current_mask = self.dirty_words[self.current_word_idx].1;
            self.current_row_offset = 0;
        }

        // Find next set bit
        let bit = self.current_mask.trailing_zeros() as usize;
        self.current_mask &= !(1u64 << bit);

        let word_idx = self.dirty_words[self.current_word_idx].0;
        Some(word_idx * 64 + bit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mark_and_consume() {
        let dirty = DirtySet::new(256);

        dirty.mark_dirty(5);
        dirty.mark_dirty(100);

        let word0 = dirty.consume_word(0);
        assert_eq!(word0 & (1u64 << 5), 1u64 << 5);

        let word1 = dirty.consume_word(1);
        assert_eq!(word1 & (1u64 << 36), 1u64 << 36);
    }

    #[test]
    fn test_dirty_rows_iter() {
        let dirty = DirtySet::new(256);

        for &row in &[5, 10, 100, 200] {
            dirty.mark_dirty(row);
        }

        let dirty_rows: Vec<_> = dirty.dirty_rows().collect();
        assert_eq!(dirty_rows, vec![5, 10, 100, 200]);
    }
}
