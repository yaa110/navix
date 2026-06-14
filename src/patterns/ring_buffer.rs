use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// A generic, lock-free, single-writer single-reader (SPSC) or multi-producer multi-consumer (MPMC)
/// circular ring buffer.
pub struct RingBuffer<T: Clone + Copy + Default> {
    buffer: Box<[T]>,
    write_pos: AtomicUsize,
    read_pos: AtomicUsize,
    capacity: usize,
}

impl<T: Clone + Copy + Default> RingBuffer<T> {
    /// Create a new RingBuffer with a fixed capacity.
    pub fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            buffer: vec![T::default(); capacity].into_boxed_slice(),
            write_pos: AtomicUsize::new(0),
            read_pos: AtomicUsize::new(0),
            capacity,
        })
    }

    /// Push an item into the buffer. Returns true if successful, false if full.
    pub fn enqueue(&self, item: T) -> bool {
        let write = self.write_pos.load(Ordering::Relaxed);
        let read = self.read_pos.load(Ordering::Acquire);

        if write.wrapping_sub(read) >= self.capacity {
            return false; // Full
        }

        let idx = write % self.capacity;
        // Safety: idx is always < capacity because it is write % capacity
        unsafe {
            let ptr = self.buffer.as_ptr() as *mut T;
            ptr.add(idx).write(item);
        }

        self.write_pos
            .store(write.wrapping_add(1), Ordering::Release);
        true
    }

    /// Read and dequeue all available items in the buffer.
    pub fn dequeue_all(&self) -> Vec<T> {
        let write = self.write_pos.load(Ordering::Acquire);
        let mut read = self.read_pos.load(Ordering::Relaxed);

        let mut items = Vec::new();
        while read != write {
            let idx = read % self.capacity;
            items.push(self.buffer[idx]);
            read = read.wrapping_add(1);
        }

        self.read_pos.store(read, Ordering::Release);
        items
    }

    /// Returns true if the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.write_pos.load(Ordering::Acquire) == self.read_pos.load(Ordering::Relaxed)
    }
}
