use std::sync::atomic::{AtomicU16, Ordering};

/// Reusable Seqlock (Sequence Lock) implementation for reader-writer synchronization
/// without blocking readers.
///
/// Excellent for lock-free single-writer multi-reader shared data.
pub struct SeqLock {
    seq: AtomicU16,
}

impl SeqLock {
    pub const fn new() -> Self {
        Self {
            seq: AtomicU16::new(0),
        }
    }
}

impl Default for SeqLock {
    fn default() -> Self {
        Self::new()
    }
}

impl SeqLock {
    /// Read data protected by the seqlock safely.
    ///
    /// The closure `read_fn` will be called up to `spin_limit` times.
    /// Returns `Some(T)` on success, or `None` if the read fails or spins out.
    #[inline]
    pub fn read<T, F>(&self, spin_limit: usize, mut read_fn: F) -> Option<T>
    where
        F: FnMut() -> T,
    {
        let mut spins = 0;
        loop {
            let s1 = self.seq.load(Ordering::Acquire);
            if s1 & 1 == 0 {
                let data = read_fn();
                let s2 = self.seq.load(Ordering::Acquire);
                if s2 == s1 {
                    return Some(data);
                }
            }
            spins += 1;
            if spins >= spin_limit {
                return None;
            }
            std::hint::spin_loop();
        }
    }

    /// Write data protected by the seqlock.
    ///
    /// Ensures that readers can detect that a write is in progress.
    #[inline]
    pub fn write<T, F>(&self, mut write_fn: F) -> T
    where
        F: FnMut() -> T,
    {
        let seq = self.seq.load(Ordering::Relaxed) & 0x1fff;
        self.seq.store(seq.wrapping_add(1), Ordering::Release);

        let result = write_fn();

        let final_seq = seq.wrapping_add(2) & 0x1fff;
        self.seq.store(final_seq, Ordering::Release);

        result
    }
}
