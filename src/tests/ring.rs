use std::thread;

use crate::collections::RingBuffer;

#[test]
fn basic_push_pop() {
    let (rx, tx) = RingBuffer::new(64).into_split();
    tx.write(b"hello").unwrap();
    let mut buf = [0u8; 32];
    let n = rx.read(&mut buf);
    assert_eq!(&buf[..n], b"hello");
}

#[test]
fn wrap_around() {
    let (rx, tx) = RingBuffer::new(8).into_split();
    tx.write(b"12345").unwrap();
    let mut buf = [0u8; 32];
    assert_eq!(rx.read(&mut buf), 5);
    tx.write(b"abcde").unwrap();
    let n = rx.read(&mut buf);
    assert_eq!(&buf[..n], b"abcde");
}

#[test]
fn multithreaded_stress() {
    let (rx, tx) = RingBuffer::new(1024 * 1024).into_split();
    let producer = thread::spawn(move || {
        for i in 0u64..100_000 {
            let bytes = i.to_le_bytes();
            tx.write(&bytes).unwrap();
        }
    });
    let consumer = thread::spawn(move || {
        let mut buf = [0u8; 8];
        let mut sum: u64 = 0;
        let mut count = 0u64;
        while count < 100_000 {
            let n = rx.read(&mut buf);
            if n == 8 {
                sum += u64::from_le_bytes(buf);
                count += 1;
            }
        }
        sum
    });
    producer.join().unwrap();
    let sum = consumer.join().unwrap();
    assert_eq!(sum, (0u64..100_000).sum());
}
