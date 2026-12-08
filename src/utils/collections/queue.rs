use std::{
    ptr,
    sync::{
        Mutex,
        atomic::{AtomicPtr, AtomicUsize, Ordering},
    },
};

/// Bounded thread-safe queue for boxed commands.
///
/// Producer and consumer sides are lock-free with respect to each other;
/// per-side mutexes serialize concurrent producers or concurrent consumers so
/// `Queue<T>` is soundly `Send + Sync` for any `T: Send`.
#[derive(Debug)]
pub struct Queue<T> {
    slots: Box<[AtomicPtr<T>]>,
    mask: usize,
    _pad1: [u64; 8],
    head: AtomicUsize,
    push_lock: Mutex<()>,
    _pad2: [u64; 8],
    tail: AtomicUsize,
    pop_lock: Mutex<()>,
}

impl<T> Queue<T> {
    /// Creates a new instance of [`Queue`].
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.clamp(64, usize::MAX / 2).next_power_of_two();
        Self {
            slots: (0..capacity)
                .map(|_| AtomicPtr::new(ptr::null_mut()))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            mask: capacity - 1,
            _pad1: [0; 8],
            head: AtomicUsize::new(0),
            push_lock: Mutex::new(()),
            _pad2: [0; 8],
            tail: AtomicUsize::new(0),
            pop_lock: Mutex::new(()),
        }
    }

    /// Returns true if the push succeeded, false if the queue is full.
    pub fn push(&self, value: T) -> bool {
        let _guard = self.push_lock.lock().unwrap_or_else(|e| e.into_inner());
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= self.slots.len() {
            return false;
        }

        let ptr = Box::into_raw(Box::new(value));
        self.slots[head & self.mask].store(ptr, Ordering::Release);

        self.head.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// Returns None if the queue is empty.
    pub fn pop(&self) -> Option<T> {
        let _guard = self.pop_lock.lock().unwrap_or_else(|e| e.into_inner());
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail == head {
            return None;
        }

        let index = tail & self.mask;
        let ptr = self.slots[index].swap(ptr::null_mut(), Ordering::Acquire);
        if ptr.is_null() {
            return None;
        }

        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(unsafe { *Box::from_raw(ptr) })
    }
}

impl<T> Drop for Queue<T> {
    fn drop(&mut self) {
        while self.pop().is_some() {}
    }
}

unsafe impl<T: Send> Send for Queue<T> {}
unsafe impl<T: Send> Sync for Queue<T> {}
