use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use crate::collections::Queue;

#[test]
fn test_basic_push_pop() {
    let queue = Queue::new(64);

    assert!(queue.push(10));
    assert!(queue.push(20));

    assert_eq!(queue.pop(), Some(10));
    assert_eq!(queue.pop(), Some(20));
    assert_eq!(queue.pop(), None);
}

#[test]
fn test_capacity_and_full() {
    // The queue rounds up to 64 or the next power of two.
    let capacity = 64;
    let queue = Queue::new(capacity);

    for i in 0..capacity {
        assert!(queue.push(i), "Failed to push item {}", i);
    }

    // The next push should fail
    assert!(!queue.push(999), "Queue should be full");

    // Pop one, then we should be able to push one
    assert_eq!(queue.pop(), Some(0));
    assert!(queue.push(999));
}

#[test]
fn test_wrapping() {
    let queue = Queue::new(64);
    for i in 0..1000 {
        queue.push(i);
        assert_eq!(queue.pop(), Some(i));
    }
    assert_eq!(queue.pop(), None);
}

#[test]
fn test_drop_cleanup() {
    static DROP_COUNT: AtomicUsize = AtomicUsize::new(0);

    struct DropTracker;
    impl Drop for DropTracker {
        fn drop(&mut self) {
            DROP_COUNT.fetch_add(1, Ordering::SeqCst);
        }
    }

    {
        let queue = Queue::new(64);
        queue.push(DropTracker);
        queue.push(DropTracker);
    }

    assert_eq!(DROP_COUNT.load(Ordering::SeqCst), 2);
}

#[test]
fn test_spsc_concurrency() {
    let queue = Arc::new(Queue::new(128));
    let q_clone = Arc::clone(&queue);
    let count = 100_000;

    // Producer thread
    let producer = thread::spawn(move || {
        for i in 0..count {
            while !q_clone.push(i) {
                thread::yield_now();
            }
        }
    });

    // Consumer thread
    let consumer = thread::spawn(move || {
        let mut expected = 0;
        while expected < count {
            if let Some(val) = queue.pop() {
                assert_eq!(val, expected);
                expected += 1;
            }
        }
    });

    producer.join().unwrap();
    consumer.join().unwrap();
}
