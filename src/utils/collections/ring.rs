use std::{
    cell::UnsafeCell,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Lock-free single-producer single-consumer ring buffer for PTY input.
///
/// # Safety
///
/// This type is `Send + Sync` because the producer only writes to slots in
/// `[tail, head)` and the consumer (worker thread) only reads from those
/// same slots, advancing `tail` after reads complete. The indices are atomics
/// with acquire/release ordering, guaranteeing happens-before between producer
/// writes and consumer reads.
#[derive(Debug)]
pub struct RingBuffer {
    buf: Box<[UnsafeCell<u8>]>,
    capacity: usize,
    mask: usize,
    _pad1: [u64; 8],
    head: AtomicUsize,
    _pad2: [u64; 8],
    tail: AtomicUsize,
}

/// Consumer half of the [`RingBuffer`].
#[derive(Debug)]
pub struct RingReadHalf(Arc<RingBuffer>);

/// Producer half of the [`RingBuffer`].
#[derive(Debug)]
pub struct RingWriteHalf(Arc<RingBuffer>);

impl RingBuffer {
    /// Creates a new device of [`RingBuffer`].
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(64).next_power_of_two();
        Self {
            buf: (0..capacity)
                .map(|_| UnsafeCell::new(0))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            capacity,
            mask: capacity - 1,
            _pad1: [0; 8],
            head: AtomicUsize::default(),
            _pad2: [0; 8],
            tail: AtomicUsize::default(),
        }
    }

    /// Creates a paired transmitter and receiver.
    pub fn into_split(self) -> (RingReadHalf, RingWriteHalf) {
        let ring = Arc::new(self);
        (RingReadHalf(Arc::clone(&ring)), RingWriteHalf(ring))
    }
}

impl RingReadHalf {
    /// Reads available data into `buf`.
    /// Returns the number of bytes read, or 0 if the ring is empty.
    pub fn read(&self, buf: &mut [u8]) -> usize {
        if buf.is_empty() {
            return 0;
        }

        let tail = self.0.tail.load(Ordering::Relaxed);
        let head = self.0.head.load(Ordering::Acquire);
        let available = head.wrapping_sub(tail);
        if available == 0 {
            return 0;
        }

        let n = available.min(buf.len());
        if n == 0 {
            return 0;
        }

        let start = tail & self.0.mask;
        let end = (tail + n) & self.0.mask;

        let ptr = self.0.buf.as_ptr() as *const u8;
        if start < end || start + n <= self.0.capacity {
            unsafe { ptr::copy_nonoverlapping(ptr.add(start), buf.as_mut_ptr(), n) };
        } else {
            let first = self.0.capacity - start;
            unsafe { ptr::copy_nonoverlapping(ptr.add(start), buf.as_mut_ptr(), first) };
            unsafe { ptr::copy_nonoverlapping(ptr, buf.as_mut_ptr().add(first), n - first) };
        }

        self.0.tail.store(tail.wrapping_add(n), Ordering::Release);
        n
    }
}

impl RingWriteHalf {
    /// Writes data into the ring.
    pub fn write(&self, data: &[u8]) -> usize {
        if data.is_empty() {
            return 0;
        }

        let max_cap = self.0.capacity - 1;
        let data = if data.len() > max_cap {
            &data[data.len() - max_cap..]
        } else {
            data
        };

        let n = data.len();
        let head = self.0.head.load(Ordering::Relaxed);
        let tail = self.0.tail.load(Ordering::Acquire);
        let used = head.wrapping_sub(tail);
        let free = self.0.capacity - used - 1;

        if n > free {
            let advance = n - free;
            self.0
                .tail
                .store(tail.wrapping_add(advance), Ordering::Release);
        }

        let start = head & self.0.mask;
        let ptr = self.0.buf.as_ptr() as *mut u8;

        if start + n <= self.0.capacity {
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), ptr.add(start), n) };
        } else {
            let cut = self.0.capacity - start;
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), ptr.add(start), cut) };
            unsafe { ptr::copy_nonoverlapping(data.as_ptr().add(cut), ptr, n - cut) };
        }

        self.0.head.store(head.wrapping_add(n), Ordering::Release);
        n
    }
}

unsafe impl Send for RingBuffer {}
unsafe impl Sync for RingBuffer {}
