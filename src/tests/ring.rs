use std::thread;

use crate::collections::RingBuffer;

#[test]
fn basic_push_pop() {
    let (rx, tx) = RingBuffer::new(64).into_split();
    tx.write(b"hello");
    let mut buf = [0u8; 32];
    let n = rx.read(&mut buf);
    assert_eq!(&buf[..n], b"hello");
}

#[test]
fn wrap_around() {
    let (rx, tx) = RingBuffer::new(8).into_split();
    tx.write(b"12345");
    let mut buf = [0u8; 32];
    assert_eq!(rx.read(&mut buf), 5);
    tx.write(b"abcde");
    let n = rx.read(&mut buf);
    assert_eq!(&buf[..n], b"abcde");
}

#[test]
fn multithreaded_stress() {
    let (rx, tx) = RingBuffer::new(1024 * 1024).into_split();
    let producer = thread::spawn(move || {
        for i in 0u64..100_000 {
            let bytes = i.to_le_bytes();
            tx.write(&bytes);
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
    assert_eq!(sum, (0u64..100_000).sum::<u64>());
}

#[test]
fn full_ring_does_not_overwrite_unread_data() {
    let (rx, tx) = RingBuffer::new(64).into_split();
    let payload = [b'A'; 63];
    assert_eq!(tx.write(&payload), 63);
    // Ring is full (capacity 64, max usable 63); further writes must return 0
    // without clobbering unread bytes.
    assert_eq!(tx.write(b"BBBB"), 0);
    let mut out = [0u8; 64];
    let n = rx.read(&mut out);
    assert_eq!(n, 63);
    assert_eq!(&out[..n], &payload);
}

#[test]
fn write_atomic_never_splits_sgr_mouse_sequence() {
    let (rx, tx) = RingBuffer::new(64).into_split();
    // Fill 60 of the 63 usable bytes, leaving only 3 bytes free (exact length of "\x1b[<").
    let filler = [b'X'; 60];
    assert_eq!(tx.write(&filler), 60);

    let sgr = b"\x1b[<0;11;6M";
    assert!(
        !tx.write_atomic(sgr),
        "atomic write must fail instead of writing truncated ESC[< prefix"
    );

    // Drain filler and verify zero partial SGR bytes leaked.
    let mut out = [0u8; 64];
    let n = rx.read(&mut out);
    assert_eq!(n, 60);
    assert_eq!(&out[..n], &filler);
    assert_eq!(rx.read(&mut out), 0);

    // Once space is available, the entire SGR sequence lands intact.
    assert!(tx.write_atomic(sgr));
    let n = rx.read(&mut out);
    assert_eq!(&out[..n], sgr);
}
