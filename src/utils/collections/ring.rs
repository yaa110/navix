use std::{
    cell::UnsafeCell,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Lock-free single-producer single-consumer ring buffer for PTY input.
///
/// # Safety
///
/// The producer only writes to free slots and advances `head`, while the
/// consumer only reads from occupied slots and advances `tail`. Per-side
/// mutexes serialize any concurrent callers on the same half so both halves
/// are soundly `Send + Sync` while remaining lock-free between producer and
/// consumer.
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
pub struct RingReadHalf {
    ring: Arc<RingBuffer>,
    lock: Mutex<()>,
}

/// Producer half of the [`RingBuffer`].
#[derive(Debug)]
pub struct RingWriteHalf {
    ring: Arc<RingBuffer>,
    lock: Mutex<()>,
}

impl RingBuffer {
    /// Creates a new device of [`RingBuffer`].
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.clamp(64, usize::MAX / 2).next_power_of_two();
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
        (
            RingReadHalf {
                ring: Arc::clone(&ring),
                lock: Mutex::new(()),
            },
            RingWriteHalf {
                ring,
                lock: Mutex::new(()),
            },
        )
    }
}

impl RingReadHalf {
    /// Reads available data into `buf`.
    /// Returns the number of bytes read, or 0 if the ring is empty.
    pub fn read(&self, buf: &mut [u8]) -> usize {
        if buf.is_empty() {
            return 0;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());

        let tail = self.ring.tail.load(Ordering::Relaxed);
        let head = self.ring.head.load(Ordering::Acquire);
        let available = head.wrapping_sub(tail);
        if available == 0 {
            return 0;
        }

        let n = available.min(buf.len());
        if n == 0 {
            return 0;
        }

        let start = tail & self.ring.mask;
        let ptr = self.ring.buf.as_ptr() as *const u8;
        if start + n <= self.ring.capacity {
            unsafe { ptr::copy_nonoverlapping(ptr.add(start), buf.as_mut_ptr(), n) };
        } else {
            let first = self.ring.capacity - start;
            unsafe { ptr::copy_nonoverlapping(ptr.add(start), buf.as_mut_ptr(), first) };
            unsafe { ptr::copy_nonoverlapping(ptr, buf.as_mut_ptr().add(first), n - first) };
        }

        self.ring
            .tail
            .store(tail.wrapping_add(n), Ordering::Release);
        n
    }
}

impl RingWriteHalf {
    /// Writes up to `data.len()` bytes into the ring without overwriting unread data.
    /// Returns the number of bytes actually written.
    pub fn write(&self, data: &[u8]) -> usize {
        if data.is_empty() {
            return 0;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());

        let head = self.ring.head.load(Ordering::Relaxed);
        let tail = self.ring.tail.load(Ordering::Acquire);
        let used = head.wrapping_sub(tail);
        let free = self.ring.capacity.saturating_sub(used).saturating_sub(1);
        let n = data.len().min(free);
        if n == 0 {
            return 0;
        }

        self.copy_in(head, &data[..n]);
        n
    }

    /// Writes `data` atomically (all-or-nothing) into the ring buffer.
    ///
    /// Returns `true` if all bytes were written, or `false` (writing zero bytes)
    /// when insufficient free space remains. Use for multi-byte escape sequences
    /// (e.g. SGR mouse reports `\x1b[<...M`) so a full ring can never truncate a
    /// sequence mid-flight and leak a partial prefix into the child PTY.
    pub fn write_atomic(&self, data: &[u8]) -> bool {
        if data.is_empty() {
            return true;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());

        let head = self.ring.head.load(Ordering::Relaxed);
        let tail = self.ring.tail.load(Ordering::Acquire);
        let used = head.wrapping_sub(tail);
        let free = self.ring.capacity.saturating_sub(used).saturating_sub(1);
        if free < data.len() {
            return false;
        }

        self.copy_in(head, data);
        true
    }

    fn copy_in(&self, head: usize, data: &[u8]) {
        let n = data.len();
        let start = head & self.ring.mask;
        let ptr = self.ring.buf.as_ptr() as *mut u8;

        if start + n <= self.ring.capacity {
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), ptr.add(start), n) };
        } else {
            let cut = self.ring.capacity - start;
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), ptr.add(start), cut) };
            unsafe { ptr::copy_nonoverlapping(data.as_ptr().add(cut), ptr, n - cut) };
        }

        self.ring
            .head
            .store(head.wrapping_add(n), Ordering::Release);
    }
}

unsafe impl Send for RingBuffer {}
unsafe impl Sync for RingBuffer {}
